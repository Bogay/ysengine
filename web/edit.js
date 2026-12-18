// The scene editor in a browser: web/edit.html#<game> runs the editor game
// (editor/ in the repo, the same YAMLScript as `gay edit`) with the
// game in examples/games/<game>/ as the folder it edits. The edited game runs beside
// it in its own ysc instance (host.js), and saves go through serve.py's /fs/
// endpoints, or stay in this tab (with a download button) on a static host.
import { openYs } from './ys.js';
import { Game, attachInput } from './engine.js';
import { makeRenderer, showNoRenderer } from './gpu.js';
import { MemoryFolder, ServerFolder } from './fs.js';
import { ProjectFolder } from './project-folder.js';

const $ = (id) => document.getElementById(id);
const meta = (name) => document.querySelector(`meta[name="${name}"]`)?.content;
const status = $('status');
const say = (text, err = false) => { status.textContent = text; status.classList.toggle('err', err); };

// Where src/ (prelude and driver), editor/ and examples/games/ live, relative to this file.
const root = new URL(meta('ysweb-root') ?? '../', import.meta.url);
const name = (location.hash.slice(1) || new URLSearchParams(location.search).get('game') || 'tumble')
  .replace(/[^\w-]/g, '');
// edit.html?studio in the studio's Scene mode (web/studio.js, a frame on the
// same page): the game's files are the studio's project, edits included,
// wherever its folder is.
const studio = new URLSearchParams(location.search).has('studio') ? window.parent?.studio ?? null : null;
const project = studio?.project ?? null;
const editedUrl = project ? new URL(project.gameUrl) : new URL(`examples/games/${name}/`, root);

let ys;
try {
  ys = openYs();
} catch (e) {
  say(e.message, true);
  throw e;
}
ys.onStderr = (t) => console.error(t);
ys.onProgress = (got, total) => {
  const mb = (n) => (n / 1e6).toFixed(1);
  say(total ? `loading the YAMLScript runtime: ${mb(got)} of ${mb(total)} MB…` : `loading the YAMLScript runtime: ${mb(got)} MB…`);
};

// The engine's wgpu renderer; without WebGPU or WebGL2 the page says so
// instead of opening the editor.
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

/** The edited game's folder: examples/games/<name>/ through serve.py, else its code
 *  (main.ys and what sources.json lists) and scene files in memory, as a
 *  static host (web/build-artifact.sh) serves them. */
async function folderFor(url) {
  const server = await ServerFolder.probe(url);
  if (server) return server;
  const files = {};
  const text = async (name) => {
    const r = await fetch(new URL(name, url));
    if (r.ok) files[name] = await r.text();
  };
  // main.ys loads even when sources.json is missing or not JSON (a host's
  // fallback page).
  let names = [];
  try {
    const r = await fetch(new URL('sources.json', url));
    const got = r.ok ? await r.json() : [];
    if (Array.isArray(got)) names = got.filter((n) => typeof n === 'string' && n);
  } catch (e) {
    console.warn(`sources.json: ${e.message}`);
  }
  try {
    await Promise.all(['main.ys', ...names].map(text));
  } catch (e) {
    console.warn(`the game's code: ${e.message}`);
  }
  try {
    const r = await fetch(new URL('scenes.json', url));
    const got = r.ok ? await r.json() : {};
    for (const kind of ['scenes', 'prefabs', 'animations', 'tilesets', 'particles', 'vfx']) {
      for (const [n, text] of Object.entries(got.yaml?.[kind] ?? {})) files[`${kind}/${n}.yaml`] = text;
    }
    if (typeof got.yaml?.input === 'string') files['input.yaml'] = got.yaml.input;
  } catch (e) {
    console.warn(`scenes.json: ${e.message}`);
  }
  const folder = new MemoryFolder(files);
  $('download').style.display = 'inline-block';
  $('download').onclick = () => folder.download();
  return folder;
}

const game = new Game({
  ys, canvas, name: 'editor', renderer,
  gameUrl: new URL('editor/', root), srcUrl: new URL('src/', root),
  rootUrl: editedUrl,
  folder: project ? new ProjectFolder(project, (paths) => studio.filesSaved(paths)) : await folderFor(editedUrl),
  edit: project ? { dir: name, embedded: true } : { dir: name },
  res: new URLSearchParams(location.search).get('res') ?? 'auto',
  log: (t) => console.log(`[editor] ${t}`),
});
window.game = game;
// The game it hosts runs with the studio's edits (web/host.js).
if (project) {
  game.hostOverlay = (url) => (url.href === editedUrl.href ? project.overlay() : null);
  game.hostFileUrls = (url) => (url.href === editedUrl.href ? project.fileUrls() : null);
}

// The editor is resizable: it fills the page above the status line.
function fit() {
  game.layout(innerWidth, innerHeight - $('bar').offsetHeight);
}
addEventListener('resize', fit);
fit();

attachInput(canvas, () => game);

try {
  const src = fetch(new URL('editor/main.ys', root)).then((r) => {
    if (!r.ok) throw new Error(`editor/main.ys: HTTP ${r.status}`);
    return r.text();
  });
  await Promise.all([game.init(), ys.ready]);
  say(`opening examples/games/${name}…`);
  await game.load(await src, { keepState: false });
  document.title = `${name} - GAY Engine editor`;
  fit();
  if (game.error) say(game.error, true);
  else if (project) say(`editing ${name} in the studio: Save keeps scene files with the studio's edits`);
  else say(game.folder.kind === 'server'
    ? `editing examples/games/${name}: Save writes its scene files`
    : `editing examples/games/${name}: saves stay in this tab; Download saved files keeps them`);
  game.run();
  canvas.focus();
} catch (e) {
  say(String(e.message ?? e), true);
  throw e;
}
