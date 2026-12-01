// The Worker: a small shim that hands each request to src/main.ys, run by
// ysc compiled to wasm (wasm/), and does what the YS asks of it. The YS
// decides everything (routes, rules, answers); this file only does the
// things YS can't: read the request body, check a token's signature with
// WebCrypto, and call a board's Durable Object. See README.md.

import { DurableObject } from 'cloudflare:workers';
import wasm from '../ys.wasm';
import serverClj from './server.clj';
import mainYs from './main.ys';
import { Ys } from './ys.js';

// One runtime per isolate, shared by the Worker and the Durable Objects in
// it (calls into it are synchronous, so they never interleave). It is made
// when the isolate starts (instantiate the module, compile and load the YS:
// about 20 ms, see README.md), which counts against Workers' startup limit
// rather than the first request's CPU time.
const ys = new Ys(wasm);
ys.load('server.clj', serverClj);
ys.load('main.ys', mainYs);
const runtime = () => ys;

const json = (status, data, headers = {}) => new Response(JSON.stringify(data), {
  status, headers: { 'Content-Type': 'application/json', 'Cache-Control': 'no-store', ...headers },
});

export default {
  async fetch(request, env) {
    try {
      return await handle(request, env);
    } catch (e) {
      // Anything unexpected still answers JSON with CORS, so a page can read it.
      console.error(e);
      return json(500, { error: 'the board failed (see the Worker log)' }, { 'Access-Control-Allow-Origin': env.ALLOW_ORIGIN || '*' });
    }
  },
};

/** The Worker's variables and secrets the YS sees: plain values, not bindings. */
function plainEnv(env) {
  const out = {};
  for (const [k, v] of Object.entries(env)) {
    if (typeof v === 'string' || typeof v === 'number' || typeof v === 'boolean') out[k] = v;
    else if (v && Object.getPrototypeOf(v) === Object.prototype) out[k] = v;
  }
  return out;
}

async function handle(request, env) {
  const url = new URL(request.url);
  const query = {};
  for (const [k, v] of url.searchParams) if (!(k in query)) query[k] = v;
  const req = {
    method: request.method,
    path: url.pathname,
    query,
    headers: Object.fromEntries(request.headers), // names in lower case
    now: Date.now() / 1000,
  };
  let out = ys.call('handle', req, plainEnv(env));
  // The YS answers, or asks for one thing and says which function takes
  // the answer. A request takes at most a few of these.
  for (let n = 0; out.ask; n++) {
    if (n > 8) throw new Error('main.ys asked too many times');
    out = ys.call(out.then, out.with, await perform(out.ask, request, env));
  }
  const r = out.reply;
  const body = r.json !== undefined ? JSON.stringify(r.json) : r.text ?? null;
  return new Response(body, { status: r.status, headers: r.headers });
}

/** Do what the YS asked: {"body" ..}, {"jwt" ..}, {"board" ..} or {"same" [a b]}. */
async function perform(ask, request, env) {
  if (ask.body) return readBody(request, ask.body.max);
  if (ask.jwt) return checkToken(ask.jwt.keys, ask.jwt.token);
  if (ask.board) return env.BOARD.get(env.BOARD.idFromName(ask.board.name)).ask(ask.board.msg);
  if (ask.same) return sameText(ask.same[0], ask.same[1]);
  throw new Error(`main.ys asked for something unknown: ${JSON.stringify(ask)}`);
}

/** The body as text, or {"too-big": true} past max bytes. */
async function readBody(request, max) {
  const chunks = [];
  let size = 0;
  if (request.body) {
    for await (const chunk of request.body) {
      size += chunk.byteLength;
      if (size > max) return { 'too-big': true };
      chunks.push(chunk);
    }
  }
  const bytes = new Uint8Array(size);
  let at = 0;
  for (const c of chunks) { bytes.set(c, at); at += c.byteLength; }
  return { text: new TextDecoder().decode(bytes) };
}

/** Compare two strings in time that doesn't depend on where they differ. */
function sameText(a, b) {
  const x = new TextEncoder().encode(String(a));
  const y = new TextEncoder().encode(String(b));
  let diff = x.length ^ y.length;
  for (let i = 0; i < Math.max(x.length, y.length); i++) diff |= (x[i] ?? 0) ^ (y[i] ?? 0);
  return diff === 0;
}

// ---- login tokens: only the signature is checked here; main.ys checks the
// claims (expiry, issuer, audience, account).

const b64url = (text) => {
  if (!/^[A-Za-z0-9_-]*$/.test(text)) throw new Error('not base64url');
  const s = text.replace(/-/g, '+').replace(/_/g, '/');
  return Uint8Array.from(atob(s + '='.repeat((4 - (s.length % 4)) % 4)), (c) => c.charCodeAt(0));
};

/**
 * JWT_KEY's keys (hs256:<secret> or ed25519:<public key>, as
 * `gay-engine serve --jwt-key`) and a token: {"error" why} when a key
 * can't be used, {"token" false} with no token, {"bad" true} for text that
 * isn't a JWT, else {"trusted" bool "alg" a "claims" {...}}.
 */
async function checkToken(text, token) {
  let keys;
  try {
    keys = await parseKeys(text);
  } catch (e) {
    console.error(`JWT_KEY: ${e.message}`);
    return { error: e.message };
  }
  if (!token) return { token: false };
  const parts = String(token).trim().split('.');
  let header, claims, sig;
  try {
    if (parts.length !== 3) throw new Error();
    header = JSON.parse(new TextDecoder().decode(b64url(parts[0])));
    claims = JSON.parse(new TextDecoder().decode(b64url(parts[1])));
    sig = b64url(parts[2]);
  } catch {
    return { bad: true };
  }
  const signed = new TextEncoder().encode(`${parts[0]}.${parts[1]}`);
  for (const k of keys) {
    if (header?.alg !== k.alg) continue;
    // A signature of the wrong length throws (Ed25519) rather than failing.
    if (await crypto.subtle.verify(k.algorithm, k.key, sig, signed).catch(() => false)) {
      return { trusted: true, alg: header.alg, claims };
    }
  }
  return { trusted: false, alg: String(header?.alg) };
}

async function parseKeys(text) {
  const keys = [];
  for (const part of String(text ?? '').split(/[\s,]+/).filter(Boolean)) {
    const at = part.indexOf(':');
    const kind = at < 0 ? '' : part.slice(0, at);
    const body = part.slice(at + 1);
    if (kind === 'hs256') {
      if (body.length < 32) throw new Error('an hs256 secret must be at least 32 characters');
      const key = await crypto.subtle.importKey('raw', new TextEncoder().encode(body), { name: 'HMAC', hash: 'SHA-256' }, false, ['verify']);
      keys.push({ alg: 'HS256', key, algorithm: 'HMAC' });
    } else if (kind === 'ed25519') {
      let raw;
      try { raw = b64url(body); } catch { throw new Error('an ed25519 public key is base64url'); }
      if (raw.length !== 32) throw new Error('an ed25519 public key is 32 bytes');
      const key = await crypto.subtle.importKey('raw', raw, { name: 'Ed25519' }, false, ['verify']);
      keys.push({ alg: 'EdDSA', key, algorithm: 'Ed25519' });
    } else if (kind === 'ed25519-secret') {
      throw new Error('JWT_KEY takes the public ed25519:... key; keep the ed25519-secret one where tokens are made');
    } else {
      throw new Error('a key looks like hs256:<secret> or ed25519:<public key>');
    }
  }
  if (keys.length === 0) throw new Error('no keys given');
  return keys;
}

// ---- a board

/**
 * One board's Durable Object. The board is one YS value (its rows, best
 * first, and the rate limit's counts); board(state msg now) in main.ys
 * answers each message and gives back the new state, which is kept in the
 * object's SQLite storage as JSON.
 */
export class Board extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec('CREATE TABLE IF NOT EXISTS board (k TEXT PRIMARY KEY, v TEXT NOT NULL)');
    const row = this.sql.exec("SELECT v FROM board WHERE k = 'state'").toArray()[0];
    this.state = row ? JSON.parse(row.v) : null;
  }

  ask(msg) {
    const out = runtime().call('board', this.state, msg, Date.now());
    if (out.state) {
      this.state = out.state;
      this.sql.exec("INSERT OR REPLACE INTO board (k, v) VALUES ('state', ?)", JSON.stringify(out.state));
    }
    return out.reply;
  }
}
