// node web/net.test.mjs: the desync check's hash batches in web/net.js,
// the same cases as src/net.rs hashes_go_out_in_batches.
import { DesyncCheck, HashBatch, hashesIn, HASH_BATCH, HASH_EVERY } from './net.js';

let failed = 0, cases = 0;
const check = (what, ok) => {
  cases++;
  if (!ok) { failed++; console.log(`FAIL ${what}`); }
};
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

const b = new HashBatch();
const sent = [];
for (let t = 1; t <= 25; t++) sent.push(...b.push(t, t * 3, 1, HASH_BATCH));
check('25 ticks are two full batches', sent.length === 2);
check('the newest is a plain hash', sent[0].tick === 10 && sent[0].hash === 30);
check('earlier holds the rest', sent[0].earlier.length === HASH_BATCH - 1);
const want = Array.from({ length: 20 }, (_, i) => [i + 1, (i + 1) * 3]);
check('every tick arrives with its hash', same(sent.flatMap(hashesIn), want));
const gap = b.push(30, 90, 1, HASH_BATCH);
check('a gap sends what was waiting', gap.length === 1 && same(hashesIn(gap[0]), [21, 22, 23, 24, 25].map((t) => [t, t * 3])));
check('a lone hash is the old message', same(b.flush(), { type: 'hash', tick: 30, hash: 90 }));
check('nothing left', b.flush() === null);
check('libys: one at a time', same(b.push(60, 1, HASH_EVERY, 1), [{ type: 'hash', tick: 60, hash: 1 }]));

const c = new DesyncCheck();
for (let t = 1; t <= 10; t++) c.mine(t, t);
const theirs = { type: 'hash', tick: 10, hash: 10, every: 1, earlier: [1, 2, 3, 4, 5, 6, 77, 8, 9] };
const found = hashesIn(theirs).map(([t, h]) => c.theirs(1, t, h)).filter(Boolean);
check('a batch pins the desync to its tick', same(found, [{ tick: 7, player: 1, mine: 7, theirs: 77 }]));
check('nonsense batch falls back', same(hashesIn({ tick: 2, hash: 5, every: 1, earlier: [1, 2, 3] }), [[2, 5]]));
check('no hash, nothing', same(hashesIn({ tick: 2 }), []));

console.log(`${cases - failed}/${cases} passed`);
if (failed) process.exit(1);
