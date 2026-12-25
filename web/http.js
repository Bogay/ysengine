// `http` effects in the browser: GET, POST and PUT to the hosts a
// game's config() lists, through fetch. An input after the response came
// back answers each request in input.http, keyed by its id.
//
// Rust decides: the allow-list, the checks of each request and the answers
// are crates/gay-http/src/lib.rs, the desktop's own code, in the engine's wasm module
// (web/engine/src/http.rs). This file only sends the checked requests with
// fetch and keeps the answers for the next input. The browser adds CORS: the
// server must allow the page's origin (and answer the preflight a JSON POST
// or a custom header brings).

import { loadEngine } from './wasm.js';
import { pickedFile } from './picked.js';

export const isHttpEffect = (e) => typeof e?.http === 'string';

/** Read a response's body into `d` (the engine's HttpDownload) a chunk
 *  at a time, until it ends or `d` says to stop; `progress(d)` after each. */
async function readBody(resp, d, progress) {
  if (!resp.body?.getReader) {
    // A response without a stream (a test's fake): its bytes at once.
    const bytes = resp.arrayBuffer ? new Uint8Array(await resp.arrayBuffer()) : new TextEncoder().encode(await resp.text());
    if (bytes.length) d.chunk(bytes);
    progress(d);
    return;
  }
  const reader = resp.body.getReader();
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      const more = d.chunk(value);
      progress(d);
      if (!more) {
        await reader.cancel();
        break;
      }
    }
  } finally {
    reader.releaseLock();
  }
}

/** The folder this page is in (`https://games.example.org/fair/`): where an
 *  `http` request whose `url` is a path reads its file. Undefined where
 *  there is no page (a test in Node). */
export const pageFolder = () => {
  // The document's base, not its address: a page shown from a frame's
  // srcdoc or a blob has an address its files are not beside.
  const at = globalThis.document?.baseURI ?? globalThis.location?.href;
  try {
    const folder = new URL('.', at.split(/[?#]/)[0]);
    return /^https?:$/.test(folder.protocol) ? folder.href : undefined;
  } catch { return undefined; }
};

/** Send one checked request (the engine's httpCheck) with fetch: its answer.
 *  `m` is the engine's module. An `"as" "image"` request's bytes go to
 *  `image(status, name, bytes)` (the renderer's addImage), which decodes
 *  them, keeps the picture and gives the answer as JSON text. An `"as"
 *  "pack"` request's bytes go to `pack(status, name, hash, bytes, game)`,
 *  which checks and mounts (or, for `"game" true`, keeps) the `.gay` and
 *  gives the answer as JSON text. `delta(r, fetchFn, progress, clock)`
 *  (web/game-packs.js GamePacks.delta) updates a game package that names a
 *  kept copy (`"from"`) by fetching only the files that changed: its answer,
 *  or null to download the package whole as usual. The request's `timeout`
 *  covers the time on the network (`clock`, a NetClock: the update's range
 *  requests and DID document, then the whole download), as on the desktop.
 *  `current()` says the request is still wanted (a restart drops it): once it
 *  isn't, nothing more is fetched, kept or mounted. */
export async function send(m, r, fetchFn = globalThis.fetch, image = null, pack = null, progress = null, delta = null, current = () => true) {
  const failed = (msg) => JSON.parse(m.httpFailed(msg));
  const limits = JSON.parse(m.httpLimits());
  if (r.image && !image) return failed('this page draws no images (no renderer)');
  if (r.pack && !pack) return failed('this page loads no packs');
  const clock = new NetClock(r.timeout * 1000);
  if (r.pack?.game && r.pack.from && r.pack.hash && r.method === 'GET' && delta) {
    const a = await delta(r, fetchFn, progress, clock);
    if (a) return a;
    if (!current()) return failed('dropped by a restart');
  }
  // What the update's network time left (checking files took none of it).
  const left = clock.left();
  if (left <= 0) return failed(`timed out after ${r.timeout} s`);
  // The body's limits, progress and answer are the engine's (crates/gay-http
  // download.rs, as on the desktop); this only reads the bytes.
  const d = new m.HttpDownload(JSON.stringify(r));
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), left);
  try {
    const accept = r.image ? 'image/png,image/jpeg' : r.pack ? 'application/zip,application/octet-stream' : 'application/json';
    const headers = { accept, ...Object.fromEntries(r.headers) };
    const sends = r.method !== 'GET';
    let body = sends ? r.body : undefined;
    if (r.upload) {
      // Files by handle (the player's, or the game's own): a Blob body or FormData.
      const made = uploadBody(r.upload, limits['max-upload']);
      if (made.error) return failed(made.error);
      body = made.body;
      // FormData sets its own multipart type, with the boundary.
      if (made.type) headers['content-type'] = made.type;
    } else if (sends) {
      headers['content-type'] = r.form ? 'application/x-www-form-urlencoded' : 'application/json';
    }
    let resp;
    try {
      // No cookies, and no redirects: a request never leaves the allowed hosts.
      // A file beside the page is asked for as the page's own files are, with
      // its own origin's cookies: a host that serves the page to its visitor
      // alone (a frame of a private page) answers 403 without them.
      resp = await fetchFn(r.url, {
        method: r.method, headers, body,
        credentials: r.beside ? 'same-origin' : 'omit', redirect: 'error', signal: ctl.signal, cache: 'no-store',
      });
    } catch (err) {
      if (ctl.signal.aborted) return failed(`timed out after ${r.timeout} s`);
      // fetch says little on purpose (CORS, refused, offline all look alike).
      return failed(`${err.message ?? err} (is the server up, and does it allow this page's origin with CORS?)`);
    }
    const len = Number(resp.headers?.get?.('content-length') ?? NaN);
    const shown = r.pack ? (dl) => progress?.(JSON.parse(dl.progress())) : () => {};
    if (d.head(resp.status, Number.isFinite(len) ? len : undefined)) {
      try {
        await readBody(resp, d, shown);
      } catch (err) {
        d.fail(ctl.signal.aborted, `${err.message ?? err}`);
      }
    } else {
      // Too large by its header (or no body wanted): don't read it.
      resp.body?.cancel?.().catch(() => {});
    }
    const done = d.finish();
    if (done.answer !== undefined) return JSON.parse(done.answer);
    if (done.image !== undefined) return JSON.parse(image(done.status, done.image, done.bytes));
    return JSON.parse(await pack(done.status, done.pack.name, done.pack.hash ?? undefined, done.bytes, !!r.pack.game, current));
  } finally {
    clearTimeout(timer);
    d.free?.();
  }
}

/** A request's `timeout` for its time on the network (ms): what is spent,
 *  and what is left. Work off the network (checking files) doesn't count. */
export class NetClock {
  constructor(timeout) {
    this.timeout = timeout;
    this.spent = 0;
  }

  left() {
    return Math.max(0, this.timeout - this.spent);
  }

  /** The time is up (a request was cut off by it): nothing is left, whatever
   *  the timer's rounding says. */
  spendAll() {
    this.spent = Math.max(this.spent, this.timeout);
  }

  /** Run `fn()` (a fetch, say) and count the time it takes. */
  async time(fn) {
    const t = performance.now();
    try {
      return await fn();
    } finally {
      this.spent += performance.now() - t;
    }
  }
}

/** The body of a checked upload (crates/gay-http/src/lib.rs upload_json): `{body, type}`
 *  (no type for FormData, which brings its own), or `{error}` when a handle
 *  names no picked file or a file is too large. `max` is the largest file. */
export function uploadBody(u, max, find = pickedFile) {
  const file = (h) => {
    const f = find(h);
    if (!f) return { error: `no picked file ${JSON.stringify(h)} (handles last until the page closes; pick it again with open-file "as" "file")` };
    if (f.size > max) return { error: `the picked file ${f.name} is ${f.size >> 20} MB, more than ${max >> 20} MB` };
    return { f };
  };
  if (u.file != null) {
    const { f, error } = file(u.file);
    if (error) return { error };
    return { body: f, type: u.type || f.type || 'application/octet-stream' };
  }
  const form = new FormData();
  for (const [name, v] of u.multipart) {
    if (v.file == null) {
      form.append(name, v.text);
      continue;
    }
    const { f, error } = file(v.file);
    if (error) return { error };
    form.append(name, v.type ? new Blob([f], { type: v.type }) : f, v.name ?? f.name);
  }
  return { body: form };
}

/** One game's requests: checked, out, and answered (crates/gay-http/src/lib.rs Http). */
export class Http {
  /** `engine()` gives the engine's module (web/wasm.js loadEngine).
   *  `image(status, name, bytes)` takes the pictures of `"as" "image"`
   *  requests (see send); set it once the page has a renderer. `pack(status,
   *  name, hash, bytes)` checks and mounts the packs of `"as" "pack"`. */
  constructor(fetchFn, engine = loadEngine, image = null, pack = null) {
    this.fetchFn = fetchFn;
    this.engine = engine;
    this.image = image;
    this.pack = pack;
    // A game package pinned to a hash kept already: its answer, or null
    // (web/game-packs.js keptAnswer; `current()` tells it the request is still wanted).
    this.keptGame = null;
    // An update of a kept game package by ranges, or null for a whole
    // download (web/game-packs.js delta).
    this.deltaGame = null;
    this.now = {};    // answers that needed no network, for the next input
    this.ready = {};  // answers that came back, for the next input
    this.progress = {}; // latest download progress per request
    this.out = 0;
    this.generation = 0;
    this.config = undefined;  // config `http` as JSON, and its hosts
    this.hosts = '[]';
    // A sandboxed game (web/sandbox.js): never this machine or its network.
    this.publicOnly = false;
  }

  /** A restart: forget every request. */
  reset() {
    this.generation++;
    this.now = {};
    this.ready = {};
    this.progress = {};
  }

  /** Check an http effect against config `http` and send it (or note its
   *  answer). Settles once the answer is in. `secrets()` gives (or
   *  resolves to) the game's stored secrets, {name: value}, for headers that
   *  name one, and throws (or rejects) with why when they are locked.
   *  @param {any} e @param {any} config @param {(msg: string) => void} [log]
   *  @param {() => object | Promise<object>} [secrets] */
  async request(e, config, log = () => {}, secrets = () => ({})) {
    const gen = this.generation;
    let m;
    try {
      m = await this.engine();
    } catch (err) {
      log(`[http] the engine's module did not load: ${err.message ?? err}`);
      return;
    }
    if (gen !== this.generation) return;
    const json = JSON.stringify(config ?? null);
    if (json !== this.config) {
      const { hosts, warnings } = JSON.parse(m.httpHosts(json));
      for (const w of warnings) log(w);
      this.config = json;
      this.hosts = JSON.stringify(hosts);
    }
    let { request, id, answer } = JSON.parse(m.httpCheck(JSON.stringify(e), this.hosts, this.publicOnly, pageFolder()));
    // Secrets go into the headers only now, as the request leaves.
    // The store may take a moment to open (web/secrets.js), or be locked.
    if (request?.secrets?.length) {
      id = e.id == null ? 'http' : typeof e.id === 'string' ? e.id : JSON.stringify(e.id);
      let stored;
      try {
        stored = await secrets();
      } catch (err) {
        answer = JSON.parse(m.httpFailed(`secrets are locked: ${err.message ?? err}`));
      }
      if (gen !== this.generation) return;
      if (stored) ({ request, answer } = JSON.parse(m.httpFill(JSON.stringify(request), JSON.stringify(stored))));
    }
    if (answer) {
      log(`[http] ${id}: ${answer.error}`);
      this.now[id] = answer;
      return;
    }
    const kept = request?.pack?.game ? await this.keptGame?.(request.pack, () => gen === this.generation) : null;
    if (gen !== this.generation) return;
    if (kept) {
      this.now[request.id] = kept;
      return;
    }
    const most = JSON.parse(m.httpLimits())['max-in-flight'];
    if (this.out >= most) {
      this.now[request.id] = JSON.parse(m.httpFailed(`more than ${most} requests out at once`));
      return;
    }
    this.out++;
    // The picture is kept now; a restart meanwhile still drops the answer.
    const a = await send(m, request, this.fetchFn ?? globalThis.fetch.bind(globalThis), this.image, this.pack,
      (p) => { if (gen === this.generation) this.progress[request.id] = p; },
      this.deltaGame && ((r, f, p, clock) => this.deltaGame(r, f, p, clock, () => gen === this.generation)),
      () => gen === this.generation);
    this.out--;
    if (gen === this.generation) this.ready[request.id] = a;
  }

  /** Is an answer waiting for the next input? */
  waiting() {
    return Object.keys(this.now).length > 0 || Object.keys(this.ready).length > 0 || Object.keys(this.progress).length > 0;
  }

  /** Put the answers into input.http. */
  answer(input) {
    if (!this.waiting()) return;
    if (Object.keys(this.now).length || Object.keys(this.ready).length) input.http = { ...this.now, ...this.ready };
    if (Object.keys(this.progress).length) input['http-progress'] = this.progress;
    this.now = {};
    this.ready = {};
    this.progress = {};
  }
}
