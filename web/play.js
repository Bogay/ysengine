// A player page: one game, no editor or REPL. `gay bundle --web` ships
// it as index.html next to the game; from the repo it is web/play.html#<game>.
import { openYs } from './ys.js';
import { Game, attachInput } from './engine.js';
import { CoreGame } from './core-game.js';
import { makeRenderer, showNoRenderer } from './gpu.js';
import { loadEngine } from './wasm.js';
import { setLogin, setMeta } from './net.js';

const $ = (id) => document.getElementById(id);
const meta = (name) => document.querySelector(`meta[name="${name}"]`)?.content;
const status = $('status');
const say = (text, err = false) => { status.textContent = text; status.classList.toggle('err', err); };

// The crash screen. A crash is the game loop dying, the game not loading, or
// a YS error stopping the game: the page shows what happened and offers a
// crash log to save (the desktop engine writes crash.log, see crates/gay-desktop/src/crash.rs).
// Other uncaught errors (an input handler, a sound that can't play) don't
// stop the game; they are kept to go in the log.
const recentErrors = [];
const keep = (text) => { recentErrors.push(`${new Date().toISOString()} ${text}`); recentErrors.splice(0, recentErrors.length - 10); };
addEventListener('error', (e) => keep(String(e.error?.stack ?? e.message)));
addEventListener('unhandledrejection', (e) => keep(String(e.reason?.stack ?? e.reason)));
let crashLog = '';
let crashShown = null;
function showCrash(what, details) {
  if (crashShown === details) return;
  crashShown = details;
  const title = globalThis.game?.config?.title ?? document.title;
  crashLog = [
    'GAY Engine crash log', '', what, '',
    `time:    ${new Date().toISOString()}`,
    `engine:  GAY Engine in a browser (${navigator.userAgent})`,
    `game:    ${title} (${gameUrl.href})`,
    `page:    ${location.href}`,
    '', details, '',
    ...(recentErrors.length ? ['other errors on the page:', ...recentErrors, ''] : []),
  ].join('\n');
  console.error(crashLog);
  say(what, true);
  $('crash-what').textContent = what;
  $('crash-details').textContent = details.trim();
  $('crash').hidden = false;
  $('crash-save').focus();
}
$('crash-save').onclick = () => {
  const a = document.createElement('a');
  a.href = URL.createObjectURL(new Blob([crashLog], { type: 'text/plain' }));
  a.download = 'crash.log';
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
};
$('crash-copy').onclick = async () => {
  try { await navigator.clipboard.writeText(crashLog); $('crash-copy').textContent = 'Copied'; } catch { $('crash-copy').textContent = 'Copy failed'; }
};
$('crash-reload').onclick = () => location.reload();
$('crash-close').onclick = () => { $('crash').hidden = true; };
const errorText = (e) => String(e?.stack ?? e?.message ?? e);

// Where src/ (prelude and driver) and the game live, relative to this file.
const root = new URL(meta('ysweb-root') ?? '../', import.meta.url);
const name = meta('ysweb-game-name') ?? (location.hash.slice(1) || 'hello');
const gameUrl = new URL(meta('ysweb-game') ?? `examples/games/${name}/`, root);

let ys;
try {
  ys = openYs();
} catch (e) {
  say(e.message, true);
  showCrash('The YAMLScript runtime could not start in this browser.', errorText(e));
  throw e;
}
ys.onStderr = (t) => console.error(t);
ys.onProgress = (got, total) => {
  const mb = (n) => (n / 1e6).toFixed(1);
  say(total ? `loading the engine: ${mb(got)} of ${mb(total)} MB…` : `loading the engine: ${mb(got)} MB…`);
};

// The engine's wgpu renderer (shaders and all); the engine's wasm keeps
// downloading meanwhile. A browser with neither WebGPU nor WebGL2 gets a message instead
// of the game.
let made;
try {
  made = await makeRenderer($('screen'), new URLSearchParams(location.search).get('renderer') || 'auto');
} catch (e) {
  ys.onProgress = () => {};
  say(e.message, true);
  showNoRenderer($('screen'), e);
  throw e;
}
const { renderer, canvas, note } = made;
console.log(`[gay-engine] drawing with ${note}`);

// The game runs on the desktop's game core in the wasm module (web/core-game.js).
// ?core=0: on engine.js's own game flow, which it replaced.
const onCore = new URLSearchParams(location.search).get('core') !== '0';
const GameClass = onCore ? CoreGame : Game;
if (!onCore) console.log("[gay-engine] running on engine.js's own game flow (?core=0)");

// ?param.NAME=VALUE: the game's start parameters, env.params (the desktop's --param NAME=VALUE).
const given = [...new URLSearchParams(location.search)].filter(([k]) => k.startsWith('param.')).map(([k, v]) => [k.slice(6), v]);
const start = given.length ? JSON.parse((await loadEngine()).startParams(JSON.stringify(given))) : { warnings: [] };
for (const w of start.warnings) console.warn(`[gay-engine] ?${w}`);
const pageEnv = Object.keys(start.params ?? {}).length ? { params: start.params } : null;

const game = new GameClass({
  ys, canvas, gameUrl, name, renderer, srcUrl: new URL('src/', root), pageEnv,
  res: new URLSearchParams(location.search).get('res') ?? 'auto',
  log: (t) => console.log(`[${name}] ${t}`),
});
window.game = game;
// A fresh seed each visit, as `gay run` does.
game.seed = crypto.getRandomValues(new Uint32Array(1))[0] % 2147483648;

// Size the canvas to the window (or the screen when fullscreen), following
// the game's scale and resizable config.
function fit() {
  const full = !!document.fullscreenElement;
  game.layout(innerWidth - (full ? 0 : 32), innerHeight - (full ? 0 : 60));
}
addEventListener('resize', fit);
document.addEventListener('fullscreenchange', fit);
fit();

attachInput(canvas, () => game);

try {
  const src = fetch(new URL('main.ys', gameUrl)).then((r) => {
    if (!r.ok) throw new Error(`main.ys: HTTP ${r.status}`);
    return r.text();
  });
  await Promise.all([game.init(), ys.ready]);
  say('starting…');
  await game.load(await src, { keepState: false });
  document.title = game.config.title ?? document.title;
  // config `icon`: assets/<icon>.png is the page's favicon, as it is the
  // window icon on the desktop.
  if (typeof game.config.icon === 'string' && game.config.icon !== '') {
    let link = document.querySelector('link[rel="icon"]');
    if (!link) {
      link = document.createElement('link');
      link.rel = 'icon';
      document.head.append(link);
    }
    link.type = 'image/png';
    link.href = (game.assetUrl(`${game.config.icon}.png`) ?? new URL(`assets/${game.config.icon}.png`, gameUrl)).href;
  }
  fit();
  // ?net=ws://host:7878/room plays online (see docs/multiplayer.md);
  // &players=N and &delay=N are for the first player in the room.
  const params = new URLSearchParams(location.search);
  // ?login=<login token> signs in on a relay with accounts. It is kept for
  // this tab (session storage) and taken out of the address bar, so it does
  // not end up in bookmarks or shared links.
  let login = params.get('login');
  try {
    if (login) sessionStorage.setItem('gay-login', login);
    else login = sessionStorage.getItem('gay-login');
  } catch { /* no storage: the URL's login still works */ }
  if (login) setLogin(login);
  // &name=Ann and &meta={"hue":210}: what this player tells the others
  // online (env.net.meta; net-name reads its name), as run --name / --meta.
  {
    let meta = {};
    try { meta = params.get('meta') ? JSON.parse(params.get('meta')) : {}; } catch { say('meta: not a JSON map', true); }
    if (params.get('name')) meta = { ...meta, name: params.get('name') };
    setMeta(meta);
  }
  if (params.has('login')) {
    const clean = new URLSearchParams(params);
    clean.delete('login');
    const q = clean.toString();
    history.replaceState(null, '', `${location.pathname}${q ? `?${q}` : ''}${location.hash}`);
  }
  // &netcode=rollback (or lockstep) plays with that netcode whatever the
  // game's config says (for tests; the relay keeps the room's first one).
  if (params.get('netcode')) game.netcodeOverride = params.get('netcode');
  const relay = params.get('net');
  if (relay && !game.error) {
    say(`connecting to ${relay.split(/[?#]/)[0]}…`);
    // &watch=1 watches the room's game instead of playing (no seat).
    await game.goOnline(relay, {
      players: Number(params.get('players') ?? 2), delay: params.has('delay') ? Number(params.get('delay')) : null, say,
      watch: ['1', 'true'].includes(params.get('watch')),
    });
  }
  // ?relay=ws://host:7878 (or relay in the game's config) starts in that
  // relay's lobby, where the game lists and joins rooms itself.
  const lobby = !relay && (params.get('relay') || game.config.relay);
  if (lobby && !game.error) await game.openLobby(lobby);
  if (game.error) say(game.error, true);
  else if (relay) {
    const online = game.net.watching ? 'watching online'
      : `online as player ${game.net.lock.me + 1}${game.net.rollback ? ' (rollback)' : ''}: click the game if keys do nothing`;
    say(online);
    // Rollback's numbers, as the desktop's F1 overlay shows them.
    if (game.net.rollback) setInterval(() => { if (!game.error && game.rollbackText()) say(`${online} · ${game.rollbackText()}`); }, 500);
  }
  else say(lobby ? `lobby at ${game.lobby.shownRelay()}: click the game if keys do nothing` : 'click the game if keys do nothing');
  // ?remote=ws://PC:7781/?token=T links the game to an editor on another
  // machine for debugging (web/remote.js, docs/commands.md "Remote debugging").
  const remote = params.get('remote');
  if (remote && !relay) {
    // A bundle ships no remote.js: only the editor's page for a phone has it (crates/gay/src/remote/web.rs).
    const mod = await import('./remote.js').catch(() => null);
    if (mod) new mod.RemoteLink(game, remote, { say: (t) => { console.log(`[remote] ${t}`); say(t); } }).start();
    else say('this build has no remote debugging', true);
  }
  game.run().catch((e) => {
    say(String(e?.message ?? e), true);
    showCrash('Something went wrong inside the engine, so the game stopped.', errorText(e));
  });
  canvas.focus();
  // What `gay run` warns about when it loads a game, in the console. A web export
  // (it names its game) is for players and says nothing.
  if (!meta('ysweb-game')) {
    import('./load-lint.js').then((m) => m.loadFindings(game))
      .then((lines) => { for (const line of lines) console.warn(`[${name}] ${line}`); })
      .catch((e) => console.warn(`[gay-engine] the lint didn't run: ${e?.message ?? e}`));
  }
  // A YS error stops the game (it waits for a fix that a player can't make).
  setInterval(() => {
    if (game.error) showCrash('The game hit an error and can\'t go on.', game.error);
  }, 250);
} catch (e) {
  say(String(e.message ?? e), true);
  showCrash(game.error ? 'The game hit an error and can\'t go on.' : 'The game could not load.', game.error ?? errorText(e));
  throw e;
}
