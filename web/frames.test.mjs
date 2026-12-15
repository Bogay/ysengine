// node web/frames.test.mjs: the browser's per-tick timing history
// (web/frames.js) gives the same `frames` section as crates/gay/src/tools/frames.rs.
import { FrameHistory, KEEP, pct } from './frames.js';

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

const v = Array.from({ length: 100 }, (_, i) => i + 1);
check('percentiles by nearest rank', [pct(v, 50), pct(v, 95), pct(v, 99), pct([3], 50)], [50, 95, 99, 3]);

const ring = new FrameHistory();
for (let t = 1; t <= KEEP + 10; t++) ring.tick(t, 1, 0.5);
check('keeps the last 600 ticks', [ring.samples.length, ring.samples[0].tick], [KEEP, 11]);
ring.tick(600, 2, 1);
check('a tick run again replaces the ticks after it', [ring.samples.at(-1).tick, ring.samples.at(-1).tickMs], [600, 2]);

const f = new FrameHistory();
for (let t = 1; t <= 100; t++) {
  f.tick(t, t === 40 ? 30 : 1, 0.5);
  f.frame(16.7);
}
f.samples[69].frameMs = 50;
check('spikes: a slow update and a long frame', f.spikes(), [{ tick: 40, why: 'tick' }, { tick: 70, why: 'frame' }]);
const r = f.report();
check('report counts and budget', [r.count, r['budget-ms'], r['first-tick'], r['last-tick']], [100, 16.667, 1, 100]);
check('report summary', r.summary['tick-ms'], { avg: 1.29, p50: 1, p95: 1, p99: 1, max: 30, 'max-tick': 40 });
check('nothing measured is null', r.summary['gpu-ms'], null);
check('spike rows', r.spikes[1], { tick: 70, 'tick-ms': 1, 'ys-ms': 0.5, 'frame-ms': 50, 'gpu-ms': null, why: 'frame' });
check('every tick listed', r.ticks.length, 100);

const slow = new FrameHistory();
for (let t = 1; t <= 60; t++) { slow.tick(t, 1, 0.5); slow.frame(33.3); }
check('a 30 Hz screen is not all spikes', slow.spikes(), []);

if (failed) {
  console.log(`${failed} failed`);
  process.exit(1);
}
