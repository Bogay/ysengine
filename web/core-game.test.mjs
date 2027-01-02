// node web/core-game.test.mjs: the game core in the wasm module (WebGame,
// web/engine/src/game.rs) on its own, in Node, with no page and no other YS
// runtime made first. It checks what the core needs from the module itself:
//   - an endless loop stops with an error (the time limit's clock is set);
//   - env.platform says "web";
//   - a `tick-rate` effect changes the rate the page reads (tickRate);
//   - a `load` request is known to wait (loadWaiting), and the next update has it;
//   - init's meshes come out before the first update (takeInitMeshes);
//   - a clock that is not a number or without end changes nothing;
//   - online play's calls: env.net, frames (snap, load, advance, render), hashes,
//     a save that waits for its tick to settle, and a rollback over a tick-rate change;
//   - a game package's progress, and `requires:` of what the page lacks;
//   - env keys from the page, and a sandbox.
// Skipped when web/engine/pkg is not built (scripts/build-web.sh).
import { existsSync, readFileSync } from 'node:fs';
import { skip } from './test-skip.mjs';

if (!existsSync(new URL('engine/pkg/gay_engine_web_bg.wasm', import.meta.url))) {
  skip('web-pkg', 'web/engine/pkg is not built (scripts/build-web.sh)');
  process.exit(0);
}
// The wasm module loads itself from a file: URL here, which Node's fetch doesn't open.
const netFetch = globalThis.fetch;
globalThis.fetch = (url, opts) => {
  const href = String(url instanceof Request ? url.url : url);
  if (!href.startsWith('file:')) return netFetch(url, opts);
  return Promise.resolve(new Response(readFileSync(new URL(href)), { headers: { 'content-type': 'application/wasm' } }));
};
const { loadEngine } = await import('./wasm.js');
const m = await loadEngine();
const { CoreGame } = await import('./core-game.js');

let failed = 0;
const check = (what, ok, detail = '') => { if (!ok) failed++; console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: ${detail}`}`); };
const open = (text, saves = '') => {
  const files = new m.WebFiles();
  files.add('main.ys', new TextEncoder().encode(text));
  return m.WebGame.open(files, 1, saves);
};
const update = (g, input = {}) => JSON.parse(g.update(JSON.stringify({ dt: 1 / 60, ...input }))).map(([, fx]) => fx);

{
  const g = open(`!ys-0
defn spin(n):
  recur(n + 1)
defn init(env):
  =>: hash-map("n" 0)
defn update(state in):
  =>: assoc(state "n" spin(0))
defn view(state):
  =>: vector()
`);
  g.setTimeLimit(200);
  const t0 = Date.now();
  update(g);
  const ms = Date.now() - t0;
  check(`an endless update stops with an error (${ms} ms)`, /kept running|endless/.test(g.error() ?? '') && ms < 4000, `${g.error()} after ${ms} ms`);
  g.free();
}
{
  const g = open(`!ys-0
defn config():
  =>: hash-map("title" "t" "tick-rate" 60)
defn init(env):
  =>: fx(hash-map("platform" env.platform "n" 0) hash-map("mesh-make" "tri" "positions" vector(0 0 0  1 0 0  0 1 0)))
defn update(state in):
  n =: inc(state.n)
  s =: assoc(state "n" n)
  =>: if((n == 2) fx(s hash-map("tick-rate" 30)) s)
defn view(state):
  =>: vector()
`);
  check('no error', !g.error(), g.error());
  check('env.platform is "web"', JSON.parse(g.state()).platform === 'web', g.state());
  const meshes = JSON.parse(g.takeInitMeshes());
  check('init\'s meshes come out before the first update', meshes.length === 1 && meshes[0]['mesh-make'] === 'tri', JSON.stringify(meshes));
  check('config\'s tick rate', g.tickRate() === 60, String(g.tickRate()));
  const first = update(g);
  check('the first update does not return the meshes again', !first.some((f) => 'mesh-make' in f), JSON.stringify(first));
  update(g);
  check('a tick-rate effect changes the rate the page reads', g.tickRate() === 30, String(g.tickRate()));
  for (const ms of [NaN, Infinity, -Infinity]) g.setNow(ms);
  update(g);
  check('a clock that is not a time changes nothing', !g.error() && JSON.parse(g.state()).n === 3, `${g.error()} ${g.state()}`);
  g.free();
}
{
  const g = open(`!ys-0
defn config():
  =>: hash-map("title" "t" "tick-rate" 0)
defn init(env):
  =>: fx(hash-map("got" nil) hash-map("load" "main"))
defn update(state in):
  =>: assoc(state "got" get(in "load"))
defn view(state):
  =>: vector()
`, JSON.stringify({ main: { gold: 7 } }));
  check('a load from init waits for an input', !g.error() && g.loadWaiting() === true, `${g.error()} ${g.loadWaiting()}`);
  update(g);
  check('the next update has the slot, and nothing waits', JSON.parse(g.state()).got?.main?.gold === 7 && g.loadWaiting() === false, g.state());
  g.free();
}
{
  // Online play: what the page's lockstep and rollback loops ask of the core.
  const g = open(`!ys-0
defn config():
  =>: hash-map("title" "t" "tick-rate" 60)
defn init(env):
  =>: hash-map("n" 0 "me" get(env.net "me") "relay" get(env.lobby "relay") "slots" count(env.saves))
defn update(state in):
  n =: state.n + get(first(in.players) "n" 1)
  =>: fx(assoc(state "n" n) hash-map("save" hash-map("n" n)))
defn view(state):
  =>: vector(hash-map("text" str(state.n) "x" 0 "y" 0))
`, JSON.stringify({ main: { n: 9 } }));
  g.setOnline(JSON.stringify({ me: 1, players: 2 }), JSON.stringify({ relay: 'r' }), '{}');
  g.restart(1);
  const st = () => JSON.parse(g.state());
  check('online, init sees env.net, env.lobby and no save slots', !g.error() && st().me === 1 && st().relay === 'r' && st().slots === 0, `${g.error()} ${g.state()}`);
  const advance = (n) => JSON.parse(g.advance(JSON.stringify({ dt: 1 / 60, players: [{ n }, {}] }), true)).later;
  check('a frame is kept', g.snap(0) == null);
  const fx = advance(5);
  check('advance runs a tick without view', st().n === 5 && g.tick() === 1 && JSON.parse(g.view())[0]?.text === '0', `${g.state()} tick ${g.tick()} view ${g.view()}`);
  check('advance leaves the save for the settled tick', fx.some((f) => 'save' in f) && JSON.parse(g.takeSaved()).length === 0, JSON.stringify(fx));
  g.snap(1);
  const h1 = g.stateHash(1, undefined);
  advance(2);
  check('the hash follows the state', typeof h1 === 'number' && g.stateHash(2, undefined) !== h1 && g.frameHash(1, 1, undefined) === h1, `${h1}`);
  check('a hashed state is kept, and forgotten when asked', JSON.parse(g.hashedState(1))?.n === 5 && (g.stateHash(3, 1), JSON.parse(g.hashedState(1)) == null), g.hashedState(1));
  check('load goes back to a frame', g.load(1) == null && st().n === 5 && g.tick() === 1, `${g.state()} tick ${g.tick()}`);
  advance(1);
  g.render();
  check('render draws the state the ticks left', st().n === 6 && JSON.parse(g.view())[0]?.text === '6', g.view());
  const rest = JSON.parse(g.commit(JSON.stringify([...fx, { title: 'x' }])));
  const saved = JSON.parse(g.takeSaved());
  check('a settled tick\'s save is carried out, and the others answered', rest.length === 1 && rest[0][0] === 'title' && saved.length === 1 && saved[0][1]?.n === 5, `${JSON.stringify(rest)} ${JSON.stringify(saved)}`);
  g.dropFrames(Float64Array.from([0, 1]));
  check('a dropped frame is gone', /not kept/.test(g.load(1) ?? ''), String(g.load(1)));
  g.setOnline(undefined, undefined, JSON.stringify({ main: { n: 9 } }));
  g.restart(1);
  check('offline again, init sees its slots and no env.net', st().me == null && st().slots === 1, g.state());
  g.free();
}
{
  // Online, maps come in the desktop's key order ("-" before "1"), though the page's objects list "1" first.
  const g = open(`!ys-0
defn init(env):
  =>: hash-map("meta" vec(keys(get(first(get(env.net "meta")) "picks"))) "held" nil)
defn update(state in):
  =>: assoc(state "held" vec(keys(get(first(in.players) "keys"))))
defn view(state): vector()
`);
  const both = { 1: true, '-': true };
  g.setOnline(JSON.stringify({ me: 0, players: 1, meta: [{ picks: both }] }), undefined, '{}');
  g.restart(1);
  const held = () => JSON.stringify(JSON.parse(g.state()).held);
  check('online, env.net has sorted keys', JSON.stringify(JSON.parse(g.state()).meta) === '["-","1"]', `${g.error()} ${g.state()}`);
  const input = JSON.stringify({ dt: 1 / 60, players: [{ keys: both }] });
  g.advance(input, true);
  check('a rollback tick has sorted keys', held() === '["-","1"]', `${g.error()} ${g.state()}`);
  g.restart(1);
  g.update(input);
  check('a lockstep tick has sorted keys', held() === '["-","1"]', `${g.error()} ${g.state()}`);
  g.free();
}
{
  // A rollback tick's request goes out once, when the tick is settled.
  const g = open(`!ys-0
defn config():
  =>: hash-map("title" "t" "http" hash-map("hosts" vector("example.com")))
defn init(env):
  =>: hash-map()
defn update(state in):
  =>: fx(state hash-map("http" "get" "id" "top" "url" "https://example.com/top"))
defn view(state): vector()
`);
  g.setLive(true);
  g.setOnline(JSON.stringify({ me: 0, players: 2 }), undefined, '{}');
  g.restart(1);
  const { now, later } = JSON.parse(g.advance(JSON.stringify({ dt: 1 / 60, players: [{}, {}] }), true));
  check('a request waits for the settled tick', now.length === 0 && later.length === 1 && g.takeHttp() === '[]', JSON.stringify([now, later]));
  const rest = g.commit(JSON.stringify(later));
  const out = JSON.parse(g.takeHttp());
  check('and then goes out', rest === '[]' && out.length === 1, `${rest} ${JSON.stringify(out)}`);
  g.free();
}
{
  // A rollback over a tick-rate effect: the ticks run again get the frame's `dt`
  // (engine.js rollbackRun and rollbackLoad, with a stand-in for the room).
  const g = open(`!ys-0
defn config():
  =>: hash-map("title" "t" "tick-rate" 60)
defn init(env):
  =>: hash-map("n" 0 "time" 0)
defn update(state in):
  n =: inc(state.n)
  s =: assoc(state "n" n "time" (state.time + in.dt))
  =>: if((n == 2) fx(s hash-map("tick-rate" 30)) s)
defn view(state):
  =>: vector()
`);
  g.setOnline(JSON.stringify({ me: 0, players: 2 }), undefined, '{}');
  g.restart(1);
  const page = Object.assign(Object.create(CoreGame.prototype), {
    core: g, config: { 'tick-rate': 60 }, tick: 0, stats: {}, error: null, log() {}, notes() {}, fsRequests: [], picks: [],
    net: { lock: { run: () => ({ inputs: [{}, {}], changes: {} }) }, rollback: { frames: new Map(), commits: new Map(), ranTo: 0 } },
  });
  const ran = async (from, to) => {
    for (let t = from; t < to; t++) await page.rollbackRun(t);
    return JSON.parse(g.state()).time;
  };
  await page.rollbackSnap(0);
  const once = await ran(0, 4);
  await page.rollbackLoad(1);
  check('going back over a tick-rate effect brings the rate back', page.config['tick-rate'] === 60, String(page.config['tick-rate']));
  const again = await ran(1, 4);
  check('and the ticks run again get the same dt', !page.error && once > 0.09 && again === once, `${page.error} ${once} ${again}`);
  g.free();
}
{
  // A game package on its way: the page says how much has come.
  const g = open(`!ys-0
defn config():
  =>: hash-map("title" "t" "http" hash-map("hosts" vector("example.com")))
defn init(env):
  =>: fx(hash-map("p" nil) hash-map("http" "get" "id" "farm" "url" "https://example.com/farm.gay" "as" "pack" "name" "farm" "game" true))
defn update(state in):
  =>: assoc(state "p" get-in(in vector("http-progress" "farm")))
defn view(state):
  =>: vector(hash-map("text" "x" "at" vector(0 0)))
`);
  g.setLive(true);
  update(g);
  const [[n]] = JSON.parse(g.takeHttp());
  g.httpProgress(n, 300, 1000);
  update(g);
  const p = JSON.parse(g.state()).p;
  check('a game package\'s progress is in http-progress', p?.got === 300 && p?.size === 1000, `${g.error()} ${g.state()}`);
  g.httpDone(n, JSON.stringify({ ok: false, status: 404 }));
  update(g);
  check('and gone once it is answered', JSON.parse(g.state()).p == null, g.state());
  g.free();
}
{
  // What the page says it lacks stops a game that requires it.
  m.WebGame.setMissing(JSON.stringify({ webgpu: 'drawing with WebGL2' }));
  const g = open(`!ys-0
defn config():
  =>: hash-map("title" "t" "requires" vector("webgpu"))
defn init(env):
  =>: hash-map()
defn update(state in): state
defn view(state): vector()
`);
  check('requires: what the page lacks is an error', /webgpu/.test(g.error() ?? '') && /WebGL2/.test(g.error()), String(g.error()));
  m.WebGame.setMissing('{}');
  g.free();
}
{
  // Env keys from the page: the studio's edit, the sketch's code.
  const files = new m.WebFiles();
  files.add('main.ys', new TextEncoder().encode(`!ys-0
defn init(env):
  =>: hash-map("dir" get-in(env vector("edit" "dir")) "code" get-in(env vector("sketch" "code")))
defn update(state in): state
defn view(state): vector()
`));
  const g = m.WebGame.open(files, 1, '', undefined, undefined, JSON.stringify({ edit: { dir: 'pong' }, sketch: { code: 'x' } }));
  const s = JSON.parse(g.state());
  check('init sees the env keys the page gave', !g.error() && s.dir === 'pong' && s.code === 'x', `${g.error()} ${g.state()}`);
  g.free();
}
{
  // Last: a sandbox holds for the module's life.
  check('an allow list with a word it does not know is said to be wrong', /fly/.test(m.WebGame.sandbox('["fly"]') ?? ''), 'no answer');
  const g = open(`!ys-0
defn config():
  =>: hash-map("title" "t" "http" hash-map("hosts" vector("example.com")))
defn init(env):
  =>: fx(hash-map("got" nil) hash-map("http" "get" "id" "a" "url" "https://example.com/x"))
defn update(state in):
  =>: assoc(state "got" or(get(in "http") state.got))
defn view(state): vector()
`);
  g.setLive(true);
  update(g);
  update(g);
  check('and allows nothing: http is refused', g.takeHttp() === '[]' && !!JSON.parse(g.state()).got?.a?.error, `${g.error()} ${g.state()}`);
  g.free();
}
console.log(failed ? `${failed} failed` : 'the game core stands on its own');
process.exit(failed ? 1 : 0);
