// A gay-server app as a Cloudflare Worker (docs/server.md, "On Cloudflare
// Workers"). `gay-server build <app> --target workers` writes this file
// next to app.js (the app: app.yaml, main.ys, migrations) and
// gay-server.wasm (crates/gay-server/workers/wasm: the same core the native
// server runs). The wasm module routes requests and runs the YS; this file
// reads requests, answers them, and does the asks the module hands out:
//
// - fetch: fetch(), already checked against app.yaml `fetch:` by the module
// - sleep: a timer
// - sql, sql-batch, kv: the D1 database bound as DB (wrangler.toml), with
//   migrations/*.sql applied on first use, as gay-server does at start
//
// - channel: pub/sub channels, one Durable Object per channel (the Channel
//   class below, bound as CHANNELS); each subscribed request holds a
//   WebSocket to each of its channels' objects while it lasts
//
// - actors (app.yaml `actors`): a WebSocket upgrade at an actor's path goes
//   to that actor's Durable Object (the Actor class below, bound as ACTORS),
//   which keeps its sockets (hibernation API), state, log and alarm, and runs
//   main.ys's reducer through the module (gs_frame, gs_actor) one event at a time
//
// - pbkdf2: a password's PBKDF2-SHA256 in WebCrypto, for password-hash and
//   password-check (the module makes and compares the hashes)
//
// - blob: files in the R2 bucket bound as BLOBS (key = the blob's key, its
//   sha256 in customMetadata); an upload's bytes come from this request's
//   body, which this file keeps while the request lasts. A blob-reply's
//   status, headers and range come from the module (gs_blob_head).
//
// Crypto asks never leave the module (random reads crypto.getRandomValues).
//
// The app's own plugins (`kind: wasm`) are modules of their own, imported by
// plugins.js; the module calls them through this file (pluginImports).
//
// app.yaml `cron` runs main.ys's scheduled(event) on Cron Triggers: list the
// same schedules under [triggers] crons in wrangler.toml (gay-server build
// writes them there when it writes the file).

import wasm from './gay-server.wasm';
import app from './app.js';
import plugins from './plugins.js';

const enc = new TextEncoder();
const dec = new TextDecoder();
const MAX_ROWS = 10000;
const MAX_RESPONSE = 1 << 20;
// Reply headers the runtime sets itself (crates/gay-server/src/server.rs FRAMING).
const FRAMING = ['content-length', 'transfer-encoding', 'connection', 'keep-alive', 'upgrade', 'te', 'trailer'];

/**
 * gay-server.wasm's imports for the app's own plugins (workers/wasm/src/plugins.rs):
 * app.js `plugins` says each function's types, plugins.js has the modules in
 * the same order. What a plugin throws (a trap, too deep a recursion) stays
 * here and becomes an error for the app: past gay-server.wasm it would take
 * the whole runtime down. `own()` is gay-server.wasm's exports.
 */
function pluginImports(own) {
  const instances = new Map();
  let next = 0;
  let error = '';
  /** `f()`, or `failed` when it throws. */
  const guard = (failed, f) => {
    try {
      return f();
    } catch (e) {
      error = String(e?.message ?? e);
      return failed;
    }
  };
  /** `bytes` in a buffer of gay-server.wasm's: ptr << 32 | len. */
  const give = (bytes) => {
    const ptr = own().gs_alloc(bytes.length);
    new Uint8Array(own().memory.buffer, ptr, bytes.length).set(bytes);
    return (BigInt(ptr) << 32n) | BigInt(bytes.length);
  };
  return {
    gs_plugin_new: (plugin) => guard(-1, () => {
      const x = new WebAssembly.Instance(plugins[plugin], {}).exports;
      // The build has read the names; a module may set itself up in it.
      x.gay_exports?.();
      instances.set(next, { x, functions: app.plugins[plugin].functions });
      return next++;
    }),
    gs_plugin_call: (instance, index, slots) => guard(1, () => {
      const { x, functions } = instances.get(instance);
      const f = functions[index];
      const view = new DataView(own().memory.buffer, slots, 8 * Math.max(1, f.in.length));
      const r = x[f.name](...f.in.map((t, i) => (t === 'i64' ? view.getBigInt64(8 * i, true) : view.getFloat64(8 * i, true))));
      if (f.out === 'i64') view.setBigInt64(0, r, true);
      else view.setFloat64(0, r, true);
      return 0;
    }),
    gs_plugin_data: (instance, index, ptr, len) => {
      const answer = guard(null, () => {
        const { x } = instances.get(instance);
        const at = x.gay_alloc(len) >>> 0;
        if (at + len > x.memory.buffer.byteLength) throw new Error("gay_alloc gave memory it doesn't have");
        new Uint8Array(x.memory.buffer, at, len).set(new Uint8Array(own().memory.buffer, ptr, len));
        const packed = BigInt.asUintN(64, x.gay_call(index, at, len));
        const [from, size] = [Number(packed >> 32n), Number(packed & 0xffffffffn)];
        if (from + size > x.memory.buffer.byteLength) throw new Error("gave back bytes that aren't an answer");
        return new Uint8Array(x.memory.buffer, from, size);
      });
      return answer ? give(answer) : -1n;
    },
    gs_plugin_error: () => give(enc.encode(error)),
    gs_plugin_drop: (instance) => {
      instances.delete(instance);
    },
  };
}

class Core {
  constructor() {
    this.start();
  }

  // A Rust panic (or a stack overflow) traps, and the instance can't be
  // trusted after that: a fresh one loads the app again. Asks still out for
  // the old one fail (their requests answer 500).
  start() {
    let x;
    const env = {
      gs_random: (ptr, len) => crypto.getRandomValues(new Uint8Array(x.memory.buffer, ptr, len)),
      ...pluginImports(() => x),
    };
    x = this.x = new WebAssembly.Instance(wasm, { env }).exports;
    this.generation = (this.generation || 0) + 1;
    this.settings = JSON.parse(this.out(x.gs_load(...this.put(JSON.stringify(app))), 'loading the app'));
    if (this.hosts) this.out(x.gs_fetch_also(...this.put(this.hosts)), 'GAY_FETCH_ALSO');
  }

  /** More hosts the app may fetch (the GAY_FETCH_ALSO variable, comma-separated). */
  fetchAlso(hosts) {
    if (!hosts || hosts === this.hosts) return;
    this.hosts = hosts;
    this.out(this.x.gs_fetch_also(...this.put(hosts)), 'GAY_FETCH_ALSO');
  }

  put(data) {
    const bytes = typeof data === 'string' ? enc.encode(data) : data;
    const ptr = this.x.gs_alloc(bytes.length);
    new Uint8Array(this.x.memory.buffer, ptr, bytes.length).set(bytes);
    return [ptr, bytes.length];
  }

  bytes() {
    return new Uint8Array(this.x.memory.buffer, this.x.gs_out_ptr(), this.x.gs_out_len()).slice();
  }

  out(code, what) {
    const text = dec.decode(this.bytes());
    if (code !== 0) throw new Error(`${what}: ${text}`);
    return text;
  }

  /** A step: {reply, body} | {jobs, k} | {error, status}, with its log. */
  step(f) {
    const generation = this.generation;
    let code;
    try {
      code = f(this.x);
    } catch (e) {
      if (e instanceof WebAssembly.RuntimeError) {
        console.error(`[gay-server] the runtime trapped (${e.message}); loading the app again`);
        this.start();
        return { error: 'the runtime trapped', status: 500, log: [] };
      }
      throw e;
    }
    const all = this.bytes();
    if (code !== 0) return { error: dec.decode(all), status: 500, log: [] };
    const nl = all.indexOf(10);
    const head = JSON.parse(dec.decode(nl < 0 ? all : all.subarray(0, nl)));
    if (head.reply || head.chunk) head.body = nl < 0 ? new Uint8Array() : all.subarray(nl + 1);
    head.generation = generation;
    return head;
  }

  begin(meta, body) {
    return this.step((x) => x.gs_begin(...this.put(JSON.stringify(meta)), ...this.put(body)));
  }

  scheduled(event) {
    return this.step((x) => x.gs_scheduled(...this.put(JSON.stringify(event))));
  }

  resume(k, generation, answers) {
    if (generation !== this.generation) return { error: 'the runtime trapped while this request waited', status: 500, log: [] };
    return this.step((x) => x.gs_resume(k, ...this.put(JSON.stringify({ now: Date.now(), answers }))));
  }

  /** A blob-reply's {status, headers, range}: crates/gay-server-core/src/blobs.rs reply_head. */
  blobHead(input) {
    return JSON.parse(this.out(this.x.gs_blob_head(...this.put(JSON.stringify(input))), 'a blob reply'));
  }

  /** {kind, key} of the actor a WebSocket at `path` joins, or null. */
  actorRoute(path) {
    return JSON.parse(this.out(this.x.gs_actor_route(...this.put(path)), 'an actor path'));
  }

  /** A socket's frame checked: {rate, pass, data?} | {rate, refuse} | {rate, close, reason, error}. */
  frame(input) {
    return JSON.parse(this.out(this.x.gs_frame(...this.put(JSON.stringify(input))), 'a frame'));
  }

  /** One actor event through its reducer: the checked reply, or {error}. */
  actor(input) {
    let code;
    try {
      code = this.x.gs_actor(...this.put(JSON.stringify(input)));
    } catch (e) {
      if (e instanceof WebAssembly.RuntimeError) {
        console.error(`[gay-server] the runtime trapped (${e.message}); loading the app again`);
        this.start();
        return { error: 'the runtime trapped' };
      }
      throw e;
    }
    const text = dec.decode(this.bytes());
    return code === 0 ? JSON.parse(text) : { error: text };
  }

  /** `text` with no secret's value in it, for a log line. */
  scrub(secrets, text) {
    if (!Object.values(secrets).some((v) => v !== null)) return text;
    return this.out(this.x.gs_scrub(...this.put(JSON.stringify({ secrets, text }))), 'a log line');
  }

  drop(k, generation) {
    if (generation === this.generation) this.x.gs_drop(k);
  }
}

// One per isolate, made when the isolate starts (instantiate the module,
// compile and load the YS), which counts against Workers' startup limit
// rather than the first request's CPU time.
const core = new Core();
let nextId = 0;

/** An error the Worker answers itself, with app.yaml `error-headers`. */
const jsonReply = (status, data) => new Response(JSON.stringify(data), { status, headers: [['content-type', 'application/json'], ...core.settings['error-headers']] });

/** The app.yaml `env:` names, from the Worker's variables and secrets. */
function plainEnv(env) {
  const out = {};
  for (const k of core.settings.env) {
    const v = env[k];
    if (typeof v === 'string' || typeof v === 'number' || typeof v === 'boolean') out[k] = v;
    else if (v && Object.getPrototypeOf(v) === Object.prototype) out[k] = v;
    else out[k] = null;
  }
  return out;
}

/** The app.yaml `secrets:` names, from the Worker's secrets (`wrangler secret
 * put NAME`). They go to the module and nowhere else: main.ys holds a handle
 * for each, and the module puts a value in only where an ask sends it. */
function secretEnv(env) {
  const out = {};
  for (const k of core.settings.secrets || []) out[k] = typeof env[k] === 'string' && env[k] !== '' ? env[k] : null;
  return out;
}

/** GAY_LOG = "json": a request's log lines go in its one log object
 * (as `gay-server run --log json`); null otherwise (printed as they come). */
const newInfo = (env) => ({ log: env.GAY_LOG === 'json' ? [] : null, asks: 0 });

/** An error about request `id`: in its log object, or printed. */
function logError(info, id, msg) {
  if (info?.log) info.log.push(`error: ${msg}`);
  else console.error(`[${app.main}] request ${id}: ${msg}`);
}

/** The bytes a reply sends (none for a streamed one). */
async function bytesOf(reply, info, head) {
  if (info.stream) return undefined;
  if (head || reply.body === null) return 0;
  if (info.bytes !== undefined) return info.bytes;
  const len = reply.headers.get('content-length');
  return len !== null ? Number(len) : (await reply.clone().arrayBuffer()).byteLength;
}

export default {
  async fetch(request, env, ctx) {
    const t0 = Date.now();
    const info = newInfo(env);
    let reply;
    try {
      reply = await handle(request, env, ctx, info);
    } catch (e) {
      if (info.log) info.log.push(`error: ${e && e.stack ? e.stack : e}`);
      else console.error(e);
      reply = jsonReply(500, { error: 'internal error' });
    }
    const head = request.method === 'HEAD';
    if (head) reply = new Response(null, reply);
    if (info.log) {
      // One object per request, which Workers Logs indexes field by field.
      const line = { time: new Date(t0).toISOString(), id: info.id, method: request.method, path: new URL(request.url).pathname, status: reply.status, ms: Date.now() - t0, asks: info.asks };
      const bytes = await bytesOf(reply, info, head);
      if (bytes !== undefined) line.bytes = bytes;
      line.log = info.log;
      console.log(line);
      // A streamed reply's later parts log on their own.
      info.log = [];
    } else if (env.GAY_LOG === '1') console.log(`${request.method} ${new URL(request.url).pathname} ${reply.status} ${Date.now() - t0} ms`);
    return reply;
  },

  async scheduled(controller, env, ctx) {
    ctx.waitUntil(runScheduled(controller, env));
  },
};

/** A Cron Trigger: main.ys's scheduled(event), its asks done as a request's. */
async function runScheduled(controller, env) {
  const t0 = Date.now();
  const id = `cron-${Date.now().toString(16)}-${(nextId++).toString(16)}`;
  const event = { cron: controller.cron, time: controller.scheduledTime, now: Date.now(), env: plainEnv(env), secrets: secretEnv(env), id };
  const info = newInfo(env);
  const req = { info };
  core.fetchAlso(env.GAY_FETCH_ALSO);
  const out = await settle(core.scheduled(event), env, Date.now() + core.settings['deadline-ms'], id, req);
  req.sub?.close();
  await later(out, env, id, info);
  const status = out.reply ? out.reply.status : out.stream ? out.stream.status : 500;
  if (out.stream) core.drop(out.k, out.generation);
  const why = out.late ? `no answer in ${core.settings['deadline-ms']} ms` : !out.reply && !out.stream ? out.error : null;
  if (info.log) {
    if (why !== null) info.log.push(`error: ${why}`);
    console.log({ time: new Date(t0).toISOString(), id, cron: controller.cron, status, ms: Date.now() - t0, asks: info.asks, log: info.log });
  } else {
    if (why !== null) console.error(`[${app.main}] cron ${controller.cron} (${id}): ${why}`);
    if (env.GAY_LOG === '1' || status >= 500) console.log(`cron ${controller.cron} ${status} ${Date.now() - t0} ms`);
  }
  // A failed run throws, so the Workers dashboard counts it as failed.
  if (status >= 500) throw new Error(`cron ${controller.cron}: ${out.error || 'failed'}`);
}

async function readBody(request, limit) {
  const len = Number(request.headers.get('content-length') || 0);
  if (len > limit) return null;
  if (!request.body) return new Uint8Array();
  const buf = new Uint8Array(await request.arrayBuffer());
  return buf.length > limit ? null : buf;
}

async function handle(request, env, ctx, info) {
  core.fetchAlso(env.GAY_FETCH_ALSO);
  const s = core.settings;
  // Text bodies may be up to limits.body-kb, uploads up to limits.upload-mb:
  // which holds depends on the route, so the module checks it (413).
  if ((request.headers.get('upgrade') || '').toLowerCase() === 'websocket' && Object.keys(s.actors || {}).length) {
    const hit = core.actorRoute(new URL(request.url).pathname);
    if (hit) return joinActor(request, env, hit, clientIp(request, s));
  }
  const limit = Math.max(s['body-kb'] * 1024, s['upload-mb'] * 1024 * 1024);
  const body = await readBody(request, limit);
  if (body === null) return jsonReply(413, { error: `the body is more than ${s['upload-mb']} MB (app.yaml limits.upload-mb)` });
  const url = new URL(request.url);
  const ip = clientIp(request, s);
  const id = request.headers.get('cf-ray') || `${Date.now().toString(16)}-${(nextId++).toString(16)}`;
  info.id = id;
  const meta = {
    method: request.method,
    target: url.pathname + url.search,
    headers: clientHeaders(request),
    ip,
    id,
    now: Date.now(),
    env: plainEnv(env),
    secrets: secretEnv(env),
  };
  const deadline = Date.now() + s['deadline-ms'];
  // The body stays here for blob asks that keep or read an upload.
  const req = { body, info };
  // The client went away (compatibility flag enable_request_signal): a
  // channel receive waiting for it answers "gone" at once, rather than at
  // the next part the stream sends.
  request.signal?.addEventListener('abort', () => req.sub?.close(true));
  let out = await settle(core.begin(meta, body), env, deadline, id, req);
  // What the reply left for later runs once it is sent (as gay-server does).
  if (out.later?.length) ctx?.waitUntil(later(out, env, id, info));
  // A streamed reply keeps its subscriptions until the stream ends.
  if (!out.stream) req.sub?.close();
  if (out.late) return jsonReply(504, { error: `no answer in ${s['deadline-ms']} ms (app.yaml limits.deadline-ms)`, id });
  // The runtime frames the body itself, as gay-server does: the app's own values go.
  const own = (headers) => headers.filter(([k]) => !FRAMING.includes(k));
  if (out.reply?.blob) return blobReply(out.reply, request, env, own);
  if (out.reply) {
    const empty = [101, 204, 205, 304].includes(out.reply.status);
    info.bytes = empty ? 0 : out.body.length;
    return new Response(empty ? null : out.body, { status: out.reply.status, headers: own(out.reply.headers) });
  }
  if (out.stream) {
    info.stream = true;
    return new Response(parts(out, env, id, req), { status: out.stream.status, headers: own(out.stream.headers) });
  }
  if (out.status >= 400 && out.status < 500) return jsonReply(out.status, { error: out.error });
  logError(info, id, out.error);
  return jsonReply(500, env.GAY_DEV === '1' ? { error: out.error, id } : { error: 'internal error', id });
}

/** The request's headers as the client sent them: Cloudflare rewrites
 * Accept-Encoding on its way to the Worker and keeps the client's in cf.
 * With none there the header isn't known to be the client's, so it goes: an
 * app then sends its files uncompressed, which every client can read. */
function clientHeaders(request) {
  const headers = [...request.headers];
  if (!request.cf) return headers;
  const accept = request.cf.clientAcceptEncoding;
  const others = headers.filter(([k]) => k !== 'accept-encoding');
  return typeof accept === 'string' ? [...others, ['accept-encoding', accept]] : others;
}

function clientIp(request, s) {
  const forwarded = s['trust-proxy'] && request.headers.get('x-forwarded-for');
  // As gay-server: the last X-Forwarded-For address is the one the proxy added.
  return request.headers.get('cf-connecting-ip') || (forwarded ? forwarded.split(',').pop().trim() : '') || '127.0.0.1';
}

/** Do the jobs a step hands out until it is something else: a reply, a
 * streamed reply's head, a chunk, the end, an error, or {late} after the
 * deadline. */
async function settle(out, env, deadline, id, req) {
  const info = req.info;
  for (;;) {
    if (info?.log) info.log.push(...(out.log || []));
    else for (const line of out.log || []) console.log(`[${app.main}] ${line}`);
    if (!out.jobs) {
      if (out.error !== undefined && out.status !== 400) out.id = id;
      return out;
    }
    const { k, generation } = out;
    if (info) info.asks++;
    let timer;
    const late = new Promise((ok) => { timer = setTimeout(() => ok(null), Math.max(0, deadline - Date.now())); });
    const answers = await Promise.race([Promise.all(out.jobs.map((j) => job(j, env, deadline, req))), late]);
    clearTimeout(timer);
    if (answers === null) {
      core.drop(k, generation);
      return { late: true };
    }
    out = core.resume(k, generation, answers);
  }
}

/** A streamed reply's body: each part pulled from the module as the client
 * reads (so a slow client holds the stream back, not the isolate). */
function parts(head, env, id, req) {
  let k = head.k;
  const { generation } = head;
  return new ReadableStream({
    async pull(controller) {
      const deadline = Date.now() + core.settings['deadline-ms'];
      const out = await settle(core.resume(k, generation, []), env, deadline, id, req);
      if (out.chunk) {
        if (out.body.length) controller.enqueue(out.body);
        if (out.k === null) {
          controller.close();
          req.sub?.close();
        } else k = out.k;
      } else if (out.end) {
        controller.close();
        req.sub?.close();
      } else {
        const why = out.late ? 'no part before the deadline' : out.error;
        logError(req.info, id, why);
        controller.error(new Error(why));
        req.sub?.close();
      }
      // JSON log: a part's lines go on their own, with the request's id.
      const info = req.info;
      if (info?.log?.length) console.log({ time: new Date().toISOString(), id, log: info.log.splice(0) });
    },
    cancel() {
      // The client went away: a receive waiting now answers "gone".
      req.sub?.close(true);
      core.drop(k, generation);
    },
  });
}

/** A reply's `later` jobs: all at once, with a request's deadline; a
 * failed one is logged, and nothing waits for the answers. */
async function later(out, env, id, info) {
  if (!out.later?.length) return;
  const deadline = Date.now() + core.settings['deadline-ms'];
  const answers = await Promise.all(out.later.map((j) => job(j, env, deadline, {})));
  answers.forEach(([, a], n) => {
    if (a && a.error !== undefined && a.ok !== true) {
      const kind = Object.keys(out.later[n]).find((k) => k !== 'i');
      // A fetch's error may quote the URL or a header a secret went in.
      const why = core.scrub(secretEnv(env), String(a.error));
      if (info?.log) console.log({ time: new Date().toISOString(), id, log: [`error: later ${kind}: ${why}`] });
      else console.error(`[${app.main}] request ${id}: later ${kind}: ${why}`);
    }
  });
}

const failed = (error) => ({ ok: false, error: String(error && error.message ? error.message : error) });

/** Do one job: [i, its answer]. */
async function job(j, env, deadline, req) {
  const { i } = j;
  try {
    if (j.fetch) return [i, await doFetch(j.fetch, env)];
    if (j.channel) return [i, await channel(j.channel, env, deadline, req)];
    if (j.pbkdf2) return [i, await pbkdf2(j.pbkdf2)];
    if (j.blob) return [i, await blob(j.blob, env, req)];
    if ('sleep' in j) {
      await new Promise((ok) => setTimeout(ok, Math.min(j.sleep, Math.max(0, deadline - Date.now()))));
      return [i, null];
    }
    const db = env.DB;
    if (!db) return [i, failed('no database: bind a D1 database as DB in wrangler.toml')];
    await migrate(db);
    if ('sql' in j) return [i, await sql(db, j.sql)];
    if ('sql-batch' in j) return [i, await sqlBatch(db, j['sql-batch'])];
    if ('kv' in j) return [i, await kv(db, j.kv)];
    return [i, failed(`not an ask the Worker does: ${JSON.stringify(j)}`)];
  } catch (e) {
    return [i, failed(e)];
  }
}

/** A stored file, sent: R2's head, then the module's status and headers
 * (ETag = its sha256, 304, 206 or 416), then the bytes of its range. */
async function blobReply(reply, request, env, own) {
  if (!env.BLOBS) return jsonReply(500, { error: 'no files: bind an R2 bucket as BLOBS in wrangler.toml' });
  const o = await env.BLOBS.head(reply.blob);
  if (!o) return jsonReply(404, { error: `no blob ${JSON.stringify(reply.blob)}` });
  const meta = { size: o.size, type: o.httpMetadata?.contentType || 'application/octet-stream', sha256: o.customMetadata?.sha256 || '' };
  const h = core.blobHead({ meta, headers: [...request.headers], status: reply.status, own: reply.headers });
  let body = null;
  if (h.range && h.range[1] > h.range[0] && request.method !== 'HEAD') {
    const g = await env.BLOBS.get(reply.blob, { range: { offset: h.range[0], length: h.range[1] - h.range[0] } });
    if (!g) return jsonReply(404, { error: `no blob ${JSON.stringify(reply.blob)}` });
    body = g.body;
  }
  const headers = own(h.headers);
  if (h.range) headers.push(['content-length', String(h.range[1] - h.range[0])]);
  // With a content-encoding the stored bytes are compressed already: without
  // "manual" the Workers runtime would compress them again.
  const encodeBody = headers.some(([k]) => k === 'content-encoding') ? 'manual' : 'automatic';
  return new Response(body, { status: h.status, headers, encodeBody });
}

const missing = (key) => ({ ok: false, missing: true, error: `no blob ${JSON.stringify(key)}` });

function base64(bytes) {
  let s = '';
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

function fromBase64(text) {
  return Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
}

/** A blob job (crates/gay-server/workers/wasm blob_job): the same answers
 * as gay-server's folder (crates/gay-server/src/blobs.rs). */
async function blob(b, env, req) {
  if (b.op === 'slice') return { bytes: base64(req.body.subarray(b.start, b.end)) };
  const r2 = env.BLOBS;
  if (!r2) return failed('no files: bind an R2 bucket as BLOBS in wrangler.toml');
  switch (b.op) {
    case 'put': {
      const bytes = 'text' in b ? enc.encode(b.text) : 'base64' in b ? fromBase64(b.base64) : req.body.subarray(b.start, b.end);
      await r2.put(b.key, bytes, { httpMetadata: { contentType: b.type }, customMetadata: { sha256: b.sha256 }, sha256: b.sha256 });
      return { ok: true, key: b.key, size: bytes.length, sha256: b.sha256 };
    }
    case 'head': {
      const o = await r2.head(b.key);
      if (!o) return missing(b.key);
      return { ok: true, size: o.size, type: o.httpMetadata?.contentType || 'application/octet-stream', sha256: o.customMetadata?.sha256 || '', updated: o.uploaded.getTime() };
    }
    case 'hash': {
      // R2 keeps a sha256 it checked itself for what blob-put stored. A file
      // sent straight to the bucket has none: read it through once.
      const o = await r2.get(b.key);
      if (!o) return missing(b.key);
      let sum = o.checksums.sha256;
      if (sum) await o.body.cancel();
      else {
        const digest = new crypto.DigestStream('SHA-256');
        await o.body.pipeTo(digest);
        sum = await digest.digest;
      }
      return { ok: true, sha256: [...new Uint8Array(sum)].map((x) => x.toString(16).padStart(2, '0')).join(''), size: o.size };
    }
    case 'list': {
      const l = await r2.list({ prefix: b.prefix, startAfter: b.after || undefined, limit: b.limit });
      const keys = l.objects.map((o) => o.key);
      return { ok: true, keys, next: l.truncated && keys.length ? keys[keys.length - 1] : null };
    }
    case 'delete': {
      const had = await r2.head(b.key);
      if (had) await r2.delete(b.key);
      return { ok: true, deleted: !!had };
    }
    case 'text': {
      const o = await r2.head(b.key);
      if (!o) return missing(b.key);
      if (o.size > b.cap) return failed(`blob text: ${JSON.stringify(b.key)} is more than ${b.cap >> 10} KB (limits.body-kb); read it in parts`);
      const g = await r2.get(b.key);
      if (!g) return missing(b.key);
      try {
        return { ok: true, text: new TextDecoder('utf-8', { fatal: true }).decode(await g.arrayBuffer()) };
      } catch {
        return failed(`blob text: ${JSON.stringify(b.key)} is not UTF-8`);
      }
    }
    case 'read': {
      const o = await r2.head(b.key);
      if (!o) return missing(b.key);
      const start = Math.min(b.start, o.size);
      const end = Math.min(b.end ?? o.size, o.size, start + b.cap);
      let bytes = new Uint8Array();
      if (end > start) {
        const g = await r2.get(b.key, { range: { offset: start, length: end - start } });
        if (!g) return missing(b.key);
        bytes = new Uint8Array(await g.arrayBuffer());
      }
      return { ok: true, bytes: base64(bytes), start, end: start + bytes.length, size: o.size };
    }
    default:
      return failed(`blob: no op ${b.op}`);
  }
}

const fromHex = (h) => new Uint8Array(h.match(/../g)?.map((x) => parseInt(x, 16)) || []);
const toHex = (b) => [...new Uint8Array(b)].map((x) => x.toString(16).padStart(2, '0')).join('');

/** A password's PBKDF2-SHA256 (32 bytes) in WebCrypto: {derived: hex}. The
 * module builds or checks the hash from it (crates/gay-server-core/src/password.rs). */
async function pbkdf2(p) {
  try {
    const key = await crypto.subtle.importKey('raw', enc.encode(p.password), 'PBKDF2', false, ['deriveBits']);
    const bits = await crypto.subtle.deriveBits({ name: 'PBKDF2', hash: 'SHA-256', salt: fromHex(p.salt), iterations: p.iterations }, key, 256);
    return { derived: toHex(bits) };
  } catch (e) {
    return { error: e && e.message ? e.message : String(e) };
  }
}

// The most a multipart body holds, as gay-http's MAX_UPLOAD.
const MAX_UPLOAD = 64 << 20;

/** A request's multipart fields, with the stored files they name. */
async function formOf(f, env) {
  const form = new FormData();
  let size = 0;
  for (const [field, part] of f.multipart) {
    if (part.file === undefined) {
      form.append(field, part.text);
      continue;
    }
    const key = f.files[Number(part.file.slice('blob-'.length))];
    if (!env.BLOBS) throw new Error('no files: bind an R2 bucket as BLOBS in wrangler.toml');
    const o = await env.BLOBS.get(key);
    if (!o) throw new Error(`no blob ${JSON.stringify(key)}`);
    size += o.size;
    if (size > MAX_UPLOAD) {
      await o.body.cancel();
      throw new Error(`the multipart body is more than ${MAX_UPLOAD >> 20} MB`);
    }
    form.append(field, new File([await o.arrayBuffer()], part.name, { type: part.type || o.httpMetadata?.contentType || 'application/octet-stream' }));
  }
  return form;
}

/** A checked request: {status, text}, or {error}. */
async function doFetch(f, env) {
  const headers = { accept: 'application/json', 'user-agent': f['user-agent'] };
  const sends = f.method !== 'GET' && f.method !== 'DELETE';
  // A form's type has its boundary, which fetch sets.
  if (sends && !f.multipart) headers['content-type'] = f['content-type'] || 'application/json';
  for (const [k, v] of f.headers) headers[k] = v;
  try {
    const r = await fetch(f.url, {
      method: f.method,
      headers,
      body: f.multipart ? await formOf(f, env) : sends ? (f.body ?? 'null') : undefined,
      redirect: 'manual',
      signal: AbortSignal.timeout(Math.max(1, Math.round(f['timeout-ms']))),
    });
    const buf = new Uint8Array(await r.arrayBuffer());
    if (buf.length > MAX_RESPONSE) return { error: `the response is more than ${MAX_RESPONSE} bytes` };
    return { status: r.status, text: dec.decode(buf) };
  } catch (e) {
    return { error: e && e.message ? e.message : String(e) };
  }
}

// ---- the database: D1, the same tables and answers as gay-server's SQLite

let migrated = null;

/** Run migrations not run before, once per isolate (as gay-server at start). */
function migrate(db) {
  migrated ||= (async () => {
    await db.batch([
      db.prepare('CREATE TABLE IF NOT EXISTS _migrations (name TEXT PRIMARY KEY, at INTEGER NOT NULL)'),
      db.prepare('CREATE TABLE IF NOT EXISTS _kv (key TEXT PRIMARY KEY, value TEXT NOT NULL, expires INTEGER)'),
      db.prepare('CREATE INDEX IF NOT EXISTS _kv_expires ON _kv (expires) WHERE expires IS NOT NULL'),
    ]);
    const done = new Set((await db.prepare('SELECT name FROM _migrations').all()).results.map((r) => r.name));
    for (const [name, statements] of app.migrations) {
      if (done.has(name)) continue;
      const steps = statements.map((q) => db.prepare(q));
      steps.push(db.prepare("INSERT INTO _migrations (name, at) VALUES (?, strftime('%s','now'))").bind(name));
      try {
        await db.batch(steps);
        console.log(`[gay-server] ran migrations/${name}`);
      } catch (e) {
        // Another isolate may have run it first.
        const again = await db.prepare('SELECT count(*) AS n FROM _migrations WHERE name = ?').bind(name).first('n');
        if (!again) throw new Error(`migrations/${name}: ${e.message}`);
      }
    }
  })().catch((e) => {
    migrated = null;
    throw e;
  });
  return migrated;
}

function arg(v) {
  if (v === null || v === undefined) return null;
  if (typeof v === 'boolean') return v ? 1 : 0;
  if (typeof v === 'object') return JSON.stringify(v);
  return v;
}

function statement(db, s) {
  if (typeof s === 'string') return db.prepare(s);
  if (s && typeof s === 'object' && typeof s.query === 'string') {
    const args = s.args === undefined || s.args === null ? [] : Array.isArray(s.args) ? s.args : [s.args];
    return db.prepare(s.query).bind(...args.map(arg));
  }
  throw new Error(`sql wants {"query" text "args" [..]}, not ${JSON.stringify(s)}`);
}

const INSERTS = /^\s*(insert|replace)\b/i;

/** As gay-server: changes this statement made (0 for a read), the id it inserted or nil. */
function result(r, query) {
  const rows = r.results || [];
  if (rows.length > MAX_ROWS) throw new Error(`more than ${MAX_ROWS} rows (add a LIMIT)`);
  const changes = r.meta.changes || 0;
  const id = r.meta.last_row_id;
  const lastId = changes > 0 && INSERTS.test(query) && id ? id : null;
  return { ok: true, rows, changes, 'last-id': lastId };
}

const queryOf = (s) => (typeof s === 'string' ? s : s.query);

async function sql(db, s) {
  try {
    return result(await statement(db, s).all(), queryOf(s));
  } catch (e) {
    return failed(e);
  }
}

async function sqlBatch(db, list) {
  if (!Array.isArray(list)) return failed('sql-batch wants a list of statements');
  let steps;
  try {
    steps = list.map((s) => statement(db, s));
  } catch (e) {
    return { ...failed(e), at: null };
  }
  try {
    // D1 runs a batch as one transaction; it doesn't say which statement failed.
    return { ok: true, results: (await db.batch(steps)).map((r, i) => result(r, queryOf(list[i]))) };
  } catch (e) {
    return { ...failed(e), at: null };
  }
}

// crates/gay-server/src/storage.rs KV_ADD: one statement, so a counter is
// atomic on D1 as on SQLite. Keep the two the same.
const KV_ADD = 'INSERT INTO _kv (key, value, expires) VALUES (?1, CAST(?2 AS TEXT), ?3) '
  + 'ON CONFLICT (key) DO UPDATE SET '
  + 'value = CASE WHEN _kv.expires IS NOT NULL AND _kv.expires <= ?4 THEN CAST(?2 AS TEXT) ELSE CAST(CAST(_kv.value AS INTEGER) + ?2 AS TEXT) END, '
  + 'expires = CASE WHEN _kv.expires IS NOT NULL AND _kv.expires <= ?4 THEN ?3 ELSE _kv.expires END '
  + 'RETURNING CAST(value AS INTEGER) AS v';

// storage.rs KV_SWEEP: a write with a ttl deletes a few expired rows.
const KV_SWEEP = 'DELETE FROM _kv WHERE key IN (SELECT key FROM _kv WHERE expires IS NOT NULL AND expires <= ?1 LIMIT 20)';

/** Run `write` (and, when it has a ttl, KV_SWEEP after it) in one trip: its rows. */
async function kvWrite(db, write, expires, now) {
  const [r] = await db.batch(expires === null ? [write] : [write, db.prepare(KV_SWEEP).bind(now)]);
  return r.results;
}

async function kv(db, m) {
  const now = Math.floor(Date.now() / 1000);
  const live = '(expires IS NULL OR expires > ?2)';
  if (!m || typeof m !== 'object') return failed('kv wants {"get" key}, {"put" key "value" v}, {"delete" key} or {"list" prefix}');
  const text = (k, what) => {
    if (typeof k !== 'string') throw new Error(`kv ${what} wants a text key`);
    return k;
  };
  if ('get' in m) {
    const v = await db.prepare(`SELECT value FROM _kv WHERE key = ?1 AND ${live}`).bind(text(m.get, 'get'), now).first('value');
    let value = null;
    if (v !== null && v !== undefined) try { value = JSON.parse(v); } catch { value = null; }
    return { ok: true, value };
  }
  if ('put' in m) {
    let expires = null;
    if (m.ttl !== undefined && m.ttl !== null) {
      if (!(typeof m.ttl === 'number' && m.ttl > 0)) return failed('kv ttl wants seconds');
      expires = now + Math.ceil(m.ttl);
    }
    const value = JSON.stringify(m.value === undefined ? null : m.value);
    await kvWrite(db, db.prepare('INSERT OR REPLACE INTO _kv (key, value, expires) VALUES (?1, ?2, ?3)').bind(text(m.put, 'put'), value, expires), expires, now);
    return { ok: true };
  }
  if ('add' in m) {
    let expires = null;
    if (m.ttl !== undefined && m.ttl !== null) {
      if (!(typeof m.ttl === 'number' && m.ttl > 0)) return failed('kv ttl wants seconds');
      expires = now + Math.ceil(m.ttl);
    }
    const n = m.n === undefined || m.n === null ? 1 : m.n;
    if (!Number.isSafeInteger(n)) return failed('kv add wants a whole number n');
    const [row] = await kvWrite(db, db.prepare(KV_ADD).bind(text(m.add, 'add'), n, expires, now), expires, now);
    return { ok: true, value: row.v };
  }
  if ('delete' in m) {
    const r = await db.prepare('DELETE FROM _kv WHERE key = ?1').bind(text(m.delete, 'delete')).run();
    return { ok: true, deleted: r.meta.changes > 0 };
  }
  if ('list' in m) {
    const p = typeof m.list === 'string' ? m.list : '';
    const limit = Math.min(typeof m.limit === 'number' && m.limit >= 0 ? Math.floor(m.limit) : 1000, MAX_ROWS);
    const r = await db
      .prepare(`SELECT key FROM _kv WHERE substr(key, 1, length(?1)) = ?1 AND ${live} ORDER BY key LIMIT ?3`)
      .bind(p, now, limit)
      .all();
    return { ok: true, keys: r.results.map((x) => x.key) };
  }
  return failed('kv wants get, put, add, delete or list');
}

// ---- channels (docs/server.md, "Channels"): the same asks and answers as
// gay-server's (crates/gay-server/src/channels.rs), kept in Durable Objects.
//
// A request's Sub holds its messages and one WebSocket per channel it is in,
// to that channel's Channel object. The object sends each published message
// down every socket but the sender's, and sees a request leave when its
// socket closes: the request ended, or its isolate went away.

const PER_SUBSCRIBER = 64;
const QUEUE = 256;
const QUEUE_BYTES = 1 << 20;
const LIST_MAX = 1000;
// The object that knows which channels have subscribers (channel-list). A
// channel's object is named '#' + its name, so no channel can be the index.
const INDEX = 'index';
// While a channel has subscribers, its object recounts them this often and
// tells the index: sockets a deploy or restart dropped send no close.
const RECOUNT_MS = 5 * 60_000;
const utf8 = new TextEncoder();

const stubNamed = (env, id) => env.CHANNELS.get(env.CHANNELS.idFromName(id));
const channelStub = (env, name) => stubNamed(env, '#' + name);
const channelUrl = (path, name) => `https://channel/${path}?name=${encodeURIComponent(name)}`;

// A channel in Sub.sockets whose socket is still opening.
const OPENING = 'opening';

class Sub {
  constructor(env) {
    this.env = env;
    // Unique across isolates: publish's `except` names it.
    this.id = Math.floor(Math.random() * 2 ** 53);
    this.member = null;
    this.sockets = new Map();
    this.queue = [];
    this.bytes = 0;
    this.missed = 0;
    this.gone = false;
    this.wake = null;
  }

  push(text) {
    // Bytes as UTF-8, as gay-server counts them.
    const n = utf8.encode(text).length;
    this.queue.push([text, n]);
    this.bytes += n;
    while (this.queue.length > 1 && (this.queue.length > QUEUE || this.bytes > QUEUE_BYTES)) {
      this.bytes -= this.queue.shift()[1];
      this.missed++;
    }
    this.poke();
  }

  poke() {
    const w = this.wake;
    this.wake = null;
    if (w) w();
  }

  /** Join one channel: open its socket, say who we are, get the others.
   * join reserved the name in `sockets` (as OPENING) before calling. */
  async open(name) {
    let res;
    try {
      res = await channelStub(this.env, name).fetch(channelUrl('join', name), { headers: { upgrade: 'websocket' } });
    } catch (e) {
      if (this.sockets.get(name) === OPENING) this.sockets.delete(name);
      throw e;
    }
    const ws = res.webSocket;
    if (!ws) {
      if (this.sockets.get(name) === OPENING) this.sockets.delete(name);
      throw new Error(`channel ${name}: the Channel object answered ${res.status}`);
    }
    ws.accept();
    // Unsubscribed (or the request ended) while the socket was opening.
    if (this.sockets.get(name) !== OPENING) {
      try { ws.close(1000, 'unsubscribed'); } catch {}
      return [];
    }
    let welcome;
    const others = new Promise((ok) => { welcome = ok; });
    ws.addEventListener('message', (e) => {
      if (welcome) {
        const w = welcome;
        welcome = null;
        w(JSON.parse(e.data).members);
      } else this.push(e.data);
    });
    ws.addEventListener('close', () => {
      if (welcome) welcome([]);
      if (this.sockets.get(name) === ws) this.sockets.delete(name);
      this.poke();
    });
    this.sockets.set(name, ws);
    ws.send(JSON.stringify({ id: this.id, member: this.member }));
    return others;
  }

  async join(names, member) {
    const fresh = [...new Set(names.filter((n) => !this.sockets.has(n)))];
    if (this.sockets.size + fresh.length > PER_SUBSCRIBER) return failed(`channel subscribe: at most ${PER_SUBSCRIBER} channels per request`);
    if (member !== null && member !== undefined && JSON.stringify(member) !== JSON.stringify(this.member)) {
      this.member = member;
      // As in gay-server, one member for all of the request's channels:
      // the ones it is already in show the new one (no `joined` again).
      const hello = JSON.stringify({ id: this.id, member });
      for (const ws of this.sockets.values()) if (ws !== OPENING) try { ws.send(hello); } catch {}
    }
    // Reserved now, so a name twice (or two subscribes at once) opens one socket.
    for (const n of fresh) this.sockets.set(n, OPENING);
    const members = {};
    await Promise.all([...new Set(names)].map(async (name) => {
      if (fresh.includes(name)) {
        members[name] = await this.open(name);
      } else {
        const r = await (await channelStub(this.env, name).fetch(channelUrl('members', name))).json();
        members[name] = r.members.filter((m) => m.id !== this.id).map((m) => m.member);
      }
    }));
    const ordered = {};
    for (const n of names) ordered[n] = members[n];
    return { ok: true, id: this.id, members: ordered };
  }

  leave(names) {
    for (const n of names) {
      const ws = this.sockets.get(n);
      this.sockets.delete(n);
      if (ws && ws !== OPENING) try { ws.close(1000, 'unsubscribed'); } catch {}
    }
  }

  /** The request is over (gone: the client went away first). */
  close(gone = false) {
    if (gone) this.gone = true;
    this.leave([...this.sockets.keys()]);
    this.poke();
  }

  async receive(ms, deadline) {
    // A little before the deadline, so the answer beats settle's timer.
    const until = Math.min(Date.now() + ms, deadline - 20);
    for (;;) {
      if (this.queue.length) {
        const messages = this.queue.map(([t]) => JSON.parse(t));
        const missed = this.missed;
        this.queue = [];
        this.bytes = 0;
        this.missed = 0;
        return { ok: true, messages, missed };
      }
      if (this.gone) return { ok: true, messages: [], missed: 0, gone: true };
      if (!this.sockets.size) return failed('channel receive: subscribe to a channel first');
      const left = until - Date.now();
      if (left <= 0) return { ok: true, messages: [], missed: 0 };
      let timer;
      await new Promise((ok) => {
        this.wake = ok;
        timer = setTimeout(ok, left);
      });
      clearTimeout(timer);
    }
  }
}

/** A channel ask, as the module checked it. */
async function channel(a, env, deadline, req) {
  if (!env.CHANNELS) return failed('no channels: bind the Channel Durable Object as CHANNELS in wrangler.toml');
  const sub = () => (req.sub ||= new Sub(env));
  if ('subscribe' in a) return sub().join(a.subscribe, a.as);
  if ('unsubscribe' in a) {
    req.sub?.leave(a.unsubscribe);
    return { ok: true };
  }
  if ('receive' in a) return sub().receive(a.receive, deadline);
  if ('publish' in a) {
    const r = await channelStub(env, a.publish).fetch(channelUrl('publish', a.publish), {
      method: 'POST',
      body: JSON.stringify({ data: a.data, except: a.except }),
    });
    return r.json();
  }
  if ('members' in a) {
    const r = await (await channelStub(env, a.members).fetch(channelUrl('members', a.members))).json();
    return { ok: true, count: r.count, members: r.members.map((m) => m.member).filter((m) => m !== null) };
  }
  if ('list' in a) {
    const r = await stubNamed(env, INDEX).fetch(`https://channel/list?prefix=${encodeURIComponent(a.list)}`);
    return r.json();
  }
  return failed(`not a channel ask: ${JSON.stringify(a)}`);
}

/**
 * A Durable Object per channel name (and one more, the index, for
 * channel-list). Its subscribers are WebSockets it accepts with the
 * hibernation API, so an idle channel costs no duration; each socket's
 * attachment is {id, member, at} once the subscriber said who it is.
 */
export class Channel {
  constructor(state, env) {
    this.state = state;
    this.env = env;
    this.indexing = Promise.resolve();
  }

  async fetch(request) {
    const url = new URL(request.url);
    const name = url.searchParams.get('name');
    if (url.pathname === '/list') return this.list(url.searchParams.get('prefix') || '');
    if (url.pathname === '/count') return this.setCount(name, Number(url.searchParams.get('count')));
    if (url.pathname === '/join') {
      if (request.headers.get('upgrade') !== 'websocket') return new Response('a WebSocket upgrade', { status: 426 });
      const [client, server] = Object.values(new WebSocketPair());
      this.state.acceptWebSocket(server, [name]);
      return new Response(null, { status: 101, webSocket: client });
    }
    const subs = this.joined();
    if (url.pathname === '/members') {
      subs.sort((a, b) => a.at - b.at);
      return Response.json({ ok: true, count: subs.length, members: subs.map((s) => ({ id: s.id, member: s.member })) });
    }
    if (url.pathname === '/publish') {
      const { data, except } = await request.json();
      const text = JSON.stringify({ channel: name, data: data ?? null });
      let n = 0;
      for (const s of subs) {
        if (s.id === except) continue;
        try {
          s.ws.send(text);
          n++;
        } catch {}
      }
      return Response.json({ ok: true, subscribers: n });
    }
    return new Response('not found', { status: 404 });
  }

  /** The sockets whose subscriber said who it is, but not `skip`. */
  joined(skip) {
    const out = [];
    for (const ws of this.state.getWebSockets()) {
      if (ws === skip || ws.readyState > 1) continue;
      const a = ws.deserializeAttachment();
      if (a) out.push({ ws, ...a });
    }
    return out;
  }

  name(ws) {
    return this.state.getTags(ws)[0];
  }

  /** The subscriber's messages, {id, member}: the first says who it is,
   * later ones change its member (a subscribe with a new `as`). */
  async webSocketMessage(ws, text) {
    let hello;
    try {
      hello = JSON.parse(text);
    } catch {
      return ws.close(1003, 'not JSON');
    }
    const was = ws.deserializeAttachment();
    if (was) {
      ws.serializeAttachment({ ...was, member: hello.member ?? null });
      return;
    }
    const name = this.name(ws);
    const others = this.joined(ws);
    others.sort((a, b) => a.at - b.at);
    const member = hello.member ?? null;
    ws.serializeAttachment({ id: hello.id, member, at: Date.now() });
    ws.send(JSON.stringify({ members: others.map((s) => s.member).filter((m) => m !== null) }));
    if (member !== null) {
      const text2 = JSON.stringify({ channel: name, joined: member });
      for (const s of others) try { s.ws.send(text2); } catch {}
    }
    this.count(name, others.length + 1);
  }

  async webSocketClose(ws, code) {
    const a = ws.deserializeAttachment();
    try { ws.close(code === 1005 ? 1000 : code, 'bye'); } catch {}
    if (!a) return;
    // Announced once, though an error may come with the close.
    ws.serializeAttachment(null);
    const name = this.name(ws);
    const others = this.joined(ws);
    if (a.member !== null) {
      const text = JSON.stringify({ channel: name, left: a.member });
      for (const s of others) try { s.ws.send(text); } catch {}
    }
    this.count(name, others.length);
  }

  async webSocketError(ws) {
    return this.webSocketClose(ws, 1011);
  }

  /** Recount (RECOUNT_MS while anyone is here), for the sockets that went
   * without a close: a deploy or a restart drops them silently. */
  async alarm() {
    const name = await this.state.storage.get('name');
    if (name !== undefined) this.count(name, this.joined().length);
  }

  /** Tell the index how many subscribe here now (in order). */
  count(name, n) {
    if (n > 0) {
      if (!this.named) this.named = this.state.storage.put('name', name);
      this.state.storage.getAlarm().then((t) => t ?? this.state.storage.setAlarm(Date.now() + RECOUNT_MS));
    }
    const index = stubNamed(this.env, INDEX);
    this.indexing = this.indexing
      .then(() => index.fetch(`https://channel/count?name=${encodeURIComponent(name)}&count=${n}`))
      .catch((e) => console.error(`[gay-server] channel index: ${e}`));
    this.state.waitUntil?.(this.indexing);
  }

  // ---- as the index

  async setCount(name, n) {
    if (n > 0) await this.state.storage.put(name, n);
    else await this.state.storage.delete(name);
    return new Response(null, { status: 204 });
  }

  async list(prefix) {
    const m = await this.state.storage.list({ prefix, limit: LIST_MAX });
    return Response.json({ ok: true, channels: [...m].map(([name, count]) => ({ name, count })) });
  }
}

// ---------------------------------------------------------------- actors
//
// app.yaml `actors` (docs/server.md, "Actors: WebSockets with state"): one
// Durable Object per actor, named kind + "\n" + key (neither has control
// characters). As gay-server run's crates/gay-server/src/actors.rs, with the
// rules in crates/gay-server-core/src/actors.rs (through the module): the
// object keeps the sockets (attachment {id, ip, rate}), and in its storage
// the state, the log (one key per entry), the next socket id and the alarm.

const actorStub = (env, kind, key) => env.ACTORS.get(env.ACTORS.idFromName(`${kind}\n${key}`));
const actorUrl = (path, kind, key, more = '') => `https://actor/${path}?kind=${encodeURIComponent(kind)}&key=${encodeURIComponent(key)}${more}`;
// Storage keys of the log's entries: LOG + a 12-digit number, so they list in order.
const LOG = 'log:';
const logKey = (n) => LOG + String(n).padStart(12, '0');

async function joinActor(request, env, hit, ip) {
  if (!env.ACTORS) return jsonReply(500, { error: 'no actors: bind the Actor Durable Object as ACTORS in wrangler.toml' });
  const q = new URL(request.url).search.slice(1);
  const url = actorUrl('join', hit.kind, hit.key, `&ip=${encodeURIComponent(ip)}&q=${encodeURIComponent(q)}`);
  return actorStub(env, hit.kind, hit.key).fetch(url, { headers: request.headers });
}

export class Actor {
  constructor(state, env) {
    this.state = state;
    this.env = env;
    this.queue = Promise.resolve();
  }

  async fetch(request) {
    const url = new URL(request.url);
    const p = url.searchParams;
    await this.named(p.get('kind'), p.get('key'));
    const limits = core.settings.actors?.[this.kind];
    if (!limits) return jsonReply(404, { error: `no actor kind ${this.kind} in app.yaml` });
    if (url.pathname === '/tell') {
      const { from, data } = await request.json();
      this.enqueue('tell', null, { from, data: data ?? null });
      return new Response(null, { status: 202 });
    }
    if (url.pathname !== '/join') return new Response('not found', { status: 404 });
    if ((request.headers.get('upgrade') || '').toLowerCase() !== 'websocket') return new Response('a WebSocket upgrade', { status: 426 });
    const ip = p.get('ip') || '';
    const socks = this.sockets();
    if (limits.sockets && socks.length >= limits.sockets) return jsonReply(503, { error: 'this actor is full' });
    if (limits['per-ip'] && socks.filter((s) => s.a.ip === ip).length >= limits['per-ip']) return jsonReply(429, { error: 'too many sockets from this address' });
    const id = ((await this.state.storage.get('next')) || 0) + 1;
    await this.state.storage.put('next', id);
    const [client, server] = Object.values(new WebSocketPair());
    this.state.acceptWebSocket(server);
    server.serializeAttachment({ id, ip, rate: null });
    const query = Object.fromEntries(new URLSearchParams(p.get('q') || ''));
    this.enqueue('open', id, { socket: id, ip, query });
    return new Response(null, { status: 101, webSocket: client });
  }

  /** Which actor this is: from the request, or (woken by a socket or the
   * alarm) from storage. */
  async named(kind, key) {
    if (kind !== null && key !== null) {
      if (this.kind !== kind || this.key !== key || !this.saved) {
        this.kind = kind;
        this.key = key;
        this.saved = true;
        await this.state.storage.put({ kind, key });
      }
      return;
    }
    if (this.kind === undefined) {
      const m = await this.state.storage.get(['kind', 'key']);
      this.kind = m.get('kind');
      this.key = m.get('key');
      this.saved = this.kind !== undefined;
    }
  }

  /** The open sockets: [{ws, a: {id, ip, rate}}] by id. */
  sockets() {
    const out = [];
    for (const ws of this.state.getWebSockets()) {
      if (ws.readyState > 1) continue;
      const a = ws.deserializeAttachment();
      if (a) out.push({ ws, a });
    }
    return out.sort((x, y) => x.a.id - y.a.id);
  }

  async webSocketMessage(ws, msg) {
    const a = ws.deserializeAttachment();
    if (!a) return;
    if (typeof msg !== 'string') {
      try { ws.close(1003, 'text frames only'); } catch {}
      return this.closed(ws, 1003);
    }
    await this.named(null, null);
    const f = core.frame({ kind: this.kind, rate: a.rate, now: Date.now(), text: msg });
    ws.serializeAttachment({ ...a, rate: f.rate });
    if (f.refuse) return ws.send(f.refuse);
    if (f.close) {
      try {
        ws.send(f.error);
        ws.close(f.close, f.reason);
      } catch {}
      return this.closed(ws, f.close);
    }
    const extra = { socket: a.id, text: msg };
    if ('data' in f) extra.data = f.data;
    return this.enqueue('message', a.id, extra);
  }

  async webSocketClose(ws, code) {
    try { ws.close(code === 1005 || code === 1006 ? 1000 : code, 'bye'); } catch {}
    return this.closed(ws, code);
  }

  async webSocketError(ws) {
    return this.closed(ws, 1006);
  }

  async alarm() {
    return this.enqueue('alarm', null, {});
  }

  /** A socket is gone: its close event, once. */
  closed(ws, code) {
    const a = ws.deserializeAttachment();
    if (!a) return;
    ws.serializeAttachment(null);
    return this.enqueue('close', a.id, { socket: a.id, code });
  }

  /** Events run one at a time, in the order they came. */
  enqueue(type, me, extra) {
    this.queue = this.queue.then(() => this.run(type, me, extra)).catch((e) => console.error(`[gay-server] actor ${this.kind}/${this.key}: ${e && e.stack ? e.stack : e}`));
    this.state.waitUntil?.(this.queue);
    return this.queue;
  }

  async run(type, me, extra) {
    await this.named(null, null);
    const kind = this.kind;
    const key = this.key;
    const limits = core.settings.actors?.[kind];
    const st = this.state.storage;
    const socks = this.sockets();
    if (!limits) {
      for (const s of socks) try { s.ws.close(1001, 'gone from app.yaml'); } catch {}
      return;
    }
    const ids = socks.map((s) => s.a.id);
    if (type === 'message' && !ids.includes(me)) return;
    const got = await st.get(['state', 'log']);
    let state = got.get('state') ?? null;
    let log = got.get('log') ?? { entries: 0, bytes: 0, full: false, next: 0 };
    const out = core.actor({ kind, key, type, sockets: ids, log, extra, state, now: Date.now(), env: plainEnv(this.env), secrets: secretEnv(this.env) });
    const where = `[${app.main}] actor ${kind}/${key}`;
    for (const line of out.print || []) console.log(`${where}: ${line}`);
    const byId = (id) => socks.find((s) => s.a.id === id);
    if (out.error) {
      console.error(`${where}: ${type}: ${out.error}`);
      // A socket whose open failed isn't in.
      const s = type === 'open' && byId(me);
      if (s) {
        try { s.ws.close(1011, 'the actor failed'); } catch {}
        this.closed(s.ws, 1011);
      }
      return this.end(state, socks);
    }
    if ('state' in out) state = out.state;
    if (out['log-reset']) {
      await this.dropLog();
      log = { entries: 0, bytes: 0, full: false, next: log.next };
    }
    const puts = {};
    for (const [at, text] of out.log) {
      if (log.full) break;
      log.bytes += utf8.encode(text).length;
      if (log.bytes > limits['log-bytes']) {
        for (const k in puts) delete puts[k];
        await this.dropLog();
        log = { entries: 0, bytes: 0, full: true, next: log.next };
        break;
      }
      puts[logKey(log.next++)] = [at, text];
      log.entries++;
    }
    const keys = Object.keys(puts);
    for (let i = 0; i < keys.length; i += 128) await st.put(Object.fromEntries(keys.slice(i, i + 128).map((k) => [k, puts[k]])));
    for (const s of out.send) {
      const to = s.to === 'all' ? ids : s.to === 'others' ? ids.filter((i) => i !== me) : s.to;
      for (const id of to) {
        const sock = byId(id);
        if (!sock) continue;
        try {
          if ('text' in s) sock.ws.send(s.text);
          else for (const [at, text] of (await st.list({ prefix: LOG })).values()) if (at === null || at >= s.replay) sock.ws.send(text);
        } catch {}
      }
    }
    for (const c of out.close) {
      const sock = byId(c.socket);
      if (!sock) continue;
      try { sock.ws.close(c.code, c.reason); } catch {}
      this.closed(sock.ws, c.code);
    }
    if (out.alarm === 'clear') await st.deleteAlarm();
    else if (typeof out.alarm === 'number') await st.setAlarm(Date.now() + out.alarm);
    for (const t of out.tell) {
      const to = t.actor ?? kind;
      if (!core.settings.actors[to]) {
        console.error(`${where}: tell ${to}/${t.key}: no actor kind ${to} in app.yaml`);
        continue;
      }
      const body = JSON.stringify({ from: { actor: kind, key }, data: t.data });
      actorStub(this.env, to, t.key)
        .fetch(actorUrl('tell', to, t.key), { method: 'POST', body })
        .catch((e) => console.error(`${where}: tell ${to}/${t.key}: ${e}`));
    }
    if (state === null) await st.delete('state');
    else await st.put('state', state);
    await st.put('log', log);
    return this.end(state, this.sockets());
  }

  /** An actor whose state is nil, with no sockets and no alarm, is over:
   * its storage goes (the next socket starts it afresh). */
  async end(state, socks) {
    if (state !== null || socks.length || (await this.state.storage.getAlarm()) !== null) return;
    await this.state.storage.deleteAll();
    this.saved = false;
  }

  async dropLog() {
    for (;;) {
      const keys = [...(await this.state.storage.list({ prefix: LOG, limit: 128 })).keys()];
      if (!keys.length) return;
      await this.state.storage.delete(keys);
    }
  }
}
