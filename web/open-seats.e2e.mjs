// node web/open-seats.e2e.mjs [--relay ws://HOST:PORT] [--netcode rollback] [--out DIR] [--core 0]
//
// Open seats (#485, docs/multiplayer.md#open-seats) across the desktop and
// the browser, with examples/games/campfire (`seats: open`):
//   1. Ann starts the room alone on the desktop (gay run --net, in
//      its own Xvfb display) and plays on her own.
//   2. Bob drops in from a browser page while she plays: he gets the next
//      seat, catches up from the relay's log, and the desync check matches
//      both machines' state hashes past the tick he joined on.
//   3. Bob leaves (his page goes away): Ann's game hears `left` and goes on.
//   4. Cy opens a page: Cy gets Bob's free seat and matches Ann again, on a
//      tick past Bob's leaving, so Ann's game went on without him.
// Screenshots of Ann's window and Cy's page go to --out (out/ by default).
// --relay plays through a relay already running (the Worker under
// `wrangler dev`, say) instead of starting examples/server/relay on gay-server (web/relay.mjs).
// --netcode rollback plays campfire with rollback netcode on both machines
// (campfire's config says lockstep), so a newcomer catches up and guesses
// as a rollback game does.
//
// Needs target/release/gay, web/engine/pkg (scripts/build-web.sh
// engine), Playwright with Chromium, Xvfb, xdotool and ImageMagick's import.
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
const room = `${opts.relay.replace(/\/$/, '') || `ws://127.0.0.1:${relayPort}`}/campfire-${Date.now() % 100000}`;
const base = `http://localhost:${webPort}/web/`;
for (let i = 0; i < 100; i++) {
  try { if ((await fetch(base)).ok) break; } catch { /* not yet */ }
  await sleep(100);
}

// Ann: the desktop, in her own X display.
let display = null;
for (let d = 140; d < 250 && display == null; d++) {
  if (!existsSync(`/tmp/.X11-unix/X${d}`) && !existsSync(`/tmp/.X${d}-lock`)) display = `:${d}`;
}
start('Xvfb', [display, '-screen', '0', '800x500x24', '-nolisten', 'tcp']);
for (let i = 0; i < 50 && !existsSync(`/tmp/.X11-unix/X${display.slice(1)}`); i++) await sleep(100);
const env = { ...process.env, DISPLAY: display, GAY_NET_SYNC_LOG: '1' };
const ann = { synced: 0, go: false, joined: [], left: [], error: null };
const annProc = start(bin, ['run', 'examples/games/campfire', '--net', room, '--name', 'Ann', '--mute', ...netcode], { env });
const seen = (t) => {
  let m;
  if ((m = /\[net\] in sync at tick (\d+)/.exec(t))) { ann.synced = Number(m[1]); return; }
  if (/\[net\] go:/.test(t)) ann.go = true;
  if ((m = /\[net\] player (\d+) joins \(tick (\d+)\)/.exec(t))) ann.joined.push(Number(m[2]));
  if ((m = /\[net\] player (\d+) left \(tick (\d+)\)/.exec(t))) ann.left.push(Number(m[2]));
  if (/out of sync|panicked|^error/i.test(t)) ann.error ??= t;
  if (/\[net\]|error|panic/i.test(t)) console.log(`  [ann desktop] ${t}`);
};
lines(annProc.stdout, seen);
lines(annProc.stderr, seen);

const { chromium } = require('playwright');
const browser = await chromium.launch();
/** A browser player: their page, and how their game stands. */
async function browserPlayer(name) {
  const page = await browser.newPage({ viewport: { width: 700, height: 460 } });
  page.on('console', (m) => { if (/\[net\]|desync|error|joins|left|catching|caught/i.test(m.text())) console.log(`  [${name} browser] ${m.text()}`); });
  page.on('pageerror', (e) => console.log(`  [${name} browser] ${e.message}`));
  await page.goto(`${base}play.html?net=${encodeURIComponent(room)}&name=${name}${opts.netcode ? `&netcode=${opts.netcode}` : ''}&core=${opts.core}#campfire`);
  await page.waitForFunction(() => window.game?.hasState && window.game.net, null, { timeout: 180000 });
  if ((opts.core !== '0') !== await page.evaluate(() => !!window.game.core)) throw new Error(`the page is not on the game flow asked for (?core=${opts.core})`);
  const status = () => page.evaluate(() => {
    const n = window.game.net;
    return { me: n?.lock.me, tick: n?.lock.next, rollback: !!n?.rollback, matched: n?.check.matched ?? null, catchUp: n?.catchUp, desync: n?.desync ?? null, error: window.game.error ?? null };
  });
  /** The name the game's state gives seat `p` (net.meta), and its news. */
  const seen = () => page.evaluate(async () => {
    const s = await window.game.getState();
    return { names: (s?.net?.meta ?? []).map((m) => m?.name ?? null), news: s?.news ?? null };
  });
  return { page, status, seen };
}

/** A newcomer's state (which matches the others' by hash) must have heard
 *  their own sit-down: their name in net.meta, and the news (#634, #638). */
async function heardJoin(player, name) {
  const s = await player.seen();
  if (s.names[1] !== name || s.news !== `${name} sat down`) throw new Error(`${name}'s game missed their sit-down: ${JSON.stringify(s)}`);
}

let code = 0;
try {
  await until('Ann starts the room alone', () => ann.go);
  await sleep(2500);
  // Bob drops in.
  const bob = await browserPlayer('Bob');
  const b0 = await bob.status();
  if (b0.me !== 1) throw new Error(`Bob should get seat 1, not ${b0.me}`);
  if (b0.rollback !== (opts.netcode === 'rollback')) throw new Error(`Bob plays ${b0.rollback ? 'rollback' : 'lockstep'}, not ${opts.netcode || 'lockstep'}`);
  await page_keys(bob.page);
  const bobIn = await until('Ann hears Bob join', () => ann.joined[0]);
  const both = await until('both match past the join', async () => {
    const b = await bob.status();
    if (b.desync || b.error || ann.error) throw new Error(`Bob ${JSON.stringify(b)}, Ann ${ann.error}`);
    return b.matched >= bobIn + 120 && ann.synced >= bobIn + 120 && b;
  });
  await heardJoin(bob, 'Bob');
  console.log(`Bob joined on tick ${bobIn} (catching up from 0), in sync with Ann at tick ${both.matched}`);
  // Bob leaves: his page goes away.
  await bob.page.goto('about:blank');
  const bobOut = await until('Ann hears Bob leave', () => ann.left[0]);
  console.log(`Bob left on tick ${bobOut}`);
  // Cy takes the free seat; matching Ann past the leave shows she went on.
  const cy = await browserPlayer('Cy');
  const c0 = await cy.status();
  if (c0.me !== 1) throw new Error(`Cy should get Bob's seat 1, not ${c0.me}`);
  const cyIn = await until('Ann hears Cy join', () => ann.joined[1]);
  const cyOk = await until('Cy and Ann match past the join', async () => {
    const c = await cy.status();
    if (c.desync || c.error || ann.error) throw new Error(`Cy ${JSON.stringify(c)}, Ann ${ann.error}`);
    return c.matched >= cyIn + 120 && ann.synced >= cyIn + 120 && c;
  });
  await heardJoin(cy, 'Cy');
  if (!(cyIn > bobOut)) throw new Error(`Cy joined on ${cyIn}, not after Bob left on ${bobOut}`);
  console.log(`Cy joined on tick ${cyIn} in Bob's seat, in sync with Ann at tick ${cyOk.matched}`);
  mkdirSync(opts.out, { recursive: true });
  await cy.page.screenshot({ path: `${opts.out}/open-seats-browser.png` });
  execFileSync('import', ['-window', 'root', `${opts.out}/open-seats-desktop.png`], { env });
  console.log(`open seats: ok after ${Math.round((Date.now() - began) / 1000)} s (screenshots in ${opts.out})`);
} catch (e) {
  console.log(`open seats: FAIL ${e.message ?? e}`);
  code = 1;
}

/** Hold an arrow key on a page for a moment, so its player moves. */
async function page_keys(page) {
  await page.click('canvas').catch(() => {});
  await page.keyboard.down('ArrowLeft');
  await sleep(600);
  await page.keyboard.up('ArrowLeft');
}

await browser.close().catch(() => {});
for (const c of children) c.kill('SIGTERM');
process.exit(code);
