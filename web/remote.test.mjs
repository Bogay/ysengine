// node web/remote.test.mjs: a browser game's end of a remote-debugging link (web/remote.js),
// with a stand-in game and WebSocket.
import { Kept, RemoteLink } from './remote.js';

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

// A game that counts its updates.
const game = {
  tick: 0, paused: false, error: null, hasState: true, config: { title: 'Counter', 'tick-rate': 60 }, state: { n: 0 },
  sceneEditPending: null,
  exclusive: (fn) => fn(),
  async update(dt, sent) {
    this.tick++;
    // An update on a sent input: what it was is kept.
    if (sent) { this.got.push(sent); return; }
    this.state.n++;
    this.effect({ log: `n=${this.state.n}` });
  },
  // An update on a sent input: what it was is kept.
  got: [],
  taken: 0,
  takeInput() { this.taken++; return {}; },
  effect(fx) { if ('log' in fx) this.onLogEffect?.(fx.log); },
  render() {},
  async getState() { return { ...this.state }; },
  async getStatePaths(p) { return Object.fromEntries(Object.entries(p).map(([k, path]) => [k, this.state[path[0]]])); },
  async step(fn, args) { if (fn === 'engine-set-state') this.state = { ...args[0] }; },
  async debugRequest(req) { return { state: { on: req.on !== false, paused: false }, value: req.value ? { name: req.value.name, value: 1 } : undefined }; },
  async profileRequest() { return { rows: [{ name: 'update' }] }; },
  ys: { async eval(src) { return { data: src.includes('S.n') ? 42 : null }; }, debugPaused: () => false, debugState: async () => ({ data: { on: false } }) },
};

// A WebSocket the test drives: what the page sends is kept.
const sockets = [];
class FakeWS {
  constructor(url) { this.url = url; this.sent = []; this.readyState = 0; sockets.push(this); }
  send(t) { this.sent.push(JSON.parse(t)); }
  close() { this.readyState = 3; this.onclose?.(); }
  open() { this.readyState = 1; this.onopen?.(); }
  async ask(req) { this.onmessage({ data: JSON.stringify(req) }); await link.queue; return this.sent.at(-1); }
}

let thrown = null;
try { new RemoteLink(game, 'http://pc:1/', { WebSocketImpl: FakeWS }); } catch (e) { thrown = e.message; }
check('only a ws:// address', /ws:\/\//.test(thrown ?? ''), true);

const link = new RemoteLink(game, 'ws://192.168.1.20:7781/?token=abc', { WebSocketImpl: FakeWS });
link.start();
let ws = sockets[0];
check('dials the address', ws.url, 'ws://192.168.1.20:7781/?token=abc');
ws.open();
let r = await ws.ask({ op: 'poll' });
check('a poll: how it is', [r.tick, r.title, r.playing], [0, 'Counter', true]);
r = await ws.ask({ op: 'step', ticks: 3 });
check('a step: 3 updates, held, with their logs', [r.tick, r.playing, game.paused, r.logs.map((l) => l.text)], [3, false, true, ['n=1', 'n=2', 'n=3']]);
r = await ws.ask({ op: 'state', paths: { n: ['n'] } });
check('state paths', r.state, { n: 3 });
await ws.ask({ op: 'set-state', state: { n: 100 } });
r = await ws.ask({ op: 'eval', code: '=>: S.n', n: 7 });
check('the Console', r.eval, { n: 7, value: 42 });
r = await ws.ask({ op: 'debug', on: true, value: { name: 's' } });
check('a debug value', r['debug-value'], { name: 's', value: 1 });
r = await ws.ask({ op: 'profile', take: true });
check('profile rows', r.profile, [{ name: 'update' }]);
await ws.ask({ op: 'scene-edit', edit: { scenes: { a: {} } } });
check('a scene edit waits for the next update', !!game.sceneEditPending, true);
// The editor's changed files: code reloads keeping the state, a scene file
// goes as a scene edit, and only what changed since the last time counts.
const did = [];
Object.assign(game, {
  overlay: null, gameUrl: new URL('http://x/'),
  async loadSources() { did.push('sources'); },
  async load(text) { did.push(`load ${text}`); return true; },
  async filesEdited() { did.push('scenes'); return {}; },
  async loadData() { did.push('data'); }, async loadScenes() {}, joinDataYaml() {}, async start() { did.push('start'); },
});
await ws.ask({ op: 'files', files: { 'main.ys': 'v2', 'scenes/a.yaml': 'a' } });
check('code and a scene', did, ['scenes', 'sources', 'load v2']);
did.length = 0;
await ws.ask({ op: 'files', files: { 'main.ys': 'v2', 'scenes/a.yaml': 'a', 'src/10-b.ys': 'b' } });
check('only what changed: the new file is code', did, ['sources', 'load v2']);
check('laid over the game\'s files', Object.keys(game.overlay).sort(), ['main.ys', 'scenes/a.yaml', 'src/10-b.ys']);
did.length = 0;
await ws.ask({ op: 'files', files: { 'main.ys': 'v2', 'scenes/a.yaml': 'a', 'src/10-b.ys': 'b', 'data/x.json': '{}' } });
check('data starts the game again', did, ['data', 'start']);
// A step that sends its input runs on it, not on the page's own.
const z = { keys: { z: true }, pressed: { z: true }, mouse: { down: true, pressed: true, clicks: 1 } };
let at = game.tick;
r = await ws.ask({ op: 'step', ticks: 3, input: z });
check('a step on one input: pressed once, held after', [r.tick - at, game.got.map((i) => [i.keys.z, i.pressed.z ?? false, i.mouse.down, i.mouse.pressed, i.mouse.clicks, i.dt])],
  [3, [[true, true, true, true, 1, 1 / 60], [true, false, true, false, 0, 1 / 60], [true, false, true, false, 0, 1 / 60]]]);
check('the page\'s own input meanwhile is dropped', game.taken, 1);
game.got = [];
r = await ws.ask({ op: 'step', inputs: [{ keys: { z: true } }, {}, { dt: 0.5 }] });
check('a step on a list: one update each, with its own dt when it has one, and the rest filled in', game.got.map((i) => [i.dt, i.keys, i.pads, i.mouse.down]),
  [[1 / 60, { z: true }, [], false], [1 / 60, {}, [], false], [0.5, {}, [], false]]);
at = game.tick;
r = await ws.ask({ op: 'step', inputs: [1] });
check('an input that is no map is a problem, and nothing runs', [/an input is a map/.test(r.problem), game.tick - at], [true, 0]);
r = await ws.ask({ op: 'step', inputs: Array(601).fill({}) });
check('more inputs than one request runs is a problem', [/600 updates at most/.test(r.problem), game.tick - at], [true, 0]);

// A restart runs init again, from the seed it names when it names one; not online.
const seeds = [];
game.start = async (seed) => { seeds.push(seed ?? null); game.tick = 0; };
r = await ws.ask({ op: 'restart', seed: 7 });
r = await ws.ask({ op: 'restart' });
check('a restart: from its seed, or from a new one', [seeds, r.tick, r.problem ?? null], [[7, null], 0, null]);
game.net = {};
r = await ws.ask({ op: 'restart', seed: 9 });
check('no restart in an online game', [/not in an online game/.test(r.problem), seeds.length], [true, 2]);
game.net = null;

// A game on the core: its state and Console are the core's.
const calls = [];
Object.assign(game, { core: {}, setState(s) { calls.push(['set', s]); }, console(code, set) { calls.push(['eval', code, set]); return { value: 7 }; } });
await ws.ask({ op: 'set-state', state: { n: 5 } });
r = await ws.ask({ op: 'eval', code: 'S.n', n: 4 });
check('on the core, set-state and the Console go to it', [calls, r.eval], [[['set', { n: 5 }], ['eval', 'S.n', false]], { n: 4, value: 7 }]);
delete game.core;

r = await ws.ask({ op: 'shot' });
check('no renderer: a shot is a problem', /shot/.test(r.problem), true);
r = await ws.ask({ op: 'nope' });
check('an unknown op is a problem', /does not answer/.test(r.problem), true);
r = await ws.ask({ op: 'files', files: { 'plugins/cam/plugin.yaml': 'kind: source' } });
check('a plugin\'s manifest is refused', /isn't taken/.test(r.problem), true);
r = await ws.ask({ op: 'play' });
check('play', [r.playing, game.paused], [true, false]);
await ws.ask({ op: 'pause' });
await ws.onclose();
check('a dropped link lets the game go, and it dials again', [game.paused, link.ws, link.again != null], [false, null, true]);
clearTimeout(link.again);
link.again = null;
link.start();
ws = sockets.at(-1);
ws.open();
await ws.ask({ op: 'pause' });
const n = ws.sent.length;
ws.onmessage({ data: JSON.stringify({ op: 'close' }) });
await link.queue;
check('close: no reply, and the game plays on', [ws.sent.length, game.paused], [n, false]);
await ws.onclose();
check('and then it doesn\'t dial again', [link.ws, link.again], [null, null]);

// A game kept for the link gives back each input, until the link is gone: then it keeps none, or
// it would stand still once there are too many.
const kept = new Kept({ tick: 0, starts: 1 }, {}, true);
kept.input({ dt: 1 });
const told = {};
kept.tell(told);
kept.input({ dt: 2 });
link.kept = kept;
link.unlinked();
kept.input({ dt: 3 });
check('a kept game\'s inputs go out, and none are kept once the link is gone', [told.ran, kept.inputs, link.kept], [[{ dt: 1 }], [], null]);

// The site's REPL leaves the link out, as bundles do (crates/gay-packages/src/bundle.rs).
const { readFileSync } = await import('node:fs');
check('web/build-artifact.sh drops remote.js', /\nrm "\$out\/remote\.js"\n/.test(readFileSync(new URL('./build-artifact.sh', import.meta.url), 'utf8')), true);

console.log(failed ? `${failed} failed` : 'all passed');
if (failed) process.exitCode = 1;
