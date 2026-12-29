// node web/core.e2e.mjs: play.html (web/engine.js and web/core-game.js) in a real browser.
// Needs web/engine/pkg (scripts/build-web.sh engine), target/release/gay (cargo build
// --release) and Playwright with Chromium (run with NODE_PATH=$(npm root -g)). It starts
// web/serve.py on a free port and, for each game in GAMES, checks that:
//   - the page loads the game with no error and draws a frame;
//   - fed key and mouse events over some updates, it ends in the state the desktop
//     ends in (`gay shot --input`) on the inputs the page made of those events.
// Then, with small games of its own, that:
//   - a game hosts another (waypost's worlds; a game that init opens);
//   - hot reload keeps the state, and a file that doesn't parse leaves it;
//   - the profiler counts the game's functions and the debugger stops, steps and continues;
//   - F1 shows the overlay (web/perf.js), which the game doesn't see, and PageDown
//     scrolls its state;
//   - engine://performance.json has the page's times, when the config asks for it;
//   - the page follows the game's tick rate and its waiting `load`;
//   - ?server.NAME=URL and ?param.NAME=VALUE reach the game;
//   - a save slot the game writes lands in the page's storage;
//   - http requests are answered: a GET of JSON, a missing page, and a host the game's
//     config doesn't list, which shows in the page's log;
//   - a secret the game set goes out in the header that names it, and is kept
//     in the page's storage; a header naming a missing secret, or one bound to
//     another host, fails the request;
//   - fs requests are answered: a write to user://, reading it back, a list, a missing
//     file and a path that leaves the folder;
//   - `notify`, sources, videos, `requires:` and an update no frame shows work;
//   - play.html says what the lint finds when a game loads, and a web export doesn't.
import { spawn, spawnSync } from 'node:child_process';
import { mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { differences } from './state-diff.mjs';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = fileURLToPath(new URL('..', import.meta.url));

const GAY = process.env.GAY_ENGINE ?? `${root}target/release/gay`;
const OUT = `${root}out/core-e2e`;
mkdirSync(OUT, { recursive: true });
const LINT = `${root}examples/games/zzc-lint`;

/** The games, and the keys held from which update to which. */
const GAMES = [
  { name: 'pong', ticks: 120, keys: [['w', 5, 40], ['ArrowDown', 20, 90], [' ', 2, 4]] },
  { name: 'tumble', ticks: 90, keys: [], clicks: [[30, 320, 100]] },
  { name: 'picking', ticks: 30, keys: [], clicks: [[3, 95, 170], [12, 95, 170]], selected: 'ball' },
  // A game that hosts games: 1 enters the Meadow (worlds/meadow in a viewport), the arrows walk there.
  { name: 'waypost', ticks: 90, keys: [['1', 5, 7], ['ArrowRight', 30, 60]], hosted: 'meadow' },
  { name: 'delve', ticks: 60, keys: [['ArrowRight', 3, 5], ['ArrowDown', 10, 12], ['ArrowRight', 20, 22], ['ArrowUp', 30, 32]] },
];

const freePort = () => new Promise((ok) => {
  const s = createServer().listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => ok(port)); });
});
const port = await freePort();
const server = spawn('python3', ['web/serve.py', String(port)], { cwd: root, stdio: 'ignore' });
const base = `http://localhost:${port}/web/`;

let failed = 0;
const check = (what, ok, detail = '') => {
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: ${detail}`}`);
};

/** Run the game's script on the page: stop its own loop, start again with
 *  seed 1, then one update at a time with the events of that update. */
async function play(p, { ticks, keys = [], clicks = [], hosted = null }) {
  return p.evaluate(async ({ ticks, keys, clicks, hosted }) => {
    const g = window.game;
    g.running = false;
    // A hosted game's requests are waited for, as a replay does on the
    // desktop, so it runs over the same updates there.
    g.hosts.wait = true;
    await new Promise((r) => setTimeout(r, 100));   // the loop's last turn ends
    g.core.keepInputs(true);
    await g.start(1);
    const inputs = [];
    const key = (k) => ({ key: k, code: k === ' ' ? 'Space' : k.length === 1 ? `Key${k.toUpperCase()}` : k, preventDefault() {}, repeat: false });
    const rect = g.canvas.getBoundingClientRect();
    for (let t = 0; t < ticks && !g.error; t++) {
      for (const [k, from, to] of keys) {
        if (t === from) g.keyDown(key(k));
        if (t === to) g.keyUp(key(k));
      }
      for (const [at, x, y] of clicks) {
        const e = { clientX: rect.left + x * rect.width / g.logical().width, clientY: rect.top + y * rect.height / g.logical().height, button: 0, preventDefault() {} };
        if (t === at) g.mouseMove(e, true);
        if (t === at + 2) g.mouseMove(e, false);
      }
      await g.exclusive(() => g.update(1 / (g.config['tick-rate'] || 60)));
      inputs.push(JSON.parse(g.core.lastInput()));
    }
    g.render();
    await new Promise((r) => setTimeout(r, 1000));   // assets the frame asked for arrive
    g.renderer.capture();
    g.render();
    const px = await g.renderer.takePixels();
    const inside = hosted ? g.hosts.games.get(hosted) : null;
    return { inputs, error: g.error ?? null, tick: g.tick, state: await g.getState(), hosted: inside ? { tick: inside.tick, problem: inside.problem, state: await inside.game?.getState() } : null, width: px?.width, height: px?.height, data: px ? Array.from(px.data) : null };
  }, { ticks, keys, clicks, hosted });
}

/** The desktop's state after the same inputs (`gay shot --input`), or an error. */
function desktop(name, inputs) {
  const [file, state] = [`${OUT}/${name}.jsonl`, `${OUT}/${name}.json`];
  writeFileSync(file, [{ seed: 1 }, ...inputs].map((l) => `${JSON.stringify(l)}\n`).join(''));
  const r = spawnSync(GAY, ['shot', `examples/games/${name}`, '--input', file, '--out', `${OUT}/${name}.png`, '--state', state], { cwd: root, encoding: 'utf8', timeout: 120000 });
  if (r.status !== 0) throw new Error(`gay shot ${name}: ${(r.stderr || r.error?.message || '').trim().split('\n').slice(-3).join(' / ')}`);
  return JSON.parse(readFileSync(state, 'utf8'));
}

// `node web/core.e2e.mjs webgpu` runs the same checks on WebGPU (plain
// --enable-unsafe-webgpu, as web/render.e2e.ys launches it); the default is WebGL2.
// In the cloud container's Chromium (SwiftShader) a WebGPU run sometimes stops at
// "takePixels: the GPU never finished the copy", so
// `cargo xtask check --full` runs the WebGL2 one only.
const RENDERER = process.argv[2] === 'webgpu' ? 'webgpu' : 'webgl';
const browser = await chromium.launch(RENDERER === 'webgpu' ? { args: ['--enable-unsafe-webgpu'] } : {});
try {
  for (let i = 0; i < 50; i++) {
    try { if ((await fetch(base)).ok) break; } catch { /* not yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  const open = async (page) => {
    const p = await browser.newPage({ viewport: { width: 1000, height: 800 } });
    const said = [];
    p.on('console', (m) => said.push(m.text()));
    p.on('pageerror', (e) => said.push(`pageerror: ${e.message}`));
    await p.goto(base + page);
    await p.waitForFunction(() => window.game?.hasState || window.game?.error, null, { timeout: 120000 });
    // Every check runs the updates itself. A page left running would queue
    // frames faster than a software GPU draws them (nothing paces frames
    // drawn offscreen), and the other page's takePixels would wait for them.
    await p.evaluate(() => { window.game.running = false; });
    return { p, said };
  };
  for (const game of GAMES) {
    const { name } = game;
    const { p } = await open(`play.html?renderer=${RENDERER}&offscreen#${name}`);
    const got = await play(p, game);
    check(`${name}: no error`, !got.error, got.error);
    check(`${name}: it ran ${game.ticks} updates`, got.tick === game.ticks, `${got.tick}`);
    const diff = differences(desktop(name, got.inputs), got.state);
    check(`${name}: the state the desktop ends in on the same inputs`, diff.length === 0, `\n     ${diff.join('\n     ')}`);
    check(`${name}: draws a frame`, !!got.data && new Set(got.data.filter((_, i) => i % 4 === 0)).size >= 2, `${got.width}x${got.height}`);
    if (game.hosted) check(`${name}: hosts ${game.hosted}, which ran`, !!got.hosted && !got.hosted.problem && got.hosted.tick > 0, JSON.stringify(got.hosted).slice(0, 200));
    if (game.selected) check(`${name}: the click picked ${game.selected}`, got.state?.selected === game.selected, JSON.stringify(got.state?.selected));
    await p.close();
  }

  // A game whose init opens a hosted game: the effect comes from the core's
  // init (WebGame.initGames), not from an update.
  const OPENER = `!ys-0
defn config():
  =>: hash-map("title" "opener" "width" 320 "height" 180 "tick-rate" 60)
defn init(env):
  =>: fx(hash-map("n" 0) host-open("m" "worlds/meadow") host-play("m"))
defn update(state in):
  =>: assoc(state "n" inc(state.n) "inside" host-tick(in "m"))
defn view(state):
  =>: vector(hash-map("viewport" "m" "rect" vector(0 0 320 180)))
`;
  const opened = async (page) => {
    const { p } = await open(page);
    const got = await p.evaluate(async (text) => {
      const g = window.game;
      g.running = false;
      await new Promise((r) => setTimeout(r, 100));
      g.hosts.wait = true;
      await g.load(text, { keepState: false });
      for (let i = 0; i < 20 && !g.error; i++) await g.exclusive(() => g.update(1 / 60));
      const m = g.hosts.games.get('m');
      return { error: g.error ?? null, state: await g.getState(), hosted: m ? { tick: m.tick, problem: m.problem, state: await m.game?.getState() } : null };
    }, OPENER);
    await p.close();
    return got;
  };
  const openedCore = await opened(`play.html?renderer=${RENDERER}&offscreen#waypost`);
  check('a game init opens runs', !openedCore.error && !!openedCore.hosted && !openedCore.hosted.problem && openedCore.hosted.tick > 0 && openedCore.state?.inside > 0, JSON.stringify(openedCore).slice(0, 300));

  // Hot reload: new code runs on the state the game had, a file that does
  // not parse leaves the state and says why, and the fixed file runs on.
  const counter = (step, extra = '') => `!ys-0
defn config():
  =>: hash-map("title" "counter" "width" 64 "height" 64 "tick-rate" 60)
defn init(env):
  =>: hash-map("n" 0${extra})
defn update(state in):
  =>: assoc(state "n" (state.n + ${step}))
defn view(state):
  =>: vector(hash-map("rect" vector(state.n 0 4 4) "color" "#fff"))
`;
  const reloaded = async (page) => {
    const { p } = await open(page);
    const got = await p.evaluate(async ([one, ten, bad, more]) => {
      const g = window.game;
      g.running = false;
      await new Promise((r) => setTimeout(r, 100));
      const step = async (k) => { for (let i = 0; i < k && !g.error; i++) await g.exclusive(() => g.update(1 / 60)); };
      const at = async () => ({ n: (await g.getState())?.n ?? null, tick: g.tick, error: g.error ? 'error' : null });
      const out = {};
      await g.load(one, { keepState: false });
      await step(5);
      out.before = await at();
      await g.load(ten);
      out.kept = await at();
      await step(2);
      out.newCode = await at();
      await g.load(bad);
      out.broken = await at();
      await g.load(ten);
      await step(1);
      out.fixed = await at();
      // init changed: its new key joins the kept state.
      await g.load(more);
      out.merged = await g.getState();
      await g.load(one, { keepState: false });
      out.fresh = await at();
      return out;
    }, [counter(1), counter(10), counter(10).replace('assoc(state', 'assoc((state'), counter(10, ' "lives" 3')]);
    await p.close();
    return got;
  };
  const hotCore = await reloaded(`play.html?renderer=${RENDERER}&offscreen#pong`);
  check('hot reload keeps the state and the tick', hotCore.kept?.n === 5 && hotCore.kept?.tick === 5, JSON.stringify(hotCore));
  check('hot reload: the new code runs on the kept state', hotCore.newCode?.n === 25, JSON.stringify(hotCore));
  check('hot reload: a file that does not parse is an error, and the fixed one runs on', hotCore.broken?.error === 'error' && hotCore.fixed?.n === 35 && !hotCore.fixed?.error, JSON.stringify(hotCore));
  check('hot reload: a new init key joins the state', hotCore.merged?.lives === 3 && hotCore.merged?.n === 35, JSON.stringify(hotCore));
  check('a load that does not keep the state starts the game again', hotCore.fresh?.n === 0 && hotCore.fresh?.tick === 0, JSON.stringify(hotCore));

  // The profiler and the debugger: rows, stops, locals and steps.
  const PROBE = `!ys-0
defn config():
  =>: hash-map("title" "probe" "width" 64 "height" 64 "tick-rate" 60)
defn init(env):
  =>: hash-map("n" 0)
defn bump(n):
  m =: n + 1
  =>: m
defn update(state in):
  k =: bump(state.n)
  =>: assoc(state "n" k)
defn view(state):
  =>: vector(hash-map("rect" vector(state.n 0 4 4) "color" "#fff"))
`;
  const probed = async (page) => {
    const { p } = await open(page);
    const got = await p.evaluate(async (text) => {
      const g = window.game;
      g.running = false;
      await new Promise((r) => setTimeout(r, 100));
      await g.load(text, { keepState: false });
      const step = async (k) => { for (let i = 0; i < k && !g.error; i++) await g.exclusive(() => g.update(1 / 60)); };
      const out = {};
      await g.profileRequest({ on: true });
      await step(10);
      const pr = await g.profileRequest({ take: true, report: true });
      out.rows = (pr.rows ?? []).filter((r) => r.file === 'main.ys').map((r) => [r.name, r.calls, r.file, r.line]).sort((a, b) => a[3] - b[3]);   // the profiler's order is by time
      out.report = { keys: Object.keys(pr.report ?? {}).sort(), ticks: pr.report?.ticks, functions: (pr.report?.functions ?? []).length > 0, frames: !!pr.frames, memory: Object.keys(pr.memory ?? {}).sort(), folded: (pr.folded ?? '').includes('bump') };
      await g.profileRequest({ on: false });
      await step(3);
      out.offRows = ((await g.profileRequest({ take: true })).rows ?? []).length;
      out.on = await g.debugRequest({ on: true, breakpoints: [{ file: 'main.ys', line: 7 }] });
      await step(1);
      out.paused = g.debugPaused();
      out.stop = g.debugState()?.stop;
      out.value = (await g.debugRequest({ value: { name: 'n', path: [] } })).value;
      await step(2);
      out.held = { tick: g.tick, n: (await g.getState()).n };
      out.over = (await g.debugRequest({ step: 'over' })).state?.stop;
      out.cont = (await g.debugRequest({ step: 'continue' })).state;
      out.ran = { tick: g.tick, n: (await g.getState()).n, error: g.error ?? null };
      out.off = await g.debugRequest({ on: false });
      await step(2);
      out.end = { tick: g.tick, n: (await g.getState()).n };
      return out;
    }, PROBE);
    await p.close();
    return got;
  };
  const devCore = await probed(`play.html?renderer=${RENDERER}&offscreen#pong`);
  check('the profiler counts the game\'s functions in its files', JSON.stringify(devCore.rows) === '[["bump",10,"main.ys",6],["update",10,"main.ys",9],["view",10,"main.ys",12]]' && devCore.report?.ticks === 10 && devCore.report?.folded, JSON.stringify(devCore.rows) + JSON.stringify(devCore.report));
  check('the profiler counts nothing once it is off', devCore.offRows === 0, JSON.stringify(devCore.offRows));
  check('the debugger stops at a breakpoint with its locals', devCore.paused === true && devCore.stop?.file === 'main.ys' && devCore.stop?.line === 7 && devCore.stop?.func === 'bump' && devCore.value?.value === 13, JSON.stringify([devCore.paused, devCore.stop, devCore.value]));
  check('the debugger holds the game while it is stopped: two more updates do nothing', devCore.held?.tick === 14 && devCore.held?.n === 14, JSON.stringify(devCore.held));
  check('the debugger steps and continues, and off lets the game run', devCore.over?.kind === 'return' && devCore.cont?.paused === false && devCore.ran?.n === 14 && devCore.end?.n === 16 && devCore.end?.tick === 16, JSON.stringify([devCore.over, devCore.cont, devCore.ran, devCore.end]));

  // The F1 overlay (web/perf.js): over the frame while it shows, with the
  // state's lines; the game sees neither F1 nor the PageDown that scrolls it.
  const KEYED = `!ys-0
defn config():
  =>: hash-map("title" "keyed" "width" 640 "height" 360 "tick-rate" 60)
defn init(env):
  =>: hash-map("seen" vector() "rows" vec(map(\\(hash-map("n" _ "text" "a line that is long enough to need a line of its own")) range(60))))
defn update(state in):
  =>: assoc(state "seen" vec(concat(state.seen keys(in.pressed))))
defn view(state):
  =>: vector()
`;
  const overlaid = async (page) => {
    const { p } = await open(page);
    const got = await p.evaluate(async (text) => {
      const g = window.game;
      g.running = false;
      await new Promise((r) => setTimeout(r, 100));
      await g.load(text, { keepState: false });
      const step = async (k) => { for (let i = 0; i < k && !g.error; i++) await g.exclusive(() => g.update(1 / 60)); };
      const press = async (key) => { const mine = g.keyDown({ key, code: key }); await step(1); g.keyUp({ key, code: key }); await step(1); return mine; };
      const pixels = async () => { g.renderer.capture(); g.render(); return Array.from((await g.renderer.takePixels()).data).join(); };
      const out = {};
      await press('PageDown');
      const plain = await pixels();
      await press('F1');
      await step(60);   // a memory sample
      g.render();
      await g.exclusive(() => {});   // the state is there
      await new Promise((r) => setTimeout(r, 0));
      out.memory = g.perf.memory(true).length;
      // Its numbers move, so the state's half is what tells a scroll.
      const right = (s) => { const d = s.split(','), w = 4 * g.canvas.width; return d.filter((_, i) => i % w >= w / 2).join(); };
      const open = await pixels();
      out.drawn = right(open) !== right(plain);
      await press('PageDown');
      out.scrolled = right(await pixels()) !== right(open);
      await press('F1');
      out.gone = (await pixels()) === plain;
      out.seen = (await g.getState()).seen;
      out.error = g.error ?? null;
      return out;
    }, KEYED);
    await p.close();
    return got;
  };
  {
    const o = await overlaid(`play.html?renderer=${RENDERER}&offscreen#pong`);
    check(`F1: the overlay shows, scrolls and goes, with a memory line`, !o.error && o.drawn && o.scrolled && o.gone && o.memory === 1, JSON.stringify(o));
    check(`F1: the game sees neither F1 nor the keys that scroll it`, JSON.stringify(o.seen) === '["pagedown"]', JSON.stringify(o.seen));
  }

  // engine://performance.json: the page's times, for a game whose config asks.
  const RECORDED = (key) => `!ys-0
defn config():
  =>: hash-map("title" "recorded" "package" hash-map("version" "1.2.0") "width" 64 "height" 64 "tick-rate" 60 ${key})
defn init(env):
  =>: hash-map("n" 0)
defn update(s in):
  n =: inc(s.n)
  =>: if((n == 5) fx(assoc(s "n" n) fs-read("r" "engine://performance.json")) assoc(s "n" n "got" (fs-answer(in "r") || s.got)))
defn view(s):
  =>: vector()
`;
  const recorded = async (page, key) => {
    const { p } = await open(page);
    const got = await p.evaluate(async (text) => {
      const g = window.game;
      g.running = false;
      await new Promise((r) => setTimeout(r, 100));
      g.stats.frames?.clear();
      await g.load(text, { keepState: false });
      for (let i = 0; i < 8 && !g.error; i++) await g.exclusive(() => g.update(1 / 60));
      return g.error ? { error: g.error } : (await g.getState()).got;
    }, RECORDED(key));
    await p.close();
    return got;
  };
  {
    const page = `play.html?renderer=${RENDERER}&offscreen#pong`;
    const r = (await recorded(page, '"run" hash-map("performance-record" true)'))?.data;
    check(`a game reads its performance record`, r?.platform === 'web' && r.game?.title === 'recorded' && r.game?.version === '1.2.0'
      && r['tick-rate'] === 60 && r.frames?.count === 5 && r.gpu?.timed === (RENDERER === 'webgpu') && r.memory?.['state-bytes'] > 0 && r.memory?.['heap-bytes'] > 1e6, JSON.stringify(r)?.slice(0, 500));
    const no = await recorded(page, '');
    check(`no record without performance-record in config`, no?.error?.includes('performance-record: true'), JSON.stringify(no));
  }

  // What the page reads and the core decides: env.platform, the rate a
  // `tick-rate` effect sets, and a turn-based game's `load` that waits.
  const RATED = `!ys-0
defn config():
  =>: hash-map("title" "rated" "width" 64 "height" 64 "tick-rate" 60)
defn init(env):
  =>: hash-map("n" 0 "platform" env.platform)
defn update(state in):
  n =: inc(state.n)
  s =: assoc(state "n" n)
  =>: if((n == 2) fx(s hash-map("tick-rate" 30)) s)
defn view(state):
  =>: vector()
`;
  const TURNS = `!ys-0
defn config():
  =>: hash-map("title" "turns" "width" 64 "height" 64 "tick-rate" 0)
defn init(env):
  =>: fx(hash-map("got" "nothing") hash-map("load" "main"))
defn update(state in):
  =>: assoc(state "got" get(in "load"))
defn view(state):
  =>: vector()
`;
  const followed = async (page) => {
    const { p } = await open(page);
    const got = await p.evaluate(async ([rated, turns]) => {
      const g = window.game;
      g.running = false;
      await new Promise((r) => setTimeout(r, 100));
      const step = async (k) => { for (let i = 0; i < k && !g.error; i++) await g.exclusive(() => g.update(1 / 60)); };
      const out = {};
      await g.load(rated, { keepState: false });
      out.platform = (await g.getState())?.platform;
      out.rate = [g.config['tick-rate']];
      await step(3);
      out.rate.push(g.config['tick-rate']);
      await g.load(turns, { keepState: false });
      out.turnRate = g.config['tick-rate'];
      out.loadWaits = g.loadRequests.length > 0;
      await step(1);
      out.loaded = { got: (await g.getState())?.got, waits: g.loadRequests.length > 0 };
      out.error = g.error ?? null;
      return out;
    }, [RATED, TURNS]);
    await p.close();
    return got;
  };
  const folCore = await followed(`play.html?renderer=${RENDERER}&offscreen#pong`);
  check('env.platform is "web"', folCore.platform === 'web', JSON.stringify(folCore));
  check('the page\'s rate follows a tick-rate effect', JSON.stringify(folCore.rate) === '[60,30]', JSON.stringify(folCore));
  check('a turn-based game\'s load makes the page update', folCore.turnRate === 0 && folCore.loadWaits === true && folCore.loaded?.waits === false && !folCore.error, JSON.stringify(folCore));

  // The page's ?server.NAME=URL points a config server elsewhere: env.servers
  // has it, and its host joins the http allow-list.
  const SERVED = `!ys-0
defn config():
  =>: hash-map("title" "served" "width" 64 "height" 64 "tick-rate" 60 "http" hash-map("servers" hash-map("hall" "http://localhost:8787" "shelf" "http://localhost:8765")))
defn init(env):
  =>: fx(hash-map("servers" env.servers "answer" nil) http-get("ping" str(get(env.servers "hall") "/examples/games/pong/files.json")))
defn update(state in):
  a =: get-in(in ["http" "ping"])
  =>: if(a assoc(state "answer" get(a "status")) state)
defn view(state):
  =>: vector()
`;
  const served = async (page) => {
    const { p } = await open(page);
    const got = await p.evaluate(async (text) => {
      const g = window.game;
      g.running = false;
      await new Promise((r) => setTimeout(r, 100));
      await g.load(text, { keepState: false });
      for (let t = Date.now(); Date.now() - t < 15000;) {
        await g.exclusive(() => g.update(1 / 60));
        if ((await g.getState())?.answer != null || g.error) break;
        await new Promise((r) => setTimeout(r, 50));
      }
      const s = await g.getState();
      return { servers: s?.servers, answer: s?.answer, error: g.error ?? null };
    }, SERVED);
    await p.close();
    return got;
  };
  const hall = `server.hall=${encodeURIComponent(`http://localhost:${port}`)}`;
  const srvCore = await served(`play.html?${hall}&renderer=${RENDERER}&offscreen#pong`);
  check('?server.NAME=URL: env.servers has it, and a request to it goes out', srvCore.servers?.hall === `http://localhost:${port}` && srvCore.servers?.shelf === 'http://localhost:8765' && srvCore.answer === 200 && !srvCore.error, JSON.stringify(srvCore));

  // ?param.NAME=VALUE: env.params, without the ones whose name isn't sound.
  const GIVEN = `!ys-0
defn init(env):
  =>: hash-map("params" env.params)
defn update(state in): state
defn view(state): vector()
`;
  const given = async (query) => {
    const { p } = await open(`play.html?${query}renderer=${RENDERER}&offscreen#pong`);
    const got = await p.evaluate(async (text) => {
      const g = window.game;
      g.running = false;
      await new Promise((r) => setTimeout(r, 100));
      await g.load(text, { keepState: false });
      return { params: (await g.getState())?.params ?? null, error: g.error ?? null };
    }, GIVEN);
    await p.close();
    return JSON.stringify(got);
  };
  const town = 'param.town=K7QX%202M&param.No=1&';
  const parCore = await given(town);
  check('?param.NAME=VALUE: env.params', parCore === '{"params":{"town":"K7QX 2M"},"error":null}', parCore);
  const parNone = await given('');
  check('no ?param: no env.params', parNone === '{"params":null,"error":null}', parNone);

  // ?locale=es: the player's language, before the browser's own.
  for (const [query, want] of [['locale=es&', 'es'], ['', 'en']]) {
    const { p } = await open(`play.html?${query}renderer=${RENDERER}&offscreen#polyglot`);
    const got = await p.evaluate(() => window.game.console('=>: locale()'));
    check(`the game speaks ${want} with ${query ? '?locale=es' : 'no ?locale'}`, got.value === want, JSON.stringify(got));
    await p.close();
  }

  const { p } = await open(`play.html?renderer=${RENDERER}&offscreen#pong`);
  const SAVER = `!ys-0
defn config()::
  title: saver
  width: 64
  height: 64
  tick-rate: 60
defn init(env):
  =>: hash-map("n" get(saved-data(env) "n" 0))
defn update(state in):
  n =: state.n + 1
  =>: fx(hash-map("n" n) save-effect(hash-map("n" n)))
defn view(state):
  =>: vector()
`;
  const saved = await p.evaluate(async (text) => {
    const g = window.game;
    g.running = false;
    await new Promise((r) => setTimeout(r, 100));
    for (const k of Object.keys(localStorage)) if (k.startsWith('gay-engine:pong:')) localStorage.removeItem(k);
    await g.load(text, { keepState: false });
    const first = (await g.getState())?.n;
    for (let i = 0; i < 3 && !g.error; i++) await g.exclusive(() => g.update(1 / 60));
    const slot = localStorage.getItem('gay-engine:pong:main');
    await g.load(text, { keepState: false });
    return { error: g.error ?? null, first, slot, again: (await g.getState())?.n };
  }, SAVER);
  check('a save lands in the page\'s storage', !saved.error && saved.first === 0 && saved.slot === '{"n":3}', JSON.stringify(saved));
  check('the next load\'s init sees the slot', saved.again === 3, JSON.stringify(saved));
  await p.close();

  // http on the core: the page only sends. A game asks this server for a JSON
  // file and a missing one, and a host its config doesn't list for anything.
  const ASKER = `!ys-0
defn config():
  =>: hash-map("title" "asker" "width" 64 "height" 64 "tick-rate" 60 "http" hash-map("hosts" vector("localhost:${port}")))
defn init(env):
  =>: fx(hash-map("got" hash-map()) http-get("list" "http://localhost:${port}/examples/games/pong/files.json") http-get("none" "http://localhost:${port}/examples/games/pong/no-such-file.json") http-get("far" "http://example.invalid/x"))
defn update(state in):
  =>: assoc(state "got" merge(state.got get(in "http" hash-map())))
defn view(state):
  =>: vector()
`;
  // `reloadThen`: once `text` has its answers, load the page again and run
  // that game instead (what the page kept is all it starts with).
  const ask = async (page, text = ASKER, want = 3, sent = [], reloadThen = null) => {
    const { p, said } = await open(page);
    p.on('request', (r) => sent.push([r.url(), r.headers()]));
    const run = (text, want) => p.evaluate(async ({ text, want }) => {
      const g = window.game;
      g.running = false;
      await new Promise((r) => setTimeout(r, 100));
      await g.load(text, { keepState: false });
      for (let i = 0; i < 200 && !g.error; i++) {
        await g.exclusive(() => g.update(1 / 60));
        const s = await g.getState();
        if (Object.keys(s?.got ?? {}).length === want) return { got: s.got, waiting: g.http.waiting(), stored: Object.keys(localStorage).filter((k) => k.startsWith('gay-engine-secrets:')) };
        await new Promise((r) => setTimeout(r, 25));
      }
      return { error: g.error ?? 'no answers', got: (await g.getState())?.got };
    }, { text, want });
    const first = await run(text, want);
    if (!reloadThen || first.error) {
      await p.close();
      return { ...first, said };
    }
    await p.reload();
    await p.waitForFunction(() => window.game?.hasState || window.game?.error, null, { timeout: 120000 });
    const got = await run(reloadThen.text, reloadThen.want);
    await p.close();
    return got;
  };
  const onCore = await ask(`play.html?renderer=${RENDERER}&offscreen#pong`);
  const g = onCore.got ?? {};
  check('http: a GET brings the JSON body', !onCore.error && g.list?.ok === true && g.list.status === 200 && Array.isArray(g.list.body), JSON.stringify(onCore).slice(0, 300));
  check('http: a missing page answers with its status', g.none?.ok === false && g.none.status === 404, JSON.stringify(g.none));
  check('http: a host the config does not list is refused', g.far?.ok === false && /example\.invalid/.test(g.far.error ?? ''), JSON.stringify(g.far));
  check('http: nothing waits once the answers are in', onCore.waiting === false, JSON.stringify(onCore.waiting));
  // What the desktop prints to stderr reaches the page's log on the core too.
  const refusal = (r) => r.said.filter((t) => t.includes('[http] far:') && t.includes('example.invalid'));
  check('the core\'s messages reach the page\'s log', refusal(onCore).length === 1, JSON.stringify([refusal(onCore), onCore.said.slice(-4)]).slice(0, 400));

  // Secrets on the core: the page's vault keeps what the game set, and the
  // core puts it in the header that names it as the request leaves.
  const file = `http://localhost:${port}/examples/games/pong/files.json`;
  const KEEPER = `!ys-0
defn config():
  =>: hash-map("title" "keeper" "width" 64 "height" 64 "tick-rate" 60 "http" hash-map("hosts" vector("localhost:${port}")))
defn init(env):
  =>: fx(hash-map("got" hash-map()) secret-set("token" "s3cret-e2e" vector("localhost:${port}")) secret-set("away" "s3cret-away" vector("api.other.dev")) http-get("away" "${file}?away" hash-map("X-Token" http-secret("away"))) http-get("with" "${file}?with" hash-map("X-Token" http-secret("token"))) http-get("without" "${file}?without" hash-map("X-Token" http-secret("nope"))))
defn update(state in):
  =>: assoc(state "got" merge(state.got get(in "http" hash-map())))
defn view(state):
  =>: vector()
`;
  const coreSent = [];
  const keptCore = await ask(`play.html?renderer=${RENDERER}&offscreen#pong`, KEEPER, 3, coreSent);
  const k = keptCore.got ?? {};
  const withToken = coreSent.find(([url]) => url.endsWith('?with'));
  check('secrets: the request goes out with the secret in its header', !keptCore.error && k.with?.ok === true && withToken?.[1]['x-token'] === 's3cret-e2e', JSON.stringify([keptCore.error, k.with?.ok, withToken?.[1]]).slice(0, 300));
  check('secrets: a header naming no stored secret fails the request, unsent', /no secret named/.test(k.without?.error ?? '') && !coreSent.some(([url]) => url.endsWith('?without')), JSON.stringify(k.without));
  check('secrets: one bound to another host fails the request, unsent', /secret away may not go to localhost/.test(k.away?.error ?? '') && !coreSent.some(([url]) => url.endsWith('?away')), JSON.stringify(k.away));
  check('secrets: the page keeps them, sealed', keptCore.stored?.length === 1 && !JSON.stringify(keptCore).includes('s3cret-e2e'), JSON.stringify(keptCore.stored));
  // A secret only the page's vault holds (set before a reload) reaches the
  // core: the game after the reload never sets it.
  const USER = `!ys-0
defn config():
  =>: hash-map("title" "keeper" "width" 64 "height" 64 "tick-rate" 60 "http" hash-map("hosts" vector("localhost:${port}")))
defn init(env):
  =>: fx(hash-map("got" hash-map()) http-get("later" "${file}?later" hash-map("X-Token" http-secret("token"))))
defn update(state in):
  =>: assoc(state "got" merge(state.got get(in "http" hash-map())))
defn view(state):
  =>: vector()
`;
  const laterSent = [];
  const later = await ask(`play.html?renderer=${RENDERER}&offscreen#pong`, KEEPER, 3, laterSent, { text: USER, want: 1 });
  const laterToken = laterSent.find(([url]) => url.endsWith('?later'));
  check('secrets: a secret kept before a reload goes out after it', !later.error && later.got?.later?.ok === true && laterToken?.[1]['x-token'] === 's3cret-e2e', JSON.stringify([later.error, later.got?.later, laterToken?.[1]]).slice(0, 300));
  // A secret that the engine makes: the same one on both requests, made again
  // or after a reload, and never a second one.
  const maker = (ids) => `!ys-0
defn config():
  =>: hash-map("title" "maker" "width" 64 "height" 64 "tick-rate" 60 "http" hash-map("hosts" vector("localhost:${port}")))
defn init(env):
  =>: fx(hash-map("got" hash-map()) ${ids.map((id) => `secret-make("made") http-get("${id}" "${file}?${id}" hash-map("X-Token" http-secret("made")))`).join(' ')})
defn update(state in):
  =>: assoc(state "got" merge(state.got get(in "http" hash-map())))
defn view(state):
  =>: vector()
`;
  {
    const sent = [];
    const after = await ask(`play.html?renderer=${RENDERER}&offscreen#pong`, maker(['one', 'two']), 2, sent, { text: maker(['three']), want: 1 });
    const keys = ['one', 'two', 'three'].map((id) => sent.find(([url]) => url.endsWith(`?${id}`))?.[1]['x-token']);
    check('secrets: one that the engine made goes out, and stays the same', !after.error && /^[0-9a-f]{64}$/.test(keys[0] ?? '') && keys.every((k) => k === keys[0]), JSON.stringify([after.error, keys.map((k) => k?.length)]));
  }

  // fs on the core: the page's folder carries the requests out
  // (here serve.py's, with user:// in examples/games/pong/user/).
  const FILER = `!ys-0
defn config():
  =>: hash-map("title" "filer" "width" 64 "height" 64 "tick-rate" 60)
defn init(env):
  =>: fx(hash-map("got" hash-map()) fs-write-json("w" "user://core-e2e/n.json" hash-map("a" 1)) fs-read("r" "user://core-e2e/n.json") fs-list("l" "user://core-e2e") fs-read("none" "user://core-e2e/none.json") fs-read("out" "../x.json"))
defn update(state in):
  =>: assoc(state "got" merge(state.got get(in "fs" hash-map())))
defn view(state):
  =>: vector()
`;
  const fsCore = await ask(`play.html?renderer=${RENDERER}&offscreen#pong`, FILER, 5);
  const f = fsCore.got ?? {};
  check('fs: a write to user:// is answered ok', !fsCore.error && f.w && !f.w.error, JSON.stringify(fsCore).slice(0, 300));
  check('fs: the file reads back', f.r?.data?.a === 1, JSON.stringify(f.r));
  check('fs: the folder lists it', JSON.stringify(f.l ?? '').includes('n.json'), JSON.stringify(f.l));
  check('fs: a missing file and a path out of the folder are errors', !!f.none?.error && !!f.out?.error, JSON.stringify([f.none, f.out]));

  // What the page answers itself: a notification's permission, a
  // plugin's source, a video, and an update whose view no frame shows.
  const PAGES = `!ys-0
defn config():
  =>: hash-map("title" "pages" "width" 64 "height" 64 "tick-rate" 60)
defn init(env):
  =>: fx(hash-map("n" 0 "got" hash-map()) hash-map("notify" "ask"))
defn update(state in):
  s =: update-in(state vector("n") inc)
  got =: merge(state.got select-keys(in vector("notify" "sources")) if(get(in "videos") hash-map("video" get-in(in vector("videos" "v" "playing"))) hash-map()))
  =>: if(zero?(state.n) fx(assoc(s "got" got) hash-map("video" "v" "file" "none.webm") hash-map("source" "sysstat" "call" "sample" "id" "cpu")) assoc(s "got" got))
defn view(state):
  =>: vector(hash-map("rect" vector(state.n 0 4 4) "color" "red"))
`;
  const answered = async (page) => {
    const { p } = await open(page);
    const got = await p.evaluate(async (text) => {
      const g = window.game;
      g.running = false;
      await new Promise((r) => setTimeout(r, 100));
      await g.load(text, { keepState: false });
      for (let i = 0; i < 40 && !g.error; i++) { await g.exclusive(() => g.update(1 / 60)); await new Promise((r) => setTimeout(r, 10)); }
      const drawn = JSON.stringify(g.view);
      await g.exclusive(() => g.update(1 / 60, undefined, false));
      const late = [g.viewLate, JSON.stringify(g.view) === drawn];
      await g.exclusive(() => g.freshView());
      const out = { error: g.error ?? null, state: await g.getState(), late, fresh: [g.viewLate, JSON.stringify(g.view) !== drawn] };
      // The next game starts without the last one's video.
      await g.load(text, { keepState: false });
      return { ...out, videos: Object.keys(g.videos?.input?.() ?? {}).length };
    }, PAGES);
    await p.close();
    return got;
  };
  const ansCore = await answered(`play.html?renderer=${RENDERER}&offscreen#pong`);
  check('notify: "ask" is answered', typeof ansCore.state?.got?.notify?.allowed === 'boolean', JSON.stringify(ansCore));
  check('a source is answered', !!ansCore.state?.got?.sources?.cpu, JSON.stringify(ansCore.state));
  check('a video is in input.videos', 'video' in (ansCore.state?.got ?? {}), JSON.stringify(ansCore.state));
  check('an update no frame shows leaves its view for later', JSON.stringify([ansCore.late, ansCore.fresh]) === '[[true,true],[false,true]]', JSON.stringify([ansCore.late, ansCore.fresh]));

  // A config that requires what the page can't do stops the game with the same words.
  const NEEDS = PAGES.replace('hash-map("title" "pages"', 'hash-map("requires" vector("webgpu") "title" "pages"');
  const needs = async (page) => {
    const { p } = await open(page);
    const error = await p.evaluate(async (text) => { window.game.running = false; await window.game.load(text, { keepState: false }); return window.game.error ?? null; }, NEEDS);
    await p.close();
    return error;
  };
  const need = await needs(`play.html?renderer=${RENDERER}&offscreen#pong`);
  check('requires: what the page lacks stops the game', RENDERER === 'webgpu' ? need === null : /webgpu/.test(need ?? ''), JSON.stringify(need));

  // What `gay run` warns about at load is in the console of play.html, not of a web export.
  mkdirSync(LINT, { recursive: true });
  writeFileSync(`${LINT}/main.ys`, '!ys-0\ndefn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\ndefn flash(x): x\ndefn f(a): nosuch(a)\n');
  const warned = async (name, web) => {
    const p = await browser.newPage();
    const said = [];
    p.on('console', (m) => { if (m.type() === 'warning') said.push(m.text()); });
    if (web) await p.route('**/play.html*', async (r) => r.fulfill({ body: (await (await r.fetch()).text()).replace('<title>', `<meta name="ysweb-game" content="../examples/games/${name}/"><title>`), contentType: 'text/html' }));
    await p.goto(`${base}play.html?renderer=${RENDERER}#${name}`);
    await p.waitForFunction(() => window.game?.tick > 0, null, { timeout: 60000 });
    // The worker loads the module again: give it time, unless the lines are there.
    for (let i = 0; i < (web ? 20 : 300) && said.filter((t) => t.includes('main.ys')).length < 2; i++) await p.waitForTimeout(100);
    await p.close();
    return said.filter((t) => t.includes('main.ys') || t.includes('lint'));
  };
  const lines = await warned('zzc-lint', false);
  check('play.html says what the lint finds at load, as gay run does', lines.length === 2 && lines[0].startsWith("[zzc-lint] warning: main.ys:5: flash replaces the prelude's") && lines[1] === '[zzc-lint] error: main.ys:6: unknown name nosuch [unknown-name]', JSON.stringify(lines));
  const quiet = await warned('zzc-lint', true);
  check('a web export says nothing of it', quiet.length === 0, JSON.stringify(quiet));
} finally {
  rmSync(LINT, { recursive: true, force: true });
  rmSync(`${root}examples/games/pong/user/core-e2e`, { recursive: true, force: true });
  await browser.close();
  server.kill();
}
console.log(failed ? `\n${failed} check(s) failed` : '\nall ok');
process.exit(failed ? 1 : 0);
