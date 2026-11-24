// node web/sprite.test.mjs: nine-slice and repeat layout in web/engine.js
// (the Canvas 2D renderer), the same cases as src/draw.rs's tests; blend,
// and the tinted copies Canvas 2D draws tinted sprites with.
import { spriteLayout, spritePieces, blendOp, colorRgba, quantizeTint, TintCache, TINT_LEVELS } from './engine.js';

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

check('no blend', blendOp({ rect: [0, 0, 1, 1] }) === null && blendOp({ blend: null }) === null);
check('blend alpha', blendOp({ blend: 'alpha' }) === 'source-over');
check('blend add is lighter', blendOp({ blend: 'add' }) === 'lighter');
check('bad blend', throws(() => blendOp({ blend: 'multiply' })));

check('rgba from hex', same(colorRgba('#ff000080'), [1, 0, 0, 128 / 255]));
check('rgba from list', same(colorRgba([0.5, 0.25, 1]), [0.5, 0.25, 1, 1]));
check('rgba of junk', colorRgba('nope') === null && colorRgba(null) === null);

check('white needs no tint', quantizeTint([1, 1, 1]) === null && quantizeTint([0.99, 1, 1]) === null);
check('tint levels', TINT_LEVELS === 16 && same(quantizeTint([1, 0.5, 0]), [15, 8, 0]));
check('near colors share a tint', same(quantizeTint([0.51, 0.2, 0.9]), quantizeTint([0.52, 0.21, 0.91])));

// A stand-in canvas that records what is drawn on it.
const fake = (w, h) => {
  const ops = [];
  const ctx = new Proxy({ ops }, {
    get: (t, k) => (k in t ? t[k] : (...a) => ops.push([k, ...a])),
    set: (t, k, v) => { ops.push([k, v]); return true; },
  });
  return { width: w, height: h, ops, getContext: () => ctx };
};
let made = 0;
const tints = new TintCache({ max: 3, pixels: 1000, make: (w, h) => { made++; return fake(w, h); } });
const img = {};
const c1 = tints.get(img, 'a', [0, 0, 10, 10], [15, 0, 0]);
check('tinted copy is the region size', c1.width === 10 && c1.height === 10);
check('multiply then destination-in', same(c1.ops.filter((o) => o[0] === 'globalCompositeOperation').map((o) => o[1]), ['multiply', 'destination-in']));
check('tint fill color', c1.ops.some((o) => o[0] === 'fillStyle' && o[1] === 'rgb(255,0,0)'));
check('cached', tints.get(img, 'a', [0, 0, 10, 10], [15, 0, 0]) === c1 && made === 1);
check('another region is another copy', tints.get(img, 'a', [10, 0, 10, 10], [15, 0, 0]) !== c1 && made === 2);
check('a reloaded image is copied again', tints.get({}, 'a', [0, 0, 10, 10], [15, 0, 0]) !== c1 && made === 3);
tints.get(img, 'b', [0, 0, 1, 1], [0, 0, 0]);
tints.get(img, 'c', [0, 0, 1, 1], [0, 0, 0]);
check('capped by count', tints.map.size === 3);
tints.get(img, 'big', [0, 0, 30, 30], [0, 0, 0]);
check('capped by pixels', tints.used <= 1000 && tints.map.size >= 1);
check('empty region has no copy', tints.get(img, 'a', [0, 0, 0, 5], [0, 0, 0]) === null);
// A frame with more tints than the cache holds would miss on every one.
check('holds every tint of one image', new TintCache().max === TINT_LEVELS ** 3);
tints.clear();
check('cleared', tints.map.size === 0 && tints.used === 0);

console.log(`${cases - failed}/${cases} sprite layout, blend and tint cases pass`);
process.exit(failed ? 1 : 0);
