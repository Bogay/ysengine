// node web/parity.test.mjs: the browser engine (web/engine.js on its wasm module),
// the game core in the browser's wasm module (WebGame, web/engine/src/game.rs) and
// the desktop engine (gay-core, through `gay shot`) play the same recordings and
// must end in the same state. In Node with no browser, as web/load.test.mjs.
//
// This is the yardstick for moving the browser's game flow into Rust
// (web/ENGINE.md): the browser path that replaces engine.js has to pass it too,
// and a difference found here is a place where the two engines disagree today.
//
// Each game in GAMES has a recording (its demo.jsonl). The desktop replays it
// with `gay shot --input ... --state`; the browser engine gets the same inputs,
// one per update, in place of what the page's events would have made. Then the
// two states are compared, value by value; KNOWN lists the paths that differ
// today, with why.
//
// Skipped when web/engine/pkg or web/physics/pkg is not built
// (scripts/build-web.sh) or there is no release build of gay (cargo build --release).
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, readdirSync, statSync } from 'node:fs';
import { createServer } from 'node:net';
import { join, relative, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { skip } from './test-skip.mjs';
import { Game } from './engine.js';
import { openYs } from './ys.js';
import { loadEngine } from './wasm.js';

const root = fileURLToPath(new URL('..', import.meta.url));
const built = (pkg, file) => existsSync(new URL(`${pkg}/pkg/${file}`, import.meta.url));
if (!built('engine', 'gay_engine_web_bg.wasm') || !built('physics', 'gay_physics_web_bg.wasm')) {
  skip('web-pkg', 'web/engine/pkg or web/physics/pkg is not built (scripts/build-web.sh)');
  process.exit(0);
}
const gay = `${root}target/release/gay`;
if (!existsSync(gay)) {
  skip('gay', 'no target/release/gay (cargo build --release)');
  process.exit(0);
}

/** The recordings: a game with physics, one that draws 3D and one with scenes
 *  and a seeded map. `known` names the state paths (dotted) that differ today. */
const GAMES = [
  { name: 'tumble', known: [] },
  { name: 'gantry', known: [] },
  { name: 'delve', known: [] },
];
const LIMIT_S = 120;

// The wasm modules load themselves from file: URLs here, which Node's fetch
// doesn't open: read those from disk (as web/load.test.mjs).
const netFetch = globalThis.fetch;
globalThis.fetch = (url, opts) => {
  const href = String(url instanceof Request ? url.url : url);
  if (!href.startsWith('file:')) return netFetch(url, opts);
  try {
    return Promise.resolve(new Response(readFileSync(new URL(href)), { headers: { 'content-type': href.endsWith('.wasm') ? 'application/wasm' : 'text/plain' } }));
  } catch {
    return Promise.resolve(new Response('', { status: 404 }));
  }
};

const none = () => [];
const RETURNS = { setShaders: none, render: none, renderPacked: none, takeWanted: none };
const FIELDS = ['lost', 'software', 'gpuTiming', 'gpuMs'];
/** A renderer that draws nothing (web/load.test.mjs has the why of each part). */
function standInRenderer() {
  return new Proxy({}, {
    get(_, key) {
      if (key === 'then' || typeof key === 'symbol') return undefined;
      if (key === 'backend') return 'stand-in';
      if (FIELDS.includes(key)) return undefined;
      return RETURNS[key] ?? (() => undefined);
    },
  });
}
const standInCanvas = () => ({
  width: 800, height: 600, style: {}, dataset: {},
  getBoundingClientRect: () => ({ left: 0, top: 0, width: 800, height: 600 }),
  addEventListener() {}, removeEventListener() {}, focus() {},
});

/** A recording's header and inputs (JSON lines). */
function recording(file) {
  const [head, ...inputs] = readFileSync(file, 'utf8').split('\n').filter((l) => l.trim()).map((l) => JSON.parse(l));
  return { head, inputs };
}

/** Where two values differ, as dotted paths (at most `max`). Numbers are equal
 *  when they are the same number: 1 and 1.0 are one value in JSON. */
export function differences(a, b, at = '', out = [], max = 20) {
  if (out.length >= max) return out;
  const kind = (v) => (v === null ? 'null' : Array.isArray(v) ? 'array' : typeof v);
  if (kind(a) !== kind(b)) {
    out.push(`${at || '(state)'}: desktop ${JSON.stringify(a)?.slice(0, 80)}, browser ${JSON.stringify(b)?.slice(0, 80)}`);
  } else if (kind(a) === 'array') {
    if (a.length !== b.length) out.push(`${at || '(state)'}: desktop has ${a.length} items, browser ${b.length}`);
    for (let i = 0; i < Math.min(a.length, b.length); i++) differences(a[i], b[i], `${at}[${i}]`, out, max);
  } else if (kind(a) === 'object') {
    for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) {
      const p = at ? `${at}.${k}` : k;
      if (!(k in a)) out.push(`${p}: only in the browser`);
      else if (!(k in b)) out.push(`${p}: only on the desktop`);
      else differences(a[k], b[k], p, out, max);
      if (out.length >= max) break;
    }
  } else if (a !== b) {
    out.push(`${at || '(state)'}: desktop ${JSON.stringify(a)}, browser ${JSON.stringify(b)}`);
  }
  return out;
}

const freePort = () => new Promise((ok) => {
  const s = createServer().listen(0, '127.0.0.1', () => {
    const { port } = s.address();
    s.close(() => ok(port));
  });
});
const port = await freePort();
const server = spawn('python3', ['web/serve.py', String(port)], { cwd: root, stdio: 'ignore' });
const base = `http://localhost:${port}/`;
for (let i = 0; ; i++) {
  try { if ((await netFetch(`${base}web/`)).ok) break; } catch {}
  if (i > 100) { server.kill(); throw new Error('web/serve.py did not start'); }
  await new Promise((r) => setTimeout(r, 50));
}
const wasmUrl = `${base}web/engine/pkg/gay_engine_web_bg.wasm`;
mkdirSync(`${root}out/parity`, { recursive: true });

let failed = 0;
const check = (what, ok, detail = '') => {
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: ${detail}`}`);
};

/** The desktop's state after the whole recording. */
function desktopState(name, file) {
  const state = `${root}out/parity/${name}.desktop.json`;
  const r = spawnSync(gay, ['shot', `examples/games/${name}`, '--input', file, '--out', `${root}out/parity/${name}.png`, '--state', state],
    { cwd: root, encoding: 'utf8', timeout: LIMIT_S * 1000 });
  if (r.status !== 0) throw new Error(`gay shot failed: ${(r.stderr || r.error?.message || '').trim().split('\n').slice(-3).join(' / ')}`);
  return JSON.parse(readFileSync(state, 'utf8'));
}

/** The browser engine's state and view after the same inputs. `every`: only
 *  each so manieth update makes its view, as when the browser shows fewer
 *  frames than there are ticks (engine.js freshView). */
async function browserState(name, { head, inputs }, every = 1) {
  const logs = [];
  const gameUrl = new URL(`examples/games/${name}/`, base);
  const ys = openYs({ wasmUrl });
  const game = new Game({
    ys, canvas: standInCanvas(), gameUrl, srcUrl: new URL('src/', base), name, renderer: standInRenderer(),
    log: (t) => logs.push(String(t)),
  });
  game.seed = head.seed ?? 1;
  const text = await (await netFetch(new URL('main.ys', gameUrl))).text();
  await Promise.all([game.init(), ys.ready]);
  await game.load(text, { keepState: false });
  // The recorded inputs, in place of the ones the page's events make.
  let next = null;
  game.takeInput = (dt) => ({ ...next, dt, tick: game.tick });
  for (const input of inputs) {
    if (game.error) break;
    next = input;
    await game.update(input.dt ?? 1 / 60, undefined, game.tick % every === 0);
    if (!game.viewLate) game.render();
  }
  await game.freshView();
  if (game.error) throw new Error(`the browser engine stopped: ${String(game.error).split('\n')[0]}`);
  return { state: await game.getState(), view: game.view, ticks: game.tick };
}

/** Every file under `dir`. */
function filesUnder(dir, out = []) {
  for (const n of readdirSync(dir)) {
    const p = join(dir, n);
    if (statSync(p).isDirectory()) filesUnder(p, out);
    else out.push(p);
  }
  return out;
}

/** The core's state in the browser's wasm module after the same inputs: the
 *  game's folder handed over as bytes, one update per recorded line. */
async function coreState(name, { head, inputs }) {
  const m = await loadEngine();
  const dir = `${root}examples/games/${name}`;
  const files = new m.WebFiles();
  for (const f of filesUnder(dir)) files.add(relative(dir, f).split(sep).join('/'), readFileSync(f));
  const game = m.WebGame.open(files, head.seed ?? 1, head.saves ? JSON.stringify(head.saves) : '');
  try {
    for (const input of inputs) {
      if (game.error()) break;
      game.update(JSON.stringify(input));
    }
    if (game.error()) throw new Error(`the core stopped: ${game.error().split('\n')[0]}`);
    return { state: JSON.parse(game.state()), ticks: game.tick() };
  } finally {
    game.free();
  }
}

try {
  for (const { name, known } of GAMES) {
    const file = `examples/games/${name}/demo.jsonl`;
    let timer;
    const late = new Promise((_, no) => { timer = setTimeout(() => no(new Error(`not done after ${LIMIT_S} s`)), LIMIT_S * 1000); });
    try {
      const rec = recording(`${root}${file}`);
      const desktop = desktopState(name, file);
      const { state, view, ticks } = await Promise.race([browserState(name, rec), late]);
      check(`${name}: the browser ran the recording's ${rec.inputs.length} updates`, ticks === rec.inputs.length, `it ran ${ticks}`);
      const all = differences(desktop, state);
      const isKnown = (d) => known.some((k) => d.startsWith(`${k}:`) || d.startsWith(`${k}.`) || d.startsWith(`${k}[`));
      const fresh = all.filter((d) => !isKnown(d));
      check(`${name}: the same state on the desktop and in the browser after ${ticks} updates`, fresh.length === 0, `\n     ${fresh.join('\n     ')}`);
      const stale = known.filter((k) => !all.some((d) => d.startsWith(`${k}:`) || d.startsWith(`${k}.`) || d.startsWith(`${k}[`)));
      check(`${name}: every known difference is still there (drop the ones that are not)`, stale.length === 0, stale.join(', '));
      const few = await Promise.race([browserState(name, rec, 3), late]);
      const lateDiff = differences({ state, view }, { state: few.state, view: few.view }).map((d) => d.replace('desktop', 'every view').replace('browser', 'one in three'));
      check(`${name}: the same state and view when only one update in three makes its view`, lateDiff.length === 0, `\n     ${lateDiff.join('\n     ')}`);
      const core = await coreState(name, rec);
      check(`${name}: the core in the wasm module ran the recording's ${rec.inputs.length} updates`, core.ticks === rec.inputs.length, `it ran ${core.ticks}`);
      const coreDiff = differences(desktop, core.state).map((d) => d.replaceAll('browser', 'core'));
      check(`${name}: the same state on the desktop and on the core in the wasm module`, coreDiff.length === 0, `\n     ${coreDiff.join('\n     ')}`);
    } catch (e) {
      check(`${name}: plays the recording on both engines`, false, e?.message ?? String(e));
    } finally {
      clearTimeout(timer);
    }
  }
} finally {
  server.kill();
}
console.log(failed ? `\n${failed} check(s) failed` : '\nthe browser and the desktop agree');
process.exit(failed ? 1 : 0);
