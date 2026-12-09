// node backend/ys-leaderboard/dev.e2e.mjs: the leaderboard Worker under
// `wrangler dev` (Durable Objects and all, on this machine), driven over
// HTTP the way a game's `http` effect would. It needs wrangler: set WRANGLER
// to its path, or have it on PATH or in backend/ys-leaderboard/node_modules
// (`npm i wrangler` there); without it the test says so and passes. It runs
// build.sh first, so the first run builds ys.wasm (cargo and the wasm32 target).
//
// Three Workers start in turn, each with its own settings: open boards
// (every rule of a board), a shared key (SCORE_KEY) and login tokens (JWT_KEY,
// tokens from `gay-engine token new` when target/release/gay-engine exists).
// GAY_SERVER=target/release/gay-server LEADERBOARD_DIR=backend/server-leaderboard
// runs them on a gay-server app instead of wrangler (docs/server.md).
import { spawn, execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createHmac } from 'node:crypto';

const here = fileURLToPath(new URL('.', import.meta.url));
const root = join(here, '../..');
const worker = process.env.LEADERBOARD_DIR ? resolve(process.env.LEADERBOARD_DIR) : here;

function findWrangler() {
  if (process.env.WRANGLER) return process.env.WRANGLER;
  const local = join(here, 'node_modules/.bin/wrangler');
  if (existsSync(local)) return local;
  try {
    return execFileSync('sh', ['-c', 'command -v wrangler'], { encoding: 'utf8' }).trim() || null;
  } catch {
    return null;
  }
}
const gayServer = process.env.GAY_SERVER ? resolve(process.env.GAY_SERVER) : null;
const wrangler = gayServer ? null : findWrangler();
if (!wrangler && !gayServer) {
  console.log('skip: no wrangler (WRANGLER=path, or npm i wrangler in backend/ys-leaderboard)');
  process.exit(0);
}

// Build ys.wasm now, so the first `wrangler dev` doesn't spend its start-up
// wait on cargo (its [build] step then finds it up to date).
if (!gayServer && existsSync(join(worker, 'build.sh'))) {
  execFileSync('sh', [join(worker, 'build.sh')], { stdio: 'inherit' });
}

const freePort = () => new Promise((ok) => {
  const s = createServer().listen(0, '127.0.0.1', () => {
    const { port } = s.address();
    s.close(() => ok(port));
  });
});

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

/** Start `wrangler dev` with these variables, run `body(base)`, stop it. */
async function withWorker(vars, body) {
  const port = await freePort();
  const state = mkdtempSync(join(tmpdir(), 'gay-leaderboard-'));
  let child;
  if (gayServer) {
    // The same settings as environment variables, as the app reads them.
    const env = { ...process.env };
    for (const [k, v] of Object.entries(vars)) env[k] = typeof v === 'string' ? v : JSON.stringify(v);
    const args = ['run', worker, '--port', String(port), '--host', '127.0.0.1', '--db', join(state, 'board.sqlite'), '--quiet'];
    child = spawn(gayServer, args, { stdio: ['ignore', 'pipe', 'pipe'], env });
  } else {
    const args = ['dev', '--port', String(port), '--ip', '127.0.0.1', '--persist-to', state, '--show-interactive-dev-session=false'];
    for (const [k, v] of Object.entries(vars)) args.push('--var', `${k}:${typeof v === 'string' ? v : JSON.stringify(v)}`);
    child = spawn(wrangler, args, { cwd: worker, stdio: ['ignore', 'pipe', 'pipe'], env: { ...process.env, CI: '1', WRANGLER_SEND_METRICS: 'false' } });
  }
  let log = '';
  child.stdout.on('data', (d) => { log += d; });
  child.stderr.on('data', (d) => { log += d; });
  const base = `http://127.0.0.1:${port}`;
  try {
    const until = Date.now() + 60_000;
    for (;;) {
      try {
        if ((await fetch(base)).ok) break;
      } catch {}
      if (Date.now() > until || child.exitCode != null) throw new Error(`${gayServer ? 'gay-server' : 'wrangler dev'} did not start:\n${log}`);
      await new Promise((r) => setTimeout(r, 250));
    }
    await body(base);
  } finally {
    child.kill('SIGTERM');
    await new Promise((r) => (child.exitCode != null ? r() : child.once('exit', r)));
    rmSync(state, { recursive: true, force: true });
  }
}

const call = async (base, method, path, body, headers = {}) => {
  const r = await fetch(base + path, {
    method,
    headers: body === undefined ? headers : { 'content-type': 'application/json', ...headers },
    body: body === undefined ? undefined : typeof body === 'string' ? body : JSON.stringify(body),
  });
  const text = await r.text();
  let json = null;
  try { json = JSON.parse(text); } catch {}
  return { status: r.status, json, headers: r.headers };
};
const post = (base, board, entry, headers) => call(base, 'POST', `/boards/${board}/scores`, entry, headers);

// ---- open boards
await withWorker({
  BOARDS: {
    mash: { max: 500, per_minute: 100 },
    speedrun: { order: 'low', keep: 'best', min: 1000, per_minute: 100 },
    tiny: { rows: 3, per_minute: 100 },
    slow: { per_minute: 2 },
  },
}, async (base) => {
  const pre = await fetch(`${base}/boards/mash/scores`, {
    method: 'OPTIONS', headers: { Origin: 'https://game.example', 'Access-Control-Request-Method': 'POST', 'Access-Control-Request-Headers': 'content-type' },
  });
  check('preflight answers', pre.status, 204);
  check('preflight allows content-type', /content-type/.test(pre.headers.get('access-control-allow-headers')), true);
  check('any origin by default', pre.headers.get('access-control-allow-origin'), '*');

  check('an empty board', (await call(base, 'GET', '/boards/mash')).json, []);
  check('ann goes first', (await post(base, 'mash', { name: 'ann', score: 20 })).json, { rank: 1, of: 1, kept: true });
  check('bob below her', (await post(base, 'mash', { name: 'bob', score: 12 })).json, { rank: 2, of: 2, kept: true });
  check('cy on top', (await post(base, 'mash', { name: 'cy', score: 30 })).json, { rank: 1, of: 3, kept: true });
  check('a tie goes after the earlier score', (await post(base, 'mash', { name: 'dee', score: 20 })).json, { rank: 3, of: 4, kept: true });
  const top = await call(base, 'GET', '/boards/mash?limit=3');
  check('the top three, best first', top.json, [{ name: 'cy', score: 30 }, { name: 'ann', score: 20 }, { name: 'dee', score: 20 }]);
  check('answers carry CORS', top.headers.get('access-control-allow-origin'), '*');
  check('a POST answers 201', (await post(base, 'mash', { name: 'eve', score: 1 })).status, 201);

  check('too high a score', (await post(base, 'mash', { name: 'x', score: 501 })).status, 422);
  check('not a whole number', (await post(base, 'mash', { name: 'x', score: 2.5 })).status, 400);
  check('too long a name', (await post(base, 'mash', { name: 'x'.repeat(17), score: 1 })).status, 422);
  check('not JSON', (await post(base, 'mash', '{')).status, 400);
  check('too big', (await post(base, 'mash', { name: 'x', score: 1, pad: 'p'.repeat(5000) })).status, 413);
  check('a board BOARDS lacks', (await call(base, 'GET', '/boards/nope')).status, 404);
  check('a bad limit', (await call(base, 'GET', '/boards/mash?limit=1000')).status, 400);
  check('GET on scores', (await call(base, 'GET', '/boards/mash/scores')).status, 405);
  check('another path', (await call(base, 'GET', '/admin')).status, 404);

  // Lower is better, and each player keeps their best.
  check('a first time', (await post(base, 'speedrun', { name: 'ann', score: 5000 })).json, { rank: 1, of: 1, kept: true });
  check('a slower one is not kept', (await post(base, 'speedrun', { name: 'ann', score: 6000 })).json, { rank: 1, of: 1, kept: false });
  check('bob is faster', (await post(base, 'speedrun', { name: 'bob', score: 4000 })).json, { rank: 1, of: 2, kept: true });
  check('ann beats her best', (await post(base, 'speedrun', { name: 'ann', score: 3000 })).json, { rank: 1, of: 2, kept: true });
  check('one row each, fastest first', (await call(base, 'GET', '/boards/speedrun')).json, [{ name: 'ann', score: 3000 }, { name: 'bob', score: 4000 }]);
  check('under min', (await post(base, 'speedrun', { name: 'cy', score: 999 })).status, 422);

  // A full board drops its worst.
  for (const [name, score] of [['a', 5], ['b', 7], ['c', 6]]) await post(base, 'tiny', { name, score });
  check('pushes out the worst', (await post(base, 'tiny', { name: 'd', score: 9 })).json, { rank: 1, of: 3, kept: true });
  check('too low for a full board', (await post(base, 'tiny', { name: 'e', score: 1 })).json, { rank: 0, of: 3, kept: false });
  check('the board kept its best three', (await call(base, 'GET', '/boards/tiny')).json.map((e) => e.name), ['d', 'b', 'c']);

  // The rate limit.
  await post(base, 'slow', { name: 'a', score: 1 });
  await post(base, 'slow', { name: 'a', score: 2 });
  const third = await post(base, 'slow', { name: 'a', score: 3 });
  check('the third score in a minute is refused', third.status, 429);
  check('with a Retry-After', Number(third.headers.get('retry-after')) > 0, true);
  check('and CORS, so the page can read it', third.headers.get('access-control-allow-origin'), '*');
});

// ---- a shared key
await withWorker({ BOARDS: { mash: {} }, SCORE_KEY: 'open-sesame', ALLOW_ORIGIN: 'https://game.example' }, async (base) => {
  check('no key', (await post(base, 'mash', { name: 'ann', score: 1 })).status, 401);
  check('a wrong key', (await post(base, 'mash', { name: 'ann', score: 1 }, { Authorization: 'Bearer nope' })).status, 401);
  check('the key', (await post(base, 'mash', { name: 'ann', score: 1 }, { Authorization: 'Bearer open-sesame' })).status, 201);
  const r = await call(base, 'GET', '/boards/mash');
  check('reading needs no key', r.json, [{ name: 'ann', score: 1 }]);
  check('one allowed origin', r.headers.get('access-control-allow-origin'), 'https://game.example');
});

// ---- login tokens
const SECRET = 'hs256:0123456789abcdef0123456789abcdef';
const engine = join(root, 'target/release/gay-engine');
const token = (id, name) => {
  if (existsSync(engine)) {
    return execFileSync(engine, ['token', 'new', '--id', id, '--name', name, '--key', SECRET], { encoding: 'utf8' }).trim().split(/\s+/).pop();
  }
  const b64 = (x) => Buffer.from(JSON.stringify(x)).toString('base64url');
  const body = `${b64({ alg: 'HS256', typ: 'JWT' })}.${b64({ sub: id, name, exp: Math.floor(Date.now() / 1000) + 3600 })}`;
  return `${body}.${createHmac('sha256', SECRET.slice(6)).update(body).digest('base64url')}`;
};
await withWorker({ BOARDS: { mash: { keep: 'best' } }, JWT_KEY: SECRET }, async (base) => {
  check('no token', (await post(base, 'mash', { name: 'ann', score: 1 })).status, 401);
  check('not a token', (await post(base, 'mash', { name: 'ann', score: 1 }, { Authorization: 'Bearer abc' })).status, 401);
  const ann = { Authorization: `Bearer ${token('github:1', 'Ann')}` };
  check('a login token', (await post(base, 'mash', { name: 'someone else', score: 8 }, ann)).json, { rank: 1, of: 1, kept: true });
  check('best per account', (await post(base, 'mash', { name: 'x', score: 5 }, ann)).json, { rank: 1, of: 1, kept: false });
  await post(base, 'mash', { score: 9 }, { Authorization: `Bearer ${token('github:2', 'Ann')}` });
  check('the token names the player', (await call(base, 'GET', '/boards/mash')).json, [{ name: 'Ann', score: 9 }, { name: 'Ann', score: 8 }]);
});

console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
