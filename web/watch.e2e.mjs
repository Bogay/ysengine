// node web/watch.e2e.mjs [--relay ws://HOST:PORT] [--netcode lockstep] [--out DIR]
//
// Spectators (#485, docs/multiplayer.md#spectators) across the desktop and
// the browser, with examples/games/pong (fixed seats, rollback by default):
//   1. Ann opens the room on the desktop (gay run --net) and waits.
//   2. Wes starts watching it on the desktop (--watch) before it starts.
//   3. Bob joins from a browser page: the room starts, Ann and Bob play.
//   4. Vi opens a page with &watch=1 in the middle of the game: she catches
//      up from the relay's log.
// Both spectators' state hashes must match the players' (the desync check)
// on ticks past Vi's arrival, Ann must never hear of them, and their views
// say WATCHING. Screenshots of the desktop (Ann and Wes) and Vi's page go to
// --out (out/ by default). --relay plays through a relay already running
// (the Worker under `wrangler dev`, say) instead of starting
// examples/server/relay on gay-server (web/relay.mjs). --netcode lockstep plays pong lockstep everywhere.
//
// Needs target/release/gay, web/engine/pkg (scripts/build-web.sh
// engine), Playwright with Chromium, Xvfb and ImageMagick's import.
// --core 0 runs the browser pages on engine.js's own game flow (play.html?core=0).
import { spawn, execFileSync } from 'node:child_process';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { existsSync, mkdirSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { relayArgs, relayBin } from './relay.mjs';

const require = createRequire(import.meta.url);
const root = fileURLToPath(new URL('..', import.meta.url));
const opts = { relay: '', netcode: '', core: '1', out: `${root}out`, timeout: 240 };
for (let a = process.argv.slice(2); a.length;) {
  const k = a.shift().replace(/^--/, '');
  if (!(k in opts)) { console.error(`unknown option --${k}`); process.exit(2); }
  opts[k] = typeof opts[k] === 'number' ? Number(a.shift()) : a.shift();
}
if (!['', 'lockstep', 'rollback'].includes(opts.netcode)) { console.error(`--netcode ${opts.netcode}: use lockstep or rollback`); process.exit(2); }
const netcode = opts.netcode ? ['--netcode', opts.netcode] : [];
const bin = `${root}target/release/gay`;
for (const [need, what] of [[bin, 'cargo build --release'], [relayBin, 'cargo build --release -p gay-server'], [`${root}web/engine/pkg`, 'scripts/build-web.sh engine']]) {
  if (!existsSync(need)) { console.error(`missing ${need} (${what})`); process.exit(2); }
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
const began = Date.now();
/** Wait until `f()` is truthy (polling), or fail saying `what`. */
async function until(what, f) {
  for (;;) {
    const v = await f();
    if (v) return v;
    if ((Date.now() - began) / 1000 > opts.timeout) throw new Error(`timed out: ${what}`);
    await sleep(200);
  }
}

const relayPort = await freePort();
const webPort = await freePort();
if (!opts.relay) {
  const relay = start(relayBin, relayArgs(relayPort));
  lines(relay.stdout, (t) => console.log(`  [relay] ${t}`));
  lines(relay.stderr, () => {});
}
start('python3', ['web/serve.py', String(webPort)]);
const room = `${opts.relay.replace(/\/$/, '') || `ws://127.0.0.1:${relayPort}`}/pong-${Date.now() % 100000}`;
const base = `http://localhost:${webPort}/web/`;
for (let i = 0; i < 100; i++) {
  try { if ((await fetch(base)).ok) break; } catch { /* not yet */ }
  await sleep(100);
}

// Ann and Wes: the desktop, in one X display of their own.
let display = null;
for (let d = 140; d < 250 && display == null; d++) {
  if (!existsSync(`/tmp/.X11-unix/X${d}`) && !existsSync(`/tmp/.X${d}-lock`)) display = `:${d}`;
}
start('Xvfb', [display, '-screen', '0', '1300x700x24', '-nolisten', 'tcp']);
for (let i = 0; i < 50 && !existsSync(`/tmp/.X11-unix/X${display.slice(1)}`); i++) await sleep(100);
const env = { ...process.env, DISPLAY: display, GAY_NET_SYNC_LOG: '1' };
/** A desktop machine: what its log says about the game. */
function desktop(name, extra) {
  const m = { synced: 0, go: false, watching: false, heard: [], error: null };
  const proc = start(bin, ['run', 'examples/games/pong', '--net', room, '--name', name, '--mute', ...netcode, ...extra], { env });
  const seen = (t) => {
    let x;
    if ((x = /\[net\] in sync at tick (\d+)/.exec(t))) { m.synced = Number(x[1]); return; }
    if (/\[net\] go:/.test(t)) m.go = true;
    if (/\[net\] watching \d+ players/.test(t)) m.watching = true;
    if (/joins|left|spectat|watch/i.test(t)) m.heard.push(t);
    if (/out of sync|panicked|^error|\[net\] relay:/i.test(t)) m.error ??= t;
    if (/\[net\]|error|panic/i.test(t)) console.log(`  [${name} desktop] ${t}`);
  };
  lines(proc.stdout, seen);
  lines(proc.stderr, seen);
  return m;
}

const { chromium } = require('playwright');
const browser = await chromium.launch();
/** A browser machine: its page, and how its game stands. */
async function browserMachine(name, watch) {
  const page = await browser.newPage({ viewport: { width: 820, height: 640 } });
  page.on('console', (m) => { if (/\[net\]|desync|error|watching|catching|caught/i.test(m.text())) console.log(`  [${name} browser] ${m.text()}`); });
  page.on('pageerror', (e) => console.log(`  [${name} browser] ${e.message}`));
  await page.goto(`${base}play.html?net=${encodeURIComponent(room)}&name=${name}${watch ? '&watch=1' : ''}${opts.netcode ? `&netcode=${opts.netcode}` : ''}&core=${opts.core}#pong`);
  await page.waitForFunction(() => window.game?.hasState && window.game.net, null, { timeout: 180000 });
  if ((opts.core !== '0') !== await page.evaluate(() => !!window.game.core)) throw new Error(`the page is not on the game flow asked for (?core=${opts.core})`);
  const status = () => page.evaluate(() => {
    const n = window.game.net;
    return { me: n?.lock.me, watching: !!n?.watching, tick: n?.lock.next, rollback: !!n?.rollback, matched: n?.check.matched ?? null, catchUp: n?.catchUp, desync: n?.desync ?? null, gone: n?.gone ?? null, error: window.game.error ?? null };
  });
  return { page, status };
}

let code = 0;
try {
  const ann = desktop('Ann', []);
  await sleep(1500);
  const wes = desktop('Wes', ['--watch']);
  await sleep(1500);
  if (ann.go || wes.watching) throw new Error('the room started before Bob came');
  const bob = await browserMachine('Bob', false);
  const b0 = await bob.status();
  if (b0.watching || b0.me !== 1) throw new Error(`Bob should play seat 1: ${JSON.stringify(b0)}`);
  await until('Ann starts', () => ann.go);
  await until('Wes watches', () => wes.watching);
  // Bob serves and moves, so there is a game to watch.
  await bob.page.click('canvas').catch(() => {});
  await bob.page.keyboard.press('Space');
  await bob.page.keyboard.down('ArrowUp');
  await sleep(4000);
  await bob.page.keyboard.up('ArrowUp');
  const vi = await browserMachine('Vi', true);
  const v0 = await vi.status();
  if (!v0.watching) throw new Error(`Vi should be watching: ${JSON.stringify(v0)}`);
  if (v0.rollback !== (opts.netcode !== 'lockstep')) throw new Error(`Vi runs ${v0.rollback ? 'rollback' : 'lockstep'}`);
  const from = ann.synced;
  console.log(`Vi came in at about tick ${from} (catching up to ${v0.catchUp})`);
  const ok = await until('both spectators match the players past Vi\'s arrival', async () => {
    const v = await vi.status();
    const b = await bob.status();
    for (const [who, s] of [['Vi', v], ['Bob', b]]) if (s.desync || s.error || s.gone) throw new Error(`${who} ${JSON.stringify(s)}`);
    for (const [who, m] of [['Ann', ann], ['Wes', wes]]) if (m.error) throw new Error(`${who}: ${m.error}`);
    const past = from + 240;
    return v.matched >= past && wes.synced >= past && ann.synced >= past && b.matched >= past && { vi: v.matched, wes: wes.synced };
  });
  console.log(`spectators in sync: Vi at tick ${ok.vi}, Wes at tick ${ok.wes}`);
  if (ann.heard.length) throw new Error(`Ann heard of spectators: ${ann.heard.join(' | ')}`);
  mkdirSync(opts.out, { recursive: true });
  await vi.page.screenshot({ path: `${opts.out}/watch-browser.png` });
  execFileSync('import', ['-window', 'root', `${opts.out}/watch-desktop.png`], { env });
  console.log(`spectators: ok after ${Math.round((Date.now() - began) / 1000)} s (screenshots in ${opts.out})`);
} catch (e) {
  console.log(`spectators: FAIL ${e.message ?? e}`);
  code = 1;
}

await browser.close().catch(() => {});
for (const c of children) c.kill('SIGTERM');
process.exit(code);
