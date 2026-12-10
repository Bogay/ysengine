// node web/panels.test.mjs: the studio's bottom panel helpers (web/panels.js).
import { placesIn, profileRows } from './panels.js';

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

const has = (p) => ['main.ys', 'src/10-a.ys', 'scenes/level.yaml'].includes(p);
check('a place in an error', placesIn('update(): main.ys:12:3: Unable to resolve symbol nope', has),
  [{ from: 10, to: 22, path: 'main.ys', line: 12, col: 3 }]);
check('a line without a column, in a folder', placesIn('at src/10-a.ys:7 and scenes/level.yaml:3', has).map((p) => [p.path, p.line, p.col]),
  [['src/10-a.ys', 7, 1], ['scenes/level.yaml', 3, 1]]);
check('files the project has not are left alone', placesIn('prelude/00-core.ys:70 engine.ys:3', has), []);
check('profile rows: slowest self time first', profileRows({ functions: [{ name: 'a', 'self-ms': 1 }, { name: 'b', 'self-ms': 3 }] }).map((r) => r.name), ['b', 'a']);
check('no report, no rows', profileRows(null), []);

console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
