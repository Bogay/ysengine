// node web/memory.test.mjs: the browser's memory profiler (web/memory.js)
// warns about growth and fills the `memory` section as crates/gay/src/tools/memprof.rs does.
import { MemoryWatch, SAMPLES, WINDOW, size } from './memory.js';

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};
const s = (tick, stateBytes) => ({ tick, stateBytes, heapBytes: 0 });

check('sizes read well', [size(812), size(14 * 1024 + 200), size(1_258_291)], ['812 B', '14.2 KB', '1.2 MB']);

let w = new MemoryWatch();
check('turning on says so once', [w.set(true), w.set(true)], [true, false]);
for (let i = 0; i <= WINDOW; i++) w.push(s(i * 60, 100_000 + i * 20_000));
let g = w.growth();
check('a steady rise is growing', [g.growing, g.ticks, Math.abs(g.perTick - 20_000 / 60) < 1e-9], [true, 600, true]);

w = new MemoryWatch();
for (let i = 0; i <= WINDOW; i++) w.push(s(i * 60, i < 2 ? 10_000 : 500_000));
check('filled up once, then steady: not growing', w.growth().growing, false);
w = new MemoryWatch();
for (let i = 0; i <= WINDOW; i++) w.push(s(i * 60, 100_000 + (i % 2) * 50_000));
check('up and down: not growing', w.growth().growing, false);
w = new MemoryWatch();
w.push(s(0, 1));
w.push(s(60, 10_000_000));
check('too few samples', w.growth(), { perTick: 0, from: 0, to: 0, ticks: 0, growing: false });

w = new MemoryWatch();
for (let i = 0; i < SAMPLES + 10; i++) w.push(s(i, 1));
check('keeps the last 600 samples', w.samples.length, SAMPLES);
w.push(s(5, 3));
check('back in time: the later samples go', [w.last().tick, w.samples.every((x) => x.tick <= 5)], [5, true]);

w = new MemoryWatch();
w.set(true);
for (let i = 0; i < WINDOW; i++) w.push({ tick: i * 60, stateBytes: 100_000 + i * 20_000, heapBytes: 5 });
const largest = [{ path: ['ents'], at: 'ents', bytes: 250_000, share: 0.8, kind: 'vector', items: 3, of: null }];
const m = w.section({
  now: { tick: WINDOW * 60, stateBytes: 300_000, heapBytes: 7_000_000 },
  state: { 'state-bytes': 300_000, 'state-values': { total: 9 }, largest },
  peak: 6_000_000, limit: 1 << 30, rate: 60,
});
check('the section has the desktop keys', Object.keys(m), ['runtime', 'tick', 'state-bytes', 'state-values', 'heap-bytes', 'heap-peak-bytes', 'heap-limit-bytes', 'history-bytes', 'history-states', 'sample-every-ticks', 'samples', 'largest', 'growth']);
check('numbers from the sample taken now', [m.tick, m['state-bytes'], m['heap-bytes'], m['heap-peak-bytes'], m['heap-limit-bytes']], [600, 300_000, 7_000_000, 7_000_000, 1 << 30]);
check('largest parts and counts from the runtime', [m.largest, m['state-values']], [largest, { total: 9 }]);
check('samples as the report writes them', m.samples.at(-1), { tick: 600, 'state-bytes': 300_000, 'heap-bytes': 7_000_000, 'history-bytes': 0 });
check('the growth warning', [m.growth.growing, m.growth['state-bytes-per-second'], /^the state grew from 97\.7 KB to 293\.0 KB over the last 600 ticks/.test(m.growth.warning)], [true, 20_000, true]);
check('no limit is null', w.section({ now: s(700, 1), state: null, peak: 0, limit: 0, rate: 0 })['heap-limit-bytes'], null);

if (failed) { console.log(`${failed} failed`); process.exit(1); }
console.log('all passed');
