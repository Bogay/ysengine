// node web/profiling.test.mjs: the profiler's numbers in the browser come
// from the engine module (web/engine/src/profiling.rs over crates/gay-ys-host's
// frames.rs, memory.rs and profile.rs, which cargo test checks): the
// bindings engine.js uses answer as the desktop's code.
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

// Memory: samples, the growth warning and the section's keys.
const w = new m.MemoryWatch();
check('memory: off at first', w.on, false);
check('memory: on from no samples', [w.set(true), w.set(true), w.on], [true, false, true]);
for (let i = 0; i < 10; i++) w.push(i * 60, 100_000 + i * 20_000, 1 << 20);
const state = { 'state-values': { total: 3 }, largest: [{ at: 'enemies', bytes: 9 }] };
const sec = JSON.parse(w.section(600, 300_000, 1 << 20, JSON.stringify(state), 60));
check('memory: the runtime', sec.runtime, 'ysc (browser)');
check('memory: samples, the newest now', [sec.samples.length, sec.tick, sec['state-bytes']], [11, 600, 300_000]);
check('memory: the census', [sec['state-values'].total, sec.largest[0].at], [3, 'enemies']);
check('memory: still growing', sec.growth.growing, true);
check('memory: no history in the browser', [sec['history-bytes'], sec['history-states']], [0, 0]);
w.set(false);
w.free();
check('trace calls kept', m.traceCalls(), 500_000);

// Profile files: places mapped by the page, paths on one place added up.
const all = {
  functions: [
    { name: 'update', file: 'ys', line: 12, calls: 2, 'total-ms': 3, 'self-ms': 1 },
    { name: 'hit', file: 'ys', line: 20, calls: 4, 'total-ms': 2, 'self-ms': 2 },
    { name: 'engine-tick', file: 'ys-eval', line: 1, calls: 2, 'total-ms': 4, 'self-ms': 1 },
  ],
  stacks: [
    { parent: null, name: 'update', file: 'ys', line: 12, calls: 2, 'total-ms': 3, 'self-ms': 1 },
    { parent: 0, name: 'hit', file: 'ys', line: 20, calls: 4, 'total-ms': 2, 'self-ms': 2 },
  ],
  calls: [[1, 10.5, 0.5], [0, 10, 1.5]],
  spans: [['tick 1', 9.9, 1.7]],
  dropped: 3,
};
const place = (file, line) => (file === 'ys' ? { file: 'main.ys', line } : { file: 'engine', line: 0 });
const p = JSON.parse(m.profileFiles(JSON.stringify(all), place, 2, true, 1.5, 'Pong'));
check('profile: rows, most self time first', p.rows.map((x) => [x.name, x.file, x.line]),
  [['hit', 'main.ys', 20], ['engine-tick', 'engine', 0], ['update', 'main.ys', 12]]);
check('profile: report sums', [p.report.version, p.report.runtime, p.report.ticks, p.report['ys-ms']], [1, 'ysc (browser)', 2, 4]);
check('profile: the GPU', p.report.gpu, { 'ms-per-frame': 1.5, timed: true });
check('profile: the call tree', p.report.stacks.map((s) => [s.id, s.parent, s.name]), [[0, null, 'update'], [1, 0, 'hit']]);
check('profile: folded stacks', p.folded, 'update main.ys:12 1000\nupdate main.ys:12;hit main.ys:20 2000\n');
const slices = p.trace.traceEvents.filter((e) => e.ph === 'X').map((e) => [e.name, e.ts, e.dur]);
check('profile: trace slices from the first, outer first', slices, [['tick 1', 0, 1700], ['update', 100, 1500], ['hit', 600, 500]]);
check('profile: dropped calls', p.trace.otherData['dropped-calls'], 3);
const rowsOnly = JSON.parse(m.profileFiles(JSON.stringify({ functions: all.functions }), place, 0, false, undefined, ''));
check('profile: rows alone without a report', [rowsOnly.rows.length, 'report' in rowsOnly], [3, false]);

// The prelude's lines name their module (this module's own prelude list).
const mods = JSON.parse(m.prelude_modules());
check('prelude: line 2 is the first module\'s line 1', m.preludePlace(2), { file: `prelude/${mods[0][0]}`, line: 1 });
check('prelude: the second module', m.preludePlace(mods[0][1] + 2), { file: `prelude/${mods[1][0]}`, line: 1 });
check('prelude: the header is no module\'s', m.preludePlace(1), undefined);

console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
