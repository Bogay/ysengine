// The browser studio (web/index.html): a game's files in a tree and tabs,
// the game running beside them, and below the Console (a REPL into it), its
// Log, Problems, Profiler, Memory and Frames (web/panels.js). Edits are kept
// in the page (web/project.js) and reach the running game as they are
// typed: code reloads keeping the state, scene files arrive as
// input.scene-edit, data starts the game again.
import { openYs } from './ys.js';
import { Game, attachInput } from './engine.js';
import { makeRenderer, showNoRenderer } from './gpu.js';
import { Copies, IdbStore, MemoryStore, Project, gameFromArchive, MAX_EDIT_BYTES, editable, fileKind, newFileProblem, pathTree, starterText } from './project.js';
import * as cm from './vendor/codemirror.mjs';
import { CodeIntel, cmSeverity, isCodeFile, nameAt, problemRange } from './code-intel.js';
import { Panels } from './panels.js';
import { zipFiles } from './zip.js';
import { loadEngine } from './wasm.js';

const $ = (id) => document.getElementById(id);
// Where examples/games/ and src/ live, relative to this file: the repo root when served
// from web/, the page's own folder when published as one bundle.
const ROOT = new URL(document.querySelector('meta[name="ysweb-root"]')?.content ?? '../', import.meta.url);
const params = new URLSearchParams(location.search);
const out = $('out'), input = $('in');
let canvas = $('screen');

function print(text, cls = '') {
  const div = document.createElement('div');
  div.className = cls;
  div.textContent = text;
  out.append(div);
  out.scrollTop = out.scrollHeight;
}
let game = null;
let project = null;
let errorSaid = null;      // the game error the Log has shown

// The bottom panel's tabs: [tab, pane, name].
const PANES = [['repl-tab', 'repl-pane', 'console'], ['log-tab', 'log-pane', 'log'], ['problems-tab', 'problems', 'problems'],
  ['profiler-tab', 'profiler-pane', 'profiler'], ['memory-tab', 'memory-pane', 'memory'], ['frames-tab', 'frames-pane', 'frames']];
let pane = 'console';
const panels = new Panels({
  $, game: () => game, has: (path) => !!project?.has(path), save: (name, text) => save(name, text),
  open: (path, at) => { setMode('play'); return openFile(path, at); },
  shown: (name) => pane === name,
});
/** A line in the Log: what the game and the studio say (cls log or err). */
function say(text, cls = 'log') {
  if (cls === 'err' && text && text === game?.error) errorSaid = text;
  panels.log(String(text), cls);
}

const show = (v) => (typeof v === 'string' ? JSON.stringify(v) : JSON.stringify(v, null, 1)
  .replace(/\n\s*/g, ' '));

// ---- runtime and renderer ----
const t0 = performance.now();
let ys;
try {
  ys = openYs();
} catch (e) {
  $('status').textContent = String(e.message);
  say(String(e.message), 'err');
  throw e;
}
ys.onStderr = (t) => say(t, 'err');
ys.onLog = (t) => say(t, 'log');
ys.onProgress = (got, total) => {
  if (ys.readyMs != null) return;
  const mb = (n) => (n / 1e6).toFixed(1);
  $('status').textContent = total ? `loading ysc: ${mb(got)} of ${mb(total)} MB…` : `loading ysc: ${mb(got)} MB…`;
};
// The renderer loads while ysc does; games wait for it. Without one
// (no WebGPU or WebGL2) no game can run: the page says so instead.
const rendering = makeRenderer(canvas, params.get('renderer') || 'auto')
  .then((r) => { canvas = r.canvas; say(`drawing with ${r.note}`, 'log'); return r.renderer; }, (e) => {
    showNoRenderer(canvas, e);
    say(e.message, 'err');
    if (e.detail) say(e.detail, 'err');
    $('status').textContent = e.message;
    ys.onProgress = () => {};
    return null;
  });

let intel = null;          // the game's code intelligence (web/code-intel.js), once it has loaded
let muted = params.has('mute');
let store = typeof indexedDB === 'undefined' ? new MemoryStore() : new IdbStore();

function status() {
  if (!game || ys.readyMs == null) return;   // onProgress shows the download
  // A YS error while the game runs goes in the Log too, with its place linked.
  if (game.error && game.error !== errorSaid) say(game.error, 'err');
  errorSaid = game.error;
  if (!game.hasState && !game.error) { $('status').textContent = 'compiling main.ys…'; return; }
  const s = game.stats;
  const rate = game.config['tick-rate'];
  $('status').textContent = [
    `ysc ready in ${(ys.readyMs / 1000).toFixed(1)}s`,
    s.loadMs != null && `load ${s.loadMs.toFixed(0)} ms`,
    `${rate ? 'tick' : 'turn'} ${s.lastMs.toFixed(1)} ms`,
    rate && s.fps && `${Math.min(s.fps, rate).toFixed(0)}/${rate} ticks/s`,
    s.gpuMs != null && `gpu ${s.gpuMs.toFixed(2)} ms`,
    game.paused && 'paused',
    game.rollbackText?.(),
  ].filter(Boolean).join(' · ');
  $('pause').textContent = game.paused ? 'Play' : 'Pause';
}
setInterval(status, 250);

// Size the canvas to the game pane, following the game's `scale` and
// `resizable` config, as the player page does.
function fit() {
  if (!game?.config) return;
  const full = document.fullscreenElement;
  const wrap = $('stage');
  game.layout(full ? innerWidth : wrap.clientWidth - 2, full ? innerHeight : wrap.clientHeight - 2);
}
new ResizeObserver(fit).observe($('stage'));
document.addEventListener('fullscreenchange', fit);

// ---- the game list (games.json: each game's title and about from its config) ----
let games = [];
const gamesReady = fetch(new URL('games.json', ROOT), { cache: 'no-cache' })
  .then((r) => (r.ok ? r.json() : []))
  .catch(() => [])
  .then((list) => { games = Array.isArray(list) ? list.filter((g) => typeof g?.name === 'string') : []; return games; });

function renderGameList() {
  const q = $('game-filter').value.trim().toLowerCase();
  const list = $('game-list');
  list.replaceChildren();
  const shown = games.filter((g) => !q || [g.name, g.title, g.about].some((t) => t?.toLowerCase().includes(q)));
  for (const g of shown) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'game-item';
    b.dataset.name = g.name;
    if (g.name === project?.name) b.setAttribute('aria-current', 'true');
    const t = document.createElement('strong');
    t.textContent = g.title ?? g.name;
    const n = document.createElement('span');
    n.className = 'dim';
    n.textContent = g.title && g.title.toLowerCase() !== g.name ? ` ${g.name}` : '';
    const a = document.createElement('p');
    a.textContent = g.about ?? '';
    b.append(t, n, a);
    b.onclick = () => { $('games').close(); openGame(g.name); };
    list.append(b);
  }
  if (!shown.length) list.textContent = games.length ? 'No game matches.' : 'No games.json here.';
  // The studio's copies come first.
  const mine = $('copy-list');
  mine.replaceChildren();
  for (const c of copies.all().filter((c) => !q || [c.id, c.title, c.from].some((t) => t.toLowerCase().includes(q)))) {
    const row = document.createElement('div');
    row.className = 'copy-item';
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'game-item';
    b.dataset.name = `copy/${c.id}`;
    if (project?.name === `copy/${c.id}`) b.setAttribute('aria-current', 'true');
    const t = document.createElement('strong');
    t.textContent = c.title;
    const a = document.createElement('p');
    a.textContent = c.zip ? `opened from ${c.zip}, ${new Date(c.made).toLocaleString()}`
      : `your copy of ${games.find((g) => g.name === c.from)?.title ?? c.from}, made ${new Date(c.made).toLocaleString()}`;
    b.append(t, a);
    b.onclick = () => { $('games').close(); openGame(`copy/${c.id}`); };
    const x = document.createElement('button');
    x.type = 'button';
    x.className = 'small';
    x.textContent = 'Delete';
    x.title = `Delete ${c.title} and its edits`;
    x.onclick = async () => {
      if (x.dataset.armed !== '1') { x.dataset.armed = '1'; x.textContent = 'Sure?'; return; }
      await removeCopy(c.id);
      renderGameList();
    };
    row.append(b, x);
    mine.append(row);
  }
}
$('copy-form').onsubmit = async (e) => {
  e.preventDefault();
  $('games').close();
  await copyGame($('copy-title').value.trim());
  $('copy-title').value = '';
};
$('open-url-form').onsubmit = (e) => {
  e.preventDefault();
  const ref = `url:${$('open-url').value.trim()}`;
  if (!resolve(ref)) { $('open-url').setCustomValidity('an http(s) URL of a game folder'); $('open-url').reportValidity(); return; }
  $('open-url').setCustomValidity('');
  $('games').close();
  openGame(ref);
};
$('open-games').onclick = () => { renderGameList(); $('games').showModal(); $('game-filter').focus(); };
$('game-filter').oninput = renderGameList;
$('game-filter').onkeydown = (e) => {
  if (e.key === 'Enter') { e.preventDefault(); $('game-list').querySelector('button')?.click(); }
};
$('close-games').onclick = () => $('games').close();

// ---- the code editor (CodeMirror 6, web/vendor/codemirror.mjs) ----
const highlight = cm.HighlightStyle.define([
  { tag: [cm.tags.keyword, cm.tags.bool, cm.tags.null], color: '#c792ea' },
  { tag: [cm.tags.propertyName, cm.tags.definition(cm.tags.propertyName)], color: '#7cc4ff' },
  { tag: [cm.tags.string, cm.tags.content, cm.tags.special(cm.tags.string)], color: '#c3e88d' },
  { tag: cm.tags.number, color: '#f78c6c' },
  { tag: [cm.tags.comment, cm.tags.lineComment], color: '#6f778a', fontStyle: 'italic' },
  { tag: [cm.tags.meta, cm.tags.typeName, cm.tags.labelName], color: '#ffcb6b' },
  { tag: [cm.tags.punctuation, cm.tags.separator, cm.tags.bracket], color: '#8a91a3' },
]);
const theme = cm.EditorView.theme({
  '&': { height: '100%', backgroundColor: 'var(--panel)', color: 'var(--fg)', fontSize: '13px' },
  '.cm-scroller': { fontFamily: 'ui-monospace, Menlo, Consolas, monospace', lineHeight: '1.5' },
  '.cm-gutters': { backgroundColor: 'var(--panel)', color: '#5b6275', border: 'none' },
  '.cm-activeLine, .cm-activeLineGutter': { backgroundColor: '#1c2030' },
  '&.cm-focused .cm-cursor': { borderLeftColor: 'var(--acc)' },
  '&.cm-focused .cm-selectionBackground, .cm-selectionBackground, ::selection': { backgroundColor: '#2b3a55' },
  '.cm-panels': { backgroundColor: 'var(--panel)', color: 'var(--fg)' },
  '.cm-searchMatch': { backgroundColor: '#3a3520' },
}, { dark: true });
const readOnly = new cm.Compartment();
const language = new cm.Compartment();
const states = new Map();   // path -> EditorState, so each tab keeps its undo history

/** Lint, completion, hover help and go to definition, for YS files. */
function codeExtensions(path, writable) {
  if (!path.endsWith('.ys')) return [];
  const out = [
    cm.autocompletion({ override: [completeSource(path)], activateOnTyping: true }),
    cm.hoverTooltip(hoverSource(path), { hoverTime: 400 }),
    cm.keymap.of([
      { key: 'F12', run: (v) => { goToDef(path, v.state.selection.main.head); return true; } },
      { key: 'Shift-Alt-f', run: () => { formatActive(); return true; } },
    ]),
    cm.EditorView.domEventHandlers({
      mousedown: (e, v) => {
        if (!(e.ctrlKey || e.metaKey) || e.button !== 0) return false;
        const pos = v.posAtCoords({ x: e.clientX, y: e.clientY });
        if (pos == null) return false;
        e.preventDefault();
        goToDef(path, pos);
        return true;
      },
    }),
  ];
  if (writable && isCodeFile(path)) out.push(cm.linter(lintSource(path), { delay: 600 }), cm.lintGutter());
  return out;
}

function editorExtensions(path, writable) {
  return [
    ...codeExtensions(path, writable),
    cm.lineNumbers(), cm.highlightActiveLineGutter(), cm.highlightSpecialChars(), cm.history(),
    cm.foldGutter(), cm.drawSelection(), cm.indentOnInput(), cm.bracketMatching(), cm.closeBrackets(),
    cm.highlightActiveLine(), cm.highlightSelectionMatches(), cm.indentUnit.of('  '),
    cm.EditorState.tabSize.of(2),
    cm.syntaxHighlighting(highlight),
    cm.keymap.of([
      ...cm.closeBracketsKeymap, ...cm.defaultKeymap, ...cm.searchKeymap, ...cm.historyKeymap,
      ...cm.foldKeymap, cm.indentWithTab,
    ]),
    language.of(/\.(ys|ya?ml|json)$/.test(path) ? cm.yaml() : []),
    readOnly.of([cm.EditorState.readOnly.of(!writable), cm.EditorView.editable.of(writable)]),
    theme,
    cm.EditorView.updateListener.of((u) => { if (u.docChanged) edited(path, u.state.doc.toString()); }),
  ];
}
const view = new cm.EditorView({ parent: $('code') });

// ---- tabs and files ----
let tabs = [];          // open paths
let active = null;      // the path shown
const tabsKey = () => `gay-engine-studio-tabs:${project?.name}`;
function keepTabs() {
  try { localStorage.setItem(tabsKey(), JSON.stringify({ tabs, active })); } catch {}
}

// Files outside the project the studio shows read-only: the prelude and
// built-in plugins' code, which go to definition opens (path -> text).
const extra = new Map();
const known = (path) => project?.has(path) || extra.has(path);

/** Open `path` in a tab; `at` (an offset or {line, col}) puts the cursor there. */
async function openFile(path, at = null) {
  if (!known(path)) return;
  // The shown file's state (its text and undo history) stays with its tab.
  if (shownPath && states.has(shownPath)) states.set(shownPath, view.state);
  if (!tabs.includes(path)) tabs.push(path);
  active = path;
  keepTabs();
  renderTabs();
  renderTree();
  const kind = fileKind(path);
  $('file-note').textContent = '';
  if (kind === 'binary') {
    $('code').hidden = true;
    const box = $('binary');
    box.hidden = false;
    box.replaceChildren();
    const p = document.createElement('p');
    p.textContent = `${path}: ${(project.size(path) / 1024).toFixed(1)} KB, not text.`;
    box.append(p);
    if (/\.(png|jpe?g|gif|webp|bmp)$/i.test(path)) {
      const img = document.createElement('img');
      img.src = project.blobUrl(path) ?? project.url(path);
      img.alt = path;
      box.append(img);
    }
    return;
  }
  $('binary').hidden = true;
  $('code').hidden = false;
  if (!states.has(path)) {
    let text;
    try {
      text = extra.has(path) ? extra.get(path) : await project.read(path);
    } catch (e) {
      say(e.message, 'err');
      text = '';
    }
    const big = new TextEncoder().encode(text).length > MAX_EDIT_BYTES;
    const writable = !extra.has(path) && editable(path) && !big;
    states.set(path, cm.EditorState.create({ doc: text, extensions: editorExtensions(path, writable) }));
    if (big) noteFor[path] = 'This file is over 1 MB, so it opens read-only here.';
  }
  if (active !== path) return;   // another tab opened while this one loaded
  view.setState(states.get(path));
  shownPath = path;
  $('file-note').textContent = noteFor[path] ?? (extra.has(path) ? 'Read-only: the engine\'s file, shown for go to definition.'
    : editable(path) ? kindNote(kind) : 'Read-only here: the game reads this file from the site, so a change here wouldn\'t reach it.');
  $('revert').hidden = !project.isEdited(path) || project.siteless;
  $('format').hidden = !(path.endsWith('.ys') && editable(path) && !extra.has(path));
  const act = !extra.has(path) && sceneAction(path);
  $('in-scene').hidden = !act;
  if (act) $('in-scene').textContent = act[0];
  if (at != null) {
    const doc = view.state.doc;
    const pos = typeof at === 'number' ? at : problemRange(doc, { line: at.line, col: at.col, end: at.col + 1 }).from;
    view.dispatch({ selection: { anchor: Math.min(pos, doc.length) }, effects: cm.EditorView.scrollIntoView(Math.min(pos, doc.length), { y: 'center' }) });
    view.focus();
  }
}
let shownPath = null;   // the path whose state the view holds
/** Drop a file's editor state (it opens from the project again). */
function forget(path) {
  states.delete(path);
  if (shownPath === path) shownPath = null;
}
const noteFor = {};
const kindNote = (kind) => ({
  code: 'Code: changes reload as you type and the game keeps its state.',
  scene: 'Scene file: changes reach the running game as input.scene-edit.',
  data: 'Data: read when the game starts, so a change starts it again.',
}[kind] ?? '');

function closeTab(path) {
  const i = tabs.indexOf(path);
  if (i < 0) return;
  flush(false);
  tabs.splice(i, 1);
  forget(path);
  if (active === path) {
    active = tabs[Math.min(i, tabs.length - 1)] ?? null;
    if (active) return openFile(active);
    view.setState(cm.EditorState.create({ doc: '' }));
    $('file-note').textContent = '';
    $('revert').hidden = true;
  }
  keepTabs();
  renderTabs();
  renderTree();
}

function mark(path) {
  if (!project.isEdited(path)) return '';
  return project.isNew(path) ? ' +' : ' ●';
}

function renderTabs() {
  const bar = $('tabs');
  bar.replaceChildren();
  for (const p of tabs) {
    const t = document.createElement('div');
    t.className = 'tab';
    t.setAttribute('role', 'tab');
    t.setAttribute('aria-selected', String(p === active));
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'tab-name';
    b.title = p;
    b.textContent = p.split('/').pop() + mark(p);
    b.onclick = () => openFile(p);
    b.onauxclick = (e) => { if (e.button === 1) closeTab(p); };
    const x = document.createElement('button');
    x.type = 'button';
    x.className = 'tab-close';
    x.title = `Close ${p}`;
    x.textContent = '×';
    x.onclick = () => closeTab(p);
    t.append(b, x);
    bar.append(t);
  }
}

const closedDirs = new Set();
function renderTree() {
  const root = $('tree');
  root.replaceChildren();
  if (!project) return;
  const walk = (node, prefix, depth) => {
    for (const name of Object.keys(node.dirs).sort()) {
      const dir = prefix + name;
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'dir';
      b.style.paddingLeft = `${8 + depth * 14}px`;
      const open = !closedDirs.has(dir);
      b.setAttribute('aria-expanded', String(open));
      b.textContent = `${open ? '▾' : '▸'} ${name}/`;
      b.onclick = () => { open ? closedDirs.add(dir) : closedDirs.delete(dir); renderTree(); };
      root.append(b);
      if (open) walk(node.dirs[name], `${dir}/`, depth + 1);
    }
    for (const path of node.files) {
      const b = document.createElement('button');
      b.type = 'button';
      b.className = 'file';
      b.dataset.path = path;
      b.style.paddingLeft = `${8 + depth * 14 + 13}px`;
      if (path === active) b.setAttribute('aria-current', 'true');
      if (!editable(path)) b.classList.add('ro');
      b.textContent = path.split('/').pop() + mark(path);
      b.title = path;
      // In Scene mode a scene or effect file opens in the scene editor; any
      // other file goes back to the code editor.
      b.onclick = () => {
        if (mode === 'scene' && sceneAction(path)) return openInScene(path);
        setMode('play');
        return openFile(path);
      };
      root.append(b);
    }
  };
  walk(pathTree(project.paths()), '', 0);
  const n = project.edits.size;
  $('revert-all').hidden = !n || project.siteless;   // a zip's files have no site's to go back to
  $('revert-all').textContent = `Revert ${n} edit${n === 1 ? '' : 's'}`;
  $('store-note').textContent = project.storeProblem ? `Edits last only this visit: ${project.storeProblem}` : '';
}

// ---- edits reach the game ----
let pending = new Map();    // path -> text not yet kept
let timer = null;
let applying = Promise.resolve();

function edited(path, text) {
  scheduleProblems();
  pending.set(path, text);
  clearTimeout(timer);
  timer = setTimeout(() => flush(true), 500);
}

/** Keep pending edits in the project, and (run) hand them to the game. */
function flush(run) {
  clearTimeout(timer);
  const batch = pending;
  pending = new Map();
  const job = applying.then(async () => {
    for (const [path, text] of batch) await project.write(path, text);
    if (batch.size) { renderTabs(); renderTree(); $('revert').hidden = !(active && project.isEdited(active)) || project.siteless; }
    if (run && $('auto').checked) await apply([...batch.keys()]);
  });
  applying = job.catch((e) => say(String(e?.message ?? e), 'err'));
  return applying;
}

/** Run `fn` after the edits already on their way: two reloads at once could
 *  finish out of order, and the older files would win. */
function queued(fn) {
  applying = applying.then(fn).catch((e) => say(String(e?.message ?? e), 'err'));
  return applying;
}

/** Hand changed files to the running game, by what they are (fileKind). */
async function apply(paths) {
  if (!game) return;
  game.overlay = project.overlay();
  game.fileUrls = project.fileUrls();
  const kinds = new Set(paths.map(fileKind));
  if (!paths.length) kinds.add('code');   // Ctrl+S with nothing new: reload anyway
  if (kinds.has('data')) {
    await game.exclusive(async () => { await game.loadData(); await game.loadScenes(); game.joinDataYaml(); });
    await game.start();
    fit();
    say(game.error ?? `${paths.filter((p) => fileKind(p) === 'data').join(', ')}: read at start, so the game started again`, game.error ? 'err' : 'log');
    return;
  }
  if (kinds.has('scene')) {
    try {
      const edit = await game.filesEdited();
      say(edit ? `sent to the game as a scene edit: ${paths.filter((p) => fileKind(p) === 'scene').join(', ')}` : 'scene files: nothing the game sees changed', 'log');
    } catch (e) {
      say(e.message, 'err');
    }
  }
  if (kinds.has('code')) {
    await game.loadSources();
    const ok = await game.load(await project.read('main.ys'));
    fit();
    say(ok ? `reloaded (${game.stats.loadMs.toFixed(0)} ms), state kept` : game.error, ok ? 'log' : 'err');
  }
}

$('revert').onclick = async () => {
  const path = active;
  if (!path) return;
  pending.delete(path);
  await applying;
  const wasNew = project.isNew(path);
  await project.revert(path);
  forget(path);
  if (wasNew) closeTab(path);
  else await openFile(path);
  renderTree();
  renderTabs();
  await queued(() => apply([path]));
};
let revertArmed = false;
$('revert-all').onclick = async () => {
  if (!revertArmed) {
    revertArmed = true;
    $('revert-all').textContent = 'Sure? Click again';
    setTimeout(() => { revertArmed = false; renderTree(); }, 3000);
    return;
  }
  revertArmed = false;
  pending.clear();
  await applying;
  const paths = [...project.edits.keys()];
  await project.revertAll();
  states.clear();
  shownPath = null;
  tabs = tabs.filter((p) => project.has(p));
  if (active && !project.has(active)) active = tabs[0] ?? null;
  renderTree();
  renderTabs();
  if (active) await openFile(active);
  await queued(() => apply(paths));
};

$('new-file').onclick = () => {
  const f = $('new-file-form');
  f.hidden = !f.hidden;
  if (!f.hidden) $('new-file-name').focus();
};
$('new-file-form').onsubmit = async (e) => {
  e.preventDefault();
  const path = $('new-file-name').value.trim().replace(/^\/+/, '');
  const problem = newFileProblem(path, project);
  $('new-file-problem').textContent = problem ?? '';
  if (problem) return;
  await project.write(path, starterText(path));
  $('new-file-name').value = '';
  $('new-file-form').hidden = true;
  await openFile(path);
  await queued(() => apply([path]));
};

// ---- code intelligence (web/code-intel.js) ----

/** The text of a project file as the studio has it this moment: the shown
 *  file from the editor, open tabs from their state, the rest as kept. */
async function currentText(path) {
  if (path === shownPath) return view.state.doc.toString();
  if (states.has(path)) return states.get(path).doc.toString();
  return project.read(path);
}

/** Every file the analyser reads: the game's code as it loaded it (built-in
 *  plugins included), with the project's code files as they are now. */
async function codeFiles(g) {
  const out = {};
  for (const f of [...(g.sources ?? []), ...(g.pluginManifests ?? [])]) out[f.name] = f.text;
  if (g.sourceText != null) out['main.ys'] = g.sourceText;
  for (const p of project.paths().filter(isCodeFile)) {
    try { out[p] = await currentText(p); } catch { /* gone meanwhile */ }
  }
  return out;
}

const describe = (d) => [d.sig || d.name, d.kind && `(${d.kind}${d.file ? `, ${d.file}:${d.line}` : ', clojure.core'})`].filter(Boolean).join(' ');

function lintSource(path) {
  return async (v) => {
    if (!intel) return [];
    let problems;
    try {
      problems = await intel.lint();
    } catch (e) {
      return [];
    }
    renderProblems(problems);
    if (v.state.doc.toString() !== await currentText(path)) return [];   // typed meanwhile: the next run has it
    return problems.filter((p) => p.file === path).map((p) => ({
      ...problemRange(v.state.doc, p),
      severity: cmSeverity(p.severity),
      message: p.msg,
      source: p.rule || p.kind,
    }));
  };
}

function completeSource(path) {
  return async (ctx) => {
    if (!intel) return null;
    const word = ctx.matchBefore(/[\w\-?!*<>=+/.]+/);
    if (!word || (word.from === word.to && !ctx.explicit) || /^\d/.test(word.text)) return null;
    const line = ctx.state.doc.lineAt(ctx.pos).number;
    let items;
    try {
      items = await intel.complete(word.text, path, line);
    } catch {
      return null;
    }
    return {
      from: word.from,
      options: items.map((it) => ({
        label: it.name,
        type: { local: 'variable', fn: 'function', macro: 'keyword', def: 'constant' }[it.kind] ?? 'function',
        detail: it.sig && it.sig !== it.name ? it.sig.replace(it.name, '').trim() : undefined,
        info: it.doc || undefined,
      })),
      validFor: /^[\w\-?!*<>=+/.]*$/,
    };
  };
}

function hoverSource(path) {
  return async (v, pos) => {
    if (!intel) return null;
    const w = nameAt(v.state.doc.toString(), pos);
    if (!w) return null;
    const d = await intel.defOf(w.name, path, v.state.doc.lineAt(pos).number);
    if (!d?.name) return null;
    return {
      pos: w.from, end: w.to, above: true,
      create() {
        const dom = document.createElement('div');
        dom.className = 'hover';
        const sig = document.createElement('code');
        sig.textContent = describe(d);
        dom.append(sig);
        if (d.doc) {
          const doc = document.createElement('p');
          doc.textContent = d.doc;
          dom.append(doc);
        }
        return { dom };
      },
    };
  };
}

/** Open where the name at `pos` in `path` is defined. */
async function goToDef(path, pos) {
  if (!intel) return;
  const w = nameAt(view.state.doc.toString(), pos);
  if (!w) return;
  const d = await intel.defOf(w.name, path, view.state.doc.lineAt(pos).number);
  if (!d?.name) { $('file-note').textContent = `${w.name}: no definition found`; return; }
  if (!d.file) { $('file-note').textContent = `${describe(d)}${d.doc ? ` - ${d.doc}` : ''}`; return; }
  if (!project.has(d.file) && !extra.has(d.file)) {
    // The prelude, or a built-in plugin's file the game loads.
    const text = d.file === 'prelude.ys' ? (await intel.ask({ op: 'prelude' })).answer.text
      : [...(game?.sources ?? []), ...(game?.pluginManifests ?? [])].find((f) => f.name === d.file)?.text;
    if (text == null) { $('file-note').textContent = `${describe(d)}: its file isn't here`; return; }
    extra.set(d.file, text);
  }
  await openFile(d.file, { line: d.line, col: d.col ?? 1 });
}

/** Lay out the shown .ys file as `gay fmt` does; one undo step. */
async function formatActive() {
  const path = shownPath;
  if (!intel || !path?.endsWith('.ys') || !editable(path) || extra.has(path)) return;
  const text = view.state.doc.toString();
  try {
    const r = await intel.format(text);
    if (!r.changed) { $('file-note').textContent = `${path}: already formatted`; return; }
    if (shownPath !== path || view.state.doc.toString() !== text) return;   // typed meanwhile
    view.dispatch({ changes: { from: 0, to: text.length, insert: r.text } });
    $('file-note').textContent = `${path}: formatted`;
  } catch (e) {
    $('file-note').textContent = `${path}: can't format: ${e.message ?? e}`;
  }
}
$('format').onclick = formatActive;

let problemsTimer = null;
function scheduleProblems() {
  clearTimeout(problemsTimer);
  problemsTimer = setTimeout(refreshProblems, 800);
}
async function refreshProblems() {
  if (!intel) return;
  try {
    renderProblems(await intel.lint());
  } catch (e) {
    renderProblems([], e.message ?? String(e));
  }
}

function renderProblems(problems, failed = null) {
  const list = $('problems');
  list.replaceChildren();
  const order = { error: 0, warning: 1, info: 2 };
  const sorted = [...problems].sort((a, b) => (order[a.severity] ?? 3) - (order[b.severity] ?? 3)
    || a.file.localeCompare(b.file) || a.line - b.line || a.col - b.col);
  for (const p of sorted) {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = `problem-row ${cmSeverity(p.severity)}`;
    const where = document.createElement('span');
    where.className = 'where';
    where.textContent = `${p.file}:${p.line}:${p.col}`;
    const msg = document.createElement('span');
    msg.textContent = p.msg;
    const rule = document.createElement('span');
    rule.className = 'dim';
    rule.textContent = p.rule || p.kind || '';
    b.append(where, msg, rule);
    b.onclick = () => openFile(p.file, { line: p.line, col: p.col });
    list.append(b);
  }
  if (!sorted.length) {
    const p = document.createElement('p');
    p.className = 'dim';
    p.textContent = failed ? `The lint couldn't run: ${failed}` : 'No problems.';
    list.append(p);
  }
  const errors = problems.filter((p) => p.severity === 'error').length;
  $('problems-tab').textContent = problems.length ? `Problems ${problems.length}` : 'Problems';
  $('problems-tab').classList.toggle('has-errors', errors > 0);
}

// The bottom panel's tabs.
function showPane(name) {
  pane = name;
  for (const [t, p, n] of PANES) {
    $(t).setAttribute('aria-selected', String(n === name));
    $(p).hidden = n !== name;
  }
  if (name === 'problems') refreshProblems();
  if (name === 'log') panels.logShown();
  if (name === 'profiler') panels.renderProfile();
  panels.tickPanes();
}
for (const [t, , n] of PANES) $(t).onclick = () => showPane(n);
$('log-clear').onclick = () => panels.clearLog();

// ---- opening a game ----
const copies = new Copies();

/**
 * What a reference opens, or null: a game's name (examples/games/<name>/), copy/<id>
 * (one of the studio's copies: its game's folder, edits of its own) or
 * url:<folder URL> (any folder served with files.json or sources.json).
 * {id: the project's (and its kept edits'), url, title, about, name: the
 * Game's (its saves), from: the game a copy is of}.
 */
function resolve(ref) {
  if (typeof ref !== 'string' || !ref) return null;
  if (ref.startsWith('copy/')) {
    const c = copies.get(ref.slice(5));
    if (c?.zip) {
      // A zip the studio opened: its files are all the project's own, and
      // its folder (fetched for sources.json and the like) has nothing.
      return { id: ref, url: new URL(`.studio-zip/${encodeURIComponent(c.id)}/`, ROOT), title: c.title, name: `zip-${c.id}`, zip: true,
        about: `Opened from ${c.zip}: its files are kept in this browser.` };
    }
    const of = c && games.find((g) => g.name === c.from);
    return c && { id: ref, url: new URL(`examples/games/${c.from}/`, ROOT), title: c.title, from: c.from, name: `copy-${c.id}`,
      about: `Your copy of ${of?.title ?? c.from}: its edits are its own. ${of?.about ?? ''}` };
  }
  if (ref.startsWith('url:')) {
    let url;
    try { url = new URL(ref.slice(4), document.baseURI); } catch { return null; }
    if (!/^https?:$/.test(url.protocol)) return null;
    if (!url.pathname.endsWith('/')) url.pathname += '/';
    const title = decodeURIComponent(url.pathname.split('/').filter(Boolean).pop() ?? url.host);
    // Saves and secrets are kept by the Game's name: a folder from a URL gets
    // one of its own (its whole address), never a listed game's or a copy's.
    const name = `url-${`${url.host}${url.pathname}`.replace(/[^\w-]+/g, '-').replace(/^-+|-+$/g, '')}`;
    return { id: `url:${url.href}`, url, title, name, about: `From ${url.href}` };
  }
  const g = games.find((x) => x.name === ref);
  return g && { id: g.name, url: new URL(`examples/games/${g.name}/`, ROOT), title: g.title ?? g.name, about: g.about ?? '', name: g.name };
}

async function openGame(ref) {
  const spec = resolve(ref);
  if (!spec) { say(`no game ${ref}`, 'err'); return; }
  const name = spec.name;
  await flush(false);
  if (game) { game.running = false; game.audio.close(); game.videos?.close(); game.hosts.closeAll(); game.notifier?.dispose(); }
  closeScene();
  panels.reset();
  try { if (location.hash !== `#${spec.id}`) history.replaceState(null, '', `${location.pathname}${location.search.replace(/([?&])open=[^&]*&?/, '$1').replace(/[?&]$/, '')}#${spec.id}`); } catch {}
  $('game-name').textContent = spec.title;
  $('about').textContent = spec.about;
  document.title = `${spec.title} · GAY Engine studio`;
  const gameUrl = spec.url;
  project = await new Project(spec.id, gameUrl, store, undefined, { siteless: !!spec.zip }).open();
  project.spec = spec;
  if (project.storeProblem && store instanceof IdbStore) {
    // IndexedDB refused (a private window, say): keep edits for this visit.
    store = new MemoryStore();
    project.store = store;
  }
  states.clear();
  shownPath = null;
  intel = null;
  tabs = [];
  active = null;
  try {
    const kept = JSON.parse(localStorage.getItem(tabsKey()) ?? 'null');
    if (kept && Array.isArray(kept.tabs)) {
      tabs = kept.tabs.filter((p) => typeof p === 'string' && project.has(p));
      active = tabs.includes(kept.active) ? kept.active : null;
    }
  } catch {}
  if (!tabs.length) tabs = ['main.ys'];
  // Folders with many files start closed.
  closedDirs.clear();
  const tree = pathTree(project.paths());
  for (const [d, node] of Object.entries(tree.dirs)) if (d === 'assets' || node.files.length > 12) closedDirs.add(d);
  await openFile(active ?? tabs[0]);

  const renderer = await rendering;
  if (!renderer) return;
  game = new Game({
    ys, canvas, gameUrl, name, renderer, srcUrl: new URL('src/', ROOT), log: (t) => say(t, 'log'),
    res: params.get('res') ?? 'auto',
  });
  game.overlay = project.overlay();
  game.fileUrls = project.fileUrls();
  game.audio.setMuted(muted);
  window.game = game;
  await game.init();
  const g = game;
  intel = new CodeIntel({ files: () => codeFiles(g), prelude: () => g.prelude, wasmUrl: ys.wasmUrl });
  extra.clear();
  say(`loading ${name}…${project.edits.size ? ` (with ${project.edits.size} edited file${project.edits.size === 1 ? '' : 's'})` : ''}`, 'log');
  await game.load(await project.read('main.ys'), { keepState: false });
  if (game.error) say(game.error, 'err');
  // A folder by URL or a zip: its own title, from its config.
  if ((spec.zip || spec.id.startsWith('url:')) && typeof game.config?.title === 'string') {
    $('game-name').textContent = game.config.title;
    document.title = `${game.config.title} · GAY Engine studio`;
  }
  fit();
  game.run();
  refreshProblems();
  canvas.focus();
}

// ---- REPL ----
const HELP = `Type YS and press Enter. It runs in the same runtime as the game, so
functions from main.ys and the prelude are in scope, and anything you
define (defn view(s):: ...) takes effect on the next frame.
  S             the current game state
  :set EXPR     make EXPR the new state, e.g.  :set assoc(S "hp" 99)
  :restart      call init again      :pause  toggle the update loop
  :mute         toggle sound and music
  :profile      start the profiler; :profile stop saves profile.json (the
                report), flame.folded (speedscope.app) and trace.json
                (ui.perfetto.dev)`;

/** Hand the viewer a file to save. */
function save(name, text) {
  const a = document.createElement('a');
  a.href = URL.createObjectURL(new Blob([text]));
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}

async function repl(text) {
  print(text, 'q');
  if (!game) return print('no game yet', 'err');
  const cmd = text.trim();
  if (cmd === ':help') return print(HELP, 'log');
  if (cmd === ':restart') { await game.start(); return print('restarted', 'log'); }
  if (cmd === ':mute') { muted = !muted; game.audio.setMuted(muted); return print(muted ? 'muted' : 'sound on', 'log'); }
  if (cmd === ':profile') {
    const r = await game.profileStart();
    return print(r.problem ?? 'profiling - :profile stop saves the files', r.problem ? 'err' : 'log');
  }
  if (cmd === ':profile stop') {
    const r = await game.profileStop();
    if (r.problem) return print(r.problem, 'err');
    save('profile.json', JSON.stringify(r.report, null, 2));
    save('flame.folded', r.folded);
    save('trace.json', JSON.stringify(r.trace));
    return print(`saved profile.json, flame.folded and trace.json (${r.report.ticks} ticks, ${r.report['ys-ms'].toFixed(2)} ms in YS)`, 'log');
  }
  if (cmd === ':pause') { game.paused = !game.paused; return print(game.paused ? 'paused' : 'running', 'log'); }
  const set = cmd.startsWith(':set ');
  // A one-line input with no YAML "key: value" in it is an expression.
  const bare = !text.includes('\n') && !/(^|[^:]):(\s|$)/.test(text) && !/^\s*#/.test(text);
  const code = set ? `=>: engine-set-state(${cmd.slice(5)})` : bare ? `=>: ${text}` : text;
  await game.exclusive(async () => {
    // S is read straight from the runtime, where the state lives.
    const bind = game.hasState ? 'S =: engine-get-state()\n' : '';
    const r = await ys.eval(`!ys-0\n${bind}${code}\n`);
    if (r.error) return print(r.error, 'err');
    if (set) {
      game.take(r, 'view');
      game.render();
      if (game.error) return print(game.error, 'err');
      return print('state replaced', 'log');
    }
    print(show(r.data));
  });
}

const replHistory = [];
let hpos = 0;
input.addEventListener('keydown', (e) => {
  if (e.key === 'Enter' && !e.shiftKey) {
    e.preventDefault();
    const text = input.value;
    if (!text.trim()) return;
    replHistory.push(text);
    hpos = replHistory.length;
    input.value = '';
    repl(text);
  } else if (e.key === 'ArrowUp' && !input.value.includes('\n') && hpos > 0) {
    input.value = replHistory[--hpos];
    e.preventDefault();
  } else if (e.key === 'ArrowDown' && hpos < replHistory.length) {
    input.value = replHistory[++hpos] ?? '';
    e.preventDefault();
  }
});
document.addEventListener('keydown', (e) => {
  // Not while the scene editor covers the page: Ctrl+S there is the editor's save.
  if ((e.ctrlKey || e.metaKey) && e.key === 's' && mode === 'play') { e.preventDefault(); flush(true); }
});

// ---- game controls ----
rendering.then((r) => r && attachInput(canvas, () => game));
$('restart').onclick = () => game?.start();
$('pause').onclick = () => { if (game) game.paused = !game.paused; status(); };

// ---- Scene mode ----
// The scene editor (edit.html?studio, itself a GAY Engine game) runs in a
// frame in the game pane, on the studio's project (web/project-folder.js):
// it sees the edits, and what it saves becomes edits that reach the game
// (filesSaved). It stays open, with its undo and unsaved changes, while the
// studio is in Play mode, until another game opens. The game is paused in
// Scene mode.
let sceneFrame = null;
let pausedByScene = false;
let mode = 'play';

function setMode(m) {
  if (m === mode) return;
  mode = m;
  document.body.classList.toggle('scene-mode', m === 'scene');
  $('mode-play').setAttribute('aria-selected', String(m === 'play'));
  $('mode-scene').setAttribute('aria-selected', String(m === 'scene'));
  $('stage').hidden = m === 'scene';
  $('scene').hidden = m !== 'scene';
  if (m === 'scene') {
    if (!sceneFrame && project) {
      sceneFrame = document.createElement('iframe');
      sceneFrame.title = 'Scene editor';
      sceneFrame.allow = 'clipboard-read; clipboard-write; fullscreen';
      sceneFrame.src = new URL(`edit.html?studio#${encodeURIComponent(project.spec.name)}`, document.baseURI).href;
      sceneFrame.onload = focusScene;
      $('scene').append(sceneFrame);
    }
    if (game && !game.paused) { game.paused = true; pausedByScene = true; }
    focusScene();
  } else {
    if (pausedByScene && game) game.paused = false;
    pausedByScene = false;
    fit();
    canvas.focus();
  }
  status();
}
function focusScene() {
  sceneFrame?.focus();
  try { sceneFrame?.contentWindow?.document.getElementById('screen')?.focus(); } catch {}
}
function closeScene() {
  sceneFrame?.remove();
  sceneFrame = null;
  setMode('play');
}
$('mode-play').onclick = () => setMode('play');
$('mode-scene').onclick = () => setMode('scene');

/** The scene editor's game, once it has started. */
async function sceneEditor(timeoutMs = 120000) {
  setMode('scene');
  const until = performance.now() + timeoutMs;
  for (;;) {
    const g = sceneFrame?.contentWindow?.game;
    if (g?.hasState && g.folder) return g;
    if (g?.error) throw new Error(`the scene editor: ${g.error}`);
    if (performance.now() > until) throw new Error('the scene editor did not start');
    await new Promise((r) => setTimeout(r, 100));
  }
}

/** Send the scene editor a command (docs/editor.md, "Commands for agents
 *  and scripts"), in Scene mode; resolves with its reply. */
async function sceneCommand(c) {
  const g = await sceneEditor();
  const reply = await g.command(c);
  if (reply && reply.ok === false) say(`scene editor: ${reply.error ?? JSON.stringify(reply)}`, 'err');
  return reply;
}

/** What the scene editor can do with a file: [label, commands], or null. */
function sceneAction(path) {
  let m = /^scenes\/(.+)\.yaml$/.exec(path);
  if (m) return ['Open in Scene', [{ cmd: 'open', scene: m[1] }]];
  m = /^(particles|vfx)\/(.+)\.yaml$/.exec(path);
  if (m) return ['VFX graph', [{ cmd: 'vfx-show', vfx: `${m[1]}/${m[2]}` }, { cmd: 'tool', tool: 'vfx-graph' }]];
  return null;
}
async function openInScene(path) {
  const a = sceneAction(path);
  if (!a) return;
  await flush(false);
  try {
    for (const c of a[1]) {
      const r = await sceneCommand(c);
      if (r?.ok === false) break;
    }
  } catch (e) {
    say(e.message ?? String(e), 'err');
  }
}
$('in-scene').onclick = () => active && openInScene(active);

/** The scene editor saved these files in the project (web/project-folder.js):
 *  show them as edits, and hand them to the game. */
function filesSaved(paths) {
  for (const p of paths) {
    pending.delete(p);
    forget(p);
    if (!project.has(p)) tabs = tabs.filter((t) => t !== p);
  }
  if (active && paths.includes(active)) {
    if (project.has(active)) openFile(active);
    else { active = tabs[0] ?? null; if (active) openFile(active); }
  }
  renderTabs();
  renderTree();
  scheduleProblems();
  queued(() => apply(paths));
}

addEventListener('keydown', (e) => {
  if (e.key === 'F5' && mode === 'scene') { e.preventDefault(); setMode('play'); }
  if (e.key === 'F6' && mode === 'play') { e.preventDefault(); setMode('scene'); }
});

// ---- start ----
ys.ready.then(() => {
  ys.readyMs = performance.now() - t0;
  print(`${ys.version} (the engine's own YS runtime) ready in ${(ys.readyMs / 1000).toFixed(1)}s. :help for REPL commands`, 'log');
}, (e) => print(String(e), 'err'));

// ---- copies and downloads ----
/** Make a copy of the open game, with its edits, and open it. */
async function copyGame(title) {
  await flush(false);
  const from = project.spec.from ?? project.spec.name;
  if (project.siteless || !games.some((g) => g.name === from)) { say('only a game from the list (or a copy of one) can be copied', 'err'); return null; }
  const c = copies.add(from, title || `${project.spec.title} copy`);
  for (const [path, text] of project.edits) await store.put(`copy/${c.id}`, path, text);
  await openGame(`copy/${c.id}`);
  return c;
}

/** Open a zip, .gay or .tgz of a game's folder (the engine's own archive
 *  reader, crates/gay-formats/src/load_archive.rs): its files become a project of their own,
 *  kept in this browser. */
async function openArchive(name, bytes) {
  const m = await loadEngine();
  const { files } = gameFromArchive(m.unpackArchive(bytes));
  const c = copies.add('', name.replace(/\.(zip|gay|tgz|tar\.gz)$/i, '') || 'game', Date.now(), { zip: name });
  for (const [path, v] of files) await store.put(`copy/${c.id}`, path, v);
  await openGame(`copy/${c.id}`);
  return { id: c.id, files: files.size };
}

/** Forget a copy and its edits. */
async function removeCopy(id) {
  const p = await new Project(`copy/${id}`, new URL('./', ROOT), store).open().catch(() => null);
  if (p) for (const path of [...p.edits.keys()]) await store.remove(p.name, path);
  const from = copies.get(id)?.from;
  copies.remove(id);
  if (project?.name === `copy/${id}`) await openGame(from || 'hello');
}

/** The project's files, edits included, as a zip to download. */
async function downloadZip() {
  await flush(false);
  const files = [];
  for (const path of project.paths()) {
    try {
      if (fileKind(path) === 'binary' && !project.isEdited(path)) {
        const r = await fetch(project.url(path));
        if (!r.ok) throw new Error(`HTTP ${r.status}`);
        files.push([path, new Uint8Array(await r.arrayBuffer())]);
      } else files.push([path, await project.read(path)]);
    } catch (e) {
      say(`${path}: left out of the zip (${e.message ?? e})`, 'err');
    }
  }
  const bytes = zipFiles(files);
  const a = document.createElement('a');
  a.href = URL.createObjectURL(new Blob([bytes], { type: 'application/zip' }));
  a.download = `${project.spec.name}.zip`;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 10000);
  say(`${a.download}: ${files.length} files, ${(bytes.length / 1024).toFixed(0)} KB`, 'log');
  return { name: a.download, files: files.length, bytes: bytes.length };
}
$('download-zip').onclick = () => downloadZip();

$('open-zip').onchange = async (e) => {
  const f = e.target.files?.[0];
  e.target.value = '';
  if (!f) return;
  $('games').close();
  try {
    await openArchive(f.name, new Uint8Array(await f.arrayBuffer()));
  } catch (err) {
    say(`${f.name}: ${err.message ?? err}`, 'err');
    showPane('log');
  }
};

window.studio = { openFile, openGame, copyGame, removeCopy, openArchive, downloadZip, resolve, flush, apply, refreshProblems, formatActive, goToDef, setMode, sceneCommand, sceneEditor, openInScene, filesSaved, get mode() { return mode; }, get project() { return project; }, get intel() { return intel; }, view };
// #name, #copy/<id>, #url:<folder URL>, ?game=name or ?open=<folder URL>.
const wanted = () => [decodeURIComponent(location.hash.slice(1)), params.get('game'), params.get('open') && `url:${params.get('open')}`]
  .find((g) => resolve(g));
addEventListener('hashchange', () => {
  const g = wanted();
  if (g && resolve(g).id !== project?.name) openGame(g);
});
gamesReady.then(() => openGame(wanted() || 'hello'));
