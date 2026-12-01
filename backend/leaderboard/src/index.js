// A leaderboard for GAY Engine games, to deploy on your own Cloudflare
// account (docs/leaderboard.md). Games reach it with the plain `http` effect:
//
//   GET  /boards/<board>?limit=N   -> [{"name": n, "score": s}, ...], best first
//   POST /boards/<board>/scores    {"name": n, "score": s} -> {"rank": r, "of": total, "kept": true}
//
// The Worker checks the request (the board's settings from BOARDS, the score,
// a shared key or login token when set) and hands it to the board's Durable
// Object, one per board, which keeps the scores in its SQLite storage and
// counts each address's scores for the rate limit.

import { DurableObject } from 'cloudflare:workers';
import {
  BOARD_NAME, MAX_BODY, bearer, beats, boardConfig, checkEntry, parseKeys, parseLimit, sameText, verifyToken,
} from './rules.js';

export default {
  async fetch(request, env) {
    try {
      return await handle(request, env);
    } catch (e) {
      // Anything unexpected still answers JSON with CORS, so a page can read it.
      console.error(e);
      return new Response(JSON.stringify({ error: 'the board failed (see the Worker log)' }), {
        status: 500, headers: { ...corsHeaders(env), 'Content-Type': 'application/json', 'Cache-Control': 'no-store' },
      });
    }
  },
};

const corsHeaders = (env) => ({
  'Access-Control-Allow-Origin': env.ALLOW_ORIGIN || '*',
  'Access-Control-Allow-Methods': 'GET, POST, OPTIONS',
  'Access-Control-Allow-Headers': 'content-type, authorization',
  'Access-Control-Max-Age': '86400',
  Vary: 'Origin',
});

async function handle(request, env) {
  const cors = corsHeaders(env);
  const reply = (status, data, more = {}) => new Response(JSON.stringify(data), {
    status, headers: { ...cors, 'Content-Type': 'application/json', 'Cache-Control': 'no-store', ...more },
  });
  const refuse = (r) => reply(r.status, { error: r.error }, r.headers);
  if (request.method === 'OPTIONS') return new Response(null, { status: 204, headers: cors });

  const url = new URL(request.url);
  if (url.pathname === '/') {
    return new Response('GAY Engine leaderboard: GET /boards/<board>, POST /boards/<board>/scores\n', { headers: cors });
  }
  const m = /^\/boards\/([^/]+)(\/scores)?\/?$/.exec(url.pathname);
  if (!m || !BOARD_NAME.test(m[1])) return reply(404, { error: 'no such path' });
  const board = m[1];
  const conf = boardConfig(env.BOARDS, board);
  if (!conf.ok) {
    if (conf.status === 500) console.error(conf.error);
    return refuse(conf);
  }
  const config = conf.config;
  const stub = env.BOARD.get(env.BOARD.idFromName(board));

  if (!m[2]) {
    if (request.method !== 'GET' && request.method !== 'HEAD') return reply(405, { error: 'GET the board' }, { Allow: 'GET, OPTIONS' });
    const limit = parseLimit(url.searchParams.get('limit'));
    if (limit == null) return reply(400, { error: 'limit is 1 to 100' });
    return reply(200, await stub.top(limit, config.order));
  }
  if (request.method !== 'POST') return reply(405, { error: 'POST a score' }, { Allow: 'POST, OPTIONS' });

  // Who may send scores: anyone, holders of the shared key, or players
  // with a login token signed by a key in JWT_KEY.
  let account = null;
  const sent = bearer(request.headers.get('Authorization'));
  if (env.JWT_KEY) {
    let keys;
    try {
      keys = await parseKeys(env.JWT_KEY);
    } catch (e) {
      // A key that doesn't parse refuses everyone rather than letting everyone in.
      console.error(`JWT_KEY: ${e.message}`);
      return reply(500, { error: 'the board cannot check login tokens (see the Worker log)' });
    }
    if (!sent) return reply(401, { error: 'send a login token: Authorization: Bearer <token>' });
    const v = await verifyToken(sent, keys, Date.now() / 1000, { issuer: env.JWT_ISSUER, audience: env.JWT_AUDIENCE });
    if (!v.ok) return refuse(v);
    account = v.account;
  } else if (env.SCORE_KEY) {
    if (!sent || !sameText(sent, env.SCORE_KEY)) return reply(401, { error: 'wrong or missing key: Authorization: Bearer <key>' });
  }

  const body = await readJson(request);
  if (!body.ok) return refuse(body);
  const entry = checkEntry(body.value, config, account);
  if (!entry.ok) return refuse(entry);
  const ip = request.headers.get('CF-Connecting-IP') || 'local';
  const r = await stub.add(entry.entry, config, ip);
  if (!r.ok) return reply(429, { error: 'too many scores; try again in a minute' }, { 'Retry-After': String(r.retry) });
  return reply(201, { rank: r.rank, of: r.of, kept: r.kept });
}

/** The request body as JSON, refusing one over MAX_BODY bytes. */
async function readJson(request) {
  const tooBig = { ok: false, status: 413, error: `the body is over ${MAX_BODY} bytes` };
  if (Number(request.headers.get('Content-Length') || 0) > MAX_BODY) return tooBig;
  const chunks = [];
  let size = 0;
  if (request.body) {
    for await (const chunk of request.body) {
      size += chunk.byteLength;
      if (size > MAX_BODY) return tooBig;
      chunks.push(chunk);
    }
  }
  const bytes = new Uint8Array(size);
  let at = 0;
  for (const c of chunks) { bytes.set(c, at); at += c.byteLength; }
  try {
    return { ok: true, value: JSON.parse(new TextDecoder().decode(bytes)) };
  } catch {
    return { ok: false, status: 400, error: 'the body is not JSON' };
  }
}

/** One board: its scores, and who sent how many this minute. */
export class Board extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.sql.exec(`CREATE TABLE IF NOT EXISTS scores (
      id INTEGER PRIMARY KEY AUTOINCREMENT,
      player TEXT NOT NULL, name TEXT NOT NULL, score INTEGER NOT NULL, at INTEGER NOT NULL)`);
    this.sql.exec('CREATE INDEX IF NOT EXISTS by_score ON scores (score, id)');
    this.sql.exec('CREATE INDEX IF NOT EXISTS by_player ON scores (player)');
    // Address -> {start, n}. Kept in memory: an object that sleeps forgets
    // it, which only ever lets a few more scores through.
    this.sent = new Map();
  }

  /** The best `limit` scores, best first; ties keep the earlier one ahead. */
  top(limit, order) {
    const dir = order === 'low' ? 'ASC' : 'DESC';
    return this.sql.exec(`SELECT name, score FROM scores ORDER BY score ${dir}, id ASC LIMIT ?`, limit).toArray();
  }

  /** Take a checked entry, or refuse it for the rate limit. */
  add(entry, config, ip) {
    const now = Date.now();
    if (config.per_minute >= 0) {
      for (const [k, v] of this.sent) if (now - v.start >= 60_000) this.sent.delete(k);
      const mine = this.sent.get(ip) ?? { start: now, n: 0 };
      if (mine.n >= config.per_minute) return { ok: false, retry: Math.ceil((mine.start + 60_000 - now) / 1000) };
      mine.n++;
      this.sent.set(ip, mine);
    }
    let kept = true;
    if (config.keep === 'best') {
      const old = this.sql.exec('SELECT score FROM scores WHERE player = ? ORDER BY id', entry.player).toArray();
      kept = old.every((o) => beats(config.order, entry.score, o.score));
      if (kept) this.sql.exec('DELETE FROM scores WHERE player = ?', entry.player);
    }
    const id = kept
      ? this.sql.exec('INSERT INTO scores (player, name, score, at) VALUES (?, ?, ?, ?) RETURNING id', entry.player, entry.name, entry.score, now).one().id
      : null;
    // Past the board's size, the worst scores go (the newest first among ties).
    const worst = config.order === 'low' ? 'score DESC, id DESC' : 'score ASC, id DESC';
    this.sql.exec(`DELETE FROM scores WHERE id IN (SELECT id FROM scores ORDER BY ${worst}
      LIMIT max(0, (SELECT count(*) FROM scores) - ?))`, config.rows);
    // The rank of this score on the board, or of the player's best when this
    // one didn't beat it; 0 when the board was too full to keep it.
    const of = this.sql.exec('SELECT count(*) AS n FROM scores').one().n;
    const row = kept
      ? this.sql.exec('SELECT id, score FROM scores WHERE id = ?', id).toArray()[0]
      : this.sql.exec('SELECT id, score FROM scores WHERE player = ? ORDER BY id DESC LIMIT 1', entry.player).toArray()[0];
    if (!row) return { ok: true, rank: 0, of, kept: false };
    const better = config.order === 'low' ? 'score < ?' : 'score > ?';
    const rank = this.sql.exec(`SELECT count(*) AS n FROM scores WHERE ${better} OR (score = ? AND id <= ?)`, row.score, row.score, row.id).one().n;
    return { ok: true, rank, of, kept };
  }
}
