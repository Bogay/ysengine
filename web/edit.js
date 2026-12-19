// The browser studio: web/edit.html#<game> runs the scene editor game
// (editor/ in the repo, the same YAMLScript as `gay edit`) as a full page,
// with a game as the folder it edits. The edited game runs beside it in its
// own ysc instance (host.js). The editor's Code tool, Console and Log, its
// Games dialog (editor/src/27-studio.ys) and the rest are all YS: this page
// only finds the game's files, keeps edits, and does what the page alone
// can (open another game, zips, the file picker), asked with to-host
// messages and answered with from-host ones.
//
// What #<ref> opens (as the classic studio's refs, web/studio.js):
// - <name>: examples/games/<name>/. Through serve.py, saves write the
//   files there; on a static host, edits stay in this browser (IndexedDB).
// - copy/<id>: one of the studio's copies (web/project.js Copies), kept in
//   this browser: a game's folder with edits of its own, or a zip's files.
// - url:<folder URL>: any folder served with files.json or sources.json.
//
// edit.html?studio is the classic studio's Scene mode (web/studio.js, a frame
// on the same page): the game's files are the classic studio's project.
import { openYs } from './ys.js';
import { Game, attachInput } from './engine.js';
import { makeRenderer, showNoRenderer } from './gpu.js';
import { ServerFolder, pickFile, saveFile } from './fs.js';
import { ProjectFolder } from './project-folder.js';
import { Copies, IdbStore, MemoryStore, Project, gameFromArchive } from './project.js';
import { zipFiles } from './zip.js';
import { loadEngine } from './wasm.js';

const $ = (id) => document.getElementById(id);
const meta = (name) => document.querySelector(`meta[name="${name}"]`)?.content;
const params = new URLSearchParams(location.search);
const status = $('status');
const say = (text, err = false) => { status.textContent = text; status.classList.toggle('err', err); };

// Where src/ (prelude and driver), editor/ and examples/games/ live, relative to this file.
const root = new URL(meta('ysweb-root') ?? '../', import.meta.url);
const classic = params.has('studio') ? window.parent?.studio ?? null : null;
if (classic) $('classic').hidden = true;

// ---- what to open ----
const copies = new Copies();
let games = [];
try {
  const r = await fetch(new URL('games.json', root), { cache: 'no-cache' });
  const list = r.ok ? await r.json() : [];
  games = Array.isArray(list) ? list.filter((g) => typeof g?.name === 'string') : [];
} catch { /* no list: the game named in the address still opens */ }

/** What a ref opens, or null: {ref, url, title, about, name (the editor's
 *  dir and the hosted game's saves), from (a copy's game), zip}. */
function resolve(ref) {
  if (typeof ref !== 'string' || !ref) return null;
  if (ref.startsWith('copy/')) {
    const c = copies.get(ref.slice(5));
    if (!c) return null;
    if (c.zip) return { ref, url: new URL(`.studio-zip/${encodeURIComponent(c.id)}/`, root), title: c.title, name: `zip-${c.id}`, zip: c.zip, copy: c };
    return { ref, url: new URL(`examples/games/${c.from}/`, root), title: c.title, name: `copy-${c.id}`, from: c.from, copy: c };
  }
  if (ref.startsWith('url:')) {
    let url;
    try { url = new URL(ref.slice(4), document.baseURI); } catch { return null; }
    if (!/^https?:$/.test(url.protocol)) return null;
    if (!url.pathname.endsWith('/')) url.pathname += '/';
    const title = decodeURIComponent(url.pathname.split('/').filter(Boolean).pop() ?? url.host);
    const name = `url-${`${url.host}${url.pathname}`.replace(/[^\w-]+/g, '-').replace(/^-+|-+$/g, '')}`;
    return { ref: `url:${url.href}`, url, title, name };
  }
  const name = ref.replace(/[^\w-]/g, '');
  if (!name || (games.length && !games.some((g) => g.name === name))) return null;
  const g = games.find((x) => x.name === name);
  return { ref: name, url: new URL(`examples/games/${name}/`, root), title: g?.title ?? name, name, listed: true };
}

const asked = [decodeURIComponent(location.hash.slice(1)), params.get('game'), params.get('open') && `url:${params.get('open')}`].filter(Boolean);
const spec = classic
  ? { ref: classic.project.name, url: new URL(classic.project.gameUrl), title: location.hash.slice(1), name: location.hash.slice(1).replace(/[^\w-]/g, '') }
  : asked.map(resolve).find(Boolean) ?? resolve('tumble') ?? resolve(games[0]?.name);
if (!spec) {
  say(`no game ${asked[0] ?? ''} here`, true);
  throw new Error('no game');
}
// A ref that opens nothing (a removed copy, say): the first game instead, and the status line says so.
const missing = !classic && asked.length && !asked.some(resolve) ? `no game ${asked[0]} here: opened ${spec.title} instead` : null;

/** The game's folder: serve.py's /fs/ for a listed game when it is there,
 *  else a project in this browser (edits kept in IndexedDB). */
let store = new IdbStore();
let project = classic?.project ?? null;
async function folderFor() {
  if (classic) return new ProjectFolder(project, (paths) => classic.filesSaved(paths));
  if (spec.listed) {
    const server = await ServerFolder.probe(spec.url);
    if (server) return server;
  }
  project = await new Project(spec.ref, spec.url, store, undefined, { siteless: !!spec.zip }).open();
  if (project.storeProblem) {
    // IndexedDB refused (a private window, say): keep edits for this visit.
    store = new MemoryStore();
    project.store = store;
    say(`edits last only while this tab is open (${project.storeProblem})`, true);
  }
  return new ProjectFolder(project);
}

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
  made = await makeRenderer($('screen'), params.get('renderer') || 'auto');
} catch (e) {
  ys.onProgress = () => {};
  say(e.message, true);
  showNoRenderer($('screen'), e);
  throw e;
}
const { renderer, canvas, note } = made;
console.log(`[gay-engine] drawing with ${note}`);

const folder = await folderFor();

/** env.edit.studio: what the Games dialog lists. */
function studioInfo() {
  return {
    ref: spec.ref,
    title: spec.title,
    kind: spec.zip ? 'zip' : spec.copy ? 'copy' : spec.ref.startsWith('url:') ? 'url' : 'game',
    saves: folder.kind === 'server' ? 'disk' : 'browser',
    games: games.map((g) => ({ name: g.name, title: g.title ?? g.name, about: g.about ?? '' })),
    copies: copies.all().map((c) => ({ id: c.id, title: c.title, from: c.from, zip: c.zip ?? null })),
  };
}

const game = new Game({
  ys, canvas, name: 'editor', renderer,
  gameUrl: new URL('editor/', root), srcUrl: new URL('src/', root),
  rootUrl: spec.url,
  folder,
  edit: classic ? { dir: spec.name, embedded: true } : { dir: spec.name, studio: studioInfo() },
  res: params.get('res') ?? 'auto',
  log: (t) => console.log(`[editor] ${t}`),
});
window.game = game;
// The game it hosts runs with the project's edits (web/host.js).
if (project) {
  game.hostOverlay = (url) => (url.href === spec.url.href ? project.overlay() : null);
  game.hostFileUrls = (url) => (url.href === spec.url.href ? project.fileUrls() : null);
}

// ---- the editor's asks (to-host {"studio" ...}) ----
/** Tell the editor (input.from-host {"studio" what ...}). */
const answer = (what, more = {}) => game.toPage({ studio: what, ...more });
const go = (ref) => {
  location.hash = `#${ref}`;
  location.reload();
};

/** Every file of the folder, edits included: [[path, bytes]]. */
async function allFiles(dir = []) {
  const out = [];
  for (const e of await folder.list(dir)) {
    if (e.name.startsWith('.')) continue;
    const parts = [...dir, e.name];
    if (e.dir) out.push(...await allFiles(parts));
    else {
      try {
        out.push([parts.join('/'), await folder.readBytes(parts)]);
      } catch (err) {
        answer('note', { text: `${parts.join('/')}: left out of the zip (${err.message ?? err})`, error: true });
      }
    }
  }
  return out;
}

const studioOps = {
  open: ({ ref }) => {
    if (!resolve(ref)) return answer('note', { text: `no game ${ref}`, error: true });
    go(resolve(ref).ref);
  },
  // A copy of this game with its edits, in this browser; then it opens.
  copy: async ({ title }) => {
    if (spec.ref.startsWith('url:')) return answer('note', { text: 'a folder from a URL can\'t be copied: download its zip, then open that', error: true });
    const name = String(title ?? '').trim() || `${spec.title} copy`;
    const c = spec.zip ? copies.add('', name, Date.now(), { zip: spec.zip })
      : copies.add(spec.from ?? spec.name, name);
    if (project) for (const [path, v] of project.edits) await store.put(`copy/${c.id}`, path, v);
    go(`copy/${c.id}`);
  },
  'remove-copy': async ({ id }) => {
    const c = copies.get(id);
    if (!c) return answer('note', { text: `no copy ${id}`, error: true });
    for (const path of Object.keys(await store.all(`copy/${id}`).catch(() => ({})))) await store.remove(`copy/${id}`, path);
    copies.remove(id);
    if (spec.ref === `copy/${id}`) return go(c.from || games[0]?.name || 'tumble');
    answer('copies', { copies: studioInfo().copies, text: `removed ${c.title}` });
  },
  'download-zip': async () => {
    const files = await allFiles();
    const bytes = zipFiles(files);
    const got = await saveFile(`${spec.copy?.id ?? spec.name}.zip`, bytes);
    answer('note', { text: got.cancelled ? 'download cancelled' : `${got.name}: ${files.length} files, ${(bytes.length / 1024).toFixed(0)} KB` });
  },
  // A zip, .gay or .tgz of a game's folder: a copy of its own, kept here.
  'open-zip': async () => {
    const file = await pickFile(['.zip', '.gay', '.tgz', '.tar.gz']);
    if (!file) return answer('note', { text: 'no file picked' });
    const m = await loadEngine();
    const { files } = gameFromArchive(m.unpackArchive(new Uint8Array(await file.arrayBuffer())));
    const c = copies.add('', file.name.replace(/\.(zip|gay|tgz|tar\.gz)$/i, '') || 'game', Date.now(), { zip: file.name });
    for (const [path, v] of files) await store.put(`copy/${c.id}`, path, v);
    go(`copy/${c.id}`);
  },
};
game.onToHost = async (msg) => {
  const op = studioOps[msg?.studio];
  if (!op) return;
  try {
    await op(msg);
  } catch (e) {
    answer('note', { text: `${msg.studio}: ${e.message ?? e}`, error: true });
  }
};

// The editor is resizable: it fills the page above the status line.
function fit() {
  game.layout(innerWidth, innerHeight - $('bar').offsetHeight);
}
addEventListener('resize', fit);
fit();

attachInput(canvas, () => game);

const where = classic ? `${spec.name} in the classic studio: Save keeps scene files with its edits`
  : folder.kind === 'server' ? `examples/games/${spec.name}: Save writes its files`
    : `${spec.title}: saves stay in this browser; Games › Download zip keeps them`;
try {
  const src = fetch(new URL('editor/main.ys', root)).then((r) => {
    if (!r.ok) throw new Error(`editor/main.ys: HTTP ${r.status}`);
    return r.text();
  });
  await Promise.all([game.init(), ys.ready]);
  say(`opening ${spec.title}…`);
  await game.load(await src, { keepState: false });
  document.title = `${spec.title} - GAY Engine studio`;
  fit();
  if (game.error) say(game.error, true);
  else say(missing ?? `editing ${where}`, !!missing);
  game.run();
  canvas.focus();
} catch (e) {
  say(String(e.message ?? e), true);
  throw e;
}
