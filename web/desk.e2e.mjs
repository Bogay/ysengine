// node web/desk.e2e.mjs: a game's other windows in a real browser
// (web/desk.js). Needs web/engine/pkg (scripts/build-web.sh) and Playwright
// with Chromium (preinstalled in cloud sessions; run with NODE_PATH=$(npm root -g)).
// It starts web/serve.py on a free port and plays examples/games/portholes, which opens
// two windows on its first update, and checks that:
//   - with ?windows=desk they are frames on the page, showing their canvases;
//     dragging a frame's title bar moves it, and its xy in the input follows;
//     the mouse over a frame is input.mouse.window, in its canvas's pixels;
//     its close button closes it and the next update hears window-closed;
//   - with ?windows=popup they are popups (headless Chromium lets a page open
//     them without a click) with the canvases' pixels, and a popup the player
//     closes is gone from the windows.
import { spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = fileURLToPath(new URL('..', import.meta.url));

const freePort = () => new Promise((ok) => {
  const s = createServer().listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => ok(port)); });
});
const port = await freePort();
const server = spawn('python3', ['web/serve.py', String(port)], { cwd: root, stdio: 'ignore' });
const base = `http://localhost:${port}/web/`;

let failed = 0, cases = 0;
const check = (what, got, want) => {
  cases++;
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};
const until = async (f, ms = 5000) => {
  const end = Date.now() + ms;
  let v;
  while (Date.now() < end) {
    v = await f();
    if (v) return v;
    await new Promise((r) => setTimeout(r, 50));
  }
  return v;
};

// Every update's input, kept by the page: the game's own view of the windows.
const watchInput = () => {
  const g = window.game;
  const take = g.takeInput.bind(g);
  window.inputs = [];
  g.takeInput = (dt) => { const i = take(dt); window.inputs.push(JSON.parse(JSON.stringify(i))); return i; };
};
// Pixels a canvas shows that are not the game's background.
const lit = (c) => {
  const x = c?.getContext('2d');
  if (!x || !c.width) return 0;
  const d = x.getImageData(0, 0, c.width, c.height).data;
  let n = 0;
  for (let i = 0; i < d.length; i += 4) if (d[i + 3] === 255 && d[i + 2] >= 20) n++;
  return n;
};

const browser = await chromium.launch();
try {
  for (let i = 0; i < 50; i++) {   // the server is up
    try { if ((await fetch(base)).ok) break; } catch { /* not yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }

  // ---- the desk: frames on the page
  {
    const p = await browser.newPage({ viewport: { width: 1400, height: 900 } });
    await p.goto(`${base}play.html?windows=desk#portholes`);
    await p.waitForFunction(() => window.game?.hasState, null, { timeout: 120000 });
    await p.evaluate(watchInput);
    const ids = await until(() => p.evaluate(() => {
      const f = [...document.querySelectorAll('.gay-window')].map((x) => x.dataset.window);
      return f.length === 2 && f;
    }));
    check('desk: two frames', ids, ['left', 'right']);
    const shows = await until(() => p.evaluate((lit) => {
      const n = [...document.querySelectorAll('.gay-window canvas')].map((c) => c.width && new Function('c', `return (${lit})(c)`)(c));
      return n.every((k) => k > 0) && n.length;
    }, lit.toString()));
    check('desk: frames show their canvases', shows, 2);
    const last = () => p.evaluate(() => window.inputs.at(-1));
    const before = (await last()).windows.left.xy;
    const bar = await p.locator('.gay-window[data-window=left] .gay-window-bar').boundingBox();
    await p.mouse.move(bar.x + bar.width / 2, bar.y + 10);
    await p.mouse.down();
    await p.mouse.move(bar.x + bar.width / 2 + 30, bar.y + 10 + 20, { steps: 4 });
    await p.mouse.up();
    // The drag's last step, not an input sent mid-drag (a busy runner sends one between steps).
    let moved = before;
    await until(async () => {
      moved = (await last()).windows.left.xy;
      return moved[0] - before[0] === 30 && moved[1] - before[1] === 20;
    });
    check('desk: a dragged frame moves in the input', [moved[0] - before[0], moved[1] - before[1]], [30, 20]);
    const view = await p.locator('.gay-window[data-window=right] canvas').boundingBox();
    await p.mouse.move(view.x + 40 * 360 / view.width, view.y + 30 * 260 / view.height);
    const m = await until(async () => { const i = await last(); return i.mouse.window === 'right' && i.mouse; });
    check('desk: the mouse over a frame', [m.window, Math.round(m.x), Math.round(m.y)], ['right', 40, 30]);
    await p.locator('.gay-window[data-window=right] button').click();
    const closed = await until(() => p.evaluate(() => window.inputs.find((i) => i['window-closed'])?.['window-closed']));
    check('desk: closing a frame', closed, ['right']);
    check('desk: the closed frame is gone', await p.evaluate(() => Object.keys(window.inputs.at(-1).windows)), ['main', 'left']);
    await p.close();
  }

  // ---- popups
  {
    const ctx = await browser.newContext({ viewport: { width: 800, height: 600 } });
    const p = await ctx.newPage();
    const pops = [];
    ctx.on('page', (q) => pops.push(q));
    await p.goto(`${base}play.html?windows=popup#portholes`);
    await p.waitForFunction(() => window.game?.hasState, null, { timeout: 120000 });
    await until(() => pops.length === 2);
    check('popup: two popups', await Promise.all(pops.map((q) => q.title())), ['Portholes, left', 'Portholes, right']);
    const shows = await until(async () => {
      const n = await Promise.all(pops.map((q) => q.evaluate((lit) => {
        const c = document.querySelector('canvas');
        return c.width && new Function('c', `return (${lit})(c)`)(c);
      }, lit.toString())));
      return n.every((k) => k > 0) && n.length;
    });
    check('popup: popups show their canvases', shows, 2);
    await pops[1].close();
    const left = await until(() => p.evaluate(() => [...window.game.desk.windows.keys()].join() === 'left' && 'left'));
    check('popup: a closed popup is gone', left, 'left');
    await ctx.close();
  }
} finally {
  await browser.close();
  server.kill();
}
console.log(`${cases - failed}/${cases} window checks passed`);
process.exit(failed ? 1 : 0);
