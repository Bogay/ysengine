import { openYs } from './ys.js';
import { Game, attachInput } from './engine.js';
import { makeRenderer, showNoRenderer } from './gpu.js';

const $ = (id) => document.getElementById(id);
// Where games/ and src/ live, relative to this file: the repo root when served
// from web/, the page's own folder when published as one bundle.
const ROOT = new URL(document.querySelector('meta[name="ysweb-root"]')?.content ?? '../', import.meta.url);
const out = $('out'), src = $('src'), input = $('in');
let canvas = $('screen');

function print(text, cls = '') {
  const div = document.createElement('div');
  div.className = cls;
  div.textContent = text;
  out.append(div);
  out.scrollTop = out.scrollHeight;
}
const show = (v) => (typeof v === 'string' ? JSON.stringify(v) : JSON.stringify(v, null, 1)
  .replace(/\n\s*/g, ' '));

const t0 = performance.now();
let ys;
try {
  ys = openYs();
} catch (e) {
  $('status').textContent = String(e.message);
  print(String(e.message), 'err');
  throw e;
}
ys.onStderr = (t) => print(t, 'err');
ys.onLog = (t) => print(t, 'log');
ys.onProgress = (got, total) => {
  if (ys.readyMs != null) return;
  const mb = (n) => (n / 1e6).toFixed(1);
  $('status').textContent = total ? `loading ysc: ${mb(got)} of ${mb(total)} MB…` : `loading ysc: ${mb(got)} MB…`;
};
// The renderer loads while ysc does; games wait for it. Without one
// (no WebGPU or WebGL2) no game can run: the page says so instead.
const rendering = makeRenderer(canvas, new URLSearchParams(location.search).get('renderer') || 'auto')
  .then((r) => { canvas = r.canvas; print(`drawing with ${r.note}`, 'log'); return r.renderer; }, (e) => {
    showNoRenderer(canvas, e);
    print(e.message, 'err');
    if (e.detail) print(e.detail, 'err');
    $('status').textContent = e.message;
    ys.onProgress = () => {};
    return null;
  });
let game = null;
let loading = Promise.resolve();
let muted = new URLSearchParams(location.search).has('mute');

function status() {
  if (!game) return;
  if (ys.readyMs == null) return;   // onProgress shows the download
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
}
setInterval(status, 250);

const ABOUT = {
  hello: 'The smallest game: arrow keys move a square. Edit SPEED, or recolor it from the REPL.',
  snake: 'Arrow keys steer, edges wrap, space restarts. Try :set assoc(S "step" 0.05) in the REPL.',
  pong: 'Up/down (or W/S) move your paddle, space serves. First to 5 wins. Online: play.html?net=ws://HOST:7878/ROOM#pong.',
  delve: 'A turn-based dungeon crawl: arrow keys move and attack, space waits, R restarts.',
  sprites: 'Arrow keys run, space jumps. Named atlas regions, frame animation, flip and pivot.',
  skyline: 'Parallax, nine-slice and repeating sprites: image layers scrolling at their own speeds and a ui panel drawn from one sliced sheet. Left/right change the speed, space pauses.',
  juice: 'Screen shake, flash, hitstop and a camera. Space hits, Z slows time, Q/E zoom.',
  typeset: 'TTF text: up/down change the size, left/right the box width. The paragraph re-wraps with text-wrap.',
  maze: 'Tilemaps: arrow keys move, walls stop you, two ghosts chase on one flow field and go around the mud. Click a cell to see the cheapest path.',
  horde: 'Three hundred chasers on one flow field from the pathfinding native plugin. Arrow keys move, point at a cell to see the path there, click to build or knock down a wall.',
  sfxlab: 'Sound from numbers with the synth native plugin: keys 1-9, 0 and - make a new effect of that kind, space plays it again, M mutates it, T plays a little tune. No sound files.',
  swarm: 'A thousand dots and which of them touch, found each tick by the spatial hash native plugin. Move the mouse to see the dots near it.',
  'avg-tutorial': 'A story built and verified by avgc, played by the avg plugin: space or click goes on, up/down and space pick, the dice lesson rolls with space. R restarts at the end.',
  terminal: 'A terminal-style dashboard drawn with ratatui widgets by the tui native plugin. Up/down pick a job, enter opens its details.',
  hexes: 'Hex grids from the hex package: point at a hex to see the way there and how far it is, click to walk it. Tab switches pointy and flat tops.',
  inputs: 'Mouse buttons, the wheel, gamepads and typing. Click, scroll, type, or plug in a pad.',
  kiln: 'Render recipes: embers brighter than white that alone glow, heat haze drawn as shapes, and a tone map (B, H, T switch them).',
  glow: 'A shader demo: a plasma background, CRT-style text and pulsing glows (drawn by the wgpu renderer).',
  putty: 'Shapes as data from the sdf package: drag the ball into the box and triangle, up/down make them melt together. Hover shows the distance the CPU measures.',
  lava: 'A lava lamp raymarched in 3D by one shader: wax blobs as a signed distance field. Up/down change how many, the mouse moves the light.',
  relief: 'Normal maps on 2D lights: a brick wall and two shields catch the lamp you move with the mouse. W/S raise and lower it, N switches the normal maps off.',
  umbra: 'Shadows on 2D lights: walls, pillars, crates and a statue block a lantern you move with the mouse, a wide lamp with soft shadows and a sweeping searchlight. H switches shadows off.',
  lantern: '2D lights: arrows move the hero and its lantern through a dark cellar, torches flicker and a searchlight sweeps. Space toggles the daylight.',
  timeline: 'Keyframe clips: a sliding platform fires bump events, a coin bobs and flashes, a sign steps through words. Space pops the box.',
  sparks: 'Particle emitters: a fountain, a fire and fireworks. Click or press space for a burst, F toggles the fountain.',
  pixels: 'Window options: a 160x90 scene at integer zoom with a CRT post shader. Arrows move, C toggles the CRT.',
  cubes: 'Real 3D: meshes, a camera and lights. Arrows/WASD walk, Q/E turn the camera, click a gem to zap it.',
  'mesh-terrain': 'A 3D mesh made at run time with the mesh-make effect: space raises a hill, which makes the same mesh again.',
  easel: 'A canvas: paint with the mouse (1-6 pick a colour, C clears, S saves it as a PNG); the picture shows as a sprite, a tilemap and a cube\'s texture.',
  lamps: '3D point lights and fog: a dark hall lit by flickering lamps and a drone with its own. Left/right turn, F fog, L lamps.',
  picking: 'Draw ids and the pick effect: move the mouse to see which ids are under it, topmost first; click to select.',
  lines: 'Concave polygons and thick polylines with joints, caps and a color per point. Hover a shape: picking follows the shape, not its hull.',
  clipping: 'Group clip: a scrolling list cut to its panel and four 3D thumbnails, each with its own camera. Wheel or arrows scroll; hover to pick.',
  widgets: 'UI widgets: a menu, sliders, toggles, a text field and buttons. Use the mouse, or arrows/tab and enter.',
  outliner: 'UI lists: drag shapes between folders, drag a colour onto the canvas, right click for a menu, Ctrl+Z/Ctrl+Y undo and redo.',
  studio: 'Hosted games: Tumble, Sprites and Picking, each in its own runtime. P plays/pauses Tumble, S steps, K keeps, R recalls; wheel zooms, right click picks.',
  tumble: '2D physics: arrows run, space jumps, click drops a crate or ball, right click blasts, R resets.',
  'ldtk-demo': 'Levels made in LDtk and imported as scenes: arrows/WASD walk, doors need a key or a button, walk off an edge into the next room. Find the gold.',
  'aseprite-demo': 'A sprite drawn in Aseprite and imported as an atlas and clips: left/right run, hold shift to moonwalk, space attacks. The panel and button are 9-patch slices.',
  dominoes: '3D physics (needs the wgpu renderer to draw): space tips the dominoes, click throws a ball, left/right turn.',
};

// Size the canvas to the room beside the editor, following the game's
// `scale` and `resizable` config, as the player page does.
function fit() {
  if (!game?.config) return;
  const full = document.fullscreenElement;
  const wrap = canvas.parentElement;
  game.layout(full ? innerWidth : wrap.clientWidth - 2, full ? innerHeight : innerHeight * 0.52);
}
addEventListener('resize', fit);
document.addEventListener('fullscreenchange', fit);

// Games with scenes/ open in the scene editor; the rest show tumble there.
const SCENE_GAMES = ['tumble', 'cubes', 'maze', 'ldtk-demo'];

async function openGame(name) {
  if (game) { game.running = false; game.audio.close(); game.hosts.closeAll(); }
  $('about').textContent = ABOUT[name] || '';
  $('open-editor').href = `edit.html#${SCENE_GAMES.includes(name) ? name : 'tumble'}`;
  try { if (location.hash !== `#${name}`) history.replaceState(null, '', `#${name}`); } catch {}
  const gameUrl = new URL(`games/${name}/`, ROOT);
  src.value = await fetch(new URL('main.ys', gameUrl)).then((r) => r.text());
  const renderer = await rendering;
  if (!renderer) return;
  game = new Game({
    ys, canvas, gameUrl, name, renderer, srcUrl: new URL('src/', ROOT), log: (t) => print(t, 'log'),
    res: new URLSearchParams(location.search).get('res') ?? 'auto',
  });
  game.audio.setMuted(muted);
  window.game = game;
  await game.init();
  print(`loading ${name}…`, 'log');
  await game.load(src.value, { keepState: false });
  if (game.error) print(game.error, 'err');
  fit();
  game.run();
  canvas.focus();
}

async function reload() {
  if (!game) return;
  loading = loading.then(async () => {
    const ok = await game.load(src.value);
    fit();
    print(ok ? `reloaded (${game.stats.loadMs.toFixed(0)} ms), state kept` : game.error, ok ? 'log' : 'err');
  });
  return loading;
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

const history = [];
let hpos = 0;
input.addEventListener('keydown', (e) => {
  if (e.key === 'Enter' && !e.shiftKey) {
    e.preventDefault();
    const text = input.value;
    if (!text.trim()) return;
    history.push(text);
    hpos = history.length;
    input.value = '';
    repl(text);
  } else if (e.key === 'ArrowUp' && !input.value.includes('\n') && hpos > 0) {
    input.value = history[--hpos];
    e.preventDefault();
  } else if (e.key === 'ArrowDown' && hpos < history.length) {
    input.value = history[++hpos] ?? '';
    e.preventDefault();
  }
});

// ---- editor ----
let timer = null;
src.addEventListener('input', () => {
  if (!$('auto').checked) return;
  clearTimeout(timer);
  timer = setTimeout(reload, 600);
});
src.addEventListener('keydown', (e) => {
  if (e.key === 'Tab') {
    e.preventDefault();
    src.setRangeText('  ', src.selectionStart, src.selectionEnd, 'end');
  }
});
document.addEventListener('keydown', (e) => {
  // Not while the scene editor covers the page: Ctrl+S there is the editor's save.
  if ((e.ctrlKey || e.metaKey) && e.key === 's') { e.preventDefault(); if ($('editor-overlay').hidden) reload(); }
});

// ---- game input ----
// After gpu.js has settled which canvas the page draws on (it may swap it).
rendering.then((r) => r && attachInput(canvas, () => game));

$('reload').onclick = reload;
$('restart').onclick = () => game?.start();
$('pause').onclick = () => { if (game) game.paused = !game.paused; };

// ---- scene editor ----
// edit.html runs in a frame over this page rather than as a page of its own:
// the claude.ai artifact frame (a sandboxed iframe) can't open its own files
// in a new tab or window, and leaving the page would lose the REPL. The frame
// stays (hidden) when closed, so its unsaved scene edits come back with it,
// until the editor opens on another game. Ctrl/Cmd/middle click still follow
// the link where the host allows it.
let editorFrame = null;
let pausedByEditor = false;
function openEditor(url) {
  const overlay = $('editor-overlay');
  if (editorFrame?.dataset.url !== url) {
    editorFrame?.remove();
    editorFrame = document.createElement('iframe');
    editorFrame.dataset.url = url;
    editorFrame.title = 'Scene editor';
    editorFrame.allow = 'clipboard-read; clipboard-write; fullscreen';
    editorFrame.src = url;
    editorFrame.onload = focusEditor;
    overlay.append(editorFrame);
  }
  $('editor-title').textContent = `Scene editor: ${new URL(url).hash.slice(1)}`;
  overlay.hidden = false;
  if (game && !game.paused) { game.paused = true; pausedByEditor = true; }
  focusEditor();
}
function focusEditor() {
  editorFrame?.focus();
  try { editorFrame?.contentWindow?.document.getElementById('screen')?.focus(); } catch {}
}
function closeEditor() {
  $('editor-overlay').hidden = true;
  if (pausedByEditor && game) game.paused = false;
  pausedByEditor = false;
  canvas.focus();
}
$('open-editor').addEventListener('click', (e) => {
  if (e.button !== 0 || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey) return;
  e.preventDefault();
  openEditor(e.currentTarget.href);
});
$('close-editor').onclick = closeEditor;
$('game').onchange = (e) => openGame(e.target.value);

ys.ready.then(() => {
  ys.readyMs = performance.now() - t0;
  print(`${ys.version} (the engine's own YS runtime) ready in ${(ys.readyMs / 1000).toFixed(1)}s. :help for REPL commands`, 'log');
}, (e) => print(String(e), 'err'));
const first = [location.hash.slice(1), new URLSearchParams(location.search).get('game')]
  .find((g) => g && g in ABOUT) || 'hello';
$('game').value = first;
openGame(first);
