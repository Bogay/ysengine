// Games in windows of their own, in the browser: `{"game" "open" "id" ..
// "pack" hash "allow" [..] "display" "window"}` (the prelude's `launch`)
// runs a game package the game downloaded inside a sandboxed frame
// (web/frame.html, docs/frame.md) laid over the page, as the desktop runs
// one in a process of its own (crates/gay/src/launch.rs). The rules are the
// desktop's: only a game package this game loaded, one window per game,
// `send`, `pause`, `play`, `state` and `close` reach it, and it reports in
// `input.games.<id>` as `{"display" "window" "status"
// "running"|"paused"|"exited"|"failed" "code" n "error" why "messages" [..]
// "state" s}`. A sandboxed game can't open windows, an online game drops
// it and a hosted game only logs it.
//
// The frame is someone else's code. Everything it sends on its port is
// checked here before anything is done with it: what it may do is read
// from the `allow` list again (never from what the frame says), addresses
// and notifications go through the engine's own checks, and what it keeps
// has limits. The strip above the frame (the game's name, its signer and
// the close button) is this page's, drawn from the package's checked
// answer, so a game can't dress up as another.

import { loadEngine } from './wasm.js';
import { checkNotify, Notifier } from './notify.js';
import { OpfsStore, folderName } from './window-store.js';

/** Limits on what a game in a window keeps and says (docs/frame.md). */
export const LIMITS = {
  saves: 64, saveBytes: 4 << 20,           // slots, and JSON bytes of one
  userFiles: 4096, userBytes: 64 << 20,    // user:// files, and their bytes together
  pathBytes: 512,
  messages: 256, messageBytes: 1 << 20,    // to-host messages between two updates, and one's JSON
  stateBytes: 16 << 20,
  logChars: 2000,
};
/** How long a frame may take to say it is ready, and how long without a
 *  beat (web/frame.js sends two a second) before it is not answering. */
const READY_MS = 30_000;
const SLOW_MS = 2000;
const SANDBOX = 'allow-scripts allow-pointer-lock allow-downloads';
const ALLOW = 'fullscreen; gamepad; autoplay';

const CSS = `
.gay-window { position: fixed; inset: 0; z-index: 1000; display: flex; flex-direction: column; background: #0b0c10; color: #d8dce6; font: 14px/1.4 system-ui, sans-serif; }
.gay-window .strip { display: flex; align-items: center; gap: 12px; padding: 6px 10px; background: #1a1c25; border-bottom: 1px solid #2d3140; }
.gay-window .title { font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
.gay-window .signer { color: #8a91a3; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; flex: 1; }
.gay-window .signer.unsigned { color: #e0b060; }
.gay-window .note { color: #ff8a8a; white-space: nowrap; }
.gay-window button { font: inherit; color: inherit; background: #2a2f3d; border: 1px solid #3c4356; border-radius: 6px; padding: 2px 10px; cursor: pointer; }
.gay-window iframe { flex: 1; border: 0; width: 100%; min-height: 0; background: #000; }
`;

const jsonBytes = (v) => { try { return JSON.stringify(v)?.length ?? 0; } catch { return Infinity; } };
const SLOT = /^[A-Za-z0-9_-]{1,64}$/;

/** A user:// path from a frame, or null when it isn't one: relative, with
 *  no empty, `.` or `..` part and no backslash. */
export function userPath(p) {
  if (typeof p !== 'string' || !p || p.length > LIMITS.pathBytes || p.includes('\\') || p.includes('\0')) return null;
  const parts = p.split('/');
  return parts.some((s) => !s || s === '.' || s === '..') ? null : p;
}

/** Where games in windows keep things, for every game on the page (web/window-store.js). */
let pageStore = null;

const sizeOf = (v) => (typeof v === 'string' ? v.length : v.byteLength);

/** One game in a window. */
class FrameWindow {
  constructor(table, id) {
    this.table = table;
    this.id = id;
    this.who = '';
    this.hash = null;
    this.status = 'running';
    this.code = null;
    this.error = null;
    this.already = null;
    this.messages = [];
    this.state = undefined;
    this.news = true;
    this.port = null;
    this.shell = null;
    this.kept = null;       // what it keeps (the store's entry)
    this.rules = null;      // what it is allowed (the engine's sandboxAllow)
    this.lastBeat = 0;
    this.notifier = null;
  }

  running() { return this.status === 'running' || this.status === 'paused'; }

  fail(error) {
    if (!this.running()) return;
    this.status = 'failed';
    this.error = String(error).slice(0, LIMITS.logChars);
    this.news = true;
    this.note(this.error);
  }

  /** The game is over: its frame goes, its entry stays for the status. */
  end(code = 0) {
    if (this.running()) { this.status = 'exited'; this.code = code; this.news = true; }
    this.drop();
  }

  drop() {
    try { this.port?.postMessage({ op: 'close' }); } catch { /* gone */ }
    this.port?.close();
    this.port = null;
    if (this.onReady) removeEventListener('message', this.onReady);
    clearTimeout(this.readyTimer);
    this.shell?.remove();
    this.shell = null;
    this.notifier?.take({ op: 'cancel', id: null }, '');
  }

  note(text) {
    const n = this.shell?.querySelector('.note');
    if (n) n.textContent = text ?? '';
  }

  ask(msg) { this.port?.postMessage(msg); }

  /** Lay the strip and the frame over the page, and start the game once the
   *  frame says it is ready. */
  show(doc, title, signature, start) {
    if (!doc.getElementById('gay-window-style')) {
      const st = doc.createElement('style');
      st.id = 'gay-window-style';
      st.textContent = CSS;
      doc.head.append(st);
    }
    const el = (tag, cls, text) => {
      const e = doc.createElement(tag);
      if (cls) e.className = cls;
      if (text != null) e.textContent = text;
      return e;
    };
    const shell = el('div', 'gay-window');
    shell.dataset.id = this.id;
    const strip = el('div', 'strip');
    const signer = signature?.verified === true ? el('span', 'signer', `signed by ${signature.did}`) : el('span', 'signer unsigned', 'unsigned');
    const close = el('button', null, 'Close');
    close.type = 'button';
    close.onclick = () => this.end(0);
    strip.append(el('span', 'title', title), signer, el('span', 'note'), close);
    const frame = doc.createElement('iframe');
    frame.setAttribute('sandbox', SANDBOX);
    frame.allow = ALLOW;
    frame.title = title;
    shell.append(strip, frame);
    this.shell = shell;
    this.onReady = (e) => {
      if (e.source !== frame.contentWindow || e.data?.gay !== 'frame' || e.data.op !== 'ready') return;
      removeEventListener('message', this.onReady);
      clearTimeout(this.readyTimer);
      const ch = new MessageChannel();
      this.port = ch.port1;
      this.port.onmessage = (m) => { try { this.heard(m.data); } catch (err) { this.table.parent.log(`[launch] ${this.id}: ${err.message ?? err}`); } };
      frame.contentWindow.postMessage({ gay: 'frame', op: 'port' }, '*', [ch.port2]);
      this.lastBeat = Date.now();
      this.ask(start);
      frame.focus();
    };
    addEventListener('message', this.onReady);
    this.readyTimer = setTimeout(() => this.fail('its frame did not load (is frame.html served, with Access-Control-Allow-Origin on the engine\'s files?)'), READY_MS);
    frame.src = new URL('frame.html', import.meta.url).href;
    doc.body.append(shell);
  }

  /** A message from the frame: someone else's code wrote it. */
  heard(m) {
    if (!m || typeof m !== 'object' || typeof m.op !== 'string' || !this.port) return;
    const log = (t) => this.table.parent.log(`[launch] ${this.id}: ${t}`);
    switch (m.op) {
      case 'beat':
        this.lastBeat = Date.now();
        this.note(null);
        if (m.status === 'failed') this.fail(typeof m.error === 'string' ? m.error : 'it stopped');
        else if (m.status === 'exited') this.end(0);
        break;
      case 'started': break;
      case 'failed': this.fail(typeof m.error === 'string' ? m.error : 'it did not start'); break;
      case 'to-host':
        if (this.messages.length >= LIMITS.messages || jsonBytes(m.msg) > LIMITS.messageBytes) { log('a message to the host dropped: too many or too big'); break; }
        this.messages.push(m.msg ?? null);
        this.news = true;
        break;
      case 'state':
        if (jsonBytes(m.state) > LIMITS.stateBytes) { log('its state is too big to hand over'); break; }
        this.state = m.state ?? null;
        this.news = true;
        break;
      case 'log':
        if (typeof m.text === 'string') this.table.parent.log(`[${this.id}] ${m.text.slice(0, LIMITS.logChars)}`);
        break;
      case 'save': this.save(m, log); break;
      case 'user': this.user(m, log); break;
      case 'secret': this.secret(m, log); break;
      case 'open':
        if (!this.rules.open) { log('open dropped: not allowed'); break; }
        // The engine's own check of the address (http, https or mailto), and its way to open it.
        this.table.parent.openEffect(m.url);
        break;
      case 'notify': this.notify(m.effect, log); break;
    }
  }

  save(m, log) {
    const saves = this.kept.saves;
    if (typeof m.slot !== 'string' || !SLOT.test(m.slot)) { log('a save dropped: not a slot name'); return; }
    if (m.data == null) { delete saves[m.slot]; this.kept.savesChanged(); return; }
    if (jsonBytes(m.data) > LIMITS.saveBytes) { log(`save ${m.slot} dropped: more than ${LIMITS.saveBytes >> 20} MB`); return; }
    if (!(m.slot in saves) && Object.keys(saves).length >= LIMITS.saves) { log(`save ${m.slot} dropped: more than ${LIMITS.saves} slots`); return; }
    saves[m.slot] = m.data;
    this.kept.savesChanged();
  }

  user(m, log) {
    const files = this.kept.user;
    const path = userPath(m.path);
    if (!path) { log('a user:// change dropped: not a path inside user://'); return; }
    const under = (p) => [...files.keys()].filter((k) => k === p || k.startsWith(`${p}/`));
    switch (m.do) {
      case 'write': {
        if (typeof m.data !== 'string' && !(m.data instanceof Uint8Array)) { log(`user://${path} dropped: neither text nor bytes`); return; }
        let total = sizeOf(m.data);
        for (const [k, v] of files) if (k !== path) total += sizeOf(v);
        if (total > LIMITS.userBytes) { log(`user://${path} dropped: more than ${LIMITS.userBytes >> 20} MB in user://`); return; }
        if (!files.has(path) && files.size >= LIMITS.userFiles) { log(`user://${path} dropped: more than ${LIMITS.userFiles} files`); return; }
        files.set(path, m.data);
        this.kept.userChanged(path);
        break;
      }
      case 'remove': {
        const gone = under(path);
        for (const k of gone) files.delete(k);
        this.kept.userChanged(path, gone);
        break;
      }
      case 'rename': {
        const to = userPath(m.to);
        if (!to) { log('a user:// rename dropped: not a path inside user://'); return; }
        for (const k of under(path)) {
          const dest = to + k.slice(path.length);
          files.set(dest, files.get(k));
          files.delete(k);
          this.kept.userChanged(dest, [k]);
        }
        break;
      }
      case 'mkdir': break;   // a folder is there once a file is in it
    }
  }

  secret(m, log) {
    if (!this.rules.secrets) { log('a secret dropped: not allowed'); return; }
    // The engine's own check of a `secret` effect (its name, its value, its hosts, how many).
    const { value = null, hosts = null } = typeof m.value === 'object' ? m.value ?? {} : m;
    const r = JSON.parse(this.table.engine.secretSet(JSON.stringify({ secret: 'set', name: m.name, value, hosts })));
    if (r.error) { log(`a secret dropped: ${r.error}`); return; }
    const secrets = this.kept.secrets;
    if (r.value == null) delete secrets[r.name];
    else if (!(r.name in secrets) && Object.keys(secrets).length >= r.most) { log(`a secret dropped: more than ${r.most}`); return; }
    else secrets[r.name] = r.value;
    this.kept.secretChanged(r.name, r.most);
  }

  notify(effect, log) {
    if (!this.rules.notify) { log('a notification dropped: not allowed'); return; }
    let op;
    try { op = checkNotify(effect && typeof effect === 'object' ? effect : {}); } catch (e) { log(e.message); return; }
    // Asking for the permission is the launcher's own to do.
    if (op.op !== 'show' && op.op !== 'cancel') { log(`notify ${op.op} dropped: a game in a window shows and cancels only`); return; }
    this.notifier ??= new Notifier({ log });
    this.notifier.take(op, this.title);
  }

  /** Its entry in input.games. */
  entry() {
    this.news = false;
    const s = { display: 'window', status: this.status };
    if (this.code != null) s.code = this.code;
    if (this.error != null) s.error = this.error;
    if (this.already != null) s.already = this.already;
    if (this.messages.length) { s.messages = this.messages; this.messages = []; }
    if (this.state !== undefined) { s.state = this.state; this.state = undefined; }
    return s;
  }
}

/** A game's windows, by id (web/host.js Hosts hands `game` effects on). */
export class Windows {
  /** @param {any} parent the engine.js Game that opens them @param {{store?: any, doc?: Document}} [opts] */
  constructor(parent, { store = null, doc = globalThis.document } = {}) {
    this.parent = parent;
    this.given = store;
    this.doc = doc;
    this.windows = new Map();
    this.engine = null;
  }

  /** Where the games keep things: made when the first one opens (a page
   *  that opens none touches no storage). */
  get store() {
    return this.given ?? (pageStore ??= new OpfsStore({ log: (t) => console.log(`[launch] ${t}`) }));
  }

  /** Is this effect for a window: an open with "display" "window", or
   *  another op on the id of one? */
  takes(e) {
    return e.game === 'open' ? e.display === 'window' : this.windows.has(e.id);
  }

  answered() { return [...this.windows.values()].some((w) => w.news); }

  runsFrom(hash) { return [...this.windows.values()].some((w) => w.running() && w.hash === hash); }

  closeAll() {
    for (const w of this.windows.values()) w.drop();
    this.windows.clear();
  }

  status() {
    const now = Date.now();
    const out = {};
    for (const [id, w] of this.windows) {
      if (w.port && w.running()) {
        const quiet = now - w.lastBeat;
        if (quiet > SLOW_MS) w.note(`not answering for ${Math.floor(quiet / 1000)} s`);
      }
      out[id] = w.entry();
    }
    return out;
  }

  async effect(e) {
    const id = e.id;
    const p = this.parent;
    if (e.game === 'open') {
      if (p.net) { p.log(`[launch] ${id}: off in online games`); return; }
      if (p.headless || !this.doc) { p.log(`[launch] ${id} (not opened: not a page's own game)`); return; }
      this.windows.get(id)?.drop();
      const w = new FrameWindow(this, id);
      this.windows.set(id, w);
      try {
        await this.open(w, e);
      } catch (err) {
        w.status = 'failed';
        w.error = err.message ?? String(err);
      }
      return;
    }
    const w = this.windows.get(id);
    if (!w) return;
    switch (e.game) {
      case 'send': w.ask({ op: 'send', msg: e.message ?? null }); break;
      case 'pause': case 'play':
        if (!w.running()) break;
        w.ask({ op: e.game });
        w.status = e.game === 'pause' ? 'paused' : 'running';
        w.news = true;
        break;
      case 'state': w.ask(e.paths && typeof e.paths === 'object' ? { op: 'state', paths: e.paths } : { op: 'state' }); break;
      case 'close':
        w.drop();
        this.windows.delete(id);
        break;
      default: p.log(`[launch] ${id}: a game in a window answers send, pause, play, state and close, not ${JSON.stringify(e.game)}`);
    }
  }

  /** The games that keep something on this page's origin, and the removal
   *  of one's (not while it runs in a window): web/window-store.js. */
  keptGames() { return this.store.list(); }
  async forget(folder) {
    for (const w of this.windows.values()) if (w.running() && await folderName(w.who) === folder) return false;
    return this.store.remove(folder);
  }

  async open(w, e) {
    const p = this.parent;
    if (p.box) throw new Error('game open: a sandboxed game can\'t open games in windows');
    if (typeof e.pack !== 'string' || !e.pack.startsWith('sha256-')) throw new Error('game open: a window runs a game package: "pack" wants its hash (sha256-...)');
    const kept = p.keptGames?.get(e.pack);
    if (!kept) throw new Error(`game open: ${e.pack} is not a game package this game loaded: load it with http "as" "pack" "game" true first`);
    this.engine ??= await loadEngine();
    // What it is allowed, read here too: the frame's own reading is never asked.
    const rules = JSON.parse(this.engine.sandboxAllow(JSON.stringify(e.allow ?? null), '[]'));
    if (rules.error) throw new Error(`game open: ${rules.error}`);
    const sig = kept.answer?.signature;
    const who = sig?.verified === true ? `signer ${sig.did} id ${sig.id}` : `hash ${e.pack}`;
    const other = [...this.windows].find(([, o]) => o !== w && o.running() && o.who === who);
    if (other) {
      w.status = 'failed';
      w.already = other[0];
      w.error = `it already runs in the window ${JSON.stringify(other[0])}`;
      return;
    }
    const title = kept.answer?.game?.title;
    w.title = typeof title === 'string' && title ? title.slice(0, 80) : w.id;
    // Throws when a signed game's key or version doesn't follow what was kept.
    Object.assign(w, { who, hash: e.pack, rules, kept: await this.store.open(who, sig, { title: w.title, secrets: rules.secrets }) });
    w.show(this.doc, w.title, sig, {
      op: 'start',
      files: Object.fromEntries(kept.files),
      allow: e.allow ?? null,
      saves: w.kept.saves,
      user: Object.fromEntries(w.kept.user),
      secrets: rules.secrets ? w.kept.secrets : {},
      seed: Number.isInteger(e.seed) ? e.seed : undefined,
    });
  }
}
