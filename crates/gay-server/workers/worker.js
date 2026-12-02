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
// Crypto asks never leave the module (random reads crypto.getRandomValues).
//
// app.yaml `cron` runs main.ys's scheduled(event) on Cron Triggers: list the
// same schedules under [triggers] crons in wrangler.toml (gay-server build
// writes them there when it writes the file).

import wasm from './gay-server.wasm';
import app from './app.js';

const enc = new TextEncoder();
const dec = new TextDecoder();
const MAX_ROWS = 10000;
const MAX_RESPONSE = 1 << 20;
// Reply headers the runtime sets itself (crates/gay-server/src/server.rs FRAMING).
const FRAMING = ['content-length', 'transfer-encoding', 'connection', 'keep-alive', 'upgrade', 'te', 'trailer'];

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
    };
    x = this.x = new WebAssembly.Instance(wasm, { env }).exports;
    this.generation = (this.generation || 0) + 1;
    this.settings = JSON.parse(this.out(x.gs_load(...this.put(JSON.stringify(app))), 'loading the app'));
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
    return this.step((x) => x.gs_resume(k, ...this.put(JSON.stringify(answers))));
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

const jsonReply = (status, data) => new Response(JSON.stringify(data), { status, headers: { 'content-type': 'application/json' } });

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

export default {
  async fetch(request, env) {
    const t0 = Date.now();
    let reply;
    try {
      reply = await handle(request, env);
    } catch (e) {
      console.error(e);
      reply = jsonReply(500, { error: 'internal error' });
    }
    if (request.method === 'HEAD') reply = new Response(null, reply);
    if (env.GAY_LOG === '1') console.log(`${request.method} ${new URL(request.url).pathname} ${reply.status} ${Date.now() - t0} ms`);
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
  const event = { cron: controller.cron, time: controller.scheduledTime, now: Date.now(), env: plainEnv(env), id };
  const out = await settle(core.scheduled(event), env, Date.now() + core.settings['deadline-ms'], id);
  const status = out.reply ? out.reply.status : out.stream ? out.stream.status : 500;
  if (out.stream) core.drop(out.k, out.generation);
  if (out.late) console.error(`[${app.main}] cron ${controller.cron} (${id}): no answer in ${core.settings['deadline-ms']} ms`);
  else if (!out.reply && !out.stream) console.error(`[${app.main}] cron ${controller.cron} (${id}): ${out.error}`);
  if (env.GAY_LOG === '1' || status >= 500) console.log(`cron ${controller.cron} ${status} ${Date.now() - t0} ms`);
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

async function handle(request, env) {
  const s = core.settings;
  const kb = s['body-kb'];
  const body = await readBody(request, kb * 1024);
  if (body === null) return jsonReply(413, { error: `the body is more than ${kb} KB` });
  const url = new URL(request.url);
  const forwarded = s['trust-proxy'] && request.headers.get('x-forwarded-for');
  // As gay-server: the last X-Forwarded-For address is the one the proxy added.
  const ip = request.headers.get('cf-connecting-ip') || (forwarded ? forwarded.split(',').pop().trim() : '') || '127.0.0.1';
  const id = request.headers.get('cf-ray') || `${Date.now().toString(16)}-${(nextId++).toString(16)}`;
  const meta = {
    method: request.method,
    target: url.pathname + url.search,
    headers: [...request.headers],
    ip,
    id,
    now: Date.now(),
    env: plainEnv(env),
  };
  const deadline = Date.now() + s['deadline-ms'];
  let out = await settle(core.begin(meta, body), env, deadline, id);
  if (out.late) return jsonReply(504, { error: `no answer in ${s['deadline-ms']} ms (app.yaml limits.deadline-ms)`, id });
  // The runtime frames the body itself, as gay-server does: the app's own values go.
  const own = (headers) => headers.filter(([k]) => !FRAMING.includes(k));
  if (out.reply) {
    const empty = [101, 204, 205, 304].includes(out.reply.status);
    return new Response(empty ? null : out.body, { status: out.reply.status, headers: own(out.reply.headers) });
  }
  if (out.stream) return new Response(parts(out, env, id), { status: out.stream.status, headers: own(out.stream.headers) });
  if (out.status === 400) return jsonReply(400, { error: out.error });
  console.error(`[${app.main}] request ${id}: ${out.error}`);
  return jsonReply(500, env.GAY_DEV === '1' ? { error: out.error, id } : { error: 'internal error', id });
}

/** Do the jobs a step hands out until it is something else: a reply, a
 * streamed reply's head, a chunk, the end, an error, or {late} after the
 * deadline. */
async function settle(out, env, deadline, id) {
  for (;;) {
    for (const line of out.log || []) console.log(`[${app.main}] ${line}`);
    if (!out.jobs) {
      if (out.error !== undefined && out.status !== 400) out.id = id;
      return out;
    }
    const { k, generation } = out;
    let timer;
    const late = new Promise((ok) => { timer = setTimeout(() => ok(null), Math.max(0, deadline - Date.now())); });
    const answers = await Promise.race([Promise.all(out.jobs.map((j) => job(j, env, deadline))), late]);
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
function parts(head, env, id) {
  let k = head.k;
  const { generation } = head;
  return new ReadableStream({
    async pull(controller) {
      const deadline = Date.now() + core.settings['deadline-ms'];
      const out = await settle(core.resume(k, generation, []), env, deadline, id);
      if (out.chunk) {
        if (out.body.length) controller.enqueue(out.body);
        if (out.k === null) controller.close();
        else k = out.k;
      } else if (out.end) {
        controller.close();
      } else {
        const why = out.late ? 'no part before the deadline' : out.error;
        console.error(`[${app.main}] request ${id}: ${why}`);
        controller.error(new Error(why));
      }
    },
    cancel() {
      core.drop(k, generation);
    },
  });
}

const failed = (error) => ({ ok: false, error: String(error && error.message ? error.message : error) });

/** Do one job: [i, its answer]. */
async function job(j, env, deadline) {
  const { i } = j;
  try {
    if (j.fetch) return [i, await doFetch(j.fetch)];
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

/** A checked request: {status, text}, or {error}. */
async function doFetch(f) {
  const headers = { accept: 'application/json', 'user-agent': f['user-agent'] };
  if (f.method === 'POST') headers['content-type'] = 'application/json';
  for (const [k, v] of f.headers) headers[k] = v;
  try {
    const r = await fetch(f.url, {
      method: f.method,
      headers,
      body: f.method === 'POST' ? (f.body ?? 'null') : undefined,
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
    await db.prepare('INSERT OR REPLACE INTO _kv (key, value, expires) VALUES (?1, ?2, ?3)').bind(text(m.put, 'put'), value, expires).run();
    return { ok: true };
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
  return failed('kv wants get, put, delete or list');
}
