// node web/lobby.e2e.mjs [--runtime libys]: two browser pages meet in a
// relay's lobby (play.html?relay=..., pong's lobby screen) and play.
// Needs target/release/gay-engine (it starts `gay-engine serve`),
// web/engine/pkg (scripts/build-web.sh) and Playwright with Chromium
// (NODE_PATH=$(npm root -g)).
//
// It checks the hand-over from the lobby to the online game when the room's
// `start` and the other player's first inputs reach a page together. That
// happens when the page looks late, for example in a background tab, whose
// timers the browser slows to once a second. The lobby used to drain the
// whole inbox and drop what came after `start`, so the game waited forever
// for the other player's input at tick 4 (the input delay). Here the second
// page holds back its lobby until an input is waiting, so the case comes up
// every run, and WebTransport is off (?wt=0): its datagrams repeat recent
// inputs and would hide a lost one.
import { spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { existsSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = fileURLToPath(new URL('..', import.meta.url));
const bin = `${root}target/release/gay-engine`;
if (!existsSync(bin)) { console.error(`missing ${bin} (cargo build --release)`); process.exit(2); }
const ri = process.argv.indexOf('--runtime');
const runtime = ri > 0 ? `&runtime=${process.argv[ri + 1]}` : '';

const freePort = () => new Promise((ok) => {
  const s = createServer().listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => ok(port)); });
});
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const relayPort = await freePort();
const webPort = await freePort();
const relay = spawn(bin, ['serve', '--port', String(relayPort), '--host', '127.0.0.1'], { cwd: root, stdio: 'ignore' });
const web = spawn('python3', ['web/serve.py', String(webPort)], { cwd: root, stdio: 'ignore' });
const base = `http://localhost:${webPort}/web/`;
for (let i = 0; i < 100; i++) {
  try { if ((await fetch(base)).ok) break; } catch { /* not yet */ }
  await sleep(100);
}

let failed = 0, cases = 0;
const check = (what, ok, detail = '') => {
  cases++;
  if (!ok) { failed++; console.log(`FAIL ${what} ${detail}`); } else console.log(`ok   ${what}`);
};

const browser = await chromium.launch();
try {
  const pages = [];
  for (let i = 0; i < 2; i++) {
    const page = await browser.newPage();
    page.on('pageerror', (e) => console.log(`  [p${i}] ${e.message}`));
    await page.goto(`${base}play.html?wt=0${runtime}&relay=${encodeURIComponent(`ws://127.0.0.1:${relayPort}`)}#pong`);
    await page.waitForFunction(() => window.game?.hasState && window.game.lobby, null, { timeout: 180000 });
    pages.push(page);
  }
  const [first, second] = pages;
  // The second page's lobby looks only once the first page's input is in.
  await second.evaluate(() => {
    const lobby = window.game.lobby;
    const poll = lobby.poll.bind(lobby);
    lobby.poll = () => (lobby.joining && !lobby.joining.client.inbox.some((m) => m.type === 'input') ? null : poll());
  });
  // The lobby effect pong's screen sends for a named room.
  await first.evaluate(() => window.game.lobbyEffect({ lobby: 'join', room: 'lobby-e2e' }));
  await first.waitForFunction(() => window.game.lobby.snapshot().status === 'waiting', null, { timeout: 30000 });
  await second.evaluate(() => window.game.lobbyEffect({ lobby: 'join', room: 'lobby-e2e' }));

  const state = (p) => p.evaluate(() => {
    const n = window.game.net;
    return n ? { tick: n.lock.next, waiting: n.lock.waitingFor(), error: window.game.error ?? null } : { tick: 0, error: window.game.error ?? null };
  });
  const goal = 120;
  let now = [];
  for (let t = Date.now(); Date.now() - t < 60000; await sleep(500)) {
    now = await Promise.all(pages.map(state));
    if (now.every((s) => s.tick >= goal) || now.some((s) => s.error)) break;
  }
  check('both pages started the room online', now.every((s) => s.tick > 0), JSON.stringify(now));
  check(`both pages play past tick ${goal} (no stall at the input delay)`, now.every((s) => s.tick >= goal), JSON.stringify(now));
} finally {
  await browser.close();
  relay.kill();
  web.kill();
}
console.log(`${cases - failed}/${cases} passed`);
process.exit(failed ? 1 : 0);
