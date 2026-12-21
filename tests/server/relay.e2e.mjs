// node tests/server/relay.e2e.mjs: the relay written in YS
// (examples/server/relay) on gay-server and, with wrangler, as a Worker,
// spoken to the way the engine's clients do (docs/multiplayer.md): seating
// and the start, forwarding, away/back with the input log, leave, the lobby,
// refusals, open seats (joined/left with their ticks), spectators, the
// token gate, and a held seat running out.
//
// GAY_SERVER (default target/release/gay-server); the Worker needs wrangler
// (WRANGLER=path, or on PATH) and is skipped without it.
import { spawn, execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { skip } from '../../web/test-skip.mjs';

const here = fileURLToPath(new URL('.', import.meta.url));
const root = join(here, '../..');
const appDir = join(root, 'examples/server/relay');
const gayServer = resolve(process.env.GAY_SERVER || join(root, 'target/release/gay-server'));
if (!existsSync(gayServer)) {
  skip('server-binary', `no ${gayServer} (cargo build --release -p gay-server)`);
  process.exit(0);
}
const VERSION = 2;
const ENV = { RELAY_TOKEN: 'sesame', REJOIN_TIMEOUT: '2' };

function findWrangler() {
  if (process.env.WRANGLER) return process.env.WRANGLER;
  try {
    return execFileSync('sh', ['-c', 'command -v wrangler'], { encoding: 'utf8' }).trim() || null;
  } catch {
    return null;
  }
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
const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));

async function serve(name, cmd, args, opts, body) {
  const child = spawn(cmd, args, { stdio: ['ignore', 'pipe', 'pipe'], ...opts });
  let log = '';
  child.stdout.on('data', (d) => { log += d; });
  child.stderr.on('data', (d) => { log += d; });
  try {
    const until = Date.now() + 90_000;
    for (;;) {
      try {
        await fetch(opts.base + '/health');
        break;
      } catch {
        if (Date.now() > until || child.exitCode !== null) throw new Error(`${name} didn't start:\n${log}`);
        await sleep(300);
      }
    }
    console.log(`# ${name}`);
    await body(opts.base);
  } finally {
    child.kill('SIGINT');
    await new Promise((ok) => { child.once('exit', ok); setTimeout(ok, 5000); });
    if (failed) console.log(log);
  }
}

/** A client: messages parsed (the relay sends JSON or KYAML; JSON here). */
function client(base, path) {
  const ws = new WebSocket(base.replace(/^http/, 'ws') + path);
  const got = [];
  let wake = null;
  const push = (x) => {
    got.push(x);
    if (wake) wake();
  };
  ws.onmessage = (e) => {
    let m;
    try { m = JSON.parse(String(e.data)); } catch { m = { raw: String(e.data) }; }
    push(m);
  };
  ws.onclose = (e) => push({ closed: e.code });
  const opened = new Promise((ok, no) => {
    ws.onopen = ok;
    ws.onerror = () => no(new Error(`${path}: no WebSocket`));
  });
  const c = {
    opened,
    send: (m) => ws.send(JSON.stringify(m)),
    close: () => ws.close(),
    async next(ms = 5000) {
      const until = Date.now() + ms;
      while (!got.length) {
        const left = until - Date.now();
        if (left <= 0) return null;
        await new Promise((ok) => { wake = ok; setTimeout(ok, left); });
        wake = null;
      }
      return got.shift();
    },
    /** The next message of this type (others before it are dropped). */
    async until(type, ms = 5000) {
      const end = Date.now() + ms;
      for (;;) {
        const m = await c.next(Math.max(1, end - Date.now()));
        if (m === null || m.type === type) return m;
      }
    },
    /** Nothing more within ms. */
    async quiet(ms = 400) {
      return (await c.next(ms)) === null;
    },
  };
  return c;
}

const hello = (room, more = {}) => ({ type: 'hello', version: VERSION, room, players: 2, delay: 2, game: 'G', runtime: 'ysc test', token: ENV.RELAY_TOKEN, ...more });
let n = 0;
const fresh = (p) => `${p}-${Date.now() % 100000}-${n++}`;

async function sit(base, room, more) {
  const c = client(base, `/${room}`);
  await c.opened;
  c.send(hello(room, more));
  return c;
}

async function checks(base) {
  // Seating and the start.
  const room = fresh('r');
  const a = await sit(base, room);
  const wa = await a.next();
  check('first player: welcome as 0', [wa.type, wa.player, wa.players, wa.room, typeof wa.rejoin], ['welcome', 0, 2, room, 'string']);
  const lobby = client(base, '/_rooms');
  await lobby.opened;
  lobby.send({ type: 'list', version: VERSION, game: 'G', runtime: 'ysc test', token: ENV.RELAY_TOKEN });
  const listed = await lobby.until('rooms');
  const mine = listed?.rooms.find((r) => r.room === room);
  check('the lobby lists a waiting room', mine && [mine.seated, mine.players, mine.locked, mine.full], [1, 2, false, undefined]);
  const b = await sit(base, room);
  const wb = await b.next();
  check('second player: welcome as 1', [wb.type, wb.player], ['welcome', 1]);
  const sa = await a.next();
  const sb = await b.next();
  check('both get start', [sa.type, sb.type, sa.seed === sb.seed, sa.players, sa.delay], ['start', 'start', true, 2, 2]);
  check('a seed below 2^31', Number.isInteger(sa.seed) && sa.seed >= 0 && sa.seed < 2 ** 31, true);
  lobby.send({ type: 'list', version: VERSION, game: 'G', runtime: 'ysc test', token: ENV.RELAY_TOKEN });
  const after = (await lobby.until('rooms')).rooms.find((r) => r.room === room);
  check('a started room is listed only to watch', after, undefined);
  lobby.send({ type: 'list', version: VERSION, game: 'G', runtime: 'ysc test', token: ENV.RELAY_TOKEN, watch: true });
  const watchable = (await lobby.until('rooms')).rooms.find((r) => r.room === room);
  check('...with started and full', watchable && [watchable.started, watchable.full], [true, true]);

  // Forwarding.
  a.send({ type: 'input', tick: 2, input: { keys: { up: true } } });
  check('an input goes to the others, stamped', await b.next(), { type: 'input', tick: 2, input: { keys: { up: true } }, player: 0 });
  check('...not back to its sender (fixed seats)', await a.quiet(), true);
  b.send({ type: 'hash', tick: 2, hash: 123 });
  check('a hash too', await a.next(), { type: 'hash', tick: 2, hash: 123, player: 1 });
  b.send({ type: 'input', tick: 2, input: {} });
  await a.next();
  b.send({ type: 'input', tick: 3, input: { k: 1 } });
  await a.next();

  // Away and back.
  b.close();
  const away = await a.until('away');
  check('a dropped player is away', away, { type: 'away', player: 1, seconds: 2 });
  const b2 = await sit(base, room, { rejoin: wb.rejoin, from: 3 });
  const w2 = await b2.next();
  check('their secret takes the seat back', [w2.type, w2.player, w2.rejoined, w2.resume], ['welcome', 1, true, 4]);
  check('then start', (await b2.next()).seed, sa.seed);
  const logged = await b2.next();
  check('then the log from tick 3', [logged.type, logged.player, logged.tick], ['input', 1, 3]);
  check('...and nothing older', await b2.quiet(), true);
  check('the others hear back', await a.until('back'), { type: 'back', player: 1 });

  // A held seat runs out (REJOIN_TIMEOUT 2 s): the game ends.
  b2.close();
  await a.until('away');
  check('after the grace, leave', await a.until('leave', 6000), { type: 'leave', player: 1 });
  a.close();

  // leave: at once, no seat held.
  const room2 = fresh('l');
  // Each one seated before the next says hello: two hellos on two sockets may reach the
  // relay in either order, and the checks name seats 0 and 1.
  const c = await sit(base, room2);
  await c.until('welcome');
  const d = await sit(base, room2);
  await c.until('start');
  await d.until('start');
  d.send({ type: 'leave' });
  check('leave frees the seat at once', await c.until('leave'), { type: 'leave', player: 1 });
  c.close();

  // Refusals.
  const bad = async (what, room3, more, want) => {
    const x = await sit(base, room3, more);
    const m = await x.until('error');
    check(what, m && m.message.includes(want), true);
    x.close();
  };
  await bad('an old protocol version', fresh('v'), { version: 1 }, 'protocol version 2');
  await bad('no token', fresh('t'), { token: 'nope' }, 'needs a token');
  const room4 = fresh('p');
  const e = await sit(base, room4, { password: 'pw', players: 3 });
  await e.next();
  await bad('a wrong password', room4, { password: 'no', players: 3 }, 'has another password');
  await bad('another game', room4, { password: 'pw', game: 'H', players: 3 }, 'is playing "G", not "H"');
  await bad('another runtime', room4, { password: 'pw', runtime: 'ysc 9', players: 3 }, 'YS runtime');
  await bad('a bad meta', fresh('m'), { meta: { a: [1] } }, 'flat map');
  await bad('a shape the schema refuses', fresh('s'), { players: 'two' }, 'players');
  e.close();

  // Open seats: a newcomer joins a game that plays, with its tick.
  const room5 = fresh('o');
  const open = { seats: 'open', max: 3 };
  const p0 = await sit(base, room5, { ...open, players: 1 });
  check('an open room of one starts at once', [(await p0.next()).player, (await p0.next()).type], [0, 'start']);
  p0.send({ type: 'input', tick: 2, input: { a: 1 } });
  check('open rooms echo an input to its sender', (await p0.next()).player, 0);
  p0.send({ type: 'input', tick: 3, input: { a: 1 } });
  await p0.next();
  const p1 = await sit(base, room5, { ...open, players: 1, meta: { name: 'Cy' } });
  const w = await p1.next();
  check('a newcomer: joined, resume', [w.player, w.joined, w.resume], [1, true, 4]);
  const st = await p1.next();
  check('their start is the room\'s', [st.type, st.seats, st.players, st.seated], ['start', 'open', 3, [0]]);
  const replay = [await p1.next(), await p1.next(), await p1.next()];
  check('then the log, with their own joined', replay.map((m) => m.type), ['input', 'input', 'joined']);
  const joined = await p0.until('joined');
  check('the others hear joined, with its tick and number', [joined.player, joined.tick, joined.n, joined.meta?.name], [1, 4, 0, 'Cy']);
  p1.send({ type: 'leave' });
  const left = await p0.until('left');
  check('one who leaves an open room: left, the game goes on', [left.player, left.tick, left.n], [1, 4, 1]);
  p0.close();

  // Spectators.
  const room6 = fresh('w');
  const q0 = await sit(base, room6);
  await q0.until('welcome');
  const q1 = await sit(base, room6);
  await q0.until('start');
  await q1.until('start');
  q0.send({ type: 'input', tick: 2, input: { z: 1 } });
  await q1.next();
  const v = await sit(base, room6, { watch: true });
  const vw = await v.next();
  check('a spectator: watching, no seat', [vw.watching, vw.player, vw.resume], [true, undefined, 2]);
  check('then start and the log', [(await v.next()).type, (await v.next()).tick], ['start', 2]);
  q1.send({ type: 'input', tick: 2, input: {} });
  // Every message, so a failure shows what came instead.
  const heard = await v.next();
  check(`then what the players hear (${JSON.stringify(heard)})`, [heard?.type, heard?.player, heard?.tick], ['input', 1, 2]);
  await q0.until('input');
  v.send({ type: 'input', tick: 9, input: {} });
  check('what a spectator sends goes nowhere', await q0.quiet(), true);
  for (const x of [q0, q1, v, lobby]) x.close();
}

const state = mkdtempSync(join(tmpdir(), 'gay-relay-e2e-'));
try {
  const port = await freePort();
  await serve('gay-server', gayServer, ['run', appDir, '--port', String(port), '--db', join(state, 'r.sqlite')],
    { base: `http://127.0.0.1:${port}`, env: { ...process.env, ...ENV } }, checks);
  const wrangler = findWrangler();
  if (!wrangler) {
    skip('wrangler', 'the Worker: no wrangler (WRANGLER=path, or on PATH)');
  } else {
    const dist = join(state, 'dist');
    execFileSync(gayServer, ['build', appDir, '--target', 'workers', '--out', dist], { stdio: 'inherit' });
    const wport = await freePort();
    const vars = Object.entries(ENV).flatMap(([k, v]) => ['--var', `${k}:${v}`]);
    const args = ['dev', '--port', String(wport), '--ip', '127.0.0.1', '--persist-to', join(state, 'wrangler'), '--show-interactive-dev-session=false', ...vars];
    await serve('Worker (wrangler dev)', wrangler, args, { cwd: dist, base: `http://127.0.0.1:${wport}`, env: { ...process.env, CI: '1', WRANGLER_SEND_METRICS: 'false' } }, checks);
  }
} finally {
  rmSync(state, { recursive: true, force: true });
}
console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
