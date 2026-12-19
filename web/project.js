// The studio's projects (web/studio.js): a game's files as the site has
// them (its files.json, which web/serve.py and web/build-artifact.sh write),
// with the edits made in the page kept in the browser (IndexedDB), so they
// are still there after a reload. Nothing here runs the game: the studio
// hands the edits to it as Game.overlay (web/engine.js).

/** Endings of files the studio shows as bytes, not text. */
const BINARY = /\.(png|jpe?g|gif|webp|bmp|ico|ttf|otf|woff2?|ogg|wav|mp3|flac|glb|gltf\.bin|bin|wasm|zip|gz|aseprite|ase|psd|blend)$/i;
const SCENE_KINDS = ['scenes', 'prefabs', 'animations', 'tilesets', 'particles', 'vfx'];
/** Text bigger than this opens read-only (a long file is slow to edit). */
export const MAX_EDIT_BYTES = 1 << 20;

/**
 * What a file is to the studio, from its path:
 * - code: main.ys, src/*.ys, plugins/<name>/*.ys and plugin.yaml: a hot
 *   reload keeps the state;
 * - scene: scenes/, prefabs/, animations/, tilesets/, particles/, vfx/ YAML,
 *   input.yaml, dialogue/*.yarn, story/*.ir.json: sent to the running game
 *   as input.scene-edit;
 * - data: data/*.json and *.yaml, lang/*.yaml: read at start, so the game
 *   starts again;
 * - text: any other text file (the game reads it from the site, so edits
 *   here don't reach it yet): read-only;
 * - binary: images, sounds, fonts and the like.
 */
export function fileKind(path) {
  if (BINARY.test(path)) return 'binary';
  if (path === 'main.ys' || /^src\/[^/]+\.ys$/.test(path)) return 'code';
  if (/^plugins\/[^/]+\/([^/]+\.ys|plugin\.yaml)$/.test(path)) return 'code';
  if (path === 'input.yaml' || path === 'input.yml') return 'scene';
  const m = /^([a-z]+)\/([^/]+)$/.exec(path);
  if (m) {
    const [, dir, file] = m;
    if (SCENE_KINDS.includes(dir) && /\.ya?ml$/.test(file)) return 'scene';
    if (dir === 'dialogue' && /.\.yarn$/.test(file)) return 'scene';
    if (dir === 'story' && /.\.ir\.json$/.test(file)) return 'scene';
    if (dir === 'data' && /\.(json|ya?ml)$/.test(file)) return 'data';
    if (dir === 'lang' && /\.ya?ml$/.test(file)) return 'data';
  }
  return 'text';
}

/** Can the studio change this file (and the game see the change)? */
export const editable = (path) => ['code', 'scene', 'data'].includes(fileKind(path));

/** What a new file starts with, by its kind. */
export function starterText(path) {
  if (path.endsWith('.ys')) return '!ys-0\n\n';
  if (path.endsWith('.json')) return '{}\n';
  return '';
}

/** Why a path can't be a new file in the project, or null when it can. */
export function newFileProblem(path, project) {
  if (!path) return 'give the file a name, such as src/enemies.ys or scenes/level-2.yaml';
  if (path.split('/').some((p) => p === '' || p === '.' || p === '..')) return `${path}: a path inside the game's folder, with no empty parts or ..`;
  if (!/^[\w./ -]+$/.test(path)) return `${path}: letters, digits, _ - . / and spaces only`;
  if (project.has(path)) return `${path} is already there`;
  if (!editable(path)) return `${path}: the studio makes code (main.ys, src/*.ys, plugins/<name>/*.ys), scene files (scenes/, prefabs/, animations/, tilesets/, particles/, vfx/ *.yaml, dialogue/*.yarn) and data (data/*.json or *.yaml, lang/*.yaml)`;
  return null;
}

/** Edits kept in the page's IndexedDB: one record per edited file,
 *  {project, path, text}. */
export class IdbStore {
  constructor(name = 'gay-engine-studio') { this.name = name; this.db = null; }

  open() {
    this.db ??= new Promise((ok, fail) => {
      const r = indexedDB.open(this.name, 1);
      r.onupgradeneeded = () => r.result.createObjectStore('edits', { keyPath: ['project', 'path'] });
      r.onsuccess = () => ok(r.result);
      r.onerror = () => fail(r.error);
    });
    return this.db;
  }

  async tx(mode, fn) {
    const db = await this.open();
    return new Promise((ok, fail) => {
      const t = db.transaction('edits', mode);
      const req = fn(t.objectStore('edits'));
      t.oncomplete = () => ok(req?.result);
      t.onerror = () => fail(t.error);
      t.onabort = () => fail(t.error);
    });
  }

  /** {path: text} of a project's edits. */
  async all(project) {
    const rows = await this.tx('readonly', (s) => s.getAll(IDBKeyRange.bound([project, ''], [project, '￿'])));
    return Object.fromEntries((rows ?? []).map((r) => [r.path, r.text]));
  }

  put(project, path, text) { return this.tx('readwrite', (s) => s.put({ project, path, text })); }
  remove(project, path) { return this.tx('readwrite', (s) => s.delete([project, path])); }
}

/** The same in memory (tests, and pages where IndexedDB is refused). */
export class MemoryStore {
  constructor() { this.rows = new Map(); }   // "project\0path" -> text
  async all(project) {
    const pre = `${project}\0`;
    return Object.fromEntries([...this.rows].filter(([k]) => k.startsWith(pre)).map(([k, v]) => [k.slice(pre.length), v]));
  }
  async put(project, path, text) { this.rows.set(`${project}\0${path}`, text); }
  async remove(project, path) { this.rows.delete(`${project}\0${path}`); }
}

/** One game's files: the site's, with the page's edits over them. */
export class Project {
  /** name: the game's folder name; gameUrl: where its files are served;
   *  store: an IdbStore or MemoryStore; fetchFn: fetch (tests pass one). */
  /** siteless: no site's files at all (a zip the studio opened): every
   *  file is the project's own, text or bytes (a Uint8Array). */
  constructor(name, gameUrl, store, fetchFn = globalThis.fetch?.bind(globalThis), { siteless = false } = {}) {
    Object.assign(this, { name, gameUrl, store, fetchFn, siteless });
    this.blobs = new Map();      // path -> [bytes, blob: URL], for the project's own binary files
    this.base = new Map();       // path -> size, the site's files
    this.edits = new Map();      // path -> text, changed or new here
    this.originals = new Map();  // path -> text, the site's, once read
  }

  /** Read the file list and the kept edits. */
  async open() {
    let listed = [];
    if (!this.siteless) try {
      const r = await this.fetchFn(new URL('files.json', this.gameUrl), { cache: 'no-cache' });
      if (r.ok) listed = await r.json();
      else {
        // A folder without files.json (a `gay bundle --web` one): its
        // code as sources.json lists it.
        const s = await this.fetchFn(new URL('sources.json', this.gameUrl), { cache: 'no-cache' });
        if (s.ok) listed = (await s.json()).map((path) => [path, 0]);
      }
    } catch { /* neither: only main.ys */ }
    if (!Array.isArray(listed)) listed = [];
    for (const [path, size] of listed.filter(Array.isArray)) {
      if (typeof path === 'string' && !path.split('/').some((p) => p === '' || p === '.' || p === '..')) this.base.set(path, Number(size) || 0);
    }
    if (!this.siteless && !this.base.has('main.ys')) this.base.set('main.ys', 0);
    try {
      for (const [path, text] of Object.entries(await this.store.all(this.name))) this.edits.set(path, text);
    } catch (e) {
      this.storeProblem = e.message ?? String(e);
    }
    return this;
  }

  /** Every path, the site's and the new ones, sorted. */
  paths() { return [...new Set([...this.base.keys(), ...this.edits.keys()])].sort(); }
  has(path) { return this.base.has(path) || this.edits.has(path); }
  isEdited(path) { return this.edits.has(path); }
  isNew(path) { return this.edits.has(path) && !this.base.has(path); }
  size(path) {
    if (!this.edits.has(path)) return this.base.get(path) ?? 0;
    const v = this.edits.get(path);
    return typeof v === 'string' ? new TextEncoder().encode(v).length : v.length;
  }
  url(path) { return new URL(path.split('/').map(encodeURIComponent).join('/'), this.gameUrl); }

  /** The site's text of a file ('' for a new one). */
  async original(path) {
    if (!this.base.has(path)) return '';
    if (!this.originals.has(path)) {
      const r = await this.fetchFn(this.url(path), { cache: 'no-cache' });
      if (!r.ok) throw new Error(`${path}: HTTP ${r.status}`);
      this.originals.set(path, await r.text());
    }
    return this.originals.get(path);
  }

  /** A file's text as the studio has it now. */
  async read(path) { return this.edits.has(path) ? this.edits.get(path) : this.original(path); }

  /** Keep text (or bytes) as the file's: an edit, or none when it is the site's text again. */
  async write(path, text) {
    if (typeof text === 'string' && this.base.has(path) && fileKind(path) !== 'binary' && text === await this.original(path)) return this.revert(path);
    this.edits.set(path, text);
    await this.keep(() => this.store.put(this.name, path, text));
  }

  /** Back to the site's text; a new file goes. */
  async revert(path) {
    this.edits.delete(path);
    await this.keep(() => this.store.remove(this.name, path));
  }

  /** Every edit undone. */
  async revertAll() { for (const p of [...this.edits.keys()]) await this.revert(p); }

  async keep(fn) {
    try {
      await fn();
      this.storeProblem = null;
    } catch (e) {
      // The edit still works for this visit; the page says it won't last.
      this.storeProblem = e.message ?? String(e);
    }
  }

  /** {path: text} of the edits, for Game.overlay (text files only). */
  overlay() { return Object.fromEntries([...this.edits].filter(([, v]) => typeof v === 'string')); }

  /** A blob: URL for one of the project's own binary files, else null. */
  blobUrl(path) {
    const v = this.edits.get(path);
    if (!(v instanceof Uint8Array)) return null;
    const had = this.blobs.get(path);
    if (had?.[0] === v) return had[1];
    if (had) URL.revokeObjectURL(had[1]);
    const url = URL.createObjectURL(new Blob([v]));
    this.blobs.set(path, [v, url]);
    return url;
  }

  /** path -> blob: URL of every binary file the project has of its own
   *  (Game.fileUrls: the game's assets from a zip). */
  fileUrls() {
    const out = new Map();
    for (const [p, v] of this.edits) if (v instanceof Uint8Array) out.set(p, this.blobUrl(p));
    return out;
  }
}

/** The project's paths as a tree: {dirs: {name: tree}, files: [path]}. */
export function pathTree(paths) {
  const root = { dirs: {}, files: [] };
  for (const p of paths) {
    const parts = p.split('/');
    let node = root;
    for (const d of parts.slice(0, -1)) node = node.dirs[d] ??= { dirs: {}, files: [] };
    node.files.push(p);
  }
  return root;
}

/** The studio's own copies of games ({id, title, from, made}), kept in
 *  localStorage under KEY: a copy runs on its game's folder with edits of
 *  its own (its project is "copy/<id>"). One with `zip` (the file's name,
 *  from '') is a zip the studio opened: all its files are its own. */
export class Copies {
  static KEY = 'gay-engine-studio-copies';
  constructor(storage = globalThis.localStorage) { this.storage = storage; }
  all() {
    try {
      const got = JSON.parse(this.storage?.getItem(Copies.KEY) ?? '[]');
      return Array.isArray(got) ? got.filter((c) => typeof c?.id === 'string' && typeof c?.from === 'string') : [];
    } catch { return []; }
  }
  get(id) { return this.all().find((c) => c.id === id) ?? null; }
  keep(list) { try { this.storage?.setItem(Copies.KEY, JSON.stringify(list)); } catch { /* full or refused */ } }
  /** A new copy of game `from` titled `title`: its id is the title made
   *  into a name, unique among the copies. */
  add(from, title, now = Date.now(), extra = {}) {
    const list = this.all();
    const base = title.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 40) || 'copy';
    let id = base;
    for (let i = 2; list.some((c) => c.id === id); i++) id = `${base}-${i}`;
    const c = { id, title: title.trim() || id, from, made: now, ...extra };
    this.keep([...list, c]);
    return c;
  }
  remove(id) { this.keep(this.all().filter((c) => c.id !== id)); }
}

/** A zip's files ([[path, Uint8Array]], as the engine's unpackArchive gives
 *  them) as a game's: the one folder they are all in is taken off, text
 *  files become text. Throws when there is no main.ys. */
export function gameFromArchive(files) {
  const dirs = new Set(files.map(([p]) => (p.includes('/') ? p.split('/')[0] : '')));
  const strip = dirs.size === 1 && !dirs.has('') && !files.some(([p]) => p === 'main.ys') ? `${[...dirs][0]}/` : '';
  const out = new Map();
  const dec = new TextDecoder('utf-8', { fatal: true });
  for (const [p, bytes] of files) {
    const path = p.slice(strip.length);
    if (!path || path.split('/').some((x) => x.startsWith('.'))) continue;   // .git, .DS_Store
    let v = bytes;
    if (fileKind(path) !== 'binary') {
      try { v = dec.decode(bytes); } catch { /* not UTF-8: keep the bytes */ }
    }
    out.set(path, v);
  }
  if (!out.has('main.ys')) throw new Error(`no main.ys in it${strip ? ` (in ${strip})` : ''}: a game's folder has one`);
  if (typeof out.get('main.ys') !== 'string') throw new Error('main.ys is not UTF-8 text');
  return { files: out, folder: strip.slice(0, -1) || null };
}
