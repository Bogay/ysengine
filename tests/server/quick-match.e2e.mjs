// The quick-match package's queue (plugins/quick-match, on
// examples/server/quick-match) with many players at once, on gay-server and as a
// Cloudflare Worker under `wrangler dev`: every match is made once, by
// rating, wider with time, and never with a player who left. The game's half
// has its own tests (plugins/quick-match/tests).
//
//   node tests/server/quick-match.e2e.mjs
//
// GAY_SERVER (default target/release/gay-server) runs the native one; the
// Worker needs wrangler (WRANGLER=path, or on PATH) and is skipped without it.
import { spawn, execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { skip } from '../../web/test-skip.mjs';

const root = fileURLToPath(new URL('../..', import.meta.url));
const appDir = join(root, 'examples/server/quick-match');
const gayServer = resolve(process.env.GAY_SERVER || join(root, 'target/release/gay-server'));
if (!existsSync(gayServer)) {
  skip('server-binary', `no ${gayServer} (cargo build --release -p gay-server)`);
  process.exit(0);
}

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
const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

async function start(name, cmd, args, opts) {
  const child = spawn(cmd, args, { stdio: ['ignore', 'pipe', 'pipe'], ...opts });
  let log = '';
  child.stdout.on('data', (d) => { log += d; });
  child.stderr.on('data', (d) => { log += d; });
  const until = Date.now() + 90_000;
  for (;;) {
    try {
      await fetch(`${opts.base}/health`);
      break;
    } catch {
      if (Date.now() > until || child.exitCode !== null) throw new Error(`${name} didn't start:\n${log}`);
      await sleep(300);
    }
  }
  console.log(`# ${name}`);
  return async () => {
    child.kill('SIGINT');
    await new Promise((ok) => { child.once('exit', ok); setTimeout(ok, 5000); });
    if (failed) console.log(log);
  };
}

async function checks(app, where) {
  const post = async (path, body) => (await fetch(`${app}${path}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) })).json();
  const join_ = (mode, rating) => post('/quick-match', { mode, rating });
  const poll = async (t) => (await fetch(`${app}/quick-match/${t.ticket}`)).json();
  // Poll as a game does until matched, or the last answer after `ms`.
  const play = async (mode, rating, ms) => {
    const until = Date.now() + ms;
    let t = await join_(mode, rating);
    while (t.status === 'waiting' && Date.now() < until) {
      await sleep(t.poll * 1000);
      t = await poll(t);
    }
    return t;
  };
  const rooms = (ts) => {
    const by = {};
    for (const t of ts) (by[t.room] ??= []).push(t.players);
    return Object.values(by).map((r) => r.join(' ')).sort();
  };

  // Twenty at once, all in each other's range: ten rooms of two.
  const duels = await Promise.all(Array.from({ length: 20 }, (_, i) => play('duel', 1000 + i, 20_000)));
  check(`${where}: twenty players at once make ten duels`, rooms(duels), Array(10).fill('2 2'));
  check(`${where}: a matched ticket keeps its room`, (await poll(duels[0])).room, duels[0].room);
  check(`${where}: and can't leave the queue any more`, await post(`/quick-match/${duels[0].ticket}/leave`, {}), { left: false });
  const brawls = await Promise.all(Array.from({ length: 12 }, () => play('brawl', 0, 20_000)));
  check(`${where}: twelve make three brawls of four`, rooms(brawls), Array(3).fill('4 4 4 4'));

  await Promise.all([
    // 100 at first and 10 a second: 140 apart takes about 4 seconds.
    (async () => {
      const from = Date.now();
      const [a, b] = await Promise.all([play('duel', 3000, 20_000), play('duel', 3140, 20_000)]);
      check(`${where}: ratings further apart are matched later`, [a.status, a.room === b.room, Date.now() - from > 3900], ['matched', true, true]);
    })(),
    (async () => {
      const [a, b] = await Promise.all([play('duel', 6000, 6000), play('duel', 9000, 6000)]);
      check(`${where}: ratings far apart are not`, [a.status, b.status], ['waiting', 'waiting']);
    })(),
    (async () => {
      const gone = await join_('duel', 12000);
      check(`${where}: leaving the queue`, await post(`/quick-match/${gone.ticket}/leave`, {}), { left: true });
      check(`${where}: the next one waits`, (await join_('duel', 12000)).status, 'waiting');
    })(),
    // Someone who closed the game: no polls for over 12 seconds.
    (async () => {
      await join_('duel', 15000);
      await sleep(13_000);
      const t = await join_('duel', 15000);
      check(`${where}: a player who is gone is not matched`, t.status, 'waiting');
    })(),
    // The app's own rule: a brawl starts short after 20 seconds.
    (async () => {
      const three = await Promise.all([1, 2, 3].map(() => play('brawl', 0, 30_000)));
      check(`${where}: after 20 seconds three make a brawl`, rooms(three), ['3 3 3']);
    })(),
  ]);
}

const state = mkdtempSync(join(tmpdir(), 'quick-match-e2e-'));
try {
  const port = await freePort();
  const app = `http://127.0.0.1:${port}`;
  const stop = await start('gay-server', gayServer, ['run', appDir, '--port', String(port), '--db', join(state, 'app.sqlite'), '--quiet'], { base: app });
  try {
    await checks(app, 'gay-server');
  } finally {
    await stop();
  }

  const wrangler = findWrangler();
  if (!wrangler) {
    skip('wrangler', 'the Worker: no wrangler (WRANGLER=path, or on PATH)');
  } else {
    const dist = join(state, 'dist');
    execFileSync(gayServer, ['build', appDir, '--target', 'workers', '--out', dist], { stdio: 'inherit' });
    const wport = await freePort();
    const wapp = `http://127.0.0.1:${wport}`;
    const args = ['dev', '--port', String(wport), '--ip', '127.0.0.1', '--persist-to', join(state, 'wrangler'), '--show-interactive-dev-session=false'];
    const wstop = await start('Worker (wrangler dev)', wrangler, args, { cwd: dist, base: wapp, env: { ...process.env, CI: '1', WRANGLER_SEND_METRICS: 'false' } });
    try {
      await checks(wapp, 'Worker');
    } finally {
      await wstop();
    }
  }
} finally {
  rmSync(state, { recursive: true, force: true });
}
console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
