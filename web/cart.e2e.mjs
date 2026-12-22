// node web/cart.e2e.mjs: a cartridge loaded in the browser (http "as"
// "pack", #844). Needs web/engine/pkg (scripts/build-web.sh engine) and
// Playwright with Chromium (preinstalled in cloud sessions; run with
// NODE_PATH=$(npm root -g)). It starts web/serve.py on a free port and a
// shelf on 8765 (examples/games/cartshell's default server; another origin than the
// page, so CORS is real) holding examples/server/cart-shelf/test/note.gay,
// then plays it in cartshell and checks that:
//   - the shelf comes, and Enter loads the cartridge (checked by the engine's
//     wasm, as on the desktop) and spawns its scene;
//   - its picture is served from the page's memory as pack://note/paper.png;
//   - a cartridge pinned to another hash is refused.
// OUT=<dir> also saves a screenshot of the cartridge playing.
import { spawn } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { createServer as httpServer } from 'node:http';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

// `core`: on play.html?core=1, where the game runs on the game core (web/core-game.js).
const CORE = process.argv.includes('core') ? '?core=1' : '';
const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = fileURLToPath(new URL('..', import.meta.url));
const NOTE = readFileSync(new URL('../examples/server/cart-shelf/test/note.gay', import.meta.url));

const freePort = (want = 0) => new Promise((ok) => {
  const s = createServer().once('error', () => ok(null)).listen(want, '127.0.0.1', () => {
    const { port } = s.address();
    s.close(() => ok(port));
  });
});
if (!(await freePort(8765))) {
  console.log('port 8765 is taken (a shelf already running?): stop it first');
  process.exit(1);
}
const port = await freePort();
const server = spawn('python3', ['web/serve.py', String(port)], { cwd: root, stdio: 'ignore' });
const base = `http://localhost:${port}/web/`;

// The shelf: shelf.json and the .gay, with CORS for the page's origin.
let shelf = { format: 'gay-shelf/1', games: [{ kind: 'assets', name: 'note', title: 'A note', author: 'ann', url: 'note.gay' }] };
const carts = httpServer((req, res) => {
  res.setHeader('access-control-allow-origin', '*');
  if (req.url === '/shelf.json') {
    res.setHeader('content-type', 'application/json');
    res.end(JSON.stringify(shelf));
  } else if (req.url === '/note.gay') {
    res.setHeader('content-type', 'application/octet-stream');
    res.end(NOTE);
  } else {
    res.statusCode = 404;
    res.end('no such file');
  }
}).listen(8765, '127.0.0.1');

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
  const p = await browser.newPage();
  const logs = [];
  p.on('console', (m) => logs.push(m.text()));
  await p.goto(`${base}play.html${CORE}#cartshell`);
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
  const listed = await until('the shelf comes', (s) => s.carts?.length === 1);
  check('the shelf', listed?.carts?.[0]?.name, 'note');

  await p.click('canvas');
  await p.keyboard.press('Enter');
  const playing = await until('the cartridge plays', (s) => s.mode === 'play' || s.status?.startsWith?.('could not'));
  check('playing', [playing?.mode, playing?.status ?? null], ['play', null]);
  check('its info', playing?.cart?.pack, 'note');
  const mounted = await p.evaluate(() => {
    const m = window.game.runtimePacks.get('note');
    return m && { hash: m.hash, files: [...m.urls.keys()], url: window.game.assetUrl('pack://note/paper.png').protocol };
  });
  check('mounted', [mounted?.files, mounted?.url], [['paper.png'], 'blob:']);
  check('its hash', mounted?.hash?.startsWith('sha256-'), true);
  // The renderer asked for the picture and got it from the page's memory.
  await p.waitForTimeout(800);
  check('no draw problems', logs.filter((l) => l.includes('draw:') || l.includes('missing')), []);
  if (process.env.OUT) await p.screenshot({ path: `${process.env.OUT}/cart-browser.png` });

  // Pinned to another hash: refused, and the shell says why.
  await p.keyboard.press('Escape');
  await until('back on the shelf', (s) => s.mode === 'shelf');
  shelf = { format: 'gay-shelf/1', games: [{ kind: 'assets', name: 'note', url: 'note.gay', hash: 'sha256-AAAA' }] };
  await p.keyboard.press('r');
  await until('the shelf again', (s) => s.carts?.[0]?.hash === 'sha256-AAAA');
  await p.keyboard.press('Enter');
  const refused = await until('a pinned cartridge is refused', (s) => s.status?.startsWith?.('could not'));
  check('refused', refused?.status?.includes('its hash is'), true);
} finally {
  await browser.close();
  carts.close();
  server.kill();
}
if (failed) {
  console.log(`${failed} failed`);
  process.exit(1);
}
console.log('cart e2e passed');
