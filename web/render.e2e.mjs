// node web/render.e2e.mjs: the wgpu renderer on WebGPU against WebGL2.
// Needs web/engine/pkg and web/physics/pkg (scripts/build-web.sh engine physics) and
// Playwright with Chromium (run with NODE_PATH=$(npm root -g)).
// It starts web/serve.py on a free port, opens each game on
// ?renderer=webgpu and on ?renderer=webgl, restarts it paused with seed 1, runs
// two ticks with no input, and checks that:
//   - the WebGPU page really draws on WebGPU (not a quiet WebGL2 fallback);
//   - neither page logs an error, and the frame isn't one flat colour;
//   - the two frames match: the pages draw offscreen (?offscreen) and the
//     pixels are read back from the GPU (renderer.capture / takePixels),
//     since the container's Chromium loses the WebGPU device on the first
//     frame it shows on a canvas, and at most 0.5% of them may differ by more
//     than 8 levels in a channel (rasterisers differ at edges).
// Frames that don't match are written to out/render-e2e/<game>-{webgpu,webgl}.png.
// `--games a,b` checks only those games; `--save` writes every frame there.
// Then it checks falling back to WebGL2 when WebGPU fails (see fallback();
// with --games only if --fallback is given too).
import { spawn } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { skip } from './test-skip.mjs';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = fileURLToPath(new URL('..', import.meta.url));

// Games that need something this test doesn't give them: multiplayer peers
// or a relay (tumble, leaderboard), or that open other games (studio).
const SKIP = new Set(['tumble', 'leaderboard', 'studio']);
// dominoes uses physics, which the browser loads from web/physics/pkg.
if (!(await import('node:fs')).existsSync(`${root}/web/physics/pkg`)) {
  skip('physics-pkg', 'web/physics/pkg is not built (scripts/build-web.sh physics): dominoes');
  SKIP.add('dominoes');
}
const save = process.argv.includes('--save');
const gi = process.argv.indexOf('--games');
const games = gi > 0
  ? process.argv[gi + 1].split(',')
  : (await import('node:fs')).readdirSync(`${root}/examples/games`).filter((g) => !SKIP.has(g) && !g.startsWith('.')).sort();

const freePort = () => new Promise((ok) => {
  const s = createServer().listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => ok(port)); });
});
const port = await freePort();
const server = spawn('python3', ['web/serve.py', String(port)], { cwd: root, stdio: 'ignore' });
const base = `http://localhost:${port}/web/`;

let failed = 0, cases = 0;
const check = (what, ok, why = '') => {
  cases++;
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: ${why}`}`);
};

// Plain --enable-unsafe-webgpu: with the Vulkan flags as well, the
// container's Chromium sometimes finds no adapter at all.
const browser = await chromium.launch({ args: ['--enable-unsafe-webgpu'] });

/** Open `game` on `renderer`; resolves to {backend, frame, errors}. */
async function frameOf(game, renderer) {
  const p = await browser.newPage({ viewport: { width: 1200, height: 900 } });
  // The same place on the desktop on both renderers: Chrome may open each page
  // a little further down and right, and portholes draws what its window covers.
  await p.addInitScript(() => {
    for (const k of ['screenX', 'screenY']) Object.defineProperty(window, k, { get: () => 0 });
  });
  const errors = [];
  p.on('console', (m) => { if (m.type() === 'error' && !/Failed to load resource/.test(m.text())) errors.push(m.text().slice(0, 300)); });
  p.on('pageerror', (e) => errors.push(String(e).slice(0, 300)));
  try {
    await p.goto(`${base}play.html?renderer=${renderer}&res=game&offscreen#${game}`);
    await p.waitForFunction(() => window.game?.hasState || window.game?.error, null, { timeout: 120000 });
    const got = await p.evaluate(async () => {
      const g = window.game;
      if (!g.renderer) return { backend: 'none' };   // can't happen: no renderer, no game
      g.paused = true;
      // The same room on both renderers: a resizable game's size follows its
      // window (play.js fit), and the page's layout around it may differ by a
      // line between runs (231x294 vs 231x307 once), so pin it here.
      if (g.config.resizable) {
        g.layout(1100, 700);
        g.layout = () => {};
      }
      await g.start(1);
      // Two ticks with no input (some games lay out on their first update).
      const rate = g.config['tick-rate'];
      for (let i = 0; i < 2; i++) await g.exclusive(() => g.update(rate > 0 ? 1 / rate : 0));
      // Assets (fonts, sprites) are fetched as the renderer meets them,
      // and each arrival draws again: give them time to land.
      await new Promise((r) => setTimeout(r, 1500));
      g.renderer.capture();
      g.render();
      const px = await g.renderer.takePixels();
      return { backend: g.renderer.backend, error: g.error ?? null, width: px?.width, height: px?.height, data: px ? Array.from(px.data) : null };
    });
    return { ...got, errors, page: p };
  } catch (e) {
    return { failure: String(e).slice(0, 300), errors, page: p };
  }
}

/** Pixels differing by more than 8 levels in any channel. */
function differing(a, b) {
  let n = 0;
  for (let i = 0; i < a.length; i += 4) {
    if (Math.abs(a[i] - b[i]) > 8 || Math.abs(a[i + 1] - b[i + 1]) > 8 || Math.abs(a[i + 2] - b[i + 2]) > 8) n++;
  }
  return n;
}

// Where the differing pixels are, and one of them, so a failure on a
// machine whose pictures can't be fetched still says what differs.
function whereDiffering(a, b, width) {
  let x0 = Infinity, y0 = Infinity, x1 = -1, y1 = -1, first = null;
  for (let i = 0; i < a.length; i += 4) {
    if (Math.abs(a[i] - b[i]) > 8 || Math.abs(a[i + 1] - b[i + 1]) > 8 || Math.abs(a[i + 2] - b[i + 2]) > 8) {
      const x = (i / 4) % width, y = Math.floor(i / 4 / width);
      x0 = Math.min(x0, x); y0 = Math.min(y0, y); x1 = Math.max(x1, x); y1 = Math.max(y1, y);
      first ??= `(${x},${y}) webgpu ${a.slice(i, i + 3).join(',')} webgl ${b.slice(i, i + 3).join(',')}`;
    }
  }
  return `in x ${x0}..${x1}, y ${y0}..${y1}; first ${first}`;
}

const flat = (d) => { for (let i = 4; i < d.length; i += 4) if (d[i] !== d[0] || d[i + 1] !== d[1] || d[i + 2] !== d[2]) return false; return true; };

async function savePng(page, f, file) {
  const url = await page.evaluate(({ width, height, data }) => {
    const c = document.createElement('canvas');
    c.width = width; c.height = height;
    c.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(data), width, height), 0, 0);
    return c.toDataURL('image/png');
  }, { width: f.width, height: f.height, data: f.data });
  mkdirSync(`${root}/out/render-e2e`, { recursive: true });
  writeFileSync(`${root}/out/render-e2e/${file}`, Buffer.from(url.split(',')[1], 'base64'));
}

try {
  for (let i = 0; i < 50; i++) {   // the server is up
    try { if ((await fetch(base)).ok) break; } catch { /* not yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  for (const game of games) {
    const gpu = await frameOf(game, 'webgpu');
    const gl = await frameOf(game, 'webgl');
    try {
      if (gpu.failure || gl.failure) { check(`${game}: opens`, false, gpu.failure ?? gl.failure); continue; }
      if (gpu.backend !== 'BrowserWebGpu') { check(`${game}: draws on WebGPU`, false, `backend is ${gpu.backend}`); continue; }
      check(`${game}: no errors`, !gpu.errors.length && !gl.errors.length && !gpu.error && !gl.error,
        JSON.stringify({ webgpu: gpu.error ?? gpu.errors, webgl: gl.error ?? gl.errors }));
      if (!gpu.data || !gl.data) { check(`${game}: frame read back`, false, 'no pixels'); continue; }
      check(`${game}: frame isn't blank`, !flat(gpu.data), 'one flat colour on WebGPU');
      if (gpu.width !== gl.width || gpu.height !== gl.height) {
        check(`${game}: same size`, false, `${gpu.width}x${gpu.height} vs ${gl.width}x${gl.height}`);
        continue;
      }
      const n = differing(gpu.data, gl.data);
      const share = n / (gpu.width * gpu.height);
      const ok = share <= 0.005;
      check(`${game}: WebGPU matches WebGL2 (${n} of ${gpu.width * gpu.height} pixels differ)`, ok, ok ? '' : `${(share * 100).toFixed(2)}% differ ${whereDiffering(gpu.data, gl.data, gpu.width)}`);
      if (!ok || save) {
        await savePng(gpu.page, gpu, `${game}-webgpu.png`);
        await savePng(gl.page, gl, `${game}-webgl.png`);
      }
    } finally {
      await gpu.page.close();
      await gl.page.close();
    }
  }
  if (gi < 0 || process.argv.includes('--fallback')) await fallback();
} finally {
  await browser.close();
  server.kill();
}

/** The page's "drawing with ..." note and any "the GPU stopped" lines
 *  (play.js logs them to the console) since its last load. */
function notes(p) {
  const lines = p.logged ?? [];
  return {
    drawing: lines.map((l) => /drawing with (.*)/.exec(l)?.[0]).find(Boolean) ?? '',
    stopped: lines.some((l) => /draw: the GPU stopped drawing/.test(l)),
  };
}

/** Falling back from WebGPU. Where showing a WebGPU canvas loses the
 *  device (this container's Chromium), the page must start on WebGL2 and
 *  say why, and a device lost mid-game must be reported and remembered so
 *  a reload uses WebGL2. With a working WebGPU it must just draw. */
async function fallback() {
  const p = await browser.newPage({ viewport: { width: 1200, height: 900 } });
  const errors = [];
  p.on('pageerror', (e) => errors.push(String(e).slice(0, 300)));
  p.on('console', (m) => p.logged.push(m.text()));
  p.on('framenavigated', (f) => { if (f === p.mainFrame()) p.logged = []; });
  p.logged = [];
  try {
    const ready = () => p.waitForFunction(() => window.game?.hasState || window.game?.error, null, { timeout: 120000 });
    const frame = () => p.evaluate(async () => {
      window.game.renderer.capture();
      window.game.render();
      return Array.from((await window.game.renderer.takePixels())?.data ?? []);
    });
    await p.goto(`${base}play.html#pong`);
    await ready();
    const auto = await notes(p);
    const backend = await p.evaluate(() => window.game.renderer?.backend);
    check(`fallback: the page draws (${auto.drawing})`, backend && !flat(await frame()), `backend ${backend}`);
    if (backend === 'BrowserWebGpu') {
      skip('webgpu-lost-device', 'WebGPU works here, so the lost-device checks are left out');
      return;
    }
    check('fallback: the note says why WebGPU isn\'t used', /WebGL2 .*WebGPU: /.test(auto.drawing), auto.drawing);
    // Draw offscreen on WebGPU, then show the canvas: the device goes.
    await p.goto(`${base}play.html?offscreen#pong`);
    await ready();
    await p.evaluate(() => window.game.renderer.setOffscreen(false));
    await p.waitForTimeout(1500);
    check('fallback: a device lost mid-game is reported', (await notes(p)).stopped, (await notes(p)).drawing);
    check('fallback: and remembered for the tab',
      await p.evaluate(() => sessionStorage.getItem('gay-engine-renderer')) === 'webgl', 'nothing in sessionStorage');
    await p.goto(`${base}play.html#pong`);
    await ready();
    const again = await notes(p);
    check(`fallback: a reload draws on WebGL2 (${again.drawing})`,
      /WebGL2 .*lost earlier in this tab/.test(again.drawing) && !flat(await frame()), again.drawing);
    check('fallback: no uncaught page errors', !errors.length, JSON.stringify(errors));
  } finally {
    await p.close();
  }
}
console.log(`${cases - failed} of ${cases} checks passed`);
process.exit(failed ? 1 : 0);
