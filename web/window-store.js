// What games in windows keep across visits (web/windows.js): each game's
// save slots, user:// files and secrets in the page's private storage
// (OPFS), as the desktop keeps a sandboxed game's in a folder of its own in
// the player's data folder (crates/gay-packages/src/sandbox_storage.rs). One folder
// per game under gay-engine/games/, named as the desktop names it (the first
// 32 hex digits of the SHA-256 of who it is):
//   about.json     who it is, its title and when it last ran, for a list
//   identity.json  a signed game's first key and newest version
//   saves.json     its save slots, {slot: data}
//   user/          its user:// files
// Its secrets are sealed with a key of their own (web/secrets.js), under
// the name games:<folder>.
//
// Who a game is: `signer <did> id <id>` when the engine verified its
// signature, else `hash <hash>`. So a new version of a signed game keeps
// its saves, and a game of the same name from someone else doesn't get
// them. did:web has no key history, so the first key a game was signed
// with is kept: a domain that changes hands, or a new key, gets no saves.
// Its version may only go up, so an older, perhaps broken, version can't be
// slipped in to read them.

import { opfsFolder } from './fs.js';
import { SECRET_PREFIX, IdbKeys, SecretVault } from './secrets.js';

const BASE = ['gay-engine', 'games'];
const hex = (b) => [...new Uint8Array(b)].map((x) => x.toString(16).padStart(2, '0')).join('');

/** The folder name of the game known as `who` (sandbox_storage.rs Storage::of). */
export async function folderName(who) {
  return hex(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(who))).slice(0, 32);
}

/** Is version `a` older than `b`? Dot-separated numbers compared in turn
 *  (1.10.0 after 1.9.2); a -pre part comes before the plain version; parts
 *  that aren't numbers compare as text (sandbox_storage.rs older). */
export function older(a, b) {
  const split = (v) => {
    const s = String(v).replace(/^v+/, '');
    const i = s.indexOf('-');
    return [(i < 0 ? s : s.slice(0, i)).split('.'), i < 0 ? null : s.slice(i + 1)];
  };
  const [[am, ap], [bm, bp]] = [split(a), split(b)];
  for (let i = 0; i < Math.max(am.length, bm.length); i++) {
    const [x, y] = [am[i] ?? '0', bm[i] ?? '0'];
    const num = /^\d+$/.test(x) && /^\d+$/.test(y);
    const [p, q] = num ? [BigInt(x), BigInt(y)] : [x, y];
    if (p !== q) return p < q;
  }
  if (ap != null && bp == null) return true;
  return ap != null && bp != null && ap < bp;
}

/** Check a verified signature's key and version against the ones kept
 *  (`kept`: identity.json's value, or null): what to keep now, or an Error
 *  saying why this game doesn't get the storage (sandbox_storage.rs pin). */
export function pin(kept, v) {
  const [key, version, id] = [v.key ?? '', v.version ?? '', v.id ?? 'this game'];
  if (kept) {
    if ((kept.key ?? '') !== key) {
      return new Error(`${id} is signed with another key now (${key}, was ${kept.key ?? ''}): its saves stay with the old key's games (remove the kept game to start it afresh)`);
    }
    if (older(version, kept.version ?? '')) {
      return new Error(`${id} ${version} is older than ${kept.version}, which already ran here: an older version doesn't get a newer one's saves`);
    }
  }
  return { did: v.did, id: v.id, key, version };
}

/** What one game keeps, in memory: web/windows.js changes it and says what
 *  changed. */
export class Kept {
  constructor() {
    /** @type {Record<string, any>} */ this.saves = {};
    /** @type {Map<string, string | Uint8Array>} */ this.user = new Map();
    /** @type {Record<string, import('./secrets.js').Secret>} */ this.secrets = {};
  }
  savesChanged() {}
  /** @param {string} _path @param {string[]} [_gone] the paths that are no more */
  userChanged(_path, _gone = []) {}
  /** @param {string} _name @param {number} _most */
  secretChanged(_name, _most) {}
  /** Everything written so far is kept. */
  async settled() {}
}

/** Storage that lasts as long as the page: where the browser has no OPFS,
 *  and in tests. */
export class MemoryStore {
  constructor() { this.games = new Map(); }
  /** @returns {Promise<Kept>} */
  async open(who) {
    if (!this.games.has(who)) this.games.set(who, new Kept());
    return this.games.get(who);
  }
  async list() { return []; }
  async remove() { return false; }
}

class OpfsKept extends Kept {
  constructor(folder, vault, log) {
    super();
    Object.assign(this, { folder, vault, log });
    this.queue = Promise.resolve();
  }

  /** Writes run one after another, and a failed one is said, not thrown. */
  then_(what, f) {
    this.queue = this.queue.then(f).catch((e) => this.log(`${what} not kept: ${e.message ?? e}`));
  }

  savesChanged() {
    const text = JSON.stringify(this.saves);
    this.then_('saves', () => this.folder.write(['saves.json'], text));
  }

  userChanged(path, gone = []) {
    for (const p of gone) this.then_(`user://${p}`, () => this.folder.remove(['user', ...p.split('/')]).catch(() => {}));
    if (!this.user.has(path)) return;
    const data = this.user.get(path);
    this.then_(`user://${path}`, () => this.folder.write(['user', ...path.split('/')], data));
  }

  secretChanged(name, most) {
    const value = this.secrets[name] ?? null;
    this.then_(`secret ${name}`, async () => {
      const err = await this.vault.set(name, value, most);
      if (err) throw new Error(err);
    });
  }

  async settled() { await this.queue; }
}

/** Every file under `parts` of a folder, as [[path, bytes] ..]. */
async function tree(folder, parts, under = []) {
  const out = [];
  let entries;
  try { entries = await folder.list([...parts, ...under]); } catch { return out; }
  for (const e of entries) {
    if (e.dir) out.push(...await tree(folder, parts, [...under, e.name]));
    else out.push([[...under, e.name].join('/'), await folder.readBytes([...parts, ...under, e.name])]);
  }
  return out;
}

const readJson = async (folder, name) => {
  try { return JSON.parse(await folder.read([name])); } catch { return null; }
};

/** localStorage, or null where the page has none (a sandboxed frame). */
function pageStorage() {
  try { return globalThis.localStorage ?? null; } catch { return null; }
}

/** The page's own storage. `open` throws when a signed game's key or
 *  version doesn't follow what was kept; it gives memory (and says so)
 *  where the browser has no OPFS. */
export class OpfsStore {
  /** @param {{log?: (msg: string) => void, storage?: Storage, keys?: any}} [opts] */
  constructor({ log = () => {}, storage = pageStorage(), keys = undefined } = {}) {
    Object.assign(this, { log, storage, keys });
    this.memory = new MemoryStore();
    this.said = false;
  }

  /** @param {string} who @param {any} [signature] the engine's verdict @param {{title?: string, secrets?: boolean}} [opts] */
  async open(who, signature = null, { title = '', secrets = false } = {}) {
    const name = await folderName(who);
    let folder;
    try {
      folder = await opfsFolder([...BASE, name]);
    } catch (e) {
      if (!this.said) this.log(`games in windows keep their saves in memory here (${e.message ?? e})`);
      this.said = true;
      return this.memory.open(who);
    }
    if (signature?.verified === true) {
      const keep = pin(await readJson(folder, 'identity.json'), signature);
      if (keep instanceof Error) throw keep;
      await folder.write(['identity.json'], JSON.stringify(keep));
    }
    await folder.write(['about.json'], JSON.stringify({ who, title, signer: signature?.verified === true ? signature.did : null, ran: Date.now() }));
    const vault = new SecretVault(`games:${name}`, { storage: this.storage, keys: this.keys ?? new IdbKeys(), log: this.log });
    const kept = new OpfsKept(folder, vault, this.log);
    const saves = await readJson(folder, 'saves.json');
    if (saves && typeof saves === 'object' && !Array.isArray(saves)) kept.saves = saves;
    const text = new TextDecoder('utf-8', { fatal: true });
    for (const [path, bytes] of await tree(folder, ['user'])) {
      // Text comes back as text, as it was written.
      let v = bytes;
      try { v = text.decode(bytes); } catch { /* bytes */ }
      kept.user.set(path, v);
    }
    // The secrets are opened only for a game that is allowed them.
    if (secrets) {
      try { kept.secrets = await vault.all(); } catch (e) { this.log(`secrets are locked: ${e.message ?? e}`); }
    }
    return kept;
  }

  /** The games that keep something here: `[{folder, who, title, signer, ran,
   *  bytes, saves}]`, the newest run first. */
  async list() {
    let base;
    try { base = await opfsFolder(BASE); } catch { return []; }
    const out = [];
    for (const e of await base.list([])) {
      if (!e.dir) continue;
      const about = await readJson({ read: (p) => base.read([e.name, ...p]) }, 'about.json');
      if (!about) continue;
      const saves = await readJson({ read: (p) => base.read([e.name, ...p]) }, 'saves.json');
      let bytes = 0;
      for (const [, b] of await tree(base, [e.name])) bytes += b.byteLength;
      out.push({ folder: e.name, who: about.who, title: about.title ?? '', signer: about.signer ?? null, ran: about.ran ?? 0, bytes, saves: Object.keys(saves ?? {}).length });
    }
    return out.sort((a, b) => b.ran - a.ran);
  }

  /** Remove everything a game keeps (its folder name from `list`): its
   *  saves, its user:// files, its secrets and its pinned key. */
  async remove(folder) {
    if (typeof folder !== 'string' || !/^[0-9a-f]{32}$/.test(folder)) return false;
    let base;
    try { base = await opfsFolder(BASE); } catch { return false; }
    try { await base.remove([folder], true); } catch { return false; }
    try { this.storage?.removeItem(SECRET_PREFIX + `games:${folder}`); } catch { /* no storage */ }
    try { await (this.keys ?? new IdbKeys()).delete(`games:${folder}`); } catch { /* no key was kept */ }
    return true;
  }
}
