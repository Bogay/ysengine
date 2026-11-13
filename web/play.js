// A player page: one game, no editor or REPL. `gay-engine bundle --web` ships
// it as index.html next to the game; from the repo it is web/play.html#<game>.
import { Ys } from './ys.js';
import { Game, attachInput } from './engine.js';

const $ = (id) => document.getElementById(id);
const meta = (name) => document.querySelector(`meta[name="${name}"]`)?.content;
const canvas = $('screen'), status = $('status');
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

const game = new Game({
  ys, canvas, gameUrl, name, srcUrl: new URL('src/', root),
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
  say('loading the YAMLScript runtime (9 MB)…');
  const src = fetch(new URL('main.ys', gameUrl)).then((r) => {
    if (!r.ok) throw new Error(`main.ys: HTTP ${r.status}`);
    return r.text();
  });
  await Promise.all([game.init(), ys.ready]);
  say('starting…');
  await game.load(await src, { keepState: false });
  document.title = game.config.title ?? document.title;
  fit();
  if (game.error) say(game.error, true);
  else say('click the game if keys do nothing');
  game.run();
  canvas.focus();
} catch (e) {
  say(String(e.message ?? e), true);
  throw e;
}
