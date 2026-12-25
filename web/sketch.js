// The sketch (web/sketch.html): examples/sketch/ in the repo, a YS app that edits one
// main.ys with the game running beside it (examples/sketch/main.ys). This page only
// starts it, and keeps the code in the address when it asks (Share):
// #code=<the code, deflate-raw, base64url>. A link with one opens that code.
import { openYs } from './ys.js';
import { Game, attachInput } from './engine.js';
import { CoreGame } from './core-game.js';
import { makeRenderer, showNoRenderer } from './gpu.js';
import { Project, IdbStore, MemoryStore } from './project.js';
import { ProjectFolder } from './project-folder.js';

const $ = (id) => document.getElementById(id);
const params = new URLSearchParams(location.search);
const say = (text, err = false) => { $('status').textContent = text; $('status').classList.toggle('err', err); };
// Where src/ (prelude and driver) and examples/sketch/ live, relative to this file.
const root = new URL(document.querySelector('meta[name="ysweb-root"]')?.content ?? '../', import.meta.url);

// In pieces: spreading a long code's bytes into one call overflows the stack.
const binary = (bytes) => { let s = ''; for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000)); return s; };
const b64url = (bytes) => btoa(binary(bytes)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
const unb64url = (s) => Uint8Array.from(atob(s.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0));
const pipe = async (bytes, stream) => new Uint8Array(await new Response(new Blob([bytes]).stream().pipeThrough(stream)).arrayBuffer());

/** The code as the address keeps it, and back. */
export async function packCode(code) { return b64url(await pipe(new TextEncoder().encode(code), new CompressionStream('deflate-raw'))); }
export async function unpackCode(s) { return new TextDecoder().decode(await pipe(unb64url(s), new DecompressionStream('deflate-raw'))); }

let code = null;
const packed = new URLSearchParams(location.hash.slice(1)).get('code');
if (packed) {
  try {
    code = await unpackCode(packed);
  } catch (e) {
    console.warn(`the link's code: ${e.message ?? e}`);
  }
}

let ys;
try {
  ys = openYs();
} catch (e) {
  say(e.message, true);
  throw e;
}
ys.onStderr = (t) => console.error(t);

let made;
try {
  made = await makeRenderer($('screen'), params.get('renderer') || 'auto');
} catch (e) {
  say(e.message, true);
  showNoRenderer($('screen'), e);
  throw e;
}
const { renderer, canvas } = made;

// The sketch's files (the assets added to its game, play/assets/) stay in
// this browser (IndexedDB), as the studio keeps a game's edits.
const sketchUrl = new URL('examples/sketch/', root);
const playUrl = new URL('play/', sketchUrl);
let project = await new Project('sketch-page', sketchUrl, new IdbStore(), undefined, { siteless: true }).open();
if (project.storeProblem) {
  console.warn(`the sketch's files last only while this tab is open (${project.storeProblem})`);
  project = await new Project('sketch-page', sketchUrl, new MemoryStore(), undefined, { siteless: true }).open();
}

// ?core=0: on engine.js's own game flow, as on play.html.
const game = new (params.get('core') === '0' ? Game : CoreGame)({
  ys, canvas, name: 'sketch', renderer,
  gameUrl: sketchUrl, srcUrl: new URL('src/', root),
  folder: new ProjectFolder(project),
  pageEnv: { sketch: code == null ? {} : { code } },
  res: params.get('res') ?? 'auto',
  log: (t) => console.log(`[sketch] ${t}`),
});
window.game = game;
// The game it hosts (play/) finds its added assets as blob: URLs.
game.hostFileUrls = (url) => {
  if (url.href !== playUrl.href) return null;
  const out = new Map();
  for (const [p, u] of project.fileUrls()) if (p.startsWith('play/')) out.set(p.slice('play/'.length), u);
  return out;
};

// And its text files (data/sfx.yaml from Sound): env.data reads them.
game.hostOverlay = (url) => {
  if (url.href !== playUrl.href) return null;
  const out = {};
  for (const [p, t] of Object.entries(project.overlay())) if (p.startsWith('play/')) out[p.slice('play/'.length)] = t;
  return out;
};

// Share: the code into the address, and the link onto the clipboard.
game.onToHost = async (msg) => {
  if (msg?.sketch !== 'share' || typeof msg.code !== 'string') return;
  let text;
  try {
    history.replaceState(null, '', `${location.pathname}${location.search}#code=${await packCode(msg.code)}`);
    try {
      await navigator.clipboard.writeText(location.href);
      text = `link copied (${location.href.length} characters)`;
    } catch {
      text = 'the link is in the address bar';
    }
  } catch (e) {
    text = `share: ${e.message ?? e}`;
  }
  game.toPage({ sketch: 'note', text });
};

function fit() {
  game.layout(innerWidth, innerHeight - $('bar').offsetHeight);
}
addEventListener('resize', fit);
fit();
attachInput(canvas, () => game);

try {
  const src = fetch(new URL('examples/sketch/main.ys', root)).then((r) => {
    if (!r.ok) throw new Error(`examples/sketch/main.ys: HTTP ${r.status}`);
    return r.text();
  });
  await Promise.all([game.init(), ys.ready]);
  await game.load(await src, { keepState: false });
  fit();
  if (game.error) say(game.error, true);
  else say(code == null ? 'your code stays in this browser; Share puts it in a link' : 'the code from the link');
  game.run();
  canvas.focus();
} catch (e) {
  say(String(e.message ?? e), true);
  throw e;
}
