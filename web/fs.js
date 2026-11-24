// `fs` effects in the browser (src/files.rs is the desktop's): list, read and
// write files inside one folder, answered in the next update's input.fs.
// Three kinds of folder:
//
// - ServerFolder: the game's folder through `python3 web/serve.py`, which
//   serves GET/PUT/POST /fs/<path> under the repo's games/ (local only).
// - HandleFolder: a folder the player picked with the File System Access API
//   (Chrome, Edge), or the page's private storage (navigator.storage).
// - MemoryFolder: the game's own files as the page knows them, kept in
//   memory, with downloads for what was written. Static hosts and the
//   artifact use this.
//
// Paths that start with user:// are in the player's own folder for the game
// instead (folder.user, set by web/engine.js): the page's private storage
// (OPFS), the game's user/ folder through serve.py, or memory.
//
// YAML and JSON are written by the engine's Rust writer (src/yaml_out.rs)
// when web/render is built, else by its copy in yaml-out.js: the same bytes
// on the desktop and in the browser either way.

import { toYaml, toJson, cmpCodePoints } from './yaml-out.js';
import { load as loadYaml } from './vendor/js-yaml.mjs';

/** The parts of a relative, /-separated path, as src/files.rs checks it. */
export function parsePath(p) {
  if (p == null || p === '' || p === '.') return [];
  if (typeof p !== 'string') throw new Error(`path must be a string, got ${JSON.stringify(p)}`);
  if (p.startsWith('/') || p.includes('\\') || p.includes('\0') || p[1] === ':') {
    throw new Error(`${JSON.stringify(p)}: paths are relative and use /`);
  }
  const parts = p.replace(/\/+$/, '').split('/');
  if (parts.some((s) => s === '' || s === '.' || s === '..')) {
    throw new Error(`${JSON.stringify(p)}: no empty, . or .. parts in a path`);
  }
  return parts;
}

/** The prefix of paths in the player's own folder (src/files.rs USER). */
export const USER = 'user://';

/** [the folder a path is in, the path inside it]: user:// paths are in
 *  folder.user. */
export function route(folder, p) {
  if (typeof p === 'string' && p.startsWith(USER)) {
    if (!folder.user) throw new Error(`${JSON.stringify(p)}: there is no user:// folder here`);
    return [folder.user, p.slice(USER.length)];
  }
  return [folder, p];
}

/** The comment lines a yaml write starts with (files.rs yaml_header). */
export function yamlHeader(h) {
  if (h == null) return '';
  if (typeof h !== 'string') throw new Error('write: header must be a string');
  return h.split(/\r?\n/).filter((l, i, a) => i < a.length - 1 || l !== '').map((l) => (l ? `# ${l}\n` : '#\n')).join('');
}

let rustWriters = null;
/** {yaml, json}: the Rust writer from web/render when it loads, else the JS copy. */
export async function writers() {
  if (rustWriters === null) {
    try {
      const m = await import('./render/pkg/gay_render_web.js');
      await m.default();
      rustWriters = m.yamlDump && m.jsonDump ? { yaml: (v) => m.yamlDump(JSON.stringify(v)), json: (v) => m.jsonDump(JSON.stringify(v)) } : false;
    } catch {
      rustWriters = false;
    }
  }
  return rustWriters || { yaml: toYaml, json: toJson };
}

class NotFound extends Error {}

/** [width, height] from a PNG's header, or null when it is not a PNG. */
export function pngSize(b) {
  const sig = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
  if (b.length < 24 || sig.some((v, i) => b[i] !== v) || String.fromCharCode(...b.subarray(12, 16)) !== 'IHDR') return null;
  const v = new DataView(b.buffer, b.byteOffset, b.byteLength);
  return [v.getUint32(16), v.getUint32(20)];
}

/** What every folder shares: running requests. Subclasses implement
 *  list(parts) -> [{name, dir, size}], read(parts) -> text, readBytes(parts)
 *  -> Uint8Array, write(parts,
 *  text), rename(parts, to), remove(parts), mkdir(parts), exists(parts). */
export class Folder {
  /** Answer requests as input.fs: {id: answer}. They run in order; a later
   *  request with the same id wins. */
  async answer(requests, watches = null) {
    const out = {};
    const wrote = [];
    for (const r of requests) {
      const id = r.id == null ? 'fs' : typeof r.id === 'string' ? r.id : JSON.stringify(r.id);
      try {
        if (r.fs === 'watch') {
          if (!watches) throw new Error('watch: files here are not watched');
          out[id] = await watches.watch(this, id, r);
        } else {
          out[id] = await this.runRouted(r);
          wrote.push(...writtenPaths(r));
        }
      } catch (e) {
        out[id] = { error: e.message ?? String(e) };
      }
    }
    if (wrote.length && watches) await watches.restamp(this, wrote);
    return out;
  }

  /** Run a request in the folder its path is in (see route), with the
   *  answers' messages naming the path as the game wrote it. */
  async runRouted(r) {
    if (r.fs === 'code') return this.run(r);
    const [f, path] = route(this, r.path ?? '');
    if (f === this) {
      if (typeof r.to === 'string' && r.to.startsWith(USER)) throw new Error('rename: both paths must be under user://, or neither');
      return this.run(r);
    }
    let to = r.to;
    if (r.fs === 'rename') {
      if (typeof to !== 'string' || !to.startsWith(USER)) throw new Error('rename: both paths must be under user://, or neither');
      to = to.slice(USER.length);
    }
    try {
      return await f.run({ ...r, path, to });
    } catch (e) {
      // A user folder nothing was written to yet is empty.
      if (r.fs === 'list' && !parsePath(path).length && !await f.exists([]).catch(() => false)) return { entries: [] };
      // "read a.json: not found" -> "read user://a.json: not found"
      const shown = parsePath(path).join('/') || '.';
      throw new Error((e.message ?? String(e)).replace(` ${shown}:`, ` ${USER}${parsePath(path).join('/')}:`));
    }
  }

  async run(r) {
    const op = r.fs;
    const path = r.path ?? '';
    const parts = parsePath(path);
    const shown = parts.length ? parts.join('/') : '.';
    const io = async (what, f) => {
      try {
        return await f();
      } catch (e) {
        if (e instanceof NotFound || e?.name === 'NotFoundError') throw new Error(`${what} ${shown}: not found`);
        throw new Error(`${what} ${shown}: ${e.message ?? e}`);
      }
    };
    switch (op) {
      case 'list': {
        const entries = await io('list', () => this.list(parts));
        entries.sort((a, b) => cmpCodePoints(a.name, b.name));
        return { entries };
      }
      case 'read': {
        const as = r.as ?? 'text';
        if (as === 'image') {
          const size = pngSize(await io('read', () => this.readBytes(parts)));
          if (!size) throw new Error(`read ${shown}: not a PNG image`);
          return { data: { size } };
        }
        const text = await io('read', () => this.read(parts));
        if (as === 'text') return { text };
        if (as === 'yaml') {
          try { return { data: loadYaml(text) ?? null }; } catch (e) { throw new Error(`read ${shown}: ${e.message}`); }
        }
        if (as === 'json') {
          try { return { data: JSON.parse(text) }; } catch (e) { throw new Error(`read ${shown}: ${e.message}`); }
        }
        throw new Error(`read: unknown "as" ${JSON.stringify(as)} (use text, yaml, json or image)`);
      }
      case 'write': {
        let text;
        if ('text' in r) {
          if (typeof r.text !== 'string') throw new Error('write: text must be a string');
          text = r.text;
        } else if ('yaml' in r) text = yamlHeader(r.header) + (await writers()).yaml(r.yaml);
        else if ('json' in r) text = (await writers()).json(r.json);
        else throw new Error('write needs text, yaml or json');
        if (!parts.length) throw new Error('write needs a path');
        await io('write', () => this.write(parts, text));
        return { ok: true };
      }
      case 'rename': {
        if (typeof r.to !== 'string') throw new Error('rename needs "to"');
        const to = parsePath(r.to);
        if (!parts.length || !to.length) throw new Error("rename can't move the folder itself");
        if (await this.exists(to)) throw new Error(`rename: ${r.to} already exists`);
        if (!await this.exists(parts)) throw new Error(`rename ${shown}: not found`);
        await io('rename', () => this.rename(parts, to));
        return { ok: true };
      }
      case 'delete': {
        if (!parts.length) throw new Error("delete can't remove the folder itself");
        await io('delete', () => this.remove(parts));
        return { ok: true };
      }
      case 'mkdir':
        await io('mkdir', () => this.mkdir(parts));
        return { ok: true };
      case 'code': {
        // The editor's Code tool (src/files.rs `code`): the engine that owns
        // this folder sets codeIntel (web/engine.js).
        if (!this.codeIntel) throw new Error('code: no code analysis here');
        return this.codeIntel(r, await gameSources(this));
      }
      default:
        throw new Error(`unknown fs operation ${JSON.stringify(op)} (list, read, write, rename, delete, mkdir, watch, code)`);
    }
  }
}

/** The game's YS files in a folder, {path: text}: main.ys, src/*.ys and
 *  plugins/<name>/*.ys (src/files.rs `code` reads the same). */
export async function gameSources(folder) {
  const out = {};
  const names = async (parts) => {
    try { return await folder.list(parts); } catch { return []; }
  };
  const read = async (path) => {
    try { out[path] = await folder.read(parsePath(path)); } catch { /* gone meanwhile */ }
  };
  if ((await names([])).some((e) => e.name === 'main.ys' && !e.dir)) await read('main.ys');
  for (const e of await names(['src'])) if (!e.dir && e.name.endsWith('.ys')) await read(`src/${e.name}`);
  for (const p of await names(['plugins'])) {
    if (!p.dir) continue;
    for (const e of await names(['plugins', p.name])) if (!e.dir && e.name.endsWith('.ys')) await read(`plugins/${p.name}/${e.name}`);
  }
  return out;
}

/** The paths a successful request changed (src/files.rs written_paths). */
function writtenPaths(r) {
  if (r.fs === 'write' || r.fs === 'delete') return typeof r.path === 'string' ? [r.path] : [];
  if (r.fs === 'rename') return [r.path, r.to].filter((p) => typeof p === 'string');
  return [];
}

/** `watch` requests (see src/files.rs): each has paths, and the text of
 *  the files under them (a path that is a file, or the files directly in a
 *  folder) as last seen. poll() reads them again and reports what changed.
 *  The browser can't ask for modification times everywhere, so it compares
 *  the text; the engine polls about once a second. */
export class Watches {
  constructor() { this.byId = new Map(); }

  get size() { return this.byId.size; }

  clear() { this.byId.clear(); }

  async watch(folder, id, r) {
    const paths = Array.isArray(r.paths) ? r.paths : r.paths == null ? (typeof r.path === 'string' ? [r.path] : []) : null;
    if (!paths || paths.some((p) => typeof p !== 'string')) throw new Error('watch: paths must be a list of strings');
    paths.forEach((p) => parsePath(route(folder, p)[1]));
    this.byId.delete(id);
    if (paths.length) this.byId.set(id, { paths, stamp: await stampOf(folder, paths) });
    return { ok: true };
  }

  /** The game wrote these paths: take them as seen. */
  async restamp(folder, wrote) {
    for (const w of this.byId.values()) {
      const now = await stampOf(folder, w.paths);
      for (const p of wrote) {
        if (now.has(p)) w.stamp.set(p, now.get(p));
        else w.stamp.delete(p);
      }
    }
  }

  /** {id: {changed: [path ...]}} for each watch whose files changed since
   *  the last look, else null. */
  async poll(folder) {
    const out = {};
    for (const [id, w] of this.byId) {
      const now = await stampOf(folder, w.paths);
      const changed = [...now.keys()].filter((k) => w.stamp.get(k) !== now.get(k));
      changed.push(...[...w.stamp.keys()].filter((k) => !now.has(k)));
      w.stamp = now;
      if (changed.length) out[id] = { changed: changed.sort(cmpCodePoints) };
    }
    return Object.keys(out).length ? out : null;
  }
}

/** path -> text for the files under these paths (user:// paths keep
 *  their prefix). */
async function stampOf(top, paths) {
  const out = new Map();
  for (const p of paths) {
    let folder, inner;
    try { [folder, inner] = route(top, p); } catch { continue; }
    const pre = folder === top ? '' : USER;
    const parts = parsePath(inner);
    let entries = null;
    try { entries = await folder.list(parts); } catch { /* a file, or missing */ }
    if (entries) {
      for (const e of entries) {
        if (e.dir) continue;
        const key = pre + [...parts, e.name].join('/');
        try { out.set(key, await folder.read([...parts, e.name])); } catch { /* gone meanwhile */ }
      }
    } else {
      try { out.set(pre + parts.join('/'), await folder.read(parts)); } catch { /* missing */ }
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
   *  is not served by it (or the game is not under games/). */
  static async probe(gameUrl) {
    const u = new URL(gameUrl);
    const m = u.pathname.match(/^\/games\/([\w-]+)\/$/);
    if (!m) return null;
    const base = new URL(`/fs/${m[1]}/`, u);
    const json = (r) => r.ok && (r.headers.get('content-type') ?? '').includes('json');
    try {
      const r = await fetch(new URL('?list', base));
      if (json(r)) return new ServerFolder(base);
      // A game folder that isn't there yet (the editor's "Create game
      // here" makes it): the server is there if it lists games/ itself.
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
    await this.write(to, await (await h.getFile()).text());
    await this.remove(parts);
  }

  async remove(parts) {
    const up = await this.dir(parts.slice(0, -1));
    try {
      await up.removeEntry(parts[parts.length - 1]);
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
      if (!out.has(name)) out.set(name, rest.length ? { name, dir: true, size: 0 } : { name, dir: false, size: new TextEncoder().encode(text).length });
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
    return this.files.get(path);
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
      a.href = URL.createObjectURL(new Blob([this.files.get(p)], { type: 'text/plain' }));
      a.download = p.split('/').pop();
      a.click();
      setTimeout(() => URL.revokeObjectURL(a.href), 1000);
    }
  }
}
