// node web/no-renderer.e2e.mjs: the pages draw only with the engine's wgpu
// renderer (WebGPU or WebGL2). It starts web/serve.py on a free port and
// checks, in Playwright's Chromium (run with NODE_PATH=$(npm root -g)), that:
//   - with WebGL and WebGPU turned off (--disable-3d-apis), the player page,
//     the studio and the sketch each show the "can't draw" message in place of
//     the canvas, with the browser's reason under it, and start no game;
//   - in a browser without WebAssembly SIMD, which the engine's module needs, they say it is
//     too old, before they download the module;
//   - with them on, the player page draws pong on wgpu and answers a pick
//     through the renderer (crates/gay-render/src/draw/), with no Canvas 2D left to fall to.
// Needs web/engine/pkg (scripts/build-web.sh).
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
const check = (what, ok, detail = '') => {
  cases++;
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: ${detail}`}`);
};

try {
  for (let i = 0; i < 50; i++) {   // the server is up
    try { if ((await fetch(base)).ok) break; } catch { /* not yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }

  const off = await chromium.launch({ args: ['--disable-3d-apis'] });
  try {
    for (const page of ['play.html#pong', 'edit.html#maze', 'sketch.html']) {
      const p = await off.newPage();
      await p.goto(base + page);
      const box = await p.waitForSelector('.no-renderer', { timeout: 60000 }).catch(() => null);
      const text = box ? await box.innerText() : '';
      check(`${page}: says it can't draw`, /can't draw GAY Engine games/.test(text) && /WebGPU nor WebGL2/.test(text), JSON.stringify(text));
      check(`${page}: gives the browser's reason`, (await p.$$('.no-renderer-detail')).length === 1);
      check(`${page}: no canvas and no game`, await p.evaluate(() => !document.querySelector('canvas#screen') && !window.game?.hasState));
      await p.close();
    }
  } finally {
    await off.close();
  }

  const on = await chromium.launch();
  try {
    for (const page of ['play.html#pong', 'edit.html#maze', 'sketch.html']) {
      const p = await on.newPage();
      let asked = 0;
      p.on('request', (r) => { if (r.url().endsWith('gay_engine_web_bg.wasm')) asked++; });
      // An old browser finds a module with SIMD in it not valid.
      await p.addInitScript(() => { WebAssembly.validate = () => false; });
      await p.goto(base + page);
      const box = await p.waitForSelector('.no-renderer', { timeout: 60000 }).catch(() => null);
      const text = box ? await box.innerText() : '';
      check(`${page}: says the browser is too old`, /too old/.test(text) && /iOS 16\.4/.test(text), JSON.stringify(text));
      check(`${page}: doesn't download the engine for it`, asked === 0, `${asked} requests`);
      await p.close();
    }
    const p = await on.newPage();
    await p.goto(`${base}play.html#pong`);
    await p.waitForFunction(() => window.game?.hasState, null, { timeout: 120000 });
    const backend = await p.evaluate(() => window.game.renderer?.backend);
    check('pong draws on wgpu', backend === 'Gl' || backend === 'BrowserWebGpu', String(backend));
    check('no message', (await p.$$('.no-renderer')).length === 0);
    // A pick answered by the renderer: a point inside the canvas gets a list.
    const picks = await p.evaluate(() => {
      const g = window.game;
      g.picks = [{ pick: [1, 1], tag: 'probe' }];
      const input = {};
      g.answerPicks(input);
      return input.picks;
    });
    check('picks come from the renderer', Array.isArray(picks?.probe), JSON.stringify(picks));
    await p.close();
  } finally {
    await on.close();
  }
} finally {
  server.kill();
}
console.log(`${cases - failed}/${cases} renderer checks passed`);
process.exit(failed ? 1 : 0);
