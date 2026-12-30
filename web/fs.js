// `fs` effects in the browser: list, read and write files inside one folder,
// answered in the next update's input.fs. The engine's module decides
// everything, with the desktop's own code (crates/gay-core/src/fs_check.rs through
// web/engine/src/fs.rs): path checks, user:// routing, the text a write puts
// down (crates/gay-formats/src/yaml_out.rs), request ids, answers, error texts and what a watch
// reports. This file only stores files, in three kinds of folder:
//
// - ServerFolder: the game's folder through `python3 web/serve.py`, which
//   serves GET/PUT/POST /fs/<path> under the repo's examples/games/ (local only).
// - HandleFolder: a folder the player picked with the File System Access API
//   (Chrome, Edge), or the page's private storage (navigator.storage).
// - MemoryFolder: the game's own files as the page knows them, kept in
//   memory, with downloads for what was written. Static hosts and the
//   artifact use this.
//
// Paths that start with user:// are in the player's own folder for the game
// instead (folder.user, set by web/engine.js): the page's private storage
// (OPFS), the game's user/ folder through serve.py, or memory.

import { loadEngine } from './wasm.js';
import { pick, pickedFile } from './picked.js';

/** What a folder reads back from game's renderer, as PNG bytes: a canvas by
 *  name (#688), and the whole picture at the game's own size. */
export const pictures = (game) => ({
  canvasPng(name) {
    if (!game.renderer?.canvasPng) throw new Error(`canvas ${JSON.stringify(name)}: no renderer here, so no canvas is drawn`);
    return game.renderer.canvasPng(name);
  },
  screenPng() {
    if (!game.renderer?.screenPng || game.gpuLost) throw new Error('the screen: no renderer here, so nothing is drawn');
    const { width, height } = game.logical();
    game.renderer.setTick?.(game.tick);
    return game.renderer.screenPng(game.packed ?? undefined, game.packed ? undefined : JSON.stringify(game.view), width, height,
      JSON.stringify(game.config.background ?? null), game.time());
  },
});

class NotFound extends Error {}

/** What every folder shares: running requests. Subclasses implement
 *  list(parts) -> [{name, dir, size}], read(parts) -> text, readBytes(parts)
 *  -> Uint8Array, write(parts,
 *  text), rename(parts, to), remove(parts), mkdir(parts), exists(parts). */
export class Folder {
  /** Answer requests as input.fs: {id: answer}. They run in order; a later
   *  request with the same id wins. */
  async answer(requests, watches = null) {
    const m = await loadEngine();
    const out = {};
    const wrote = [];
    for (const r of requests) {
      const json = JSON.stringify(r);
      const req = JSON.parse(m.fsCheck(json, !!this.user, !!this.noCapture));
      try {
        if (req.error != null) throw new Error(req.error);
        if (req.op === 'watch') {
          if (!watches) throw new Error('watch: files here are not watched');
          await watches.watch(this, req);
          out[req.id] = { ok: true };
        } else {
          out[req.id] = await this.run(m, req, r);
          if (!out[req.id]?.error) wrote.push(...JSON.parse(m.fsWritten(json)));
        }
      } catch (e) {
        out[req.id] = { error: e.message ?? String(e) };
      }
    }
    if (wrote.length && watches) await watches.restamp(this, wrote);
    return out;
  }

  /** Canvas name as PNG bytes, through the engine's canvasPng; errors
   *  start with what (the request). */
  async canvasBytes(name, what) {
    try {
      if (!this.canvasPng) throw new Error('no renderer here, so no canvas is drawn');
      return await this.canvasPng(name);
    } catch (e) {
      throw new Error(`${what}: ${e.message ?? e}`);
    }
  }

  /** Carry out a checked request (fsCheck's answer) in the folder its path
   *  is in. */
  async run(m, req, r) {
    if (req.op === 'pkg') {
      // The editor's Packages tool fetches with git and HTTP (crates/gay-packages/src/pkg.rs),
      // which a page can't do.
      throw new Error('pkg: packages change in the desktop editor (gay edit) or with gay pkg');
    }
    if (req.op === 'code') {
      // The editor's Code tool (crates/gay-core/src/files.rs `code`): the engine that owns
      // this folder sets codeIntel (web/engine.js).
      if (!this.codeIntel) throw new Error('code: no code analysis here');
      // "root" (checked by fsCheck: req.user, req.parts) is the folder to
      // check instead of the game's own (crates/gay-core/src/files.rs `code`).
      const base = req.user ? this.user : this;
      if (req.user || req.parts.length) {
        let ok = !!base;
        try { if (ok) await base.list(req.parts); } catch { ok = false; }
        if (!ok) throw new Error(`code: root ${JSON.stringify(req.shown)} is not a folder`);
      }
      const at = (parts) => [...req.parts, ...parts];
      const sub = { list: (parts) => base.list(at(parts)), read: (parts) => base.read(at(parts)) };
      const files = await gameSources(sub);
      // Completing a package address: the game's addresses, as the desktop
      // lists them (crates/gay-core/src/files.rs with_addresses).
      if (r.op === 'complete' && String(r.prefix ?? '').startsWith('pack:') && r.addresses === undefined) {
        const plugins = await packFiles(sub);
        const texts = Object.entries(files).filter(([k]) => k.endsWith('.ys')).map(([, t]) => t);
        r = { ...r, addresses: JSON.parse(m.packCompletions(JSON.stringify(plugins), JSON.stringify(texts))) };
      }
      return this.codeIntel(r, files);
    }
    // engine:// files: the module's own copy, no folder (crates/gay-core/src/fs_check.rs);
    // the page knows the ones that say how things are now (web/report.js `reports`).
    if (req.op === 'engine') return JSON.parse(m.fsEngine(req.as ?? undefined, req.shown, await this.engineText?.(req.shown)));
    const f = req.user ? this.user : this;
    const parts = req.parts;
    const io = async (what, call) => {
      try {
        return await call();
      } catch (e) {
        const notFound = e instanceof NotFound || e?.name === 'NotFoundError';
        throw new Error(m.fsIoError(what, req.shown, notFound, e.message ?? String(e)));
      }
    };
    switch (req.op) {
      case 'list': {
        let entries;
        try {
          entries = await io('list', () => f.list(parts));
        } catch (e) {
          if (req.emptyIfMissing && !await f.exists([]).catch(() => false)) return { entries: [] };
          throw e;
        }
        return JSON.parse(m.fsList(JSON.stringify(entries.map((e) => [e.name, e.dir, e.size]))));
      }
      case 'read':
        return JSON.parse(m.fsRead(req.as ?? undefined, req.shown, await io('read', () => f.readBytes(parts)), req.ordered === true, req.side ?? undefined));
      case 'write': {
        // Over a YAML file that is there, write only what changed (fs_check.rs `rewrite_over`).
        let text = req.text;
        if (r.yaml != null && r.text == null) {
          const old = await f.read(parts).catch(() => null);
          if (old != null) text = m.fsRewrite(JSON.stringify(r), old) ?? text;
        }
        await io('write', () => f.write(parts, text));
        return { ok: true };
      }
      case 'write-bytes':
        // The game's bytes (fs_check.rs `bytes_of`), base64 from the module.
        await io('write', () => f.write(parts, Uint8Array.from(atob(req.bytes), (c) => c.charCodeAt(0))));
        return { ok: true };
      case 'write-canvas': {
        // A canvas's pixels as a PNG (#688): the renderer reads it back (web/engine.js sets canvasPng).
        const png = await this.canvasBytes(req.canvas, `write ${req.shown}`);
        await io('write', () => f.write(parts, png));
        return { ok: true };
      }
      case 'write-screen': {
        // The whole picture as a PNG (crates/gay/src/app/effects.rs screen_png).
        let png;
        try {
          if (!this.screenPng) throw new Error('the screen: no renderer here, so nothing is drawn');
          png = await this.screenPng();
        } catch (e) {
          throw new Error(`write ${req.shown}: ${e.message ?? e}`);
        }
        await io('write', () => f.write(parts, png));
        return { ok: true };
      }
      case 'handle': {
        // The game's own file, kept as a picked one is (web/picked.js), as it is now.
        const name = parts.at(-1);
        const file = new File([await io('handle', () => f.readBytes(parts))], name, { type: m.httpFileType(name) });
        return { name, file: pick(file), size: file.size };
      }
      case 'rename':
        if (await f.exists(req.to.parts)) throw new Error(req.clash);
        if (!await f.exists(parts)) throw new Error(m.fsIoError('rename', req.shown, true, ''));
        await io('rename', () => f.rename(parts, req.to.parts));
        return { ok: true };
      case 'copy': {
        // The bytes as they are: write() takes a Uint8Array in every folder.
        if (await f.exists(req.to.parts)) throw new Error(req.clash);
        const bytes = await io('copy', () => f.readBytes(parts));
        await io('copy', () => f.write(req.to.parts, bytes));
        return { ok: true };
      }
      case 'import': {
        // A file the player picked (open-file "as" "file"), its bytes as they are.
        if (await f.exists(parts)) throw new Error(req.clash);
        const file = pickedFile(req.file);
        if (!file) throw new Error(`copy: no picked file ${JSON.stringify(req.file)} (handles last until the page closes; pick it again with open-file "as" "file")`);
        if (file.size > MAX_OPEN) throw new Error(`copy: the picked file ${file.name} is ${file.size} bytes, more than the ${MAX_OPEN} a copy takes`);
        await io('copy', async () => f.write(parts, new Uint8Array(await file.arrayBuffer()), req.side ?? undefined));
        return { ok: true };
      }
      case 'delete':
        await io('delete', () => f.remove(parts));
        return { ok: true };
      case 'mkdir':
        await io('mkdir', () => f.mkdir(parts));
        return { ok: true };
      default:
        // save-as, offer and open-file ask the player: web/engine.js.
        throw new Error(DIALOG_OPS.has(req.op) ? `${req.op}: the engine asks the player, not the folder` : `fs: ${req.op}`);
    }
  }
}

// fs save-as, offer and open-file: the player's own files (crates/gay-desktop/src/file_dialogs.rs on
// the desktop). The page asks with what it has: a save picker where the
// browser offers one (else a download), and a file input. They need the
// user gesture of the click or key press whose update asked, as fullscreen
// does; web/engine.js puts their answers in a later input.

/** The fs operations that ask the player (crates/gay-core/src/fs_check.rs DIALOG_OPS). */
export const DIALOG_OPS = new Set(['save-as', 'open-file', 'offer']);

/** Is request `r` answered in a later input? One that asks the player, or
 *  that records a bus or stops doing so (crates/gay-core/src/fs_check.rs is_sound). */
export const isLater = (r) => DIALOG_OPS.has(r.fs) || r.fs === 'stop-sound' || (r.fs === 'write' && r.sound != null);

/** Carry out a checked request that `isLater` (fsCheck's answer req, for
 *  the folder) for `game`, and give its answer; null for none. A recording
 *  answers twice, as crates/gay-core/src/game/record_sound.rs does: once it
 *  records, and once its file is there. */
export async function laterAnswer(game, m, folder, req) {
  if (req.op === 'stop-sound') {
    if (!game.audio.stopRecording(req.id)) throw new Error(`stop-sound: nothing records as ${JSON.stringify(req.id)}`);
    return null;
  }
  if (req.op !== 'write-sound') return fileDialog(m, folder, req);
  try {
    const started = await game.audio.record(req.id, req.bus, req.secs);
    if (!started) return null; // the game restarted meanwhile: it asked for nothing
    game.fsEvents[req.id] = { recording: true };
    const got = await started.ended;
    if (!got) return null;
    await (req.user ? folder.user : folder).write(req.parts, got.wav);
    return { ok: true, secs: got.secs };
  } catch (e) {
    throw new Error(`write ${req.shown}: ${e.message ?? e}`);
  }
}

/** The largest file an open-file reads (crates/gay-core/src/dialogs.rs MAX_OPEN). */
export const MAX_OPEN = 64 << 20;

/** Hand the player bytes as a file called name: a save picker where there
 *  is one (the answer says if they cancelled), else a download. */
export async function saveFile(name, bytes, win = globalThis) {
  if (typeof win.showSaveFilePicker === 'function') {
    try {
      const handle = await win.showSaveFilePicker({ suggestedName: name });
      const w = await handle.createWritable();
      await w.write(bytes);
      await w.close();
      return { ok: true, name: handle.name };
    } catch (e) {
      if (e?.name === 'AbortError') return { cancelled: true };
      // No user gesture left (SecurityError), or no picker here: download.
      if (e?.name !== 'SecurityError' && e?.name !== 'NotAllowedError') throw e;
    }
  }
  const url = URL.createObjectURL(new Blob([bytes]));
  const a = win.document.createElement('a');
  a.href = url;
  a.download = name;
  a.style.display = 'none';
  win.document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
  return { ok: true, name };
}

/** Ask the player for a file (accept: extensions like ".yaml"): the File,
 *  or null when they cancelled. Browsers show a file picker only right after
 *  a click or key press; without one it fails rather than wait forever. */
export function pickFile(accept, win = globalThis) {
  if (win.navigator?.userActivation && !win.navigator.userActivation.isActive) {
    return Promise.reject(new Error('open-file: the browser shows a file picker only right after a click or key press'));
  }
  return new Promise((resolve) => {
    const input = win.document.createElement('input');
    input.type = 'file';
    if (accept.length) input.accept = accept.join(',');
    input.style.display = 'none';
    const done = (file) => { input.remove(); resolve(file); };
    input.addEventListener('change', () => done(input.files?.[0] ?? null));
    input.addEventListener('cancel', () => done(null));
    win.document.body.append(input);
    input.click();
  });
}

/** Carry out a checked save-as, offer or open-file (fsCheck's answer req,
 *  for the folder) and answer as crates/gay-desktop/src/file_dialogs.rs does. */
export async function fileDialog(m, folder, req, win = globalThis) {
  if (req.op === 'open-file') {
    const file = await pickFile(req.accept, win);
    if (!file) return { cancelled: true };
    if (file.size > MAX_OPEN) {
      return { error: `open-file ${file.name}: ${file.size} bytes is more than the ${MAX_OPEN} an open-file reads` };
    }
    // "as" "file": a handle to send it by (web/picked.js), not its bytes.
    if (req.as === 'file') return { name: file.name, file: pick(file), size: file.size };
    return JSON.parse(m.fsOpened(req.as ?? undefined, file.name, new Uint8Array(await file.arrayBuffer()), req.side ?? undefined));
  }
  let bytes;
  if (req.op === 'offer') {
    const f = req.user ? folder.user : folder;
    if (!f) throw new Error(`offer ${req.shown}: there is no user:// folder here`);
    try {
      bytes = await f.readBytes(req.parts);
    } catch (e) {
      const notFound = e instanceof NotFound || e?.name === 'NotFoundError';
      throw new Error(m.fsIoError('offer', req.shown, notFound, e.message ?? String(e)));
    }
  } else if (req.canvas != null) {
    bytes = await folder.canvasBytes(req.canvas, 'save-as');
  } else {
    bytes = new TextEncoder().encode(req.text);
  }
  return saveFile(req.name, bytes, win);
}

/** Each plugin's name, plugin.yaml text (or null) and files under its
 *  folder: assets/ at any depth, the data folders' top (crates/gay-core/src/files.rs
 *  pack_files). */
export async function packFiles(folder) {
  const names = async (parts) => {
    try { return await folder.list(parts); } catch { return []; }
  };
  const out = [];
  for (const p of await names(['plugins'])) {
    if (!p.dir) continue;
    const at = ['plugins', p.name];
    const files = [];
    const walk = async (rel, depth) => {
      for (const e of (await names([...at, ...rel])).sort((a, b) => (a.name < b.name ? -1 : 1))) {
        if (e.dir && depth > 0) await walk([...rel, e.name], depth - 1);
        else if (!e.dir) files.push([...rel, e.name].join('/'));
      }
    };
    await walk(['assets'], 8);
    for (const k of ['scenes', 'prefabs', 'animations', 'tilesets', 'particles', 'vfx']) await walk([k], 0);
    let manifest = null;
    try { manifest = await folder.read([...at, 'plugin.yaml']); } catch { /* none */ }
    out.push([p.name, manifest, files]);
  }
  return out.sort((a, b) => (a[0] < b[0] ? -1 : 1));
}

/** The game's YS files in a folder, {path: text}: main.ys, src/*.ys and
 *  plugins/<name>/*.ys (crates/gay-core/src/files.rs `code` reads the same). */
export async function gameSources(folder) {
  const out = {};
  const names = async (parts) => {
    try { return await folder.list(parts); } catch { return []; }
  };
  const read = async (parts) => {
    try { out[parts.join('/')] = await folder.read(parts); } catch { /* gone meanwhile */ }
  };
  const top = await names([]);
  if (top.some((e) => e.name === 'main.ys' && !e.dir)) await read(['main.ys']);
  // The lint's rule levels (crates/gay-ys-host/src/rules.rs); web/engine reads it.
  if (top.some((e) => e.name === 'lint.yaml' && !e.dir)) await read(['lint.yaml']);
  for (const e of await names(['src'])) if (!e.dir && e.name.endsWith('.ys')) await read(['src', e.name]);
  for (const p of await names(['plugins'])) {
    if (!p.dir) continue;
    const files = await names(['plugins', p.name]);
    for (const e of files) if (!e.dir && e.name.endsWith('.ys')) await read(['plugins', p.name, e.name]);
    // A plugin's lint rules (crates/gay-ys-host/src/rules.rs `add_package`).
    if (files.some((e) => e.name === 'lint.yaml' && !e.dir)) await read(['plugins', p.name, 'lint.yaml']);
    // Its manifest: a kind: wasm plugin's functions are names the code knows.
    if (files.some((e) => e.name === 'plugin.yaml' && !e.dir)) await read(['plugins', p.name, 'plugin.yaml']);
    for (const e of await names(['plugins', p.name, 'lint'])) if (!e.dir && e.name.endsWith('.ys')) await read(['plugins', p.name, 'lint', e.name]);
  }
  // The game's rule functions (crates/gay-ys-host/src/rulefns.rs).
  for (const e of await names(['lint'])) if (!e.dir && e.name.endsWith('.ys')) await read(['lint', e.name]);
  return out;
}

/** `watch` requests (crates/gay-core/src/fs_check.rs Watches, in the engine's module): this
 *  only reads the files under each watch's paths (a path that is a file, or
 *  the files directly in a folder). The browser can't ask for modification
 *  times everywhere, so a watch keeps the text; the engine polls about once
 *  a second. */
export class Watches {
  constructor() { this.rust = null; }

  get size() { return this.rust?.size ?? 0; }

  clear() { this.rust?.clear(); }

  /** Start (or replace, or stop) the watch of a checked request. */
  async watch(folder, req) {
    const m = await loadEngine();
    this.rust ??= new m.FsWatches();
    this.rust.set(req.id, JSON.stringify(req.paths), JSON.stringify(await stampOf(m, folder, req.paths)));
  }

  /** The game wrote these paths: take them as seen. */
  async restamp(folder, wrote) {
    if (!this.size) return;
    this.rust.restamp(JSON.stringify(await this.fresh(folder)), JSON.stringify(wrote));
  }

  /** {id: {changed: [path ...]}} for each watch whose files changed since
   *  the last look, else null. */
  async poll(folder) {
    if (!this.size) return null;
    const got = this.rust.poll(JSON.stringify(await this.fresh(folder)));
    return got == null ? null : JSON.parse(got);
  }

  /** Every watch's files as they are now. */
  async fresh(folder) {
    const m = await loadEngine();
    const out = [];
    for (const paths of JSON.parse(this.rust.paths())) out.push(await stampOf(m, folder, paths));
    return out;
  }
}

/** {path: text} for the files under these paths (user:// paths keep
 *  their prefix). */
async function stampOf(m, top, paths) {
  const out = {};
  // Bytes that aren't UTF-8 all read as U+FFFD, so such a file is compared by its bytes.
  const text = async (folder, parts) => {
    const v = await folder.read(parts);
    return String(typeof v === 'string' && v.includes('\uFFFD') ? await folder.readBytes(parts) : v);
  };
  for (const t of JSON.parse(m.fsTargets(JSON.stringify(paths), !!top.user))) {
    const folder = t.user ? top.user : top;
    let entries = null;
    try { entries = await folder.list(t.parts); } catch { /* a file, or missing */ }
    if (entries) {
      for (const e of entries) {
        if (e.dir) continue;
        try { out[t.prefix + e.name] = await text(folder, [...t.parts, e.name]); } catch { /* gone meanwhile */ }
      }
    } else {
      try { out[t.path] = await text(folder, t.parts); } catch { /* missing */ }
    }
  }
  return out;
}

/** The game's folder through serve.py's /fs/ endpoints. `base` is the URL
 *  of the folder, ending in /. */
export class ServerFolder extends Folder {
  constructor(base) {
    super();
    this.base = base;
    this.kind = 'server';
  }

  url(parts, query = '') { return new URL(parts.map(encodeURIComponent).join('/') + query, this.base); }

  async call(parts, init, query) {
    const r = await fetch(this.url(parts, query), init);
    if (r.status === 404) throw new NotFound();
    if (!r.ok) throw new Error((await r.text()).trim() || `HTTP ${r.status}`);
    return r;
  }

  async list(parts) { return (await (await this.call(parts, {}, '?list')).json()).entries; }
  async read(parts) { return (await this.call(parts, {})).text(); }
  async readBytes(parts) { return new Uint8Array(await (await this.call(parts, {})).arrayBuffer()); }
  async write(parts, text) { await this.call(parts, { method: 'PUT', body: text }); }
  async exists(parts) { return (await fetch(this.url(parts, '?stat'))).ok; }
  post(parts, body) { return this.call(parts, { method: 'POST', body: JSON.stringify(body) }); }
  rename(parts, to) { return this.post(parts, { op: 'rename', to: this.url(to).pathname }); }
  remove(parts) { return this.post(parts, { op: 'delete' }); }
  mkdir(parts) { return this.post(parts, { op: 'mkdir' }); }

  /** The /fs/ folder of a game served by serve.py, or null when the page
   *  is not served by it (or the game is not under examples/games/). */
  static async probe(gameUrl) {
    const u = new URL(gameUrl);
    const m = u.pathname.match(/^\/examples\/games\/([\w-]+)\/$/);
    if (!m) return null;
    const base = new URL(`/fs/${m[1]}/`, u);
    const json = (r) => r.ok && (r.headers.get('content-type') ?? '').includes('json');
    try {
      const r = await fetch(new URL('?list', base));
      if (json(r)) return new ServerFolder(base);
      // A game folder that isn't there yet (the editor's "Create game
      // here" makes it): the server is there if it lists examples/games/ itself.
      if (r.status === 404 && json(await fetch(new URL('/fs/?list', u)))) return new ServerFolder(base);
    } catch {}
    return null;
  }
}

/** A FileSystemDirectoryHandle: a folder the player picked
 *  (showDirectoryPicker) or the page's own storage (navigator.storage). */
export class HandleFolder extends Folder {
  constructor(handle) {
    super();
    this.handle = handle;
    this.kind = 'handle';
  }

  async dir(parts, create = false) {
    let d = this.handle;
    for (const p of parts) d = await d.getDirectoryHandle(p, { create });
    return d;
  }

  /** The handle at parts (a file or a folder), or null. */
  async entry(parts) {
    if (!parts.length) return this.handle;
    let up;
    try { up = await this.dir(parts.slice(0, -1)); } catch { return null; }
    const name = parts[parts.length - 1];
    for (const kind of ['getFileHandle', 'getDirectoryHandle']) {
      try { return await up[kind](name); } catch {}
    }
    return null;
  }

  async list(parts) {
    const out = [];
    for await (const [name, h] of (await this.dir(parts)).entries()) {
      const dir = h.kind === 'directory';
      out.push({ name, dir, size: dir ? 0 : (await h.getFile()).size });
    }
    return out;
  }

  async read(parts) {
    const up = await this.dir(parts.slice(0, -1));
    const f = await up.getFileHandle(parts[parts.length - 1]);
    return (await f.getFile()).text();
  }

  async readBytes(parts) {
    const up = await this.dir(parts.slice(0, -1));
    const f = await up.getFileHandle(parts[parts.length - 1]);
    return new Uint8Array(await (await f.getFile()).arrayBuffer());
  }

  /** createWritable writes to a swap file and swaps it in on close, the
   *  browser's own write-then-rename. */
  async write(parts, text) {
    const up = await this.dir(parts.slice(0, -1), true);
    const f = await up.getFileHandle(parts[parts.length - 1], { create: true });
    const w = await f.createWritable();
    await w.write(text);
    await w.close();
  }

  async exists(parts) { return !!await this.entry(parts); }

  async rename(parts, to) {
    const h = await this.entry(parts);
    const dest = await this.dir(to.slice(0, -1), true);
    if (h.move) {
      await h.move(dest, to[to.length - 1]);
      return;
    }
    if (h.kind === 'directory') throw new Error('this browser cannot rename folders');
    await this.write(to, await h.getFile()); // the bytes as they are
    await this.remove(parts);
  }

  /** Remove a file or an empty folder; `recursive` removes a folder with
   *  what is in it. */
  async remove(parts, recursive = false) {
    const up = await this.dir(parts.slice(0, -1));
    try {
      await up.removeEntry(parts[parts.length - 1], recursive ? { recursive: true } : undefined);
    } catch (e) {
      if (e?.name === 'InvalidModificationError') throw new Error('the folder is not empty');
      throw e;
    }
  }

  async mkdir(parts) { await this.dir(parts, true); }

  /** Ask the player for a folder (needs a click or key press first). */
  static async pick() {
    return new HandleFolder(await window.showDirectoryPicker({ mode: 'readwrite' }));
  }
}

/** The page's private storage (OPFS) folder `parts` (made when missing) as a
 *  HandleFolder. Throws where the page has none or can't write to it:
 *  Safari before 26 has OPFS without createWritable on the page. Asks the
 *  browser to keep the storage (persist). */
export async function opfsFolder(parts) {
  if (!globalThis.FileSystemFileHandle?.prototype?.createWritable) throw new Error('no createWritable');
  let d = await navigator.storage.getDirectory();
  for (const p of parts) d = await d.getDirectoryHandle(p, { create: true });
  navigator.storage.persist?.().catch(() => {});
  return new HandleFolder(d);
}

/** The file `path` of a game's folder on the server. A game package (`inMemory`) has no folder there:
 *  its files are in its overlay and fileUrls, and one it doesn't have is a 404 without a request.
 *  (Asking is not harmless: Cloudflare sends Chrome round in circles for a missing address with a
 *  %2B or %3D in it, as a package's hash has, so the fetch throws.) */
export async function gameFile(game, path, init) {
  if (!game.inMemory) return fetch(new URL(path, game.gameUrl), init);
  const text = game.overlay?.[path];
  if (typeof text === 'string') return new Response(text);
  const url = game.fileUrls?.get(path);
  return url ? fetch(url) : new Response(null, { status: 404 });
}

/** The game folder's files that `gay bundle --web` ships, path -> Shipped,
 *  from its game/files.json ([path, size] pairs) in `game`'s folder (gameFile). None where
 *  there is no files.json (the REPL's games, a folder served by serve.py). */
export async function shippedFiles(game) {
  const r = await gameFile(game, 'files.json', { cache: 'no-cache' });
  if (!r.ok) return {};
  const files = {};
  for (const [path, size] of await r.json()) {
    if (typeof path === 'string' && !path.split('/').some((p) => p === '' || p === '.' || p === '..')) {
      files[path] = new Shipped(new URL(path.split('/').map(encodeURIComponent).join('/'), game.gameUrl), Number(size) || 0);
    }
  }
  return files;
}

/** A file a web export ships (game/files.json, crates/gay-packages/src/bundle.rs): MemoryFolder
 * fetches it from `url` on its first read and keeps it. `size` is for list. */
export class Shipped {
  constructor(url, size) {
    this.url = url;
    this.size = size;
  }

  async load() {
    if (!this.loaded) {
      this.loaded = fetch(this.url).then(async (r) => {
        if (!r.ok) throw new Error(`${this.url}: ${r.status}`);
        const bytes = new Uint8Array(await r.arrayBuffer());
        // Text when it is UTF-8, as fs-read returns it; bytes otherwise.
        try {
          return new TextDecoder('utf-8', { fatal: true }).decode(bytes);
        } catch {
          return bytes;
        }
      });
      // A failed fetch can be tried again on the next read.
      this.loaded.catch(() => (this.loaded = null));
    }
    return this.loaded;
  }
}

const sizeOf = (v) => (v instanceof Shipped ? v.size : v instanceof Uint8Array ? v.length : new TextEncoder().encode(v).length);

/** Files kept in memory: {path: text}. Folders are implied by the paths
 *  (plus the empty ones mkdir made). What was written can be downloaded. */
export class MemoryFolder extends Folder {
  constructor(files = {}) {
    super();
    this.files = new Map(Object.entries(files));
    this.dirs = new Set();
    this.changed = new Set();
    this.kind = 'memory';
  }

  isDir(path) {
    if (path === '') return true;
    if (this.dirs.has(path)) return true;
    const pre = `${path}/`;
    for (const k of this.files.keys()) if (k.startsWith(pre)) return true;
    for (const k of this.dirs) if (k.startsWith(pre)) return true;
    return false;
  }

  async list(parts) {
    const path = parts.join('/');
    if (this.files.has(path) || !this.isDir(path)) throw new NotFound();
    const pre = path ? `${path}/` : '';
    const out = new Map();
    for (const [k, text] of this.files) {
      if (!k.startsWith(pre)) continue;
      const [name, ...rest] = k.slice(pre.length).split('/');
      if (!out.has(name)) out.set(name, rest.length ? { name, dir: true, size: 0 } : { name, dir: false, size: sizeOf(text) });
    }
    for (const k of this.dirs) {
      if (!k.startsWith(pre)) continue;
      const name = k.slice(pre.length).split('/')[0];
      if (name && !out.has(name)) out.set(name, { name, dir: true, size: 0 });
    }
    return [...out.values()];
  }

  async read(parts) {
    const path = parts.join('/');
    if (!this.files.has(path)) throw new NotFound();
    const v = this.files.get(path);
    if (!(v instanceof Shipped)) return v;
    const loaded = await v.load();
    // Keep it, unless it was written, renamed or removed while it loaded.
    if (this.files.get(path) === v) this.files.set(path, loaded);
    return loaded;
  }

  async readBytes(parts) {
    const v = await this.read(parts);
    return v instanceof Uint8Array ? v : new TextEncoder().encode(v);
  }

  async write(parts, text) {
    const path = parts.join('/');
    if (this.isDir(path)) throw new Error('is a folder');
    this.files.set(path, text);
    this.changed.add(path);
  }

  async exists(parts) {
    const path = parts.join('/');
    return this.files.has(path) || (parts.length > 0 && this.isDir(path));
  }

  async rename(parts, to) {
    const from = parts.join('/'), dest = to.join('/');
    if (this.files.has(from)) {
      this.files.set(dest, this.files.get(from));
      this.files.delete(from);
      this.changed.delete(from);
      this.changed.add(dest);
      return;
    }
    const move = (k) => (k === from || k.startsWith(`${from}/`) ? dest + k.slice(from.length) : k);
    this.files = new Map([...this.files].map(([k, v]) => [move(k), v]));
    this.dirs = new Set([...this.dirs].map(move));
    this.changed = new Set([...this.changed].map(move));
  }

  async remove(parts) {
    const path = parts.join('/');
    if (this.files.delete(path)) {
      this.changed.delete(path);
      return;
    }
    if (!this.isDir(path)) throw new NotFound();
    const pre = `${path}/`;
    if ([...this.files.keys(), ...this.dirs].some((k) => k.startsWith(pre))) throw new Error('the folder is not empty');
    this.dirs.delete(path);
  }

  async mkdir(parts) {
    const path = parts.join('/');
    if (this.files.has(path)) throw new Error('a file is in the way');
    for (let i = 1; i <= parts.length; i++) this.dirs.add(parts.slice(0, i).join('/'));
  }

  /** Save one file (by default every file written so far) as downloads. */
  download(path = null) {
    for (const p of path == null ? [...this.changed] : [path]) {
      if (!this.files.has(p)) continue;
      const a = document.createElement('a');
      const v = this.files.get(p);
      a.href = v instanceof Shipped ? v.url : URL.createObjectURL(new Blob([v], { type: 'text/plain' }));
      a.download = p.split('/').pop();
      a.click();
      setTimeout(() => URL.revokeObjectURL(a.href), 1000);
    }
  }
}
