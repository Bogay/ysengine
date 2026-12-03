// node web/input.e2e.mjs: quick clicks and key taps in a real browser.
// Needs web/ys.wasm.gz (scripts/get-libys.sh --wasm) and Playwright with
// Chromium (preinstalled in cloud sessions; run with NODE_PATH=$(npm root -g)).
// It starts web/serve.py on a free port and checks that:
//   - the inputs game gets every one of several key taps sent together
//     (four Backspaces delete four letters, not one), and a click sent
//     inside one update drops a ring, and touch pointer events show up in
//     input.touches (small ids, canvas pixels) until the fingers lift, and
//     a key and a button held when focus leaves the canvas let go, and so
//     does a button let go outside the canvas;
//   - on a phone-sized page with real touch events, the inputs game's
//     on-screen stick moves the dot and a tap on Drop drops one ring (the
//     browser's emulated click on the button drops none);
//   - IME: composition events on the hidden textarea a focused ui-text-field brings reach the
//     game as input.preedit and input.text, and typing still works;
//   - the scene editor (web/edit.html#maze) selects on mouse.click with no
//     hold, in the entity list and in the view, and on a press and release
//     sent together.
// The editor part takes about a minute while the hosted game opens.
// `--runtime ysc` runs the pages on the engine's own YS runtime (web/ysc.js;
// needs web/engine/pkg from scripts/build-web.sh) instead of ys.wasm.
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
const ri = process.argv.indexOf('--runtime');
const runtime = ri > 0 ? process.argv[ri + 1] : null;
// page.html#x -> page.html?runtime=R#x
const url = (page) => base + (runtime ? page.replace(/^([^#]*)/, `$1?runtime=${runtime}`) : page);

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
    await p.goto(url(page));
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

  // ---- IME: composition events reach a focused ui-text-field (widgets game)
  {
    const p = await open('play.html#widgets');
    const ime = () => p.evaluate(() => {
      const t = document.querySelector('textarea');
      return t && getComputedStyle(t).display !== 'none' && document.activeElement === t;
    });
    // Find the name field (row 3) by clicking down the page until the IME is on.
    const r = await p.evaluate(() => { const b = document.querySelector('canvas').getBoundingClientRect(); return { x: b.left, y: b.top, w: b.width, h: b.height }; });
    let on = false;
    for (let y = 150; y < 300 && !on; y += 8) {
      await p.mouse.click(r.x + 300 * r.w / 640, r.y + y * r.h / 400);
      await p.waitForTimeout(150);
      on = await ime();
    }
    check('ime: a focused text field focuses the hidden textarea', on, true);
    const box = await p.evaluate(() => { const t = document.querySelector('textarea').getBoundingClientRect(); return [t.left, t.top]; });
    check('ime: the textarea is placed at the field (inside the canvas)', box[0] >= r.x && box[0] <= r.x + r.w && box[1] >= r.y && box[1] <= r.y + r.h, true);
    const name0 = (await state(p)).name;
    const comp = (type, data) => p.evaluate(([type, data]) => {
      document.querySelector('textarea').dispatchEvent(new CompositionEvent(type, { data, bubbles: true }));
    }, [type, data]);
    await comp('compositionstart', '');
    await comp('compositionupdate', 'ni');
    await p.waitForTimeout(300);
    check('ime: composing is not typed yet', (await state(p)).name, name0);
    await comp('compositionupdate', '\u4f60');
    await comp('compositionend', '\u4f60\u597d');
    let s = await until(p, (s) => s.name === name0 + '\u4f60\u597d');
    check('ime: the committed text is typed into the field', s.name, name0 + '\u4f60\u597d');
    // Normal typing still works, once per key.
    await p.keyboard.type('ab');
    s = await until(p, (s) => s.name === name0 + '\u4f60\u597dab');
    check('ime: typing keeps working without doubling', s.name, name0 + '\u4f60\u597dab');
    await p.keyboard.press('Backspace');
    s = await until(p, (s) => s.name === name0 + '\u4f60\u597da');
    check('ime: Backspace reaches the field', s.name, name0 + '\u4f60\u597da');
    // Clicking elsewhere ends the focus: the IME is off and the canvas has the keys again.
    await p.mouse.click(r.x + 20, r.y + 20);
    await p.waitForTimeout(300);
    check('ime: off when the field loses the focus', await ime(), false);
    check('ime: the canvas has the focus again', await p.evaluate(() => document.activeElement === document.querySelector('canvas')), true);
    await p.close();
  }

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
    // Focus leaves the canvas with a key and a button held: both let go
    // (the keyup and mouseup go elsewhere).
    await p.click('canvas', { position: { x: 300, y: 120 } });
    await p.keyboard.down('ArrowRight');
    await p.mouse.move(400, 200);
    await p.mouse.down({ button: 'right' });
    s = await until(p, (s) => s.held.includes('right') && s.held.includes('mouse-right'));
    check('inputs: right and mouse-right held', s.held, 'mouse-right right');
    await p.evaluate(() => { const t = document.createElement('input'); document.body.append(t); t.focus(); });
    s = await until(p, (s) => s.held === '');
    check('inputs: focus loss releases them', s.held, '');
    await p.keyboard.up('ArrowRight');
    await p.mouse.up({ button: 'right' });
    // A drag let go outside the canvas: the mouseup goes to the page.
    await together(p, [['mousedown', 300, 120]]);
    s = await until(p, (s) => s.held.includes('mouse-left'));
    check('inputs: mouse-left held', s.held, 'mouse-left');
    await p.evaluate(() => document.body.dispatchEvent(new MouseEvent('mouseup', { button: 0, bubbles: true })));
    s = await until(p, (s) => s.held === '');
    check('inputs: let go outside the canvas', s.held, '');
    await p.close();
  }

  // ---- the inputs game on a phone: on-screen touch controls
  {
    // A phone held sideways, with real touch events (CDP), so the browser's
    // own mouse emulation clicks on a tap as it does on a phone.
    const ctx = await browser.newContext({ viewport: { width: 844, height: 390 }, hasTouch: true, isMobile: true });
    const p = await ctx.newPage();
    await p.goto(url('play.html#inputs'));
    await p.waitForFunction(() => window.game?.hasState, null, { timeout: 120000 });
    const cdp = await ctx.newCDPSession(p);
    const r = await p.evaluate(() => { const b = document.querySelector('canvas').getBoundingClientRect(); return [b.left, b.top, b.width, b.height]; });
    const at = ([x, y], id = 0) => ({ x: r[0] + x * r[2] / 640, y: r[1] + y * r[3] / 400, id });
    const touch = (type, pts) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints: pts });
    let s = await state(p);
    check('phone: no touch controls before a touch', s.act?.touch?.seen ?? false, false);
    const start = s;
    // The stick (input.yaml: 90 px in from the left, 180 up from the bottom).
    await touch('touchStart', [at([90, 220])]);
    await p.waitForTimeout(100);
    await touch('touchMove', [at([140, 220])]);
    s = await until(p, (s) => s.x > start.x + 20);
    check('phone: the stick moves the dot right', s.x > start.x + 20 && Math.round(s.y) === Math.round(start.y), true);
    check('phone: the stick holds its keys', s.held.includes('touch-move-right'), true);
    check('phone: the controls show after a touch', s.act.touch.seen, true);
    await touch('touchEnd', []);
    s = await until(p, (s) => !s.held.includes('touch-move'));
    const x = s.x;
    await p.waitForTimeout(300);
    check('phone: letting go stops the dot', (await state(p)).x, x);
    // A tap on Drop drops one ring at the dot, and the browser's emulated
    // click there drops none.
    const rings = s.rings.length;
    await touch('touchStart', [at([576, 220])]);
    await touch('touchEnd', []);
    s = await until(p, (s) => s.rings.length > rings);
    await p.waitForTimeout(500);
    s = await state(p);
    check('phone: a tap on Drop drops one ring at the dot', s.rings.slice(rings).map((g) => [Math.round(g.x), Math.round(g.y)]), [[Math.round(s.x), Math.round(s.y)]]);
    await touch('touchStart', [at([135, 200])]);
    await touch('touchStart', [at([135, 200]), at([578, 222], 1)]);
    await p.waitForTimeout(300);
    await p.screenshot({ path: 'out/phone-inputs.png' }).catch(() => {});
    await touch('touchEnd', []);
    await ctx.close();
  }

  // ---- the editor: clicks with no hold
  {
    const p = await open('edit.html#maze');
    // The middle of each entity list row, from editor/src/30-panels.ys: the
    // toolbar (40) and the scenes panel (184), the panel's title bar (32) and
    // inset (4), the filter field's strip (32), then rows of 27 in file order.
    // Change these if that layout changes.
    const listTop = 40 + 184 + 32 + 4 + 32, rowH = 27;
    const rows = Object.fromEntries(['player', 'ghost', 'ghost2', 'gem1', 'gem2']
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
