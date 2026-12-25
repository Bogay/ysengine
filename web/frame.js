// The page inside a launcher's sandboxed frame: one game someone else made,
// with nothing it wasn't given (web/sandbox.js; docs/frame.md). The launcher
// embeds it as
//   <iframe sandbox="allow-scripts allow-pointer-lock" allow="fullscreen; gamepad; autoplay" src="frame.html">
// so its origin is opaque: no storage, no cookies, no way to the launcher's
// own data. It says {gay: 'frame', op: 'ready'} to its parent, takes one
// MessagePort back ({gay: 'frame', op: 'port'}), and everything else goes
// over that port:
//   in:  {op: 'start', files, allow, saves, user, secrets, seed, limit, renderer}
//        {op: 'send', msg}  {op: 'pause'}  {op: 'play'}  {op: 'state', paths}
//        {op: 'notify', answer}  {op: 'close'}
//   out: {op: 'started', title, width, height}  {op: 'failed', error}
//        {op: 'beat', tick, status, error}  {op: 'state', state}
//        {op: 'to-host', msg}  {op: 'log', text}
//        and a sandboxed game's own (web/sandbox.js): save, user, secret, open, notify.
import { openYs } from './ys.js';
import { attachInput } from './engine.js';
import { KeptGame } from './game-packs.js';
import { MemoryFolder } from './fs.js';
import { makeRenderer, showNoRenderer } from './gpu.js';
import { loadEngine } from './wasm.js';
import { Box, SandboxedGame } from './sandbox.js';

const $ = (id) => document.getElementById(id);
const meta = (name) => document.querySelector(`meta[name="${name}"]`)?.content;
const status = $('status');
const say = (text, err = false) => { status.textContent = text; status.classList.toggle('err', err); };
const errorText = (e) => String(e?.message ?? e);

// How long one update may run before the runtime stops it (as a hosted
// game's, crates/gay/src/host.rs TIME_LIMIT_MS), and how often the launcher
// hears the game is alive.
const TIME_LIMIT_MS = 1000;
const BEAT_MS = 500;
// Where the game's files seem to be: nowhere. They are in memory, and
// fetches under this address are answered from them (see below).
const GAME = 'https://game.invalid/';

const root = new URL(meta('ysweb-root') ?? '../', import.meta.url);

/** The launcher's port: the first one the parent hands over. A page that
 *  isn't the parent can't hand one over, and a second one is ignored. */
const port = await new Promise((resolve) => {
  const take = (e) => {
    if (e.source !== parent || e.data?.gay !== 'frame' || e.data.op !== 'port' || !e.ports[0]) return;
    removeEventListener('message', take);
    resolve(e.ports[0]);
  };
  addEventListener('message', take);
  parent.postMessage({ gay: 'frame', op: 'ready' }, '*');
});
const post = (msg) => port.postMessage(msg);

/** @type {SandboxedGame | null} */
let game = null;
let closed = false;
// The game's loop runs: until then it is starting, however long its files take to load.
let running = false;

async function start(m) {
  const files = new Map();
  for (const [path, v] of m.files instanceof Map ? m.files : Object.entries(m.files ?? {})) {
    files.set(path, typeof v === 'string' ? new TextEncoder().encode(v) : new Uint8Array(v));
  }
  const pack = new KeptGame(files, {}).served();
  if (typeof pack.overlay['main.ys'] !== 'string') throw new Error('the game has no main.ys');
  // The game's own folder is its files in memory: a fetch under GAME gets
  // one of them or a 404, never the network.
  const realFetch = globalThis.fetch.bind(globalThis);
  globalThis.fetch = (input, init) => {
    const url = String(input?.url ?? input);
    if (!url.startsWith(GAME)) return realFetch(input, init);
    let path = url.slice(GAME.length).split(/[?#]/)[0];
    try { path = decodeURIComponent(path); } catch { /* as written */ }
    const bytes = files.get(path);
    return Promise.resolve(bytes ? new Response(bytes) : new Response('', { status: 404 }));
  };

  const ys = openYs();
  ys.onStderr = (t) => console.error(t);
  let made;
  try {
    made = await makeRenderer($('screen'), m.renderer || 'auto');
  } catch (e) {
    showNoRenderer($('screen'), e);
    throw e;
  }
  const { renderer, canvas } = made;
  const box = new Box({ allow: m.allow, saves: m.saves, user: m.user, secrets: m.secrets, post });
  game = new SandboxedGame({
    ys, canvas, gameUrl: new URL(GAME), name: 'game', renderer, srcUrl: new URL('src/', root),
    folder: new MemoryFolder(Object.fromEntries([...files].map(([p, b]) => [p, p in pack.overlay ? pack.overlay[p] : b]))),
    log: (t) => { console.log(`[game] ${t}`); post({ op: 'log', text: String(t) }); },
  }, box);
  globalThis.game = game;
  game.overlay = pack.overlay;
  game.fileUrls = pack.fileUrls;
  game.seed = Number.isInteger(m.seed) ? m.seed : crypto.getRandomValues(new Uint32Array(1))[0] % 2147483648;
  game.onToHost = (msg) => post({ op: 'to-host', msg });

  const fit = () => game.layout(innerWidth, innerHeight);
  addEventListener('resize', fit);
  document.addEventListener('fullscreenchange', fit);
  fit();
  attachInput(canvas, () => game);

  const [engine] = await Promise.all([loadEngine(), game.init(), ys.ready]);
  // For good, before any game opens (a list it can't read allows nothing: Box.rules says so).
  engine.WebGame.sandbox(JSON.stringify(m.allow ?? null));
  await ys.setCallLimit?.(Number.isFinite(m.limit) && m.limit > 0 ? m.limit : TIME_LIMIT_MS);
  await game.load(pack.overlay['main.ys'], { keepState: false });
  fit();
  if (game.error) throw new Error(game.error);
  // Online play (config `relay`) only when the launcher allows "net".
  if (game.config.relay) {
    if (game.allowed().net) await game.openLobby(game.config.relay);
    else game.log('[net] config relay is off: a sandboxed game, without "net" allowed');
  }
  say('');
  post({ op: 'started', title: game.config.title ?? null, width: game.config.width ?? null, height: game.config.height ?? null });
  running = true;
  game.run().catch((e) => fail(e));
  canvas.focus();
}

function fail(e) {
  const error = errorText(e);
  say(error, true);
  post({ op: 'failed', error });
}

function beat() {
  if (closed) return;
  const status = game?.error ? 'failed' : !running ? 'starting' : !game.running ? 'exited' : game.paused ? 'paused' : 'running';
  post({ op: 'beat', tick: game?.tick ?? 0, status, error: game?.error ?? null });
}

let started = false;
port.onmessage = async ({ data: m }) => {
  if (closed || !m || typeof m !== 'object') return;
  try {
    switch (m.op) {
      case 'start':
        if (started) return;
        started = true;
        await start(m);
        break;
      case 'send': game?.toPage(m.msg); break;
      case 'pause': if (game) game.paused = true; break;
      case 'play': if (game) game.paused = false; break;
      case 'state': post({ op: 'state', state: !game ? null : m.paths && typeof m.paths === 'object' ? await game.getStatePaths(m.paths) : await game.getState() }); break;
      case 'notify': if (game) game.box.notifyAnswer = m.answer; break;
      case 'close':
        closed = true;
        if (game) { game.running = false; game.audio?.ctx?.close?.(); }
        say('closed');
        post({ op: 'beat', tick: game?.tick ?? 0, status: 'exited', error: null });
        break;
    }
  } catch (e) {
    fail(e);
  }
};
setInterval(beat, BEAT_MS);
beat();
