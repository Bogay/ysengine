// A player page: one game, no editor or REPL. `gay-engine bundle --web` ships
// it as index.html next to the game; from the repo it is web/play.html#<game>.
import { Ys } from './ys.js';
import { Game, attachInput } from './engine.js';
import { makeRenderer } from './gpu.js';
import { setLogin } from './net.js';

const $ = (id) => document.getElementById(id);
const meta = (name) => document.querySelector(`meta[name="${name}"]`)?.content;
const status = $('status');
const say = (text, err = false) => { status.textContent = text; status.classList.toggle('err', err); };

// Where src/ (prelude and driver) and the game live, relative to this file.
const root = new URL(meta('ysweb-root') ?? '../', import.meta.url);
const name = meta('ysweb-game-name') ?? (location.hash.slice(1) || 'hello');
const gameUrl = new URL(meta('ysweb-game') ?? `games/${name}/`, root);
const wasm = meta('ysweb-wasm');

let ys;
try {
  ys = new Ys(wasm ? new URL(wasm, import.meta.url).href : undefined);
} catch (e) {
  say(e.message, true);
  throw e;
}
ys.onStderr = (t) => console.error(t);
ys.onProgress = (got, total) => {
  const mb = (n) => (n / 1e6).toFixed(1);
  say(total ? `loading the YAMLScript runtime: ${mb(got)} of ${mb(total)} MB…` : `loading the YAMLScript runtime: ${mb(got)} MB…`);
};

// The engine's wgpu renderer (shaders and all) when there is one; ys.wasm
// keeps downloading meanwhile.
const { renderer, canvas, note } = await makeRenderer($('screen'), new URLSearchParams(location.search).get('renderer') || 'auto');
console.log(`[gay-engine] drawing with ${note}`);

const game = new Game({
  ys, canvas, gameUrl, name, renderer, srcUrl: new URL('src/', root),
  res: new URLSearchParams(location.search).get('res') ?? 'auto',
  log: (t) => console.log(`[${name}] ${t}`),
});
window.game = game;
// A fresh seed each visit, as `gay-engine run` does.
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
  if (params.has('login')) {
    const clean = new URLSearchParams(params);
    clean.delete('login');
    const q = clean.toString();
    history.replaceState(null, '', `${location.pathname}${q ? `?${q}` : ''}${location.hash}`);
  }
  const relay = params.get('net');
  if (relay && !game.error) {
    say(`connecting to ${relay.split(/[?#]/)[0]}…`);
    await game.goOnline(relay, {
      players: Number(params.get('players') ?? 2), delay: Number(params.get('delay') ?? 4), say,
    });
  }
  // ?relay=ws://host:7878 (or relay in the game's config) starts in that
  // relay's lobby, where the game lists and joins rooms itself.
  const lobby = !relay && (params.get('relay') || game.config.relay);
  if (lobby && !game.error) await game.openLobby(lobby);
  if (game.error) say(game.error, true);
  else if (relay) say(`online as player ${game.net.lock.me + 1}: click the game if keys do nothing`);
  else say(lobby ? `lobby at ${game.lobby.shownRelay()}: click the game if keys do nothing` : 'click the game if keys do nothing');
  game.run();
  canvas.focus();
} catch (e) {
  say(String(e.message ?? e), true);
  throw e;
}
