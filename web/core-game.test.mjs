// node web/core-game.test.mjs: the game core in the wasm module (WebGame,
// web/engine/src/game.rs) on its own, in Node, with no page and no other YS
// runtime made first. It checks what the core needs from the module itself:
//   - an endless loop stops with an error (the time limit's clock is set);
//   - env.platform says "web";
//   - a `tick-rate` effect changes the rate the page reads (tickRate);
//   - a `load` request is known to wait (loadWaiting), and the next update has it;
//   - init's meshes come out before the first update (takeInitMeshes);
//   - a clock that is not a number or without end changes nothing.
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

let failed = 0;
const check = (what, ok, detail = '') => { if (!ok) failed++; console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: ${detail}`}`); };
const open = (text, saves = '') => {
  const files = new m.WebFiles();
  files.add('main.ys', new TextEncoder().encode(text));
  return m.WebGame.open(files, 1, saves);
};
const update = (g, input = {}) => JSON.parse(g.update(JSON.stringify({ dt: 1 / 60, ...input })));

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
console.log(failed ? `${failed} failed` : 'the game core stands on its own');
process.exit(failed ? 1 : 0);
