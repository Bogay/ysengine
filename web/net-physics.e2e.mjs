// node web/net-physics.e2e.mjs [--game tumble] [--peers db] [--ticks 5000] [--seed N] [--runtime ysc]
//                              [--lag MS] [--jitter MS] [--relay ws://HOST:PORT] [--netcode rollback]
//
// Plays a physics game online, two machines in one room, and checks that they
// stay in sync: the engine's desync check (docs/multiplayer.md) compares the
// players' state hashes every 60 network ticks, and this waits until every
// peer has seen the others' hash match its own past --ticks, failing on the
// first mismatch. scripts/net-physics.sh runs the usual combinations.
// --runtime ysc runs every peer on ysc, the engine's own YS runtime
// (GAY_ENGINE_RUNTIME on the desktop, ?runtime=ysc in the browser).
// --lag and --jitter start the relay with test lag (serve --lag MS --jitter
// MS): lockstep plays slower, and the machines still agree. Any game works,
// for example `--game pong --peers dd --lag 100 --jitter 30`. --relay plays
// through a relay already running (the Worker under `wrangler dev`, say)
// instead of starting `gay-engine serve`.
// --netcode rollback|lockstep plays that way whatever the game's config
// says (`run --netcode`, play.html?netcode=; rollback is ysc only), and fails
// if a peer plays the other way. By rollback the machines guess late inputs,
// go back when a guess was wrong, and must still agree on every settled tick;
// with --lag it also checks that rollbacks happened (also for a game whose
// config chose rollback), and prints how many.
//
// --peers names the machines, one letter each: d = desktop (gay-engine run
// --net, in its own Xvfb display, driven with xdotool), b = browser (a
// headless Chromium page, play.html?net=..., driven with Playwright). So
// `db` is a mixed room, `bb` two browsers, `dd` two desktops.
//
// Every peer gets random clicks (left and right), arrow keys, space and, now
// and then, R (which rebuilds the world), from a PRNG seeded with --seed, so
// a failing run can be tried again. The inputs need not match between runs:
// lockstep shares whatever was pressed, and the check is that every machine
// computed the same game from it.
//
// Needs: target/release/gay-engine; for browser peers web/engine/pkg and
// web/physics/pkg (scripts/build-web.sh), plus web/ys.wasm.gz with
// --runtime libys (scripts/get-libys.sh --wasm) and Playwright with Chromium
// (NODE_PATH=$(npm root -g)); for desktop peers Xvfb and xdotool.
import { spawn, execFileSync } from 'node:child_process';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const root = fileURLToPath(new URL('..', import.meta.url));

const opts = { game: 'tumble', peers: 'db', ticks: 5000, seed: Date.now() % 100000, timeout: 1200, runtime: '', lag: 0, jitter: 0, relay: '', netcode: '' };
for (let a = process.argv.slice(2); a.length;) {
  const k = a.shift().replace(/^--/, '');
  if (!(k in opts)) { console.error(`unknown option --${k}`); process.exit(2); }
  opts[k] = typeof opts[k] === 'number' ? Number(a.shift()) : a.shift();
}
if (opts.netcode === 'rollback') {
  opts.runtime ||= 'ysc';
  if (opts.runtime !== 'ysc') { console.error('--netcode rollback needs --runtime ysc'); process.exit(2); }
}
// The check runs every 60 ticks: the first one at or past --ticks.
const target = Math.ceil(opts.ticks / 60) * 60;
const tag = `${opts.game} ${opts.peers}${opts.netcode ? ` ${opts.netcode}` : ''}`;

// A small PRNG (mulberry32), so a run's inputs follow from --seed.
function rng(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const freePort = () => new Promise((ok) => {
  const s = createServer().listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => ok(port)); });
});
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const children = [];
const start = (cmd, args, o = {}) => {
  const c = spawn(cmd, args, { cwd: root, stdio: ['ignore', 'pipe', 'pipe'], ...o });
  children.push(c);
  return c;
};
const lines = (stream, f) => {
  let buf = '';
  stream.on('data', (d) => {
    buf += d;
    let i;
    while ((i = buf.indexOf('\n')) >= 0) { f(buf.slice(0, i)); buf = buf.slice(i + 1); }
  });
};

const bin = `${root}target/release/gay-engine`;
const needs = [[bin, 'cargo build --release']];
if (opts.peers.includes('b')) {
  // Both ends run ysc unless --runtime says libys.
  if (opts.runtime === 'libys') needs.push([`${root}web/ys.wasm.gz`, 'scripts/get-libys.sh --wasm']);
  needs.push([`${root}web/engine/pkg`, 'scripts/build-web.sh engine']);
  needs.push([`${root}web/physics/pkg`, 'scripts/build-web.sh physics']);
}
for (const [need, what] of needs) {
  if (!existsSync(need)) { console.error(`missing ${need} (${what})`); process.exit(2); }
}

const relayPort = await freePort();
const webPort = await freePort();
const lag = opts.lag || opts.jitter ? ['--lag', String(opts.lag), '--jitter', String(opts.jitter), '--lag-seed', String(opts.seed)] : [];
if (!opts.relay) {
  const relay = start(bin, ['serve', '--port', String(relayPort), '--host', '127.0.0.1', ...lag]);
  lines(relay.stderr, () => {});
  lines(relay.stdout, () => {});
} else if (lag.length) {
  console.error('--lag and --jitter set up the relay this starts; give a --relay its own lag');
  process.exit(2);
}
const web = start('python3', ['web/serve.py', String(webPort)]);
const room = `${opts.relay.replace(/\/$/, '') || `ws://127.0.0.1:${relayPort}`}/physics-${opts.seed}`;
const base = `http://localhost:${webPort}/web/`;
for (let i = 0; i < 100; i++) {   // the relay and the web server are up
  try { if ((await fetch(base)).ok) break; } catch { /* not yet */ }
  await sleep(100);
}

let browser = null;
const W = 640, H = 360;   // both games are 640 x 360
const KEYS = ['ArrowLeft', 'ArrowRight', 'ArrowUp', ' '];

/** A browser peer: a page in headless Chromium. */
async function browserPeer(n, rand) {
  if (!browser) {
    const { chromium } = require('playwright');
    browser = await chromium.launch();
  }
  const page = await browser.newPage({ viewport: { width: 900, height: 600 } });
  page.on('console', (m) => {
    const t = m.text();
    if (/\[net\]|desync|error/i.test(t)) console.log(`  [p${n} browser] ${t}`);
  });
  page.on('pageerror', (e) => console.log(`  [p${n} browser] ${e.message}`));
  await page.goto(`${base}play.html?net=${encodeURIComponent(room)}&players=2${opts.runtime ? `&runtime=${opts.runtime}` : ''}${opts.netcode ? `&netcode=${opts.netcode}` : ''}#${opts.game}`);
  await page.waitForFunction(() => window.game?.hasState, null, { timeout: 180000 });
  const box = async () => page.locator('canvas').boundingBox();
  await page.click('canvas');   // the keys go to the game
  return {
    name: `p${n} browser`,
    async status() {
      return page.evaluate(() => {
        const n = window.game.net;
        return n ? { tick: n.lock.next, matched: n.check.matched, desync: n.desync ?? null, gone: n.gone ?? null, error: window.game.error ?? null,
          rollback: n.rollback ? { ...window.game.rollbackStats(), total: n.misses } : null }
          : { tick: 0, matched: null, desync: null, gone: null, error: window.game.error ?? null };
      });
    },
    /** How many physics bodies the game has now (asks YS, so only at the end). */
    async bodies() {
      return page.evaluate(async () => Object.keys((await window.game.getState())?.physics?.bodies ?? {}).length);
    },
    async act() {
      const b = await box();
      if (!b) return;
      const r = rand();
      const x = b.x + (0.1 + 0.8 * rand()) * b.width, y = b.y + (0.1 + 0.6 * rand()) * b.height;
      if (r < 0.35) {
        await page.mouse.move(x, y);
        await page.mouse.click(x, y, { button: rand() < 0.8 ? 'left' : 'right' });
      } else if (r < 0.97) {
        const k = KEYS[Math.floor(rand() * KEYS.length)];
        await page.keyboard.down(k);
        await sleep(50 + rand() * 300);
        await page.keyboard.up(k);
      } else {
        await page.keyboard.press('r');
      }
    },
    async stop() { await page.close().catch(() => {}); },
  };
}

/** A desktop peer: gay-engine run --net in its own Xvfb display. */
async function desktopPeer(n, rand) {
  let display = null;
  for (let d = 90 + n * 7; d < 200 && display == null; d++) {
    if (!existsSync(`/tmp/.X11-unix/X${d}`) && !existsSync(`/tmp/.X${d}-lock`)) display = `:${d}`;
  }
  start('Xvfb', [display, '-screen', '0', '1280x720x24', '-nolisten', 'tcp']);
  for (let i = 0; i < 50 && !existsSync(`/tmp/.X11-unix/X${display.slice(1)}`); i++) await sleep(100);
  const env = { ...process.env, DISPLAY: display, GAY_NET_SYNC_LOG: '1', ...(opts.runtime ? { GAY_ENGINE_RUNTIME: opts.runtime } : {}) };
  const netcode = opts.netcode ? ['--netcode', opts.netcode] : [];
  const p = start(bin, ['run', `games/${opts.game}`, '--net', room, '--players', '2', '--mute', ...netcode], { env });
  const st = { tick: 0, matched: null, desync: null, gone: null, error: null, rollback: null };
  const seen = (t) => {
    let m;
    if ((m = /\[net\] in sync at tick (\d+)/.exec(t))) { st.matched = Number(m[1]); st.tick = Math.max(st.tick, st.matched); return; }
    // GAY_NET_SYNC_LOG prints the F1 overlay's rollback line once a second.
    if ((m = /\[net\] rollback: .*misses (\d+)/.exec(t))) { st.rollback = { total: Number(m[1]) }; return; }
    if (/out of sync/.test(t)) st.desync ??= t;
    else if (/left the game|lost the relay|relay:/.test(t)) st.gone ??= t;
    else if (/^error|panicked/i.test(t)) st.error ??= t;
    if (/\[net\]|error|panic|desync/i.test(t)) console.log(`  [p${n} desktop] ${t}`);
  };
  lines(p.stdout, seen);
  lines(p.stderr, seen);
  p.on('exit', (code) => { if (code) st.error ??= `exited with ${code}`; });
  const xdo = (...a) => {
    try { return execFileSync('xdotool', a, { env, encoding: 'utf8', timeout: 5000 }).trim(); } catch { return ''; }
  };
  // The window opens once the room starts (every player is in).
  let win = '';
  const window = () => {
    if (!win) {
      win = xdo('search', '--onlyvisible', '--name', '.').split('\n')[0];
      // No window manager: keys go to the window under the pointer.
      if (win) xdo('mousemove', '--window', win, '100', '100');
      // Without focus the window gets clicks but not keys.
      if (win) xdo('windowfocus', '--sync', win);
    }
    return win;
  };
  const geo = () => {
    const g = Object.fromEntries(xdo('getwindowgeometry', '--shell', win).split('\n').map((l) => l.split('=')));
    return { w: Number(g.WIDTH) || W, h: Number(g.HEIGHT) || H };
  };
  const xkey = { ArrowLeft: 'Left', ArrowRight: 'Right', ArrowUp: 'Up', ' ': 'space' };
  return {
    name: `p${n} desktop`,
    async status() { return { ...st }; },
    async act() {
      if (!window()) return;
      const g = geo();
      const r = rand();
      const x = Math.round((0.1 + 0.8 * rand()) * g.w), y = Math.round((0.1 + 0.6 * rand()) * g.h);
      if (r < 0.35) {
        xdo('mousemove', '--window', win, String(x), String(y));
        xdo('click', rand() < 0.8 ? '1' : '3');
      } else if (r < 0.97) {
        const k = xkey[KEYS[Math.floor(rand() * KEYS.length)]];
        xdo('keydown', k);
        await sleep(50 + rand() * 300);
        xdo('keyup', k);
      } else {
        xdo('key', 'r');
      }
    },
    async stop() { p.kill('SIGTERM'); },
  };
}

/** A rollback peer's numbers, for the progress lines. */
const rolled = (s) => (s.rollback ? ` (${s.rollback.total} rollbacks${s.rollback.skips != null ? `, ${s.rollback.skips} skips, rtt ${s.rollback.rttMs?.toFixed(0) ?? '-'} ms` : ''})` : '');

let code = 1;
const t0 = Date.now();
try {
  const lagged = lag.length ? `, relay lag ${opts.lag} ± ${opts.jitter} ms` : '';
  console.log(`${tag}: ${opts.peers.length} peers, ${target} ticks, seed ${opts.seed}${lagged}, room ${room}`);
  const peers = [];
  for (const [i, kind] of [...opts.peers].entries()) {
    const rand = rng(opts.seed * 31 + i);
    if (kind === 'b') peers.push(await browserPeer(i + 1, rand));
    else if (kind === 'd') peers.push(await desktopPeer(i + 1, rand));
    else throw new Error(`--peers: ${kind} is not d or b`);
  }
  // Each peer acts on its own, a few times a second.
  let done = false;
  const actors = peers.map(async (p, i) => {
    const rand = rng(opts.seed * 17 + i);
    while (!done) {
      await p.act().catch(() => {});
      await sleep(100 + rand() * 400);
    }
  });
  let last = 0, sts = [], lastTicks = [];
  for (;;) {
    sts = await Promise.all(peers.map((p) => p.status()));
    const bad = sts.find((s) => s.desync || s.error || s.gone);
    if (bad) { console.log(`${tag}: FAIL ${JSON.stringify(bad)}`); break; }
    if (sts.every((s) => (s.matched ?? 0) >= target)) {
      // Rollback when asked, or when the game's own config chose it.
      const rollback = opts.netcode ? opts.netcode === 'rollback' : sts.some((s) => s.rollback);
      if (rollback && sts.some((s) => s.rollback === null)) { console.log(`${tag}: FAIL a peer plays lockstep: ${JSON.stringify(sts)}`); break; }
      if (opts.netcode === 'lockstep' && sts.some((s) => s.rollback)) { console.log(`${tag}: FAIL a peer plays rollback: ${JSON.stringify(sts)}`); break; }
      if (rollback && (opts.lag || opts.jitter) && !sts.some((s) => s.rollback.total > 0)) {
        console.log(`${tag}: FAIL in sync, but no peer ever rolled back under ${opts.lag} ms of lag`);
        break;
      }
      code = 0;
      break;
    }
    const secs = (Date.now() - t0) / 1000;
    if (secs > opts.timeout) { console.log(`${tag}: FAIL timed out after ${opts.timeout} s`); break; }
    if (secs - last >= 15) {
      // Ticks a second since the last line (once every peer is playing).
      const rate = (i) => (lastTicks[i] ? `, ${((sts[i].tick - lastTicks[i]) / (secs - last)).toFixed(0)} ticks/s` : '');
      console.log(`  ${Math.round(secs)} s: ${peers.map((p, i) => `${p.name} tick ${sts[i].tick}${rate(i)}, in sync at ${sts[i].matched ?? '-'}${rolled(sts[i])}`).join('; ')}`);
      last = secs;
      lastTicks = sts.map((s) => s.tick);
    }
    await sleep(500);
  }
  done = true;
  await Promise.all(actors);
  const secs = Math.round((Date.now() - t0) / 1000);
  const bodies = await peers.find((p) => p.bodies)?.bodies().catch(() => null);
  console.log(`${tag}: ${code ? 'FAIL' : 'ok'} after ${secs} s; ${peers.map((p, i) => `${p.name} in sync at tick ${sts[i].matched ?? '-'}${rolled(sts[i])}`).join(', ')}` +
    `${bodies == null ? '' : `; ${bodies} bodies at the end`}`);
  for (const p of peers) await p.stop();
} catch (e) {
  console.log(`${tag}: FAIL ${e.stack ?? e}`);
} finally {
  await browser?.close().catch(() => {});
  for (const c of children) c.kill('SIGTERM');
}
process.exit(code);
