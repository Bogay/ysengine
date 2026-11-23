// The browser's copies of src/draw.rs's polygon fill, thick lines and their
// picking: `node web/shapes.test.mjs`.
import assert from 'node:assert/strict';
import { triangulate, polylinePieces, pickTris, triContains, answerPicks, polylineOf } from './engine.js';

const area = (tris) => tris.reduce((s, [a, b, c]) => s + Math.abs((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) / 2, 0);
const polyTris = (pts) => triangulate(pts).map((t) => t.map((i) => pts[i]));

// Convex: the fan poly always drew.
assert.deepEqual(triangulate([[0, 0], [10, 0], [10, 10], [0, 10]]), [[0, 1, 2], [0, 2, 3]]);
// An L either way round.
const ell = [[0, 0], [30, 0], [30, 10], [10, 10], [10, 30], [0, 30]];
for (const pts of [ell, [...ell].reverse()]) {
  const tris = polyTris(pts);
  assert.equal(tris.length, 4);
  assert.ok(Math.abs(area(tris) - 500) < 1e-6);
  assert.ok(!tris.some((t) => triContains(t, [20, 20])));
}
// A bow tie still ends.
assert.ok(triangulate([[0, 0], [10, 10], [10, 0], [0, 10], [5, -3]]).length > 0);

// The same triangles and pieces as src/draw.rs (numbers from its f32 run).
const pts = [[0, 0], [30, 5], [35, 40], [20, 20], [5, 45], [0, 0]];
assert.deepEqual(triangulate(pts.slice(0, 5)), [[1, 2, 3], [3, 4, 0], [0, 1, 3]]);
// Per style, per piece: [corner point indices, sum of x, sum of y].
const rust = [
  [
    [[0,1,1,0],57.83,9.64],
    [[1,2,2,1],128.65,80.58],
    [[2,3,3,2],105.65,114.2],
    [[3,4,4,3],52.28,126.2],
    [[4,5,5,4],9.02,81.17],
    [[1,1,1,1],123.46,16.62],
    [[2,2,2],100.94,110.21],
    [[3,3,3,3],79.83,76.66],
    [[4,4,4,4],19.59,181.87],
  ],
  [
    [[0,1,1,0],57.83,9.64],
    [[1,2,2,1],128.65,80.58],
    [[2,3,3,2],105.65,114.2],
    [[3,4,4,3],52.28,126.2],
    [[4,5,5,4],9.02,81.17],
    [[0,0,0,0,0,0,0,0],-11.04,-1.84],
    [[1,1,1,1,1],155.0,20.11],
    [[2,2,2,2,2,2,2,2],280.63,321.53],
    [[3,3,3,3,3,3],119.68,113.74],
    [[4,4,4,4,4,4,4],34.41,317.69],
    [[5,5,5,5,5,5,5,5],-1.24,-11.13],
  ],
  [
    [[0,1,1,0],51.92,8.65],
    [[1,2,2,1],128.65,80.58],
    [[2,3,3,2],105.65,114.2],
    [[3,4,4,3],52.28,126.2],
    [[4,5,5,4],8.36,75.2],
    [[1,1,1],90.8,14.21],
    [[2,2,2],100.94,110.21],
    [[3,3,3],60.1,62.03],
    [[4,4,4],16.59,127.71],
  ],
  [
    [[0,1,1,0],61.75,10.29],
    [[1,2,2,1],128.65,80.58],
    [[2,3,3,2],105.65,114.2],
    [[3,4,4,3],52.28,126.2],
    [[4,0,0,4],9.46,85.11],
    [[0,0,0,0],-2.49,-2.63],
    [[1,1,1,1],123.46,16.62],
    [[2,2,2],100.94,110.21],
    [[3,3,3,3],79.83,76.66],
    [[4,4,4,4],19.59,181.87],
  ],
];
const styles = [['miter', 'butt', false], ['round', 'round', false], ['bevel', 'square', false], ['miter', 'butt', true]];
styles.forEach(([joint, cap, closed], k) => {
  const pieces = polylinePieces(pts, 6, joint, cap, closed, 1);
  assert.equal(pieces.length, rust[k].length, `${joint} ${cap} ${closed}: piece count`);
  pieces.forEach((q, i) => {
    const [tags, sx, sy] = rust[k][i];
    assert.deepEqual(q.map(([, t]) => t), tags, `${joint} piece ${i} tags`);
    assert.ok(Math.abs(q.reduce((s, [[x]]) => s + x, 0) - sx) < 0.02, `${joint} piece ${i} x`);
    assert.ok(Math.abs(q.reduce((s, [[, y]]) => s + y, 0) - sy) < 0.02, `${joint} piece ${i} y`);
  });
});

// Errors read as src/draw.rs's.
assert.throws(() => polylineOf({ polyline: [[0, 0], [1, 1]], colors: ['red'] }), /2 points but 1 colors/);
assert.throws(() => polylineOf({ polyline: [[0, 0], [1, 1]], joint: 'sharp' }), /miter, round or bevel/);
assert.throws(() => polylineOf({ polyline: [[0, 0], 4] }), /is not \[x y\]/);

// Picking, as pick_concave_polys_and_polylines in src/draw.rs.
const I = [1, 0, 0, 1, 0, 0];
const hull = (tris) => tris.flat();
const shapes = [
  { id: 'back', hull: [[0, 0], [200, 0], [200, 100], [0, 100]], tris: [] },
  ...[
    { poly: ell, id: 'ell' },
    { poly: [[40, 0], [70, 0], [70, 10], [50, 10], [50, 30], [40, 30]], fill: false, line: 2, id: 'hollow' },
    { polyline: [[100, 10], [100, 50], [140, 50], [140, 10]], width: 6, id: 'u' },
  ].map((cmd) => {
    const tris = pickTris(cmd, I);
    return { id: cmd.id, hull: [[-1e9, -1e9], [1e9, -1e9], [1e9, 1e9], [-1e9, 1e9]], tris, all: hull(tris) };
  }),
  { id: 'moved', hull: [[-1e9, -1e9], [1e9, -1e9], [1e9, 1e9], [-1e9, 1e9]], tris: pickTris({ poly: ell }, [2, 0, 0, 2, 150, 60]) },
];
const at = (p) => answerPicks(shapes, [{ pick: p }]).pick;
assert.deepEqual(at([5, 5]), ['ell', 'back']);
assert.deepEqual(at([20, 20]), ['back']);
assert.deepEqual(at([45, 20]), ['hollow', 'back']);
assert.deepEqual(at([60, 20]), ['back']);
assert.deepEqual(at([101, 30]), ['u', 'back']);
assert.deepEqual(at([120, 30]), ['back']);
assert.deepEqual(at([120, 52]), ['u', 'back']);
assert.deepEqual(at([155, 95]), ['moved', 'back']);
assert.deepEqual(at([180, 95]), ['back']);
// Not a poly: no triangles, the hull alone.
assert.deepEqual(pickTris({ rect: [0, 0, 1, 1] }, I), []);
assert.deepEqual(pickTris({ poly: [[0, 0], [5, 0], [0, 5]], line: 3 }, I).length, 1);

console.log('shapes ok');
