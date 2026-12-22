// Kept game packages in the page's private storage (OPFS), so they last
// across visits as the desktop's kept copies do (crates/gay-packages/src/runtime_packs.rs).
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

/** The most bytes of files a package may have to be stored (the browser's
 *  download limit, crates/gay-http/src/download.rs Limits::BROWSER). A copy is
 *  read back whole and hashed again each time it is asked for, and treeHash
 *  copies every file into one buffer (crypto.subtle can't hash in pieces), so
 *  a stored copy costs up to twice its size in memory while it is checked. A
 *  larger package stays in memory only, where it is checked once. */
export const MAX_STORED = 64 << 20;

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
    this.warned = new Set();
    this.n = 0;
    // What is being done to each hash's folder: one thing at a time.
    this.tails = new Map();
    // Set once the browser's folder move fails: copies are written in place.
    this.inPlace = false;
  }

  /** Run `fn` after what was asked of this hash before it, whoever asked. */
  lock(hash, fn) {
    const run = (this.tails.get(hash) ?? Promise.resolve()).then(fn);
    const tail = run.catch(() => {});
    this.tails.set(hash, tail);
    tail.then(() => { if (this.tails.get(hash) === tail) this.tails.delete(hash); });
    return run;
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

  /** Say once per kind of failure (what failed, and the error's name) that a
   *  package stays in memory. */
  fail(what, e) {
    const kind = `${what}/${e?.name ?? 'Error'}`;
    if (this.warned.has(kind)) return;
    this.warned.add(kind);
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
  put(hash, files, answer) {
    return this.lock(hash, () => this.write(hash, files, answer));
  }

  async write(hash, files, answer) {
    const tmp = `tmp-${Date.now()}-${this.n++}`;
    try {
      const name = await keptName(hash);
      let total = 0;
      for (const [p, b] of files) {
        if (!safe(p)) throw new Error(`the path ${JSON.stringify(p)} is not one a package may have`);
        total += b.length;
      }
      if (total > MAX_STORED) throw new Error(`${total >> 20} MiB is more than the ${MAX_STORED >> 20} MiB a stored copy may have`);
      const { signature, ...rest } = answer;
      const fill = async (where) => {
        for (const [p, bytes] of files) await this.folder.write([where, ...parts(p)], bytes);
        await this.folder.write([where, META, 'answer.json'], JSON.stringify(rest));
        await this.folder.write([where, META, 'verdict.json'], JSON.stringify(signature ?? null));
        // Last: a folder without it is not used.
        await this.folder.write([where, ...DONE], '1');
      };
      // Moved into place if the browser can; else (or when the move is refused) written in place.
      if (!this.inPlace) {
        const root = await this.folder.dir([tmp], true);
        let filled = false;
        if (typeof root.move === 'function') {
          try {
            await fill(tmp);
            filled = true;
            await this.folder.remove([name], true).catch(() => {});
            await this.folder.rename([tmp], [name]);
            return true;
          } catch (e) {
            // A failed write is a failure; a refused move is not.
            if (!filled) throw e;
          }
        }
        this.inPlace = true;
        await this.folder.remove([tmp], true).catch(() => {});
      }
      try {
        await this.folder.remove([name], true).catch(() => {});
        await fill(name);
        return true;
      } catch (e) {
        await this.folder.remove([name], true).catch(() => {});
        throw e;
      }
    } catch (e) {
      await this.folder.remove([tmp], true).catch(() => {});
      this.fail('keeping one failed', e);
      return false;
    }
  }

  /** The package with this hash kept here, `{files, answer}`, once its files
   *  are checked against the hash again (as runtime_packs.rs kept_answer);
   *  null when none is kept, or the copy is damaged. */
  get(hash) {
    return this.lock(hash, () => this.read(hash));
  }

  async read(hash) {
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
  remove(hash) {
    return this.lock(hash, async () => {
      const name = await keptName(hash);
      if (!(await this.folder.exists([name]))) return false;
      await this.folder.remove([name], true);
      return true;
    });
  }
}

let page = null;
/** The page's one store (or null: see PackStore.open), opened on first use. */
export function pageStore() {
  page ??= PackStore.open();
  return page;
}
