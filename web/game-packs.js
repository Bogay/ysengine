// Game packages a page downloads (http "as" "pack" "game" true) and keeps:
// in memory while the page is open, and in the page's private storage
// (web/pack-store.js) so they last across visits; memory only where the
// browser has none. The browser's side of
// crates/gay-packages/src/runtime_packs.rs keep_game. The engine's module checks the
// package as the desktop does (crates/gay-core/src/pack_check.rs check_game) and
// gives the verdict on its signature; this file fetches the signer's DID
// document for it. web/host.js opens a kept package as a hosted game
// (host-open-pack).

import { loadEngine } from './wasm.js';
import { pageStore } from './pack-store.js';
import { NetClock } from './http.js';

/** The most bytes of a DID document read (as crates/gay-packages/src/pkg/owner.rs did_document). */
const MAX_DID = 1 << 20;

/** One kept game package: its files (path -> bytes) and the answer the
 *  download gave. */
export class KeptGame {
  constructor(files, answer) {
    this.files = files;
    this.answer = answer;
    this.made = null;
  }

  /** Its files as a hosted game reads them (web/host.js): `overlay`, the
   *  text files by path (Game.overlay), and `fileUrls`, a blob: URL for
   *  each other file (Game.fileUrls). Made once. */
  served() {
    if (this.made) return this.made;
    const overlay = {};
    const fileUrls = new Map();
    const text = new TextDecoder('utf-8', { fatal: true });
    for (const [path, bytes] of this.files) {
      if (!path.startsWith('assets/')) {
        try {
          overlay[path] = text.decode(bytes);
          continue;
        } catch { /* not text: served as bytes */ }
      }
      fileUrls.set(path, URL.createObjectURL(new Blob([bytes])));
    }
    this.made = { overlay, fileUrls };
    return this.made;
  }

  /** Let its blob: URLs go. */
  drop() {
    for (const u of this.made?.fileUrls.values() ?? []) URL.revokeObjectURL(u);
    this.made = null;
  }
}

const PAGE = Symbol('the page storage');
/** GamePacks by the storage they share: store (or PAGE) -> Set<WeakRef<GamePacks>>. */
const siblings = new Map();

/** A game's kept game packages, by hash (one per Game, as each page has
 *  its own runtime packs): the ones this page loaded. What is in the
 *  page's storage (`store`, shared by every Game on the page) is read in
 *  when a request asks for its hash. `store` is a PackStore, null for memory
 *  only; left out, the page's own. */
export class GamePacks extends Map {
  constructor(game, store) {
    super();
    this.game = game;
    // The page's storage is opened on the first request that needs it (see
    // `stored`), so a page that never uses packages never touches it.
    this.opened = store !== undefined ? Promise.resolve(store) : null;
    // Reads, writes and removals of one hash run one after another.
    this.chains = new Map();
    // How often each hash was forgotten: a read that began before can't use what it read.
    this.forgets = new Map();
    // Background writes of kept packages (idle() waits for them).
    this.writes = new Set();
    // The other GamePacks on the page's storage: a copy one of them holds stays.
    const key = store === undefined ? PAGE : store;
    if (key) {
      if (!siblings.has(key)) siblings.set(key, new Set());
      siblings.get(key).add(new WeakRef(this));
      this.key = key;
    }
    // A request pinned to a kept hash is answered at once (web/http.js).
    if (game) {
      game.http.keptGame = (pack, current) => this.keptAnswer(pack, current);
      game.http.deltaGame = (r, fetchFn, progress, deadline, current) => this.delta(r, fetchFn, progress, deadline, current);
    }
  }

  /** The page's storage (a PackStore, or null for memory only), opened on first use. */
  get stored() {
    this.opened ??= this.game?.headless || !globalThis.navigator?.storage?.getDirectory ? Promise.resolve(null) : pageStore();
    return this.opened;
  }

  /** Run `fn` after what was asked of this hash's stored copy before it. */
  chain(hash, fn) {
    const run = (this.chains.get(hash) ?? Promise.resolve()).then(fn);
    const tail = run.catch(() => {});
    this.chains.set(hash, tail);
    tail.then(() => { if (this.chains.get(hash) === tail) this.chains.delete(hash); });
    return run;
  }

  /** Wait for the background writes started so far. */
  async idle() {
    await Promise.all([...this.writes]);
  }

  /** How many other games on this page's storage have `hash` in memory. */
  others(hash) {
    const set = siblings.get(this.key) ?? new Set();
    let n = 0;
    for (const ref of [...set]) {
      const p = ref.deref();
      if (!p) set.delete(ref);
      else if (p !== this && p.has(hash)) n++;
    }
    return n;
  }

  /** Check a game package's response, keep it and serve its assets as
   *  pack://<name>/...: the game's answer as JSON text, `{"ok" true "pack"
   *  name "hash" h "size" n "files" n "game" preview "signature" verdict}`
   *  as on the desktop. `current()` says the request is still wanted: a
   *  dropped one (a restart) stops before the signature is checked and keeps
   *  and mounts nothing, as keptAnswer. */
  async load(status, name, hash, bytes, fetchFn = globalThis.fetch.bind(globalThis), current = () => true) {
    const g = this.game;
    if (g && !g.runtimePacks.get(name) && status >= 200 && status < 300 && g.assetUrl(`pack://${name}/x`)) {
      return JSON.stringify({ ok: false, status, error: `http: the pack: pack://${name}/ is already one of the game's packages: load the pack by another name` });
    }
    const m = await loadEngine();
    const out = m.httpGamePack(status, name, hash, bytes);
    const answer = JSON.parse(out.answer);
    if (!answer.ok) return out.answer;
    if (!current()) return JSON.stringify(DROPPED);
    answer.signature = out.signature == null ? { verified: false, why: 'unsigned' } : await verdict(m, out.signature, answer.hash, fetchFn);
    if (!current()) return JSON.stringify(DROPPED);
    answer.delta = false;
    answer.fetched = answer.size;
    // Answered once it is checked and in memory; the page's storage follows.
    this.keep(name, out.files, answer);
    return JSON.stringify(answer);
  }

  /** Keep a checked package (`files` as `[[path, bytes] ..]`) and its answer
   *  in memory and mounted; then write it to the page's storage in the
   *  background. A store that fails warns (PackStore.fail), and the game never hears. */
  keep(name, files, answer) {
    const had = this.get(answer.hash);
    this.set(answer.hash, had ?? new KeptGame(new Map(files), answer));
    if (had) had.answer = answer;
    this.mount(name, answer.hash);
    this.persist(answer.hash);
  }

  /** Write the package with this hash to the page's storage, after what is under way for it. */
  persist(hash) {
    const done = this.chain(hash, async () => {
      const store = await this.stored;
      const k = this.get(hash);
      // Forgotten meanwhile: nothing to write.
      if (store && k) await store.put(hash, k.files, k.answer);
    }).catch((e) => console.warn(`game packages: keeping one failed: ${e?.message ?? e}`));
    this.writes.add(done);
    done.finally(() => this.writes.delete(done));
  }

  /** A kept package: in memory, else read from the page's storage (its files
   *  checked against the hash again). Null when it isn't kept, or was
   *  forgotten while it was read. */
  async copy(hash) {
    const here = this.get(hash);
    if (here) return here;
    const was = this.forgets.get(hash) ?? 0;
    const kept = await this.chain(hash, async () => (await (await this.stored)?.get(hash)) ?? null);
    if (!kept || (this.forgets.get(hash) ?? 0) !== was) return null;
    if (!this.has(hash)) this.set(hash, new KeptGame(kept.files, kept.answer));
    return this.get(hash);
  }

  /** `"from"` a kept copy: the new package with only the files that
   *  changed fetched, by `Range` requests (the planning is the engine's, as on the
   *  desktop: crates/gay-packages/src/pack_delta.rs). The answer (an object) is a
   *  whole download's with `"delta" true` and `"fetched"`, or null when
   *  it can't be done (the old copy isn't kept or has no known signer,
   *  the server doesn't answer ranges or hides Content-Range from the page,
   *  a file doesn't match, another owner signed it): the caller downloads
   *  it whole. */
  async delta(r, fetchFn, progress, clock = new NetClock(r.timeout * 1000), current = () => true) {
    const { name, hash, from } = r.pack;
    const g = this.game;
    const why = (t) => {
      g?.log?.(`[http] ${name}: not updated from ${from} by ranges (${t})${current() ? ': downloading it whole' : ''}`);
      return null;
    };
    try {
      if (g && !g.runtimePacks.get(name) && g.assetUrl(`pack://${name}/x`)) return null;
      const old = await this.copy(from);
      // A failed verdict names the DID the signature claimed: only a verified one is the signer.
      const oldDid = old?.answer?.signature?.verified === true ? old.answer.signature.did : null;
      if (!old) return why('the old copy is not kept here');
      if (!oldDid) return why("the old copy's signer is unknown (its signature was not verified)");
      const m = await loadEngine();
      const hints = {};
      for (const [p, b] of old.files) hints[hex(await crypto.subtle.digest('SHA-256', b))] ??= p;
      const src = new RangeSource(m, fetchFn, r, clock);
      const [total, tail] = await src.tail(m.deltaTail());
      const d = new m.GameDelta(total, tail, hash, JSON.stringify(hints));
      let fetched = tail.length;
      let done = null;
      try {
        for (let i = 0; i < 64 && !done; i++) {
          progress?.({ got: fetched, size: total });
          const s = JSON.parse(d.step());
          if (s.error) return why(s.error);
          if (s.done) {
            done = d.take();
            break;
          }
          for (const [a, b] of s.need) {
            d.add(a, await src.range(a, b));
            fetched += b - a;
          }
        }
      } finally {
        d.free?.();
      }
      if (!done) return why('too many requests');
      // The files: fetched, or the old copy's, checked as the planner checked the fetched ones.
      const files = [];
      for (const [path, oldPath, bytes, size, sha] of done.files) {
        let b = bytes;
        if (b == null) {
          b = old.files.get(oldPath);
          if (!b || b.length !== size || hex(await crypto.subtle.digest('SHA-256', b)) !== sha) return why(`${oldPath} is not what the old index said`);
        }
        files.push([path, b]);
      }
      const enc = new TextEncoder();
      files.push(['.gay/index.yaml', done.index]);
      if (done.signature != null) files.push(['.gay/signature.json', enc.encode(done.signature)]);
      const out = m.httpGameFiles(200, name, hash, files, done.size);
      const answer = JSON.parse(out.answer);
      if (!answer.ok) return why(answer.error);
      if (out.signature == null) return why('it is unsigned');
      // A dropped request stops before the DID document is fetched.
      if (!current()) return DROPPED;
      // The DID document gets the network time left, and counts against it.
      const v = await clock.time(() => verdict(m, out.signature, answer.hash, fetchFn, clock.left(), () => clock.spendAll()));
      if (!v.verified) return why(`its signature doesn't verify: ${v.why}`);
      if (v.did !== oldDid) return why(`signed by ${v.did}, not by the old copy's ${oldDid}`);
      answer.signature = v;
      answer.delta = true;
      answer.fetched = done.fetched;
      // A request a restart dropped keeps and mounts nothing (as keptAnswer); its answer is dropped too.
      if (!current()) return DROPPED;
      this.keep(name, out.files, answer);
      progress?.({ got: done.fetched, size: total });
      return answer;
    } catch (e) {
      return why(e.message ?? e);
    }
  }

  /** Serve a kept package's assets/ as pack://<name>/... (Game.runtimePacks),
   *  as the desktop mounts it for the game that loaded it. */
  mount(name, hash) {
    const packs = this.game?.runtimePacks;
    const k = this.get(hash);
    if (!packs || !k) return;
    const mine = packs.get(name);
    if (mine?.hash === hash) return;
    if (mine && !mine.game) for (const u of mine.urls.values()) URL.revokeObjectURL(u);
    const urls = new Map();
    for (const [p, u] of k.served().fileUrls) if (p.startsWith('assets/')) urls.set(p.slice('assets/'.length), u);
    packs.set(name, { hash, urls, game: true });
    if (mine) this.game.assetsChanged?.();
  }

  /** The answer for a request pinned to a hash kept here already (as
   *  crates/gay-packages/src/runtime_packs.rs kept_answer): no download, `"kept" true`
   *  and no size. Null when it isn't kept. Not in memory, it is read from
   *  the page's storage, and its files checked against the hash again. */
  async keptAnswer(pack, current = () => true) {
    if (!pack?.hash) return null;
    const k = await this.copy(pack.hash);
    // A request a restart dropped mounts nothing.
    if (!k || !current()) return null;
    this.mount(pack.name, pack.hash);
    const { size: _, ...a } = k.answer;
    return { ...a, pack: pack.name, kept: true, delta: false, fetched: 0 };
  }

  /** `{"pack-forget" hash}`: drop it, and its copy in the page's storage,
   *  unless a hosted game runs from it, or another game on this page still
   *  has it (as the desktop keeps a copy other games use,
   *  crates/gay-packages/src/runtime_packs.rs forget). */
  async forget(hash) {
    const log = (t) => this.game?.log(t);
    if (typeof hash !== 'string' || !hash.startsWith('sha256-')) {
      log(`pack-forget wants a kept pack's hash (sha256-...), not ${JSON.stringify(hash)}`);
      return;
    }
    if (this.game?.hosts?.runsFrom(hash)) {
      log(`[pack-forget] not done: ${hash} runs a game this one hosts; forget it once it is closed`);
      return;
    }
    // From here a read of the stored copy that began earlier can't bring it back.
    this.forgets.set(hash, (this.forgets.get(hash) ?? 0) + 1);
    const k = this.get(hash);
    if (k) {
      for (const [name, p] of this.game?.runtimePacks ?? []) if (p.hash === hash) this.game.runtimePacks.delete(name);
      k.drop();
      this.delete(hash);
    }
    const others = this.others(hash);
    if (others > 0) {
      log(`[pack-forget] ${hash}: kept, ${others} other game(s) here still use it`);
      return;
    }
    let stored = false;
    try {
      // After any write of it that is under way.
      stored = await this.chain(hash, async () => (await (await this.stored)?.remove(hash)) ?? false);
    } catch (e) {
      log(`pack-forget ${hash}: the stored copy: ${e.message ?? e}`);
    }
    if (k || stored) log(`[pack-forget] ${hash}: removed`);
  }
}

/** The answer to a request a restart dropped (never seen: it is dropped too). */
const DROPPED = { ok: false, status: 0, error: 'http: dropped by a restart' };

const hex = (b) => [...new Uint8Array(b)].map((x) => x.toString(16).padStart(2, '0')).join('');

/** A game package's bytes by `Range` request (the desktop's side is
 *  crates/gay-http/src/native.rs `Ranges`). Anything but a 206 for the bytes
 *  asked for throws, and the package is downloaded whole. The server of
 *  another origin must allow the Range header and expose Content-Range. */
class RangeSource {
  constructor(m, fetchFn, r, clock = new NetClock(r.timeout * 1000)) {
    this.m = m;
    this.fetchFn = fetchFn;
    this.r = r;
    this.clock = clock;
    // If-Range only to the page's own origin: another may allow only Range in
    // its CORS preflight, and a replaced package is caught by its size and hashes.
    // self.origin, not location.origin: a sandboxed frame's is "null", and its
    // requests are cross-origin even to its own host.
    try {
      this.sameOrigin = new URL(r.url).origin === globalThis.origin;
    } catch {
      this.sameOrigin = false;
    }
    // What the first answer said of the package (as crates/gay-http/src/range.rs
    // Package): every later part must be of a package that size, and is asked
    // for with If-Range and its ETag, so a package replaced meanwhile answers whole.
    this.size = null;
    this.etag = null;
  }

  get(spec, most) {
    return this.clock.time(() => this.ask(spec, most));
  }

  async ask(spec, most) {
    const left = this.clock.left();
    if (left <= 0) throw new Error(`timed out after ${this.r.timeout} s`);
    const ctl = new AbortController();
    const timer = setTimeout(() => ctl.abort(), left);
    try {
      const headers = { accept: 'application/zip,application/octet-stream', ...Object.fromEntries(this.r.headers), range: `bytes=${spec}` };
      if (this.etag && this.sameOrigin) headers['if-range'] = this.etag;
      // Cookies only for a package beside the page, as in web/http.js send.
      const credentials = this.r.beside ? 'same-origin' : 'omit';
      const resp = await this.fetchFn(this.r.url, { method: 'GET', headers, credentials, redirect: 'error', signal: ctl.signal, cache: 'no-store' });
      if (resp.status !== 206) {
        resp.body?.cancel?.().catch(() => {});
        // 200 to If-Range, or 412 from a server that took it as a precondition.
        if (headers['if-range'] && (resp.status === 200 || resp.status === 412)) throw new Error(`the package changed on the server while its parts were fetched (${resp.status} to If-Range)`);
        throw new Error(`the server answered ${resp.status}, not 206 (it doesn't do ranges)`);
      }
      const got = JSON.parse(this.m.httpContentRange(resp.headers?.get?.('content-range') ?? ''));
      if (!got) {
        resp.body?.cancel?.().catch(() => {});
        throw new Error('no readable Content-Range (a server on another origin must list it in Access-Control-Expose-Headers)');
      }
      if (this.size == null) {
        this.size = got[2];
        const tag = resp.headers?.get?.('etag')?.trim();
        // A weak tag can't be If-Range's.
        this.etag = tag && !tag.startsWith('W/') ? tag : null;
      } else if (got[2] !== this.size) {
        resp.body?.cancel?.().catch(() => {});
        throw new Error(`the package was ${this.size} bytes, now ${got[2]}: it changed on the server`);
      }
      if (got[1] - got[0] + 1 > most) {
        resp.body?.cancel?.().catch(() => {});
        throw new Error(`the server would send ${got[1] - got[0] + 1} bytes, more than the ${most} asked for`);
      }
      const bytes = await readAtMost(resp, most);
      if (bytes.length !== got[1] - got[0] + 1) throw new Error('the bytes are not the range the server said');
      return [got, bytes];
    } finally {
      clearTimeout(timer);
    }
  }

  /** `[size, last n bytes]`. */
  async tail(n) {
    const [[, last, size], bytes] = await this.get(`-${n}`, n);
    if (last + 1 !== size) throw new Error("the server's range doesn't end at the end");
    return [size, bytes];
  }

  /** Bytes `start..end`. */
  async range(start, end) {
    const [[first, last], bytes] = await this.get(`${start}-${end - 1}`, end - start);
    if (first !== start || last + 1 !== end) throw new Error('the server gave other bytes than asked for');
    return bytes;
  }
}

/** A response's body, read a chunk at a time: an error as soon as it is
 *  past `most` bytes, before the rest is read (as the desktop's take(most + 1)). */
export async function readAtMost(resp, most) {
  const too = () => new Error(`the server sent more than the ${most} bytes asked for`);
  if (!resp.body?.getReader) {
    // A response without a stream (a test's fake): its bytes at once.
    const b = new Uint8Array(await resp.arrayBuffer());
    if (b.length > most) throw too();
    return b;
  }
  const reader = resp.body.getReader();
  const chunks = [];
  let n = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      n += value.length;
      if (n > most) {
        await reader.cancel().catch(() => {});
        throw too();
      }
      chunks.push(value);
    }
  } finally {
    reader.releaseLock();
  }
  const out = new Uint8Array(n);
  let at = 0;
  for (const c of chunks) {
    out.set(c, at);
    at += c.length;
  }
  return out;
}

/** How long a DID document may take (as the desktop's, crates/gay-packages/src/pkg/owner.rs did_document). */
const DID_TIMEOUT = 60_000;

/** The verdict on a signature (`.gay/signature.json` text) for files with
 *  `hash`, fetching its signer's DID document in at most `ms` (`onTimeout()` when
 *  `ms` ran out, not the DID document's own limit). */
async function verdict(m, signature, hash, fetchFn, ms = DID_TIMEOUT, onTimeout = () => {}) {
  const where = JSON.parse(m.gameSignatureDid(signature));
  if (where.verdict) return where.verdict;
  let doc = null, why = null;
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), Math.max(0, Math.min(ms, DID_TIMEOUT)));
  if (ms <= 0) {
    why = `its DID document (${where.url}): timed out`;
    onTimeout();
  }
  else try {
    const r = await fetchFn(where.url, { credentials: 'omit', redirect: 'error', cache: 'no-store', signal: ctl.signal });
    const text = await r.text();
    if (r.status !== 200) why = `its DID document (${where.url}): ${r.status}`;
    else if (text.length > MAX_DID) why = `its DID document (${where.url}): more than ${MAX_DID >> 10} KB`;
    else doc = text;
  } catch (e) {
    if (ctl.signal.aborted && ms <= DID_TIMEOUT) onTimeout();
    why = ctl.signal.aborted ? `its DID document (${where.url}): timed out` : `its DID document (${where.url}): ${e.message ?? e} (does it allow this page's origin with CORS?)`;
  } finally {
    clearTimeout(timer);
  }
  return JSON.parse(m.gameSignatureVerdict(signature, hash, doc, why));
}
