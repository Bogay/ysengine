// `http` effects in the browser: GET and POST with JSON to the hosts a
// game's config() lists, through fetch. An input after the response came
// back answers each request in input.http, keyed by its id.
//
// Rust decides: the allow-list, the checks of each request and the answers
// are crates/gay/src/http.rs, the desktop's own code, in the engine's wasm module
// (web/engine/src/http.rs). This file only sends the checked requests with
// fetch and keeps the answers for the next input. The browser adds CORS: the
// server must allow the page's origin (and answer the preflight a JSON POST
// or a custom header brings).

import { loadEngine } from './wasm.js';
import { pickedFile } from './picked.js';

export const isHttpEffect = (e) => typeof e?.http === 'string';

// Deployment setting, not supplied by downloaded game code. The separate
// archive expansion limit still applies; do not allow unbounded allocations.
export function packLimit(defaultBytes, setting = globalThis.document?.querySelector('meta[name="ysweb-pack-limit-mib"]')?.content) {
  if (setting == null || !/^(?:[1-9]|[1-5][0-9]|6[0-4])$/.test(setting)) return defaultBytes;
  return Number(setting) * 1024 * 1024;
}

async function readPack(resp, max, progress) {
  if (!resp.body?.getReader) {
    const bytes = new Uint8Array(await resp.arrayBuffer());
    if (bytes.length > max) throw new Error(`reading the response: more than ${max} bytes`);
    progress?.(bytes.length);
    return bytes;
  }
  const reader = resp.body.getReader();
  const chunks = [];
  let size = 0;
  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.byteLength;
      if (size > max) {
        await reader.cancel();
        throw new Error(`reading the response: more than ${max} bytes`);
      }
      chunks.push(value);
      progress?.(size);
    }
  } finally {
    reader.releaseLock();
  }
  const bytes = new Uint8Array(size);
  let offset = 0;
  for (const chunk of chunks) { bytes.set(chunk, offset); offset += chunk.byteLength; }
  return bytes;
}

/** Send one checked request (the engine's httpCheck) with fetch: its answer.
 *  `m` is the engine's module. An `"as" "image"` request's bytes go to
 *  `image(status, name, bytes)` (the renderer's addImage), which decodes
 *  them, keeps the picture and gives the answer as JSON text. An `"as"
 *  "pack"` request's bytes go to `pack(status, name, hash, bytes, game)`,
 *  which checks and mounts (or, for `"game" true`, keeps) the `.gay` and
 *  gives the answer as JSON text. */
export async function send(m, r, fetchFn = globalThis.fetch, image = null, pack = null, progress = null) {
  const failed = (msg) => JSON.parse(m.httpFailed(msg));
  const limits = JSON.parse(m.httpLimits());
  const max = r.image ? limits['max-image'] : r.pack ? packLimit(limits['max-pack']) : limits['max-response'];
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), r.timeout * 1000);
  try {
    if (r.image && !image) return failed('this page draws no images (no renderer)');
    if (r.pack && !pack) return failed('this page loads no packs');
    const accept = r.image ? 'image/png,image/jpeg' : r.pack ? 'application/zip,application/octet-stream' : 'application/json';
    const headers = { accept, ...Object.fromEntries(r.headers) };
    let body = r.post ? r.body : undefined;
    if (r.upload) {
      // Files the player picked, by handle: a Blob body or FormData.
      const made = uploadBody(r.upload, limits['max-upload']);
      if (made.error) return failed(made.error);
      body = made.body;
      // FormData sets its own multipart type, with the boundary.
      if (made.type) headers['content-type'] = made.type;
    } else if (r.post) {
      headers['content-type'] = r.form ? 'application/x-www-form-urlencoded' : 'application/json';
    }
    // No cookies, and no redirects: a request never leaves the allowed hosts.
    const resp = await fetchFn(r.url, {
      method: r.post ? 'POST' : 'GET', headers, body,
      credentials: 'omit', redirect: 'error', signal: ctl.signal, cache: 'no-store',
    });
    const len = Number(resp.headers?.get?.('content-length'));
    if (len > max) return failed(`reading the response: more than ${max} bytes`);
    if (r.image) {
      const bytes = new Uint8Array(await resp.arrayBuffer());
      if (bytes.length > max) return failed(`reading the response: more than ${max} bytes`);
      return JSON.parse(image(resp.status, r.image, bytes));
    }
    if (r.pack) {
      const size = Number.isFinite(len) && len > 0 ? len : null;
      const bytes = await readPack(resp, max, (got) => progress?.({ got, size }));
      return JSON.parse(await pack(resp.status, r.pack.name, r.pack.hash ?? undefined, bytes, !!r.pack.game));
    }
    const text = await resp.text();
    if (text.length > max) return failed(`reading the response: more than ${max} bytes`);
    return JSON.parse(m.httpAnswer(resp.status, text));
  } catch (err) {
    if (ctl.signal.aborted) return failed(`timed out after ${r.timeout} s`);
    if (err.message?.startsWith('reading the response: more than ')) return failed(err.message);
    // fetch says little on purpose (CORS, refused, offline all look alike).
    return failed(`${err.message ?? err} (is the server up, and does it allow this page's origin with CORS?)`);
  } finally {
    clearTimeout(timer);
  }
}

/** The body of a checked upload (crates/gay/src/http.rs upload_json): `{body, type}`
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

/** One game's requests: checked, out, and answered (crates/gay/src/http.rs Http). */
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
    // (web/game-packs.js keptAnswer).
    this.keptGame = null;
    this.now = {};    // answers that needed no network, for the next input
    this.ready = {};  // answers that came back, for the next input
    this.progress = {}; // latest download progress per request
    this.out = 0;
    this.generation = 0;
    this.config = undefined;  // config `http` as JSON, and its hosts
    this.hosts = '[]';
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
   *  name one, and throws (or rejects) with why when they are locked. */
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
    let { request, id, answer } = JSON.parse(m.httpCheck(JSON.stringify(e), this.hosts));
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
    const kept = request?.pack?.game ? this.keptGame?.(request.pack) : null;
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
      (p) => { if (gen === this.generation) this.progress[request.id] = p; });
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
