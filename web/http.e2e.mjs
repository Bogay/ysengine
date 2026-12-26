// node web/http.e2e.mjs: the http effect in a real browser. Needs web/engine/pkg
// (scripts/build-web.sh engine) and Playwright with Chromium (preinstalled in
// cloud sessions; run with NODE_PATH=$(npm root -g)). It starts web/serve.py
// on a free port and the leaderboard app (examples/server/server-leaderboard on
// target/release/gay-server, `cargo build --release -p gay-server`) on 8787, the
// server examples/games/leaderboard talks to: another origin than the page, so
// CORS is real. It plays a round with the keyboard and checks that:
//   - init's GET brings the board in a later input;
//   - the score POSTed with a JSON body (a CORS preflight) gets its rank,
//     and the board comes again with it on top;
//   - a host the game's config doesn't list is refused without a request;
//   - a path as the url reads a file beside the page, and none above its folder.
import { spawn } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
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
  console.log('port 8787 is taken (a leaderboard already running?): stop it first');
  process.exit(1);
}
const serverBin = `${root}target/release/gay-server`;
if (!existsSync(serverBin)) { console.error(`missing ${serverBin} (cargo build --release -p gay-server)`); process.exit(2); }
const port = await freePort();
const server = spawn('python3', ['web/serve.py', String(port)], { cwd: root, stdio: 'ignore' });
// A board that keeps every score, with no key, in a database of its own.
const dbDir = mkdtempSync(join(tmpdir(), 'gay-board-'));
const api = spawn(serverBin, ['run', `${root}examples/server/server-leaderboard`, '--port', '8787', '--host', '127.0.0.1', '--db', join(dbDir, 'board.sqlite'), '--quiet'], {
  cwd: root,
  stdio: 'ignore',
  env: { ...process.env, BOARDS: JSON.stringify({ mash: { max: 1000 } }), SCORE_KEY: '', JWT_KEY: '' },
});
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

// A game that returns the effects the page sends it (input.from-host) and
// keeps the http answers it gets.
const SENDER = `!ys-0
defn config():
  =>: hash-map("title" "sender" "width" 64 "height" 64 "tick-rate" 60 "http" hash-map("hosts" vector("localhost:8787")))
defn init(env):
  =>: hash-map("got" hash-map())
defn update(state in):
  =>: apply(fx assoc(state "got" merge(state.got get(in "http" hash-map()))) get(in "from-host" vector()))
defn view(state):
  =>: vector()
`;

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
  await p.evaluate((text) => window.game.load(text, { keepState: false }), SENDER);
  const send = (fx) => p.evaluate((fx) => { (window.game.pageInbox ??= []).push(fx); }, fx);
  await send({ http: 'get', id: 'top', url: 'https://example.com/' });
  const refused = await until('a host off the list is refused', (s) => /not in config\(\) http/.test(s.got?.top?.error ?? ''));
  check('refused', refused ? 'refused' : null, 'refused');
  check('the page logged it', logs.some((l) => l.includes('[http] top') && l.includes('example.com is not in config() http')), true);

  // A path is a file beside the page: read with no host listed, and only
  // below the page's folder.
  // It carries the page's cookies; a whole address carries none (a cookie of
  // localhost would go to all its ports).
  await p.context().addCookies([{ name: 'visitor', value: 'ann', url: base }]);
  const cookieOf = (url) => p.waitForRequest((r) => r.url() === url, { timeout: 10000 }).then(async (r) => (await r.allHeaders()).cookie ?? 'none', () => null);
  const cookies = Promise.all([cookieOf(`${base}serve.py`), cookieOf(`${board}?limit=1`)]);
  const beside = p.waitForResponse((r) => r.url() === `${base}serve.py`, { timeout: 10000 }).then((r) => r.status(), () => null);
  await send({ http: 'get', id: 'beside', url: 'serve.py' });
  check('a path reads a file beside the page', await beside, 200);
  await send({ http: 'get', id: 'whole', url: `${board}?limit=1` });
  check('the page\'s cookies go with it alone', await cookies, ['visitor=ann', 'none']);
  await send({ http: 'get', id: 'above', url: '../README.md' });
  await p.waitForTimeout(300);
  check('not above the page\'s folder', logs.some((l) => l.includes('[http] above') && l.includes('below the page\'s folder')), true);
} finally {
  await browser.close();
  server.kill();
  // The database is the app's until it has stopped.
  await new Promise((r) => { if (api.exitCode !== null || api.signalCode) r(); else { api.once('exit', r); api.kill(); } });
  rmSync(dbDir, { recursive: true, force: true });
}
if (failed) {
  console.log(`${failed} failed`);
  process.exit(1);
}
console.log('http e2e passed');
