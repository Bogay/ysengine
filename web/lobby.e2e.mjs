// node web/lobby.e2e.mjs: two browser pages meet in a
// relay's lobby (play.html?relay=..., pong's lobby screen) and play, and a
// third finds their game in the lobby and watches it (#485).
// Needs target/release/gay and target/release/gay-server (it starts
// examples/server/relay, web/relay.mjs; --relay ws://HOST:PORT uses a relay
// already running instead),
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
import { relayArgs, relayBin } from './relay.mjs';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = fileURLToPath(new URL('..', import.meta.url));
const bin = `${root}target/release/gay`;
if (!existsSync(bin)) { console.error(`missing ${bin} (cargo build --release)`); process.exit(2); }
if (!existsSync(relayBin)) { console.error(`missing ${relayBin} (cargo build --release -p gay-server)`); process.exit(2); }

const freePort = () => new Promise((ok) => {
  const s = createServer().listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => ok(port)); });
});
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
// `old`: the pages run on engine.js's own game flow (play.html?core=0).
const old = process.argv.includes('old');
const core = old ? '&core=0' : '';
const at = process.argv.indexOf('--relay');
const given = at > 0 ? process.argv[at + 1].replace(/\/$/, '') : '';
const relayPort = await freePort();
const webPort = await freePort();
const relayUrl = given || `ws://127.0.0.1:${relayPort}`;
const relay = given ? null : spawn(relayBin, relayArgs(relayPort), { cwd: root, stdio: 'ignore' });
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
    await page.goto(`${base}play.html?wt=0${core}&relay=${encodeURIComponent(relayUrl)}#pong`);
    await page.waitForFunction(() => window.game?.hasState && window.game.lobby, null, { timeout: 180000 });
    // A game that waits draws nothing, so the next page has the software GPU to itself: on a
    // slow runner one that starts beside running games may wait for minutes to get a renderer.
    await page.evaluate(() => { window.game.paused = true; });
    pages.push(page);
  }
  // The third page (the spectator, below) loads now, while nothing plays: on a
  // slow runner a page that starts loading beside two running games may not
  // get the engine going in time. Its waits poll on a timer, since headless
  // Chromium may run no animation frames for it (the default polling).
  const fan = await browser.newPage();
  fan.on('pageerror', (e) => console.log(`  [fan] ${e.message}`));
  await fan.goto(`${base}play.html?wt=0${core}&relay=${encodeURIComponent(relayUrl)}#pong`);
  await fan.waitForFunction(() => window.game?.hasState && window.game.lobby, null, { timeout: 180000, polling: 250 })
    .catch(async (e) => {
      const seen = await fan.evaluate(() => ({ game: !!window.game, state: !!window.game?.hasState, lobby: !!window.game?.lobby,
        status: document.querySelector('#status')?.textContent })).catch((x) => String(x));
      throw new Error(`the spectator page didn't start: ${JSON.stringify(seen)} (${e.message})`);
    });
  const [first, second] = pages;
  for (const page of pages) await page.evaluate(() => { window.game.paused = false; });
  if (!old) check('the pages run on the game core', (await Promise.all([first, second, fan].map((p) => p.evaluate(() => !!window.game.core)))).every(Boolean));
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
  if (!old) {
    const ticks = await Promise.all(pages.map((p) => p.evaluate(() => window.game.core.tick())));
    check('the core ran the room\'s ticks', ticks.every((t) => t >= goal - 10), JSON.stringify(ticks));
  }
  check(`both pages play past tick ${goal} (no stall at the input delay)`, now.every((s) => s.tick >= goal), JSON.stringify(now));

  // A third page finds the room that plays in the lobby (asking for rooms
  // to watch), watches it, and goes back to the lobby with Escape.
  const listed = await fan.evaluate(async () => {
    for (let i = 0; i < 100; i++) {
      window.game.lobbyEffect({ lobby: 'list', watch: true });
      await new Promise((r) => setTimeout(r, 200));
      const room = (window.game.lobby.snapshot().rooms ?? []).find((r) => r.room === 'lobby-e2e');
      if (room) return room;
    }
    return null;
  });
  check('a room that plays is listed to watch', listed?.full === true && listed?.started === true, JSON.stringify(listed));
  await fan.evaluate(() => window.game.lobbyEffect({ lobby: 'watch', room: 'lobby-e2e' }));
  await fan.waitForFunction(() => window.game.net?.watching, null, { timeout: 30000, polling: 250 }).catch(() => {});
  const target = (await state(first)).tick + 120;
  let w = null;
  for (let t = Date.now(); Date.now() - t < 60000; await sleep(500)) {
    w = await fan.evaluate(() => ({ watching: !!window.game.net?.watching, matched: window.game.net?.check.matched ?? null, desync: window.game.net?.desync ?? null, error: window.game.error ?? null }));
    if (w.matched >= target || w.desync || w.error) break;
  }
  check('the spectator matches the players', w?.watching && w.matched >= target && !w.desync, JSON.stringify(w));
  await fan.click('canvas').catch(() => {});
  await fan.keyboard.press('Escape');
  const back = await fan.waitForFunction(() => !window.game.net && window.game.lobby?.notice === 'you stopped watching', null, { timeout: 20000, polling: 250 }).then(() => true, () => false);
  check('Escape takes the spectator back to the lobby', back);
  const players = await Promise.all(pages.map(state));
  check('the players play on', players.every((s) => s.tick > target && !s.error), JSON.stringify(players));
} finally {
  await browser.close();
  relay?.kill();
  web.kill();
}
console.log(`${cases - failed}/${cases} passed`);
process.exit(failed ? 1 : 0);
