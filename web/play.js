// A player page: one game, no editor or REPL. `gay-engine bundle --web` ships
// it as index.html next to the game; from the repo it is web/play.html#<game>.
import { Ys } from './ys.js';
import { Game } from './engine.js';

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

// Scale the canvas to fill the window, keeping the game's aspect ratio.
function fit() {
  const s = Math.min((innerWidth - 32) / canvas.width, (innerHeight - 60) / canvas.height);
  canvas.style.width = `${Math.max(1, Math.floor(canvas.width * s))}px`;
  canvas.style.height = `${Math.max(1, Math.floor(canvas.height * s))}px`;
}
addEventListener('resize', fit);
fit();

canvas.addEventListener('keydown', (e) => { if (game.keyDown(e)) e.preventDefault(); });
canvas.addEventListener('keyup', (e) => { if (game.keyUp(e)) e.preventDefault(); });
canvas.addEventListener('mousemove', (e) => game.mouseMove(e));
canvas.addEventListener('mousedown', (e) => { canvas.focus(); game.mouseMove(e, true); });
canvas.addEventListener('mouseup', (e) => game.mouseMove(e, false));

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
