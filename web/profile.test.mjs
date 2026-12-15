// node web/profile.test.mjs: the browser's profile files (web/profile.js)
// match what crates/gay/src/tools/profiler.rs writes on the desktop.
import { makeProfile, makeReport, folded, traceJson, preludePlace } from './profile.js';

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

const all = {
  functions: [
    { name: 'update', file: 'ys', line: 12, calls: 2, 'total-ms': 3, 'self-ms': 1 },
    { name: 'hit', file: 'ys', line: 20, calls: 4, 'total-ms': 2, 'self-ms': 2 },
  ],
  stacks: [
    { parent: null, name: 'update', file: 'ys', line: 12, calls: 2, 'total-ms': 3, 'self-ms': 1 },
    { parent: 0, name: 'hit', file: 'ys', line: 20, calls: 4, 'total-ms': 2, 'self-ms': 2 },
  ],
  calls: [[1, 10.5, 0.5], [0, 10, 1.5]],
  spans: [['tick 1', 9.9, 1.7]],
  dropped: 3,
};
const place = (f, l) => (f === 'ys' ? { file: 'main.ys', line: l } : null);
const p = makeProfile(all, place);
p.ticks = 2;

check('rows by self time, placed', p.rows.map((r) => [r.name, r.file, r.line]), [['hit', 'main.ys', 20], ['update', 'main.ys', 12]]);
check('the call tree keeps its parents', p.stacks.map((n) => [n.id, n.parent, n.name]), [[0, null, 'update'], [1, 0, 'hit']]);
check('folded stacks, self time in microseconds', folded(p), 'update main.ys:12 1000\nupdate main.ys:12;hit main.ys:20 2000\n');

const t = traceJson(p, 'Pong');
const slices = t.traceEvents.filter((e) => e.ph === 'X').map((e) => [e.name, e.ts, e.dur]);
check('trace slices from the first, outer first', slices, [['tick 1', 0, 1700], ['update', 100, 1500], ['hit', 600, 500]]);
check('trace says what it dropped', t.otherData['dropped-calls'], 3);

const r = makeReport({ runtime: 'ysc (browser)', profile: p, frames: { count: 0 } });
check('report keys', Object.keys(r), ['version', 'runtime', 'ticks', 'ys-ms', 'frames', 'gpu', 'functions', 'stacks']);
check('report numbers', [r.version, r.ticks, r['ys-ms'], r.gpu], [1, 2, 3, null]);

// Two runtime places on one place in the game's files add up.
const twice = makeProfile({ ...all, stacks: [all.stacks[0], { ...all.stacks[0] }], calls: [] }, () => ({ file: 'main.ys', line: 1 }));
check('paths on one place add up', twice.stacks.map((n) => n.calls), [4]);

// A long take: more calls than a function call may have arguments.
const many = { ...p, calls: Array.from({ length: 500_000 }, (_, i) => [0, 20 + i, 0.001]), spans: [] };
check('a long take makes its trace', traceJson(many, 'Big').traceEvents.length, 500_002);

// Prelude lines name their module, as crates/gay/src/tools/profiler.rs prelude_place does:
// line 1 is `!ys-0`, then 00-a.ys (3 lines), then 10-b.ys (2 lines).
const mods = [['00-a.ys', 3], ['10-b.ys', 2]];
check('prelude lines name their module', [2, 4, 5, 6, 1, 7].map((l) => preludePlace(mods, l)),
  [{ file: 'prelude/00-a.ys', line: 1 }, { file: 'prelude/00-a.ys', line: 3 }, { file: 'prelude/10-b.ys', line: 1 },
   { file: 'prelude/10-b.ys', line: 2 }, null, null]);

if (failed) { console.log(`${failed} failed`); process.exit(1); }
