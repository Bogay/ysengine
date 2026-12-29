// A sandboxed game: a game someone else made, run inside a sandboxed frame
// (web/frame.html, an <iframe sandbox> without allow-same-origin) with
// nothing it wasn't given, as `gay run --sandboxed` runs one on the desktop
// (crates/gay-core/src/sandbox.rs). The frame has no storage of its own (its
// origin is opaque), so everything the game keeps goes to the page that
// opened it, over a MessagePort: save slots, user:// files and secrets. That
// page, the launcher, decides where they live; the game never names the
// place. What the game may do beyond that is the launcher's `allow` list,
// read by the desktop's own code (web/engine/src/sandbox.rs).
//
// Messages the frame sends on the port (docs/frame.md):
//   {op: 'save', slot, data}            a slot written (data null: deleted)
//   {op: 'user', do: 'write', path, data}   a user:// file (text or bytes)
//   {op: 'user', do: 'remove', path}
//   {op: 'user', do: 'rename', path, to}
//   {op: 'user', do: 'mkdir', path}
//   {op: 'secret', name, value}         a secret kept, as web/secrets.js has it (value null: forgotten)
//   {op: 'open', url}                   the `open` effect, when allowed
//   {op: 'notify', effect}              a checked `notify` effect, when allowed

import { CoreGame } from './core-game.js';
import { openUrl } from './engine.js';
import { MemoryFolder } from './fs.js';
import { madeSecret } from './secrets.js';
import { checkNotify } from './notify.js';
import { loadedEngine } from './wasm.js';

/** user:// in a sandboxed frame: the files the launcher gave at the start,
 *  in memory, with every change sent to the launcher to keep. */
export class PortFolder extends MemoryFolder {
  /** @param {Record<string, string | Uint8Array>} files @param {(msg: any) => void} post */
  constructor(files, post) {
    super(files);
    this.post = post;
    this.kind = 'port';
  }

  async write(parts, data) {
    await super.write(parts, data);
    this.post({ op: 'user', do: 'write', path: parts.join('/'), data });
  }

  async rename(parts, to) {
    await super.rename(parts, to);
    this.post({ op: 'user', do: 'rename', path: parts.join('/'), to: to.join('/') });
  }

  async remove(parts) {
    await super.remove(parts);
    this.post({ op: 'user', do: 'remove', path: parts.join('/') });
  }

  async mkdir(parts) {
    await super.mkdir(parts);
    this.post({ op: 'user', do: 'mkdir', path: parts.join('/') });
  }
}

/** The game's secrets in a sandboxed frame: the ones the launcher gave,
 *  with every change sent to the launcher, which seals and keeps them
 *  (the frame has no key store). The same calls as web/secrets.js's vault. */
export class PortSecrets {
  constructor(secrets, post) {
    this.secrets = { ...secrets };
    this.post = post;
  }

  async all() { return { ...this.secrets }; }

  async set(name, value, most) {
    if (value == null) delete this.secrets[name];
    else if (!(name in this.secrets) && Object.keys(this.secrets).length >= most) return `more than ${most} secrets`;
    else this.secrets[name] = value;
    this.post({ op: 'secret', name, value: value ?? null });
    return null;
  }

  async make(name, most, hosts = []) {
    const now = Object.hasOwn(this.secrets, name) ? this.secrets[name] : undefined;
    const made = madeSecret(now, hosts);
    return made === now ? null : this.set(name, made, most);
  }
}

/** What a sandboxed game was given. `allow` is the launcher's list (words
 *  as `--allow` takes them, "all" or null); `post(msg)` sends to the
 *  launcher. */
export class Box {
  constructor({ allow = null, saves = {}, user = {}, secrets = {}, post }) {
    this.allow = allow;
    this.post = post;
    this.saves = { ...saves };
    this.user = new PortFolder(user, post);
    this.secrets = new PortSecrets(secrets, post);
    this.notifyAnswer = undefined;
    this.cache = null;
  }

  /** The allow list read against the game's hosts (the engine's
   *  sandboxAllow): {all, hosts, "public-only", capture, open, notify, secrets, net}.
   *  A list the engine can't read allows nothing. */
  rules(hosts = []) {
    const key = JSON.stringify(hosts);
    if (this.cache?.key === key) return this.cache.rules;
    let rules = JSON.parse(loadedEngine().sandboxAllow(JSON.stringify(this.allow ?? null), key));
    if (rules.error) {
      if (!this.warned) console.warn(`[sandbox] ${rules.error}: nothing is allowed`);
      this.warned = true;
      rules = JSON.parse(loadedEngine().sandboxAllow('null', key));
    }
    this.cache = { key, rules };
    return rules;
  }
}

/** A game that keeps to its Box. The core refuses what isn't allowed
 *  (`WebGame.sandbox`, web/frame.js): http hosts, sources and pictures. What
 *  the page carries out itself is checked here. */
export class SandboxedGame extends CoreGame {
  /** @param {ConstructorParameters<typeof CoreGame>[0]} opts @param {Box} box */
  constructor(opts, box) {
    super(opts);
    this.box = box;
  }

  /** What it is allowed, with its config's hosts (config `http` and its
   *  servers'). */
  allowed() {
    return this.box.rules([...[].concat(this.config?.http ?? []), ...(this.serverHosts ?? [])]);
  }

  saves() { return structuredClone(this.box.saves); }

  keepSlot(slot, data) {
    if (data == null) delete this.box.saves[slot];
    else this.box.saves[slot] = structuredClone(data);
    this.box.post({ op: 'save', slot, data });
  }

  /** user:// is the launcher's to keep. */
  async userFolder() { return this.box.user; }

  /** Pictures of the screen, handles to its files and engine://system.yaml
   *  and log.txt only with "capture". */
  async getFolder() {
    const folder = await super.getFolder();
    folder.noCapture = !this.allowed().capture;
    return folder;
  }

  /** Sources reach the system: a sandboxed game has none. */
  sourceEffect() {
    this.log('[source] sources are off in a sandboxed game: 1 dropped');
  }

  /** The launcher's secrets, or none at all without "secrets" allowed. */
  secrets() {
    if (this.allowed().secrets) return this.box.secrets;
    const refused = async () => 'not kept: a sandboxed game, without "secrets" allowed';
    return { all: async () => ({}), set: refused, make: refused };
  }

  notifyEffect(fx) {
    if (this.net) { this.log('[notify] notifications are off in online games: 1 dropped'); return; }
    let op;
    try { op = checkNotify(fx); } catch (e) { this.log(e.message); return; }
    if (!this.allowed().notify) { this.log(`[notify] ${op.op} (not shown: a sandboxed game, without "notify" allowed)`); return; }
    this.box.post({ op: 'notify', effect: fx });
  }

  answerNotify(input) {
    if (this.box.notifyAnswer === undefined) return;
    if (input.notify === undefined) input.notify = this.box.notifyAnswer;
    this.box.notifyAnswer = undefined;
  }

  /** The frame opens no tabs (no allow-popups): the launcher does, when
   *  the game is allowed. */
  openEffect(v) {
    const url = openUrl(v);
    if (typeof url !== 'string') { this.log(url.error); return; }
    if (this.net) { this.log(`[open] ${url}: off in online games`); return; }
    if (this.quiet) return;
    if (!this.allowed().open) { this.log(`[open] ${url} (not opened: a sandboxed game, without "open" allowed)`); return; }
    this.log(`[open] ${url}`);
    this.box.post({ op: 'open', url });
  }
}
