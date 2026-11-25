// node web/net.test.mjs: the desync check's hash batches in web/net.js,
// the same cases as src/net.rs hashes_go_out_in_batches, rollback
// bookkeeping against tests/net/rollback-vectors.yaml (as src/net.rs
// rollback_vectors), and the lobby handing over a started room.
import { readFileSync } from 'node:fs';
import { DesyncCheck, HashBatch, hashesIn, HASH_BATCH, HASH_EVERY, Rollback, withoutEdges, decode, Lobby, NetClient } from './net.js';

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

const vectors = decode(readFileSync(new URL('../tests/net/rollback-vectors.yaml', import.meta.url), 'utf8'));
for (const c of vectors['without-edges']) check(`withoutEdges(${JSON.stringify(c.in)})`, same(withoutEdges(c.in), c.out));
for (const c of vectors.cases) {
  const r = new Rollback(c.me, c.players, c.delay, c.window, c.neutral);
  c.steps.forEach((step, i) => {
    const at = `${c.name}, step ${i}`;
    if ('local' in step) check(`${at}: local`, same(r.local(step.local), step.tick));
    else if ('receive' in step) r.receive(step.receive.player, step.receive.tick, step.receive.input);
    else if ('run' in step) {
      const s = r.run(step.run);
      check(`${at}: tick`, s.tick === step.run);
      if ('inputs' in step) check(`${at}: inputs`, same(s.inputs, step.inputs));
      if ('predicted' in step) check(`${at}: predicted`, same(s.predicted, step.predicted));
    } else if ('advance' in step) for (let n = 0; n < step.advance; n++) r.run(r.next);
    else if ('predicted' in step) check(`${at}: guess`, same(r.predicted(step.predicted.player, step.predicted.tick), step.input));
    else if ('skip' in step) {
      const said = [];
      for (let n = 0; n < step.skip.times; n++) if (r.shouldSkip(step.skip.rtt)) said.push(n);
      check(`${at}: skipped`, same(said, step.skipped));
    } else if ('expect' in step) {
      const got = { next: r.next, confirmed: r.confirmed(), settled: r.settled(), rollback_to: r.rollbackTo(),
        can_advance: r.canAdvance(), waiting_for: r.waitingFor() };
      for (const [k, w] of Object.entries(step.expect)) check(`${at}: ${k} is ${JSON.stringify(got[k])}, want ${JSON.stringify(w)}`, same(got[k], w));
    } else check(`${at}: unknown step`, false);
  });
}
{
  const n = { keys: {} };
  const r = new Rollback(0, 2, 2, 8, n);
  let small = true;
  for (let t = 0; t < 1000; t++) {
    r.local(n);
    if (t >= 2) r.receive(1, t, n);
    r.run(r.next);
    small &&= r.inputs.size <= 4 && r.ran.size <= 1;
  }
  check('rollback forgets settled inputs', small && r.settled() === 1000);
}
// The room starts and the other player's first input comes with it (this
// page polled late): poll hands over the start and leaves the input for the
// online game, which otherwise waits for it forever at tick `delay`.
const lobby = new Lobby('ws://relay', 'test');
const client = new NetClient({ readyState: 1, send() {}, close() {} });
client.inbox.push({ type: 'welcome', player: 1, players: 2 }, { type: 'start', players: 2, delay: 4, seed: 7 },
  { type: 'input', player: 0, tick: 4, input: {} });
lobby.joining = { client, room: 'r', players: 2, delay: 4, me: null };
const joined = lobby.poll();
check('the lobby hands over the started room', joined?.me === 1 && joined.start.seed === 7);
check('the input after start stays for the game', same(client.drain(), [{ type: 'input', player: 0, tick: 4, input: {} }]));

console.log(`${cases - failed}/${cases} passed`);
if (failed) process.exit(1);
