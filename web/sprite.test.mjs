// node web/sprite.test.mjs: nine-slice and repeat layout in web/engine.js
// (the Canvas 2D renderer), the same cases as src/draw.rs's tests.
import { spriteLayout, spritePieces } from './engine.js';

let failed = 0, cases = 0;
const check = (what, ok) => {
  cases++;
  if (!ok) { failed++; console.log(`FAIL ${what}`); }
};
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
const throws = (f) => { try { f(); return false; } catch { return true; } };
const none = [false, false];

let p = spritePieces([32, 0, 30, 30], [100, 50], [10, 10, 10, 10], false, none, [0, 0]);
check('nine pieces', p.length === 9);
check('corner kept', same(p[0], [[0, 0, 10, 10], [32, 0, 10, 10]]));
check('middle stretched', same(p[4], [[10, 10, 80, 30], [42, 10, 10, 10]]));
check('last corner', same(p[8], [[90, 40, 10, 10], [52, 20, 10, 10]]));
p = spritePieces([32, 0, 30, 30], [100, 50], [10, 10, 10, 10], true, none, [0, 0]);
check('tiled middle', p.length === 10 * 5);
p = spritePieces([0, 0, 30, 30], [10, 30], [10, 0, 10, 0], false, none, [0, 0]);
check('borders scale down', same(p.map((q) => q[0][2]), [5, 5]));
check('borders too big', throws(() => spritePieces([0, 0, 30, 30], [10, 10], [20, 0, 20, 0], false, none, [0, 0])));
check('empty box', spritePieces([0, 0, 30, 30], [0, 10], [10, 10, 10, 10], false, none, [0, 0]).length === 0);

p = spritePieces([0, 0, 16, 8], [40, 8], null, false, [true, false], [4, 0]);
check('repeat with offset', same(p.map((q) => [q[0][0], q[0][2], q[1][0], q[1][2]]), [[0, 12, 4, 12], [12, 16, 0, 16], [28, 12, 0, 12]]));
p = spritePieces([0, 0, 16, 8], [16, 20], null, false, [true, false], [-4, 0]);
check('negative offset wraps', same(p.map((q) => [q[0][0], q[0][2], q[0][3], q[1][0], q[1][2]]), [[0, 4, 20, 12, 4], [4, 12, 20, 0, 12]]));
check('too many repeats', throws(() => spritePieces([0, 0, 1, 1], [1e6, 1], null, false, [true, true], [0, 0])));

check('plain sprite has no layout', spriteLayout({ sprite: 'a' }, { rect: [0, 0, 1, 1] }) === null);
check('atlas slice', same(spriteLayout({ sprite: 'a' }, { slice: [1, 2, 3, 4] }).slice, [1, 2, 3, 4]));
check('command slice wins', same(spriteLayout({ sprite: 'a', slice: [0, 0, 0, 0] }, { slice: [1, 2, 3, 4] }).slice, [0, 0, 0, 0]));
check('repeat x', same(spriteLayout({ sprite: 'a', repeat: 'x' }, null).repeat, [true, false]));
check('bad repeat', throws(() => spriteLayout({ sprite: 'a', repeat: 'z' }, null)));
check('bad slice', throws(() => spriteLayout({ sprite: 'a', slice: [1, 2] }, null)));
check('bad slice-mode', throws(() => spriteLayout({ sprite: 'a', slice: [1, 1, 1, 1], 'slice-mode': 'wrap' }, null)));
check('slice-mode not a string', throws(() => spriteLayout({ sprite: 'a', slice: [1, 1, 1, 1], 'slice-mode': 1 }, null)));

console.log(`${cases - failed}/${cases} sprite layout cases pass`);
process.exit(failed ? 1 : 0);
