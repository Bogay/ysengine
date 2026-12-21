// node web/load.test.mjs: a few example games load and run in the browser
// engine (web/engine.js on its wasm module), in Node with no browser: the page's
// path through init, load, finishLoad and some updates and draws, with a stand-in
// renderer and no Web Audio. Seconds, so PR CI runs it (the browser e2e tests
// run nightly): a change that stops every browser game from loading fails here.
// #1034 was one: a field that hid GameAudio's buses() method made finishLoad throw.
//
// It serves the repo with web/serve.py (sources.json, scenes.json and data.json
// are made there). Skipped when web/engine/pkg or web/physics/pkg is not built
// (scripts/build-web.sh).
import { spawn } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { createServer } from 'node:net';
import { fileURLToPath } from 'node:url';
import { skip } from './test-skip.mjs';
import { Game } from './engine.js';
import { openYs } from './ys.js';

const root = fileURLToPath(new URL('..', import.meta.url));
const built = (pkg, file) => existsSync(new URL(`${pkg}/pkg/${file}`, import.meta.url));
if (!built('engine', 'gay_engine_web_bg.wasm') || !built('physics', 'gay_physics_web_bg.wasm')) {
  skip('web-pkg', 'web/engine/pkg or web/physics/pkg is not built (scripts/build-web.sh)');
  process.exit(0);
}

// The games: one plain, one with sounds, one with physics. Every load builds the
// audio buses (finishLoad), so each would have caught #1034.
const GAMES = ['pong', 'sfxlab', 'tumble'];
const TICKS = 30;
const LIMIT_S = 60; // a game that never finishes loading fails here, not at CI's job limit

// The wasm modules load themselves from file: URLs here (import.meta.url),
// which Node's fetch doesn't open: read those from disk.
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

/** A renderer that draws nothing: every method is there and returns nothing,
 *  but those whose answer the engine reads (RETURNS). Its FIELDS are unset: a
 *  function there would read as a lost GPU. */
const none = () => [];
const RETURNS = { setShaders: none, render: none, renderPacked: none, takeWanted: none };
const FIELDS = ['lost', 'software', 'gpuTiming', 'gpuMs'];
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

/** The canvas, as much of it as the engine touches without a page. */
const standInCanvas = () => ({
  width: 800, height: 600, style: {}, dataset: {},
  getBoundingClientRect: () => ({ left: 0, top: 0, width: 800, height: 600 }),
  addEventListener() {}, removeEventListener() {}, focus() {},
});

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

let failed = 0;
const check = (what, ok, detail = '') => {
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: ${detail}`}`);
};

try {
  for (const name of GAMES) {
    const logs = [];
    const gameUrl = new URL(`examples/games/${name}/`, base);
    let error = null;
    let game = null;
    let timer;
    const late = new Promise((_, no) => { timer = setTimeout(() => no(new Error(`not done after ${LIMIT_S} s`)), LIMIT_S * 1000); });
    const run = async () => {
      const ys = openYs({ wasmUrl });
      game = new Game({
        ys, canvas: standInCanvas(), gameUrl, srcUrl: new URL('src/', base), name, renderer: standInRenderer(),
        log: (t) => logs.push(String(t)),
      });
      game.seed = 1;
      const text = await (await netFetch(new URL('main.ys', gameUrl))).text();
      await Promise.all([game.init(), ys.ready]);
      await game.load(text, { keepState: false });
      for (let i = 0; i < TICKS && !game.error; i++) {
        await game.update(1 / 60);
        game.render();
      }
    };
    try {
      await Promise.race([run(), late]);
    } catch (e) {
      error = e?.stack ?? String(e);
    } finally {
      clearTimeout(timer);
    }
    const why = error ?? game?.error;
    check(`${name}: loads and runs ${TICKS} updates`, !why && game?.hasState && game.tick >= TICKS,
      `${why ?? `tick ${game?.tick}, state ${game?.hasState}`}\n  log: ${logs.slice(-5).join('\n       ')}`);
  }
} finally {
  server.kill();
}
console.log(failed ? `${failed} failed` : `${GAMES.length}/${GAMES.length} games loaded`);
process.exit(failed ? 1 : 0);
