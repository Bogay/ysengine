// node web/net.test.mjs: web/net.js on the engine's wasm module. The
// protocol itself is crates/gay-formats/src/netcode.rs, tested by `cargo test` (netcode::); this
// checks the bridge to it: that the page's calls reach the same code with
// the same values and get the same answers back. It runs the shared
// rollback vectors (tests/net/rollback-vectors.yaml, also run by cargo test
// rollback_vectors), the desync check's hash batches through web/net.js,
// and the lobby handing over a started room.
// Skipped when web/engine/pkg is not built (scripts/build-web.sh).
import { isDeepStrictEqual } from 'node:util';
import { readFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import * as net from './net.js';
import { skip } from './test-skip.mjs';

let failed = 0, cases = 0;
const check = (what, ok) => {
  cases++;
  if (!ok) { failed++; console.log(`FAIL ${what}`); }
};
// As JSON, in any key order.
const plain = (v) => JSON.parse(JSON.stringify(v) ?? 'null');
const same = (a, b) => isDeepStrictEqual(plain(a), plain(b));

const pkg = new URL('engine/pkg/', import.meta.url);
if (!existsSync(new URL('gay_engine_web_bg.wasm', pkg))) {
  skip('web-pkg', 'web/engine/pkg is not built (scripts/build-web.sh)');
  process.exit(0);
}
const m = await import(new URL('gay_engine_web.js', pkg).href);
await m.default({ module_or_path: await readFile(new URL('gay_engine_web_bg.wasm', pkg)) });
await net.ready(m);

let threw = false;
// Messages: KYAML out, KYAML or JSON in, canonical.
const msg = { type: 'input', tick: 3, input: { mouse: { y: 0.5, x: 12 }, keys: { up: true } } };
const text = net.encode(msg);
check('messages are KYAML', text.startsWith('{') && text.includes('type: "input"') && !text.includes('\n'));
check('and read back', same(net.decode(text), { input: { keys: { up: true }, mouse: { x: 12, y: 0.5 } }, tick: 3, type: 'input' }));
threw = false;
try { net.decode('type: input'); } catch { threw = true; }
check('block YAML is refused', threw);
check('JSON is KYAML too', net.decode('{"type": "leave", "player": 1}').player === 1);
threw = false;
try { net.decode('- not a map'); } catch { threw = true; }
check('a message is a map', threw);
check('floats survive the trip', net.decode(net.encode({ x: 0.1 + 0.2 })).x === 0.1 + 0.2);

// URLs, hellos and secrets.
check('room from the path', net.roomOf('ws://h:7878/pong-1?token=t') === 'pong-1');
check('no path, the lobby', net.roomOf('ws://h:7878') === 'lobby');
check('room urls keep the token', net.roomUrl('wss://h/old/?token=t', 'r') === 'wss://h/r?token=t');
check('clean room names', net.cleanRoom('  My room #2! ') === 'My-room--2');
check('no query', net.withoutQuery('wss://h/r?token=t&login=a.b.c#x') === 'wss://h/r');
net.setRuntime(() => 'ysc 1');
net.setLogin('page-login');
const hello = net.rejoinHello('ws://h/room-1?token=t', 'G', 's3cret', 120);
check('a rejoin hello', same(hello, { delay: 0, from: 120, game: 'G', login: 'page-login', players: 0, rejoin: 's3cret',
  room: 'room-1', runtime: 'ysc 1', token: 't', type: 'hello', version: net.VERSION }));
check('the URL login wins', net.rejoinHello('ws://h/r?login=url', 'G', 's', 0).login === 'url');
// The id of the game's package files, the same as the desktop's (crates/gay-packages/src/pkg.rs
// the_browser_hashes_the_same_text_for_the_lock_id).
const lock = 'packages: {ui: {source: a, hash: sha256-u}, sfx: {source: b, hash: sha256-s}}';
const id = await net.packsId(lock);
check('a lock gives the desktop\'s package id', id === '3e684cd5f77a5727');
check('no packages, no id', (await net.packsId('')) === null && (await net.packsId('packages: {}')) === null);
check('a hello without packages says nothing', !('packs' in net.rejoinHello('ws://h/r', 'G', 's', 0)));
net.setPacks(() => id);
check('a hello with packages says which', net.rejoinHello('ws://h/r', 'G', 's', 0).packs === id);
net.setPacks(() => null);
check('constants', net.DEFAULT_DELAY === 4 && net.HASH_EVERY === 60 && net.LOBBY_PATH === '_rooms' && net.REPEAT === 8);
const store = new Map();
globalThis.localStorage = {
  getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, v), removeItem: (k) => store.delete(k),
};
const s = new net.Secrets('ws://h:1/r?token=x', 'G');
check('the token is not part of the key', s.key === new net.Secrets('ws://h:1/r', 'G').key);
s.keep(0, 'a');
s.keep(1, 'b');
check('secrets kept', same(s.all(), ['a', 'b']));
s.forget(0);
s.forget(1);
check('and forgotten', same(s.all(), []) && store.size === 0);

// Inputs.
check('player input drops dt and tick', same(net.playerInput({ tick: 4, dt: 0.016, keys: {}, text: '' }), { keys: {}, text: '' }));
const NEUTRAL = net.neutral();
check('no edge', !net.hasEdge(NEUTRAL));
check('an edge', net.hasEdge({ pressed: { space: true } }));
check('env.net', same(net.netEnv(1, 2, { accounts: [{ id: 'a' }] }), { accounts: [{ id: 'a' }], me: 1, players: 2 }));
check('neutral is canonical', same(JSON.parse(m.netPlayerInput(JSON.stringify(NEUTRAL))), NEUTRAL));
check('neutral has every mouse field', same(Object.keys(NEUTRAL.mouse).sort(),
  ['clicks', 'down', 'dx', 'dy', 'locked', 'pressed', 'released', 'wheel', 'wheel-x', 'x', 'y']));
const l = new net.Lockstep(0, 2, 2, NEUTRAL);
check('lockstep: neutral first', l.ready() && l.local({ me: 0 }) === 2 && same(l.take(), [NEUTRAL, NEUTRAL]));
l.local({ me: 1 });
l.take();
check('lockstep: waits', !l.ready() && same(l.waitingFor(), [1]) && l.next === 2);
l.receive(1, 2, { them: 2 });
check('lockstep: then runs', l.ready() && same(l.take(), [{ me: 0 }, { them: 2 }]));
l.receive(0, 5, { me: 'logged' });
check('lockstep: logged inputs are not sampled again', l.local({ me: 'now' }) === null);

// Datagrams.
const entries = [[5, { keys: { up: true }, mouse: { x: 5 } }], [4, { keys: { up: true }, mouse: { x: 4 } }]];
const d = net.packInputs(entries, 1, net.DATAGRAM_BYTES);
check('a datagram', same(net.unpackInputs(net.decode(d)), entries.map(([tick, input]) => ({ input, player: 1, tick, type: 'input' }))));
check('too big, none', net.packInputs([[1, { text: 'x'.repeat(2000) }]], null, net.DATAGRAM_BYTES) === null);

// The desync check's hash batches (as crates/gay-formats/src/netcode.rs hashes_go_out_in_batches).
const b = new net.HashBatch();
const sent = [];
for (let t = 1; t <= 25; t++) sent.push(...b.push(t, t * 3, 1, net.HASH_BATCH));
check('25 ticks are two full batches', sent.length === 2);
check('the newest is a plain hash', sent[0].tick === 10 && sent[0].hash === 30);
const want = Array.from({ length: 20 }, (_, i) => [i + 1, (i + 1) * 3]);
check('every tick arrives with its hash', same(sent.flatMap(net.hashesIn), want));
check('a lone hash is the old message', same(b.push(30, 90, 1, net.HASH_BATCH), [{ earlier: [63, 66, 69, 72], every: 1, hash: 75, tick: 25, type: 'hash' }])
  && same(b.flush(), { hash: 90, tick: 30, type: 'hash' }) && b.flush() === null);
check('due every', net.DesyncCheck.dueEvery(60, 60) && !net.DesyncCheck.dueEvery(0, 1) && net.DesyncCheck.forget(650) === 50
  && net.DesyncCheck.forget(10) === null);
const c = new net.DesyncCheck();
for (let t = 1; t <= 10; t++) c.mine(t, t);
const theirs = { type: 'hash', tick: 10, hash: 10, every: 1, earlier: [1, 2, 3, 4, 5, 6, 77, 8, 9] };
const found = net.hashesIn(theirs).map(([t, h]) => c.theirs(1, t, h)).filter(Boolean);
check('a batch pins the desync to its tick', same(found, [{ mine: 7, player: 1, text: 'out of sync with player 2 since tick 7 or earlier', theirs: 77, tick: 7 }]));
check('matched and found', c.matched === 10 && c.found.tick === 7 && net.desyncText(c.found).includes('player 2'));
check('big hashes', c.mine(11, -2147483648) === null && c.theirs(1, 11, -2147483648) === null && c.matched === 11);
check('state diff', same(net.stateDiff({ a: { x: 1 } }, { a: { x: 2 } }), ['a.x: 1 vs 2']));

// Rollback, on the shared vectors.
const vectors = net.decode(await readFile(new URL('../tests/net/rollback-vectors.yaml', import.meta.url), 'utf8'));
for (const v of vectors['without-edges']) check(`withoutEdges(${JSON.stringify(v.in)})`, same(net.withoutEdges(v.in), v.out));
for (const v of vectors.cases) {
  const r = new net.Rollback(v.me, v.players, v.delay, v.window, v.neutral);
  v.steps.forEach((step, i) => {
    const at = `${v.name}, step ${i}`;
    if ('local' in step) check(`${at}: local`, same(r.local(step.local), step.tick));
    else if ('receive' in step) r.receive(step.receive.player, step.receive.tick, step.receive.input);
    else if ('run' in step) {
      const got = r.run(step.run);
      check(`${at}: tick`, got.tick === step.run);
      if ('inputs' in step) check(`${at}: inputs`, same(got.inputs, step.inputs));
      if ('predicted' in step) check(`${at}: predicted`, same(got.predicted, step.predicted));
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
threw = false;
try { new net.Rollback(0, 1, 0, 8, {}).run(5); } catch { threw = true; }
check('rollback: running a tick out of order throws', threw);
// The room starts and the other player's first input comes with it (this
// page polled late): poll hands over the start and leaves the input for the
// online game, which otherwise waits for it forever at tick `delay`.
const lobby = new net.Lobby('ws://relay', 'test');
const client = new net.NetClient({ readyState: 1, send() {}, close() {} });
client.inbox.push({ type: 'welcome', player: 1, players: 2 }, { type: 'start', players: 2, delay: 4, seed: 7 },
  { type: 'input', player: 0, tick: 4, input: {} });
lobby.joining = { client, room: 'r', players: 2, delay: 4, me: null };
const joined = lobby.poll();
check('the lobby hands over the started room', joined?.me === 1 && joined.start.seed === 7);
check('the input after start stays for the game', same(client.drain(), [{ type: 'input', player: 0, tick: 4, input: {} }]));
// The lobby's list carries the package id, so the relay leaves out rooms
// with other packages (fits-list? in examples/server/relay/main.ys).
const listed = [];
lobby.lister = new net.NetClient({ readyState: 1, send(s) { listed.push(s); }, close() {} });
lobby.list();
net.setPacks(() => id);
lobby.list();
net.setPacks(() => null);
const lists = listed.map((s) => net.decode(s));
check('a list without packages says nothing', lists[0]?.type === 'list' && !('packs' in lists[0]));
check('a list with packages says which', lists[1]?.packs === id);

console.log(`${cases - failed}/${cases} passed`);
if (failed) process.exit(1);
