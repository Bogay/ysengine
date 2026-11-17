// node web/input.e2e.mjs: quick clicks and key taps in a real browser.
// Needs web/ys.wasm.gz (scripts/get-ys-wasm.sh) and Playwright with
// Chromium (preinstalled in cloud sessions; run with NODE_PATH=$(npm root -g)).
// It starts web/serve.py on a free port and checks that:
//   - the inputs game gets every one of several key taps sent together
//     (four Backspaces delete four letters, not one), and a click sent
//     inside one update drops a ring, and touch pointer events show up in
//     input.touches (small ids, canvas pixels) until the fingers lift;
//   - the scene editor (web/edit.html#maze) selects on mouse.click with no
//     hold, in the entity list and in the view, and on a press and release
//     sent together.
// The editor part takes about a minute while the hosted game opens.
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

const browser = await chromium.launch();
try {
  for (let i = 0; i < 50; i++) {   // the server is up
    try { if ((await fetch(base)).ok) break; } catch { /* not yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  const open = async (page) => {
    const p = await browser.newPage({ viewport: { width: 1400, height: 900 } });
    await p.goto(base + page);
    await p.waitForFunction(() => window.game?.hasState, null, { timeout: 120000 });
    return p;
  };
  const state = (p) => p.evaluate(() => window.game.getState());
  // Send events to the canvas in one go, so they land inside one update.
  const together = (p, events) => p.evaluate((events) => {
    const c = document.querySelector('canvas');
    const r = c.getBoundingClientRect();
    for (const [type, a, b] of events) {
      const e = type.startsWith('key')
        ? new KeyboardEvent(type, { key: a, bubbles: true, cancelable: true })
        : new MouseEvent(type, { clientX: r.left + a, clientY: r.top + b, button: 0, bubbles: true, cancelable: true });
      c.dispatchEvent(e);
    }
  }, events);
  const until = async (p, f, ms = 5000) => {
    const end = Date.now() + ms;
    let s;
    while (Date.now() < end) {
      s = await state(p);
      if (f(s)) return s;
      await p.waitForTimeout(50);
    }
    return s;
  };

  // ---- the inputs game
  {
    const p = await open('play.html#inputs');
    await p.click('canvas');
    await p.waitForTimeout(300);
    const rings = (await state(p)).rings.length;
    await together(p, ['abcd', 'efgh'].flatMap((w) => [...w].flatMap((k) => [['keydown', k], ['keyup', k]])));
    let s = await until(p, (s) => s.line === 'abcdefgh');
    check('inputs: typed text', s.line, 'abcdefgh');
    const bs = [['keydown', 'Backspace'], ['keyup', 'Backspace']];
    await together(p, [...bs, ...bs, ...bs, ...bs]);
    s = await until(p, (s) => s.line === 'abcd');
    check('inputs: four Backspaces sent together delete four letters', s.line, 'abcd');
    await together(p, [['mousedown', 100, 300], ['mouseup', 100, 300]]);
    s = await until(p, (s) => s.rings.length > rings);
    check('inputs: a click inside one update drops a ring', s.rings.length, rings + 1);
    // Two fingers down (touch pointer events with large ids), then up.
    const fingers = (type, pts) => p.evaluate(([type, pts]) => {
      const c = document.querySelector('canvas');
      const r = c.getBoundingClientRect();
      for (const [id, x, y] of pts) {
        c.dispatchEvent(new PointerEvent(type, { pointerId: id, pointerType: 'touch', isPrimary: id === pts[0][0],
          clientX: r.left + x * r.width / 640, clientY: r.top + y * r.height / 400, bubbles: true, cancelable: true }));
      }
    }, [type, pts]);
    const near = (ts) => ts.map((t) => [t.id, Math.round(t.x), Math.round(t.y)]);
    await fingers('pointerdown', [[731, 100, 120], [732, 400, 200]]);
    s = await until(p, (s) => s.touches.length === 2);
    check('inputs: two fingers in input.touches', near(s.touches), [[0, 100, 120], [1, 400, 200]]);
    await fingers('pointermove', [[732, 420, 210]]);
    s = await until(p, (s) => Math.round(s.touches[1]?.x) === 420);
    check('inputs: a finger moves', near(s.touches), [[0, 100, 120], [1, 420, 210]]);
    await fingers('pointerup', [[731, 100, 120]]);
    s = await until(p, (s) => s.touches.length === 1);
    check('inputs: a lifted finger is gone, the other keeps its id', near(s.touches), [[1, 420, 210]]);
    await fingers('pointercancel', [[732, 420, 210]]);
    s = await until(p, (s) => s.touches.length === 0);
    check('inputs: a cancelled finger is gone', s.touches.length, 0);
    await p.close();
  }

  // ---- the editor: clicks with no hold
  {
    const p = await open('edit.html#maze');
    // The middle of each entity list row, from editor/src/30-panels.ys: the
    // toolbar (40) and the scenes panel (184), the panel's title bar (32) and
    // inset (4), the filter field's strip (32), then rows of 27 in file order.
    // Change these if that layout changes.
    const listTop = 40 + 184 + 32 + 4 + 32, rowH = 27;
    const rows = Object.fromEntries(['player', 'ghost', 'gem1', 'gem2']
      .map((name, i) => [name, listTop + i * rowH + 13]));
    // Where maze's entities are in the view.
    const view = { player: [286, 170], ghost: [682, 432], gem1: [903, 170] };
    // The view's picks need the hosted game: wait until a slow click works.
    for (let i = 0; i < 120; i++) {
      await p.mouse.click(...view.ghost, { delay: 100 });
      if ((await until(p, (s) => s.sel === 'ghost', 1000)).sel === 'ghost') break;
    }
    for (const name of ['player', 'gem1', 'ghost', 'gem2']) {
      await p.mouse.click(40, rows[name]);
      check(`editor: mouse.click in the list selects ${name}`, (await until(p, (s) => s.sel === name)).sel, name);
    }
    for (const name of ['player', 'gem1', 'ghost']) {
      await p.mouse.click(...view[name]);
      check(`editor: mouse.click in the view selects ${name}`, (await until(p, (s) => s.sel === name)).sel, name);
    }
    for (const name of ['player', 'gem1']) {
      const [x, y] = view[name];
      await together(p, [['mousemove', x, y], ['mousedown', x, y], ['mouseup', x, y]]);
      check(`editor: a click inside one update selects ${name}`, (await until(p, (s) => s.sel === name)).sel, name);
    }
    check('editor: no drag left over', (await state(p)).drag, null);
    await p.close();
  }
} finally {
  await browser.close();
  server.kill();
}
console.log(`${cases - failed}/${cases} browser input checks passed`);
process.exit(failed ? 1 : 0);
