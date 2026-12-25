// node web/limits.e2e.mjs: ysc's limits hold in Chromium. It starts
// web/serve.py on a free port and checks, in Playwright's Chromium
// (NODE_PATH=$(npm root -g)):
//   - recursion far too deep stops with ysc's catchable "stack overflow"
//     (STACK_BUDGET) before the page's ~1 MB native stack runs out, and the
//     page runs on (a call's frames grew once, in #709, and this crashed the
//     page near 1,000 deep instead);
//   - an allocation past the memory limit stops the call, and the page runs on;
//   - a frame of 1,500 canvases on WebGL2 holds little memory: wgpu kept what
//     each pass submitted until the frame was over (a WebGL fence can't signal
//     inside a task), 117 MB here and over 1 GB in a street of game booths,
//     until web/engine/src/render.rs asked for fences that finish at once.
// Needs web/engine/pkg (scripts/build-web.sh).
import { spawn } from 'node:child_process';
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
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

let failed = 0;
const check = (what, ok, detail = '') => {
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: ${detail}`}`);
};

const F = 'defn f(n): (if (zero? n) 0 (inc (f (dec n))))\n';
// A vector of fresh strings, far past 64 MB.
const GROW = '=>: (loop [v [] n 0] (if (< n 50000000) (recur (conj v (str "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" n)) (inc n)) (count v)))';

// Each canvas changes every tick, so every frame draws all of them again.
const CANVASES = `${root}examples/games/zzl-canvases`;
const CANVASES_PEAK_MB = 48;
mkdirSync(CANVASES, { recursive: true });
writeFileSync(`${CANVASES}/main.ys`, `!ys-0

defn init(env):
  hash-map("t" 0)

defn update(s in):
  assoc(s "t" (s.t + 1))

defn pane(t i):
  hash-map("canvas" str("c" i) "size" vector(16 16)
           "draw" vector(hash-map("rect" vector(0 0 (1 + mod((t + i) 12)) 8) "color" "#fff")))

defn view(s):
  mapv(\\(pane(s.t _)) range(1500))
`);

try {
  for (let i = 0; i < 50; i++) {   // the server is up
    try { if ((await fetch(base)).ok) break; } catch { /* not yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  const browser = await chromium.launch();
  try {
    const p = await browser.newPage();
    await p.goto(`${base}play.html#pong`);
    await p.waitForFunction(() => window.game?.hasState, null, { timeout: 120000 });
    const run = (src, mb) => p.evaluate(async ([src, mb]) => {
      const ys = window.game.ys;
      if (mb) await ys.setMemoryLimit(mb);
      try {
        return await ys.eval(src);
      } finally {
        if (mb) await ys.setMemoryLimit(0);
      }
    }, [src, mb]);
    check(`1,000 deep runs`, (await run(`${F}=>: f(1000)`)).data === 1000);
    let r = await run(`${F}=>: f(5000)`);
    check(`5,000 deep is a stack overflow`, /^ys:\S+ stack overflow: calls nested too deeply/.test(r.error ?? ''), JSON.stringify(r));
    r = await run(`${F}=>: (try (f 5000) (catch Exception e (str "caught " (ex-message e))))`);
    check(`try catches it`, /^caught stack overflow/.test(r.data ?? ''), JSON.stringify(r));
    r = await run(GROW, 64);
    check(`past the memory limit it stops`, /memory went over its limit of 64 MB/.test(r.error ?? ''), JSON.stringify(r));
    r = await run(`${F}=>: f(100)`);
    check(`the page runs on`, r.data === 100, JSON.stringify(r));
    await p.close();

    // Without WebGPU flags the page draws on WebGL2.
    const c = await browser.newPage();
    await c.goto(`${base}play.html#zzl-canvases`);
    await c.waitForFunction(() => window.game?.hasState, null, { timeout: 120000 });
    await c.evaluate(() => window.game.ys.memory({ resetPeak: true }));
    const from = await c.evaluate(() => window.game.tick);
    await c.waitForFunction((t) => window.game.tick > t + 3 || window.game.error, from, { timeout: 120000 });
    const m = await c.evaluate(async () => ({ ...(await window.game.ys.memory()), error: String(window.game.error ?? '') }));
    check(`1,500 canvases a frame on WebGL2 stay under ${CANVASES_PEAK_MB} MB`, !m.error && m.peak > 0 && m.peak < CANVASES_PEAK_MB * 2 ** 20, JSON.stringify(m));
    await c.close();
  } finally {
    await browser.close();
  }
} finally {
  server.kill();
  rmSync(CANVASES, { recursive: true, force: true });
}
console.log(failed ? `${failed} failed` : 'all ok');
process.exit(failed ? 1 : 0);
