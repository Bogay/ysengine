// node web/profiling.test.mjs: the frame times in the browser come from the
// engine module (web/engine/src/profiling.rs over crates/gay-ys-host's
// frames.rs, which cargo test checks): the bindings engine.js uses answer as
// the desktop's code. The memory profiler and the profile files are the game
// core's (crates/gay-core/src/memprof.rs, profiler.rs; web/core.e2e.mjs opens both).
// Skipped when web/engine/pkg is not built (scripts/build-web.sh).
import { readFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { skip } from './test-skip.mjs';

const pkg = new URL('engine/pkg/', import.meta.url);
if (!existsSync(new URL('gay_engine_web_bg.wasm', pkg))) {
  skip('web-pkg', 'web/engine/pkg is not built (scripts/build-web.sh)');
  process.exit(0);
}
// web/wasm.js fetches the module; node's fetch doesn't read files.
const netFetch = globalThis.fetch;
globalThis.fetch = async (u, init) => {
  const url = new URL(u);
  if (url.protocol !== 'file:') return netFetch(u, init);
  return new Response(await readFile(url));
};
const m = await (await import('./wasm.js')).loadEngine();

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

// The overlay asks for the state at most 4 times a second, and never for the one it has.
const o = new m.FrameHistory();
check('overlay: wants a first state', o.wantsState(1, 0), true);
o.setState('{"a":1}', 1, 0);
check('overlay: not the same tick again, not too soon', [o.wantsState(1, 900), o.wantsState(2, 200), o.wantsState(2, 250)], [false, false, true]);

// Frames: a tick over budget and a long frame are spikes; a tick run again replaces the later ones.
const f = new m.FrameHistory();
f.setRate(60);
for (let t = 1; t <= 100; t++) { f.tick(t, t === 40 ? 30 : 1, 0.5); f.frame(t === 70 ? 50 : 16.7); }
f.gpu(2);
let r = JSON.parse(f.report());
check('frames: count and budget', [r.count, r['budget-ms']], [100, 16.667]);
check('frames: spikes', r.spikes.map((s) => [s.tick, s.why]), [[40, 'tick'], [70, 'frame']]);
check('frames: max tick', [r.summary['tick-ms'].max, r.summary['tick-ms']['max-tick']], [30, 40]);
check('frames: the GPU time goes to the newest tick', r.ticks.at(-1)['gpu-ms'], 2);
f.tick(50, 1, 0.5);
check('frames: a rollback replaces the ticks after it', JSON.parse(f.report())['last-tick'], 50);
f.clear();
check('frames: cleared', JSON.parse(f.report()).count, 0);
f.free();

console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
