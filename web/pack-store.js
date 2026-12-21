// Kept game packages in the page's private storage (OPFS), so they last
// across visits as the desktop's kept copies do (src/packages/runtime_packs.rs).
// One folder per package under gay-engine/packs/, named as the desktop names
// it (`kept(hash)`: the SHA-256 in hex of the hash text), shared by every
// game on the page's origin. In it: the package's files, and beside them
//   .gay/answer.json   the download's answer, without its signature verdict
//   .gay/verdict.json  the signature verdict (the desktop's .gay/verdict.json)
//   .gay/done          written last: a folder without it is not used
// A copy is written to a tmp-<ms>-<n> folder and moved into place, so a
// half-written one is never used. Where the browser can't move a folder, it
// is written in place and the done marker says it is whole.

import { opfsFolder } from './fs.js';

const META = '.gay';
const DONE = [META, 'done'];
/** A tmp folder older than this (ms) is a leftover of a page that closed. */
const STALE = 10 * 60 * 1000;

const hex = (b) => [...new Uint8Array(b)].map((x) => x.toString(16).padStart(2, '0')).join('');

/** The folder name of the package with this hash (as runtime_packs.rs kept). */
export async function keptName(hash) {
  return hex(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(hash)));
}

/** The hash of a package's files `[[path, bytes] ..]` (crates/gay-formats/src/package.rs
 *  tree_hash): each file in path order as its path, a 0 byte, its length
 *  (8 bytes, little-endian) and its bytes. */
export async function treeHash(files) {
  const enc = new TextEncoder();
  const list = [...files].map(([p, b]) => [enc.encode(p), b]);
  // Byte order, as Rust sorts the paths.
  list.sort(([a], [b]) => {
    for (let i = 0; i < a.length && i < b.length; i++) if (a[i] !== b[i]) return a[i] - b[i];
    return a.length - b.length;
  });
  const out = new Uint8Array(list.reduce((n, [p, b]) => n + p.length + 9 + b.length, 0));
  const view = new DataView(out.buffer);
  let at = 0;
  for (const [p, b] of list) {
    out.set(p, at);
    at += p.length + 1;
    view.setBigUint64(at, BigInt(b.length), true);
    at += 8;
    out.set(b, at);
    at += b.length;
  }
  return `sha256-${btoa(String.fromCharCode(...new Uint8Array(await crypto.subtle.digest('SHA-256', out))))}`;
}

const parts = (path) => path.split('/');
const safe = (path) => parts(path).every((p) => p && p !== '.' && p !== '..') && parts(path)[0] !== META;

export class PackStore {
  /** `folder` is a HandleFolder (web/fs.js) at gay-engine/packs; `warn(text)`
   *  is told once when keeping a package fails. */
  constructor(folder, warn = (t) => console.warn(t)) {
    this.folder = folder;
    this.warn = warn;
    this.warned = false;
    this.n = 0;
  }

  /** The page's store, or null (with one warning) where the browser has no
   *  OPFS or won't let the page write to it (Safari before 26, a private
   *  window). Leftover tmp folders go. */
  static async open(warn = (t) => console.warn(t)) {
    try {
      const store = new PackStore(await opfsFolder(['gay-engine', 'packs']), warn);
      await store.sweep();
      return store;
    } catch (e) {
      warn(`game packages are kept in memory here, not in the page's storage (${e.message ?? e})`);
      return null;
    }
  }

  fail(what, e) {
    if (this.warned) return;
    this.warned = true;
    this.warn(`game packages: ${what}: ${e?.message ?? e}; this one stays in memory`);
  }

  /** Remove the tmp folders a closed page left behind. */
  async sweep() {
    const now = Date.now();
    for (const { name, dir } of await this.folder.list([])) {
      if (!dir || !name.startsWith('tmp-')) continue;
      const at = Number(name.split('-')[1]);
      if (Number.isFinite(at) && now - at < STALE) continue; // maybe another tab's, still writing
      await this.folder.remove([name], true).catch(() => {});
    }
  }

  /** Keep a package: its `files` (path -> bytes), `answer` (as the download
   *  gave it, with its signature verdict). True when it is kept. */
  async put(hash, files, answer) {
    const tmp = `tmp-${Date.now()}-${this.n++}`;
    let where = tmp;
    try {
      const name = await keptName(hash);
      for (const p of files.keys()) if (!safe(p)) throw new Error(`the path ${JSON.stringify(p)} is not one a package may have`);
      // Moved into place if the browser can; else written in place.
      const root = await this.folder.dir([tmp], true);
      const moves = typeof root.move === 'function';
      if (!moves) {
        await this.folder.remove([tmp], true);
        where = name;
        await this.folder.remove([name], true).catch(() => {});
      }
      const { signature, ...rest } = answer;
      const json = (v) => JSON.stringify(v);
      for (const [p, bytes] of files) await this.folder.write([where, ...parts(p)], bytes);
      await this.folder.write([where, META, 'answer.json'], json(rest));
      await this.folder.write([where, META, 'verdict.json'], json(signature ?? null));
      await this.folder.write([where, ...DONE], '1');
      if (moves) {
        await this.folder.remove([name], true).catch(() => {});
        await this.folder.rename([tmp], [name]);
      }
      return true;
    } catch (e) {
      await this.folder.remove([where], true).catch(() => {});
      this.fail('keeping one failed', e);
      return false;
    }
  }

  /** The package with this hash kept here, `{files, answer}`, once its files
   *  are checked against the hash again (as runtime_packs.rs kept_answer);
   *  null when none is kept, or the copy is damaged. */
  async get(hash) {
    try {
      const name = await keptName(hash);
      if (!(await this.folder.exists([name, ...DONE]))) return null;
      const answer = JSON.parse(await this.folder.read([name, META, 'answer.json']));
      answer.signature = JSON.parse(await this.folder.read([name, META, 'verdict.json']));
      const files = new Map();
      const walk = async (dir) => {
        for (const { name: n, dir: isDir } of await this.folder.list([name, ...dir])) {
          if (!dir.length && n === META) continue;
          if (isDir) await walk([...dir, n]);
          else files.set([...dir, n].join('/'), await this.folder.readBytes([name, ...dir, n]));
        }
      };
      await walk([]);
      if (answer.ok !== true || answer.hash !== hash || (await treeHash(files)) !== hash) {
        console.warn(`http: the kept copy of ${hash} doesn't match its hash: downloading it again`);
        return null;
      }
      return { files, answer };
    } catch {
      return null;
    }
  }

  /** Remove the copy with this hash. True when there was one. */
  async remove(hash) {
    const name = await keptName(hash);
    if (!(await this.folder.exists([name]))) return false;
    await this.folder.remove([name], true);
    return true;
  }
}

let page = null;
/** The page's one store (or null: see PackStore.open), opened on first use. */
export function pageStore() {
  page ??= PackStore.open();
  return page;
}
