// node web/limits.e2e.mjs: ysc's limits hold in Chromium. It starts
// web/serve.py on a free port and checks, in Playwright's Chromium
// (NODE_PATH=$(npm root -g)):
//   - recursion far too deep stops with ysc's catchable "stack overflow"
//     (STACK_BUDGET) before the page's ~1 MB native stack runs out, and the
//     page runs on (a call's frames grew once, in #709, and this crashed the
//     page near 1,000 deep instead);
//   - an allocation past the memory limit stops the call, and the page runs on.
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

let failed = 0;
const check = (what, ok, detail = '') => {
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: ${detail}`}`);
};

const F = 'defn f(n): (if (zero? n) 0 (inc (f (dec n))))\n';
// A vector of fresh strings, far past 64 MB.
const GROW = '=>: (loop [v [] n 0] (if (< n 50000000) (recur (conj v (str "xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx" n)) (inc n)) (count v)))';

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
  } finally {
    await browser.close();
  }
} finally {
  server.kill();
}
console.log(failed ? `${failed} failed` : 'all ok');
process.exit(failed ? 1 : 0);
