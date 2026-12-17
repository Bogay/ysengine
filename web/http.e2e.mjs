// node web/http.e2e.mjs: the http effect in a real browser. Needs web/engine/pkg
// (scripts/build-web.sh engine) and Playwright with Chromium (preinstalled in
// cloud sessions; run with NODE_PATH=$(npm root -g)). It starts web/serve.py
// on a free port and scripts/mock-leaderboard.py on 8787 (examples/games/leaderboard's
// server; another origin than the page, so CORS is real), plays a round with
// the keyboard and checks that:
//   - init's GET brings the board in a later input;
//   - the score POSTed with a JSON body (a CORS preflight) gets its rank,
//     and the board comes again with it on top;
//   - a host the game's config doesn't list is refused without a request.
import { spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = fileURLToPath(new URL('..', import.meta.url));

const freePort = (want = 0) => new Promise((ok) => {
  const s = createServer().once('error', () => ok(null)).listen(want, '127.0.0.1', () => {
    const { port } = s.address();
    s.close(() => ok(port));
  });
});
if (!(await freePort(8787))) {
  console.log('port 8787 is taken (a mock-leaderboard already running?): stop it first');
  process.exit(1);
}
const port = await freePort();
const server = spawn('python3', ['web/serve.py', String(port)], { cwd: root, stdio: 'ignore' });
const api = spawn('python3', ['scripts/mock-leaderboard.py', '--port', '8787'], { cwd: root, stdio: 'ignore' });
const base = `http://localhost:${port}/web/`;
const board = 'http://localhost:8787/boards/mash';

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};
const up = async (url) => {
  for (let i = 0; i < 100; i++) {
    try { await fetch(url); return; } catch { /* not yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`${url} never came up`);
};

const browser = await chromium.launch();
try {
  await up(base);
  await up(board);
  await fetch(`${board}/scores`, { method: 'POST', body: JSON.stringify({ name: 'bot', score: 1 }) });
  const p = await browser.newPage();
  const logs = [];
  p.on('console', (m) => logs.push(m.text()));
  await p.goto(`${base}play.html#leaderboard`);
  await p.waitForFunction(() => window.game?.hasState, null, { timeout: 120000 });
  const state = () => p.evaluate(() => window.game.getState());
  const until = async (what, f, secs = 15) => {
    for (let i = 0; i < secs * 10; i++) {
      const s = await state();
      if (f(s)) return s;
      await new Promise((r) => setTimeout(r, 100));
    }
    check(what, await state(), 'something else');
    return null;
  };
  const shown = await until('the board comes', (s) => s.top?.length === 1);
  check('the board', shown?.top, [{ name: 'bot', score: 1 }]);

  await p.click('canvas');
  for (let i = 0; i < 4; i++) { await p.keyboard.press('Space'); await p.waitForTimeout(80); }
  await until('time is up', (s) => s.mode === 'name', 12);
  await p.keyboard.type('ann', { delay: 60 });
  await p.waitForTimeout(200);
  await p.keyboard.press('Enter');
  const placed = await until('the rank comes', (s) => s.rank != null && s.top?.length === 2);
  check('the rank', placed?.rank, 1);
  check('the board again', placed?.top?.map((e) => e.name), ['ann', 'bot']);

  // A host the config doesn't list: refused in the page, nothing sent.
  await p.evaluate(() => window.game.httpEffect({ http: 'get', id: 'top', url: 'https://example.com/' }));
  const refused = await until('a host off the list is refused', (s) => /not in config\(\) http/.test(s.status ?? ''));
  check('refused', refused ? 'refused' : null, 'refused');
  check('the page logged it', logs.some((l) => l.includes('[http] top') && l.includes('example.com is not in config() http')), true);
} finally {
  await browser.close();
  server.kill();
  api.kill();
}
if (failed) {
  console.log(`${failed} failed`);
  process.exit(1);
}
console.log('http e2e passed');
