// The browser side of GAY Engine: the same protocol as src/game.rs (prelude +
// main.ys + driver loaded into one persistent YS runtime, then direct calls to
// the driver's engine-start/engine-tick). The state stays in the runtime
// between ticks, as in src/game.rs. Drawing goes to the engine's own wgpu
// renderer (gpu.js) on WebGPU or WebGL2, which draws what the desktop draws.

import { GameAudio, isOneShot, isVolumeEffect } from './audio.js';
import * as net from './net.js';
import { Hosts, viewports } from './host.js';
import { load as loadYaml } from './vendor/js-yaml.mjs';
import { HandleFolder, MemoryFolder, ServerFolder, Watches } from './fs.js';
import { Http, httpList, isHttpEffect } from './http.js';
import { codeRequest } from './ysc.js';
import { loadEngine, loadedEngine } from './wasm.js';
import { toJson, toYaml } from './yaml-out.js';
import { evalCached } from './codecache.js';

// Version numbers, as in src/version.rs (a Rust test keeps them the same):
// the engine's, and the newest format of scene/prefab files it reads.
export const ENGINE_VERSION = '0.1.0';
export const FILE_FORMAT = 1;

/** A data file's `format` (missing is 1), or an error naming `what` when it
 *  is newer than this engine reads or not a whole number. */
export function checkFormat(what, data, newest = FILE_FORMAT) {
  const f = data && typeof data === 'object' ? data.format : undefined;
  if (f == null) return 1;
  if (!Number.isInteger(f) || f < 1) throw new Error(`${what}: format should be a whole number from 1, got ${JSON.stringify(f)}`);
  if (f > newest) {
    throw new Error(`${what} is format ${f}, but GAY Engine ${ENGINE_VERSION} reads up to format ${newest}: update the engine to open it`);
  }
  return f;
}

const parseVersion = (v) => {
  const m = /^v?(\d+)\.(\d+)(?:\.(\d+))?$/.exec(String(v).trim());
  return m && [Number(m[1]), Number(m[2]), Number(m[3] ?? 0)];
};

/** Config `engine:` against this engine, as src/version.rs check_engine:
 *  null when it fits, {warning} for an older release line, {error} for a
 *  newer engine or a bad value. */
export function checkEngine(need, have = ENGINE_VERSION) {
  if (need == null) return null;
  const short = have.split('.').slice(0, 2).join('.');
  if (typeof need !== 'string') return { error: `config engine: want a version string like "${short}", got ${JSON.stringify(need)}` };
  const n = parseVersion(need), h = parseVersion(have);
  if (!n) return { error: `config engine: want a version like "${short}", got ${JSON.stringify(need)}` };
  const cmp = n[0] - h[0] || n[1] - h[1] || n[2] - h[2];
  if (cmp > 0) return { error: `this game needs GAY Engine ${need} or newer, but this is ${have}: update the engine to play it` };
  const line = (v) => v[0] === 0 ? `0.${v[1]}` : `${v[0]}`;
  if (line(n) !== line(h)) {
    return { warning: `this game was made for GAY Engine ${need}; this is ${have}, which may have changed what it uses (see CHANGELOG.md)` };
  }
  return null;
}

/** The capabilities config `requires:` can name, as src/capabilities.rs ALL. */
export const CAPABILITIES = ['webgpu', 'shaders', '3d', 'physics', 'net', 'http', 'audio', 'gamepad', 'clipboard'];

/** Config `requires:` against this page, as src/capabilities.rs
 *  check_requires: null when the game can run, else {error}. `missing(name)`
 *  says why a known capability is missing, or null when the page has it. */
export function checkRequires(need, missing) {
  if (need == null) return null;
  if (!Array.isArray(need)) return { error: `config requires: want a list of capabilities like [physics], got ${JSON.stringify(need)}` };
  const lacks = [];
  for (const name of need) {
    if (typeof name !== 'string') return { error: `config requires: want capability names like physics, got ${JSON.stringify(name)}` };
    if (!CAPABILITIES.includes(name)) {
      return { error: `config requires: unknown capability ${JSON.stringify(name)}; a newer GAY Engine may have it (this one knows ${CAPABILITIES.join(', ')})` };
    }
    const why = missing(name);
    if (why) lacks.push(`${name} (${why})`);
  }
  return lacks.length ? { error: `this game needs ${lacks.join(', ')}, which this browser doesn't have` } : null;
}

const KEY_NAMES = {
  ArrowLeft: 'left', ArrowRight: 'right', ArrowUp: 'up', ArrowDown: 'down',
  ' ': 'space', Enter: 'enter', Escape: 'escape', Tab: 'tab', Backspace: 'backspace',
  Shift: 'shift', Control: 'ctrl', Alt: 'alt', Delete: 'delete', Home: 'home', End: 'end',
};
export const keyName = (e) => KEY_NAMES[e.key] ??
  (/^[a-z0-9]$/i.test(e.key) ? e.key.toLowerCase() : null);

const MOUSE_BUTTONS = ['mouse-left', 'mouse-middle', 'mouse-right', 'mouse-back', 'mouse-forward'];
// Presses of the same button this close (ms, logical px) are a double or
// triple click: input.mouse.clicks, as in src/input.rs.
const CLICK_TIME = 500, CLICK_SLOP = 4;
// The `cursor` effect's names (CSS cursors).
const CURSORS = new Set(['default', 'pointer', 'text', 'move', 'grab', 'grabbing', 'crosshair', 'ew-resize', 'ns-resize', 'not-allowed']);

/** The CSS cursor for a `cursor` effect's value, or null when it is not
 *  one: a shape, `none`, or {"image" name "hot" [x y]} (an assets/ PNG, its
 *  URL from `url(name)`). */
export function cursorCss(c, url) {
  if (c === 'none' || CURSORS.has(c)) return c;
  if (!c || typeof c !== 'object' || Array.isArray(c) || typeof c.image !== 'string' || c.image === '') return null;
  let hot = [0, 0];
  if (c.hot != null) {
    const ok = Array.isArray(c.hot) && c.hot.length === 2 && c.hot.every((n) => typeof n === 'number' && n >= 0 && n < 65536);
    if (!ok) return null;
    hot = c.hot.map(Math.floor);
  }
  return `url(${JSON.stringify(url(c.image))}) ${hot[0]} ${hot[1]}, auto`;
}

/** A `rumble` effect as {pad, strong, weak, secs} (pad a number or 'all'),
 *  clamped as on the desktop (src/gamepad.rs), or null when it is not one. */
export function parseRumble(fx) {
  const pad = fx.rumble;
  if (!(pad === 'all' || (Number.isInteger(pad) && pad >= 0))) return null;
  const num = (k, d, hi) => {
    const v = fx[k];
    if (v == null) return d;
    return typeof v === 'number' && Number.isFinite(v) ? Math.min(hi, Math.max(0, v)) : NaN;
  };
  const r = { pad, strong: num('strong', 0, 1), weak: num('weak', 0, 1), secs: num('secs', 0.2, 5) };
  return [r.strong, r.weak, r.secs].some(Number.isNaN) ? null : r;
}
// The browser's "standard" gamepad layout, named as in src/gamepad.rs.
const PAD_BUTTONS = ['a', 'b', 'x', 'y', 'lb', 'rb', 'lt', 'rt', 'back', 'start', 'l3', 'r3',
  'up', 'down', 'left', 'right', 'guide'];
const PAD_AXES = ['lx', 'ly', 'rx', 'ry', 'lt', 'rt'];
const STICK_KEY_AT = 0.5;

/** Stick directions held, as key names (lstick-left ... rstick-down). */
function stickKeys(axes) {
  const out = [];
  ['lstick', 'rstick'].forEach((s, i) => {
    const x = axes[2 * i], y = axes[2 * i + 1];
    if (x <= -STICK_KEY_AT) out.push(`${s}-left`);
    if (x >= STICK_KEY_AT) out.push(`${s}-right`);
    if (y <= -STICK_KEY_AT) out.push(`${s}-up`);
    if (y >= STICK_KEY_AT) out.push(`${s}-down`);
  });
  return out;
}
const trueMap = (keys) => Object.fromEntries([...keys].map((k) => [k, true]));

/** Route a canvas's keyboard, mouse, wheel and touch events to game() (which may be null). */
export function attachInput(canvas, game) {
  canvas.addEventListener('keydown', (e) => { if (game()?.keyDown(e)) e.preventDefault(); });
  canvas.addEventListener('keyup', (e) => { if (game()?.keyUp(e)) e.preventDefault(); });
  canvas.addEventListener('mousemove', (e) => game()?.mouseMove(e));
  canvas.addEventListener('mousedown', (e) => { canvas.focus(); game()?.mouseMove(e, true); e.preventDefault(); });
  canvas.addEventListener('mouseup', (e) => game()?.mouseMove(e, false));
  // A drag let go outside the canvas (but on the page): its mouseup goes to
  // whatever is under the pointer, so catch it on the window too. A button
  // the game does not hold is ignored (see mouseMove).
  window.addEventListener('mouseup', (e) => { if (e.target !== canvas) game()?.mouseMove(e, false); });
  canvas.addEventListener('wheel', (e) => { if (game()?.wheel(e)) e.preventDefault(); }, { passive: false });
  canvas.addEventListener('contextmenu', (e) => e.preventDefault());
  // Touches (input.touches). The browser's own mouse emulation still clicks
  // on a tap; touch-action: none keeps it from scrolling or zooming instead.
  canvas.style.touchAction = 'none';
  const touch = (phase) => (e) => {
    if (e.pointerType !== 'touch') return;
    if (phase === 'start') {
      canvas.focus();
      try { canvas.setPointerCapture(e.pointerId); } catch { /* a synthetic pointer */ }
    }
    game()?.touch(e, phase);
  };
  canvas.addEventListener('pointerdown', touch('start'));
  canvas.addEventListener('pointermove', touch('move'));
  canvas.addEventListener('pointerup', touch('end'));
  canvas.addEventListener('pointercancel', touch('end'));
  // Focus loss (another element, another window or tab): the key and button
  // ups go elsewhere, so let go of everything now instead of leaving keys held.
  const letGo = () => game()?.releaseAll();
  canvas.addEventListener('blur', letGo);
  window.addEventListener('blur', letGo);
  document.addEventListener('visibilitychange', () => { if (document.hidden) letGo(); });
  // Ctrl+V / Cmd+V: keyDown lets the key through, so the browser pastes here.
  canvas.addEventListener('paste', (e) => { if (game()?.paste(e.clipboardData?.getData('text/plain') ?? '')) e.preventDefault(); });
}

// Physics (src/physics compiled to wasm by scripts/build-web.sh physics),
// loaded the first time a game returns a `physics` effect.
let physicsModule = null;
async function loadPhysics() {
  physicsModule ??= import('./physics/pkg/gay_physics_web.js').then(async (m) => { await m.default(); return m; });
  try {
    return await physicsModule;
  } catch (e) {
    physicsModule = null;
    throw new Error('web/physics is not built (scripts/build-web.sh physics)');
  }
}
async function newPhysicsWorld() {
  return new (await loadPhysics()).World();
}

/** The share of cosmetic particles drawn (`vfx-quality`, 0..1): `?vfx-quality=`
 *  on the page, else the game's config. */
export function vfxQuality(config, search = globalThis.location?.search ?? '') {
  const q = new URLSearchParams(search).get('vfx-quality');
  if (q != null && q !== '' && Number.isFinite(Number(q))) return Math.min(1, Math.max(0, Number(q)));
  return Number.isFinite(config?.['vfx-quality']) ? Math.min(1, Math.max(0, config['vfx-quality'])) : 1;
}

// The folders of scene data files, as in src/scenes.rs KINDS.
const SCENE_KINDS = ['scenes', 'prefabs', 'animations', 'tilesets', 'particles', 'vfx'];

// The player's languages, best first: ?locale=es,fr on the page, else the
// browser's. The desktop uses --locale or the system's (src/game.rs).
function playerLocales() {
  try {
    const q = new URLSearchParams(globalThis.location?.search ?? '').get('locale');
    if (q) return q.split(',').map((l) => l.trim()).filter(Boolean);
  } catch {}
  const nav = globalThis.navigator;
  return [...(nav?.languages ?? (nav?.language ? [nav.language] : []))];
}

// {"locale": code-or-null}, from set-locale (src/prelude/76-lang.ys).
export function isLocaleEffect(fx) {
  const keys = Object.keys(fx ?? {});
  return keys.length === 1 && keys[0] === 'locale' && (fx.locale === null || typeof fx.locale === 'string');
}

// Save slots live in localStorage under "gay-engine:<game>:<slot>", the
// browser's version of <game>/saves/<slot>.json. Storage can be missing or
// full (private windows, sandboxed frames), so every access is guarded.
const SAVE_PREFIX = 'gay-engine:';
const SLOT_RE = /^[A-Za-z0-9_-]+$/;

export class Game {
  constructor({ ys, canvas, gameUrl, srcUrl, log, name = 'game', renderer = null, res = 'auto', folder = null, headless = false, rootUrl = null, edit = null }) {
    // The relay keeps players on other YS runtimes out of the room (web/net.js).
    if (!headless) net.setRuntime(() => (ys.kind === 'ysc' ? ys.version ?? 'ysc' : 'libys'));
    Object.assign(this, { ys, canvas, gameUrl, srcUrl, log, name, renderer, headless });
    this.edit = edit;   // env.edit: {dir}, for the editor game (web/edit.js)
    // Where a hosted game's `dir` starts from (web/host.js): the folder
    // holding games/, like the desktop's current directory.
    this.rootUrl = rootUrl ?? new URL('../../', gameUrl);
    this.hosts = new Hosts(this);   // games this one hosts (web/host.js)
    this.gameFx = [];               // game effects not carried out yet
    this.sceneOverrides = null;     // a hosted game's scenes from its editor
    this.particles = {};            // particle-registry: the systems the renderer draws
    this.particlesFrom = null;      // what it was made from (JSON)
    this.particleEdits = {};        // particles/, animations/ and vfx/ live edits since the start
    this.particlesVersion = 0;
    this.memorySaves = {};          // a hosted game's saves (never stored)
    // Draw at the screen's resolution (wgpu renderer only), or at the game's
    // size scaled up by the browser. "auto" picks the screen's unless the
    // browser draws on the CPU (no GPU), where every pixel costs frame rate.
    this.nativeRes = !!renderer && (res === 'native' || (res !== 'game' && !renderer.software));
    this.data = {};
    this.scenes = { scenes: {}, prefabs: {}, animations: {}, tilesets: {}, particles: {}, vfx: {}, input: {}, lang: {} };   // see loadScenes
    this.localeChoice = null;   // the last locale effect's code (outlasts a reload, as on the desktop)
    this.localeFx = [];         // locale effects the last step returned
    this.fetching = new Set();   // asset files on their way to the renderer
    renderer?.clearAssets();
    this.config = { title: 'GAY Engine', width: 800, height: 600, 'tick-rate': 60 };
    this.hasState = false;   // the state itself lives in YS: see getState()
    this.view = [];
    this.tick = 0;
    this.error = null;
    this.fonts = new Map();   // name -> metrics per 1px em (see src/fonts.rs)
    this.audio = new GameAudio({ gameUrl, log });
    this.held = {}; this.pressed = {}; this.released = {};
    this.repeated = {}; this.typed = ''; this.wheelX = 0; this.wheelY = 0;
    this.pasted = ''; this.clicks = 0; this.moved = false;
    this.lastClick = null;    // {b, t, x, y, n}: the last mouse press, for clicks
    this.later = [];          // [apply, key]: input events held for a later update (see edge)
    this.latched = false;     // the next input has events that were held back
    this.rateOverride = null; // the rate a tick-rate effect set, until the next init
    this.mouse = { x: 0, y: 0 };
    this.mouseDx = 0; this.mouseDy = 0;  // motion since the last update, in canvas pixels
    // `{"cursor" "lock"}`: the game wants the pointer locked (until another
    // cursor effect); `locked` is whether the browser granted it.
    this.wantLock = false; this.locked = false;
    if (!headless && typeof document !== 'undefined') {
      document.addEventListener('pointerlockchange', () => {
        const on = document.pointerLockElement === this.canvas;
        if (on !== this.locked) { this.locked = on; this.moved = true; }
      });
    }
    this.pads = new Map();  // gamepad index -> {name, held: Set, pressed: Set, released: Set, axes}
    this.touches = new Map(); // small touch id -> {x, y, pressed, released} (input.touches)
    this.touchIds = new Map(); // pointerId -> small touch id
    this.running = false;
    this.lock = Promise.resolve();
    this.stats = { lastMs: 0 };
    this.physics = null;      // the Rapier world, once the game uses physics
    this.physicsFx = [];      // physics effects not applied yet
    this.screen = null;       // logical size for resizable games (see layout)
    this.resized = false;
    this.net = null;          // online play: see goOnline()
    this.quiet = false;       // replaying the past (catching up): no sounds or rumbles
    this.lobby = null;        // the relay's lobby: see openLobby()
    this.lobbyEnv = null;     // env.lobby for init
    this.lastLobby = null;    // the last input.lobby, for turn-based games
    this.picks = [];          // the last update's pick effects, answered in the next input
    this.fsRequests = [];     // the last update's (or init's) fs effects, answered in the next input
    this.folder = folder;     // where fs effects work (see fs.js); found on first use
    this.watches = new Watches(); // fs watch requests (see fs.js)
    this.fsEvents = {};       // watched files that changed, for the next input.fs
    this.lastWatchPoll = 0;
    this.http = new Http();   // http effects (http.js), answered in a later input
  }

  async init() {
    [this.prelude, this.driver] = await Promise.all(
      ['prelude.ys', 'driver.ys'].map((f) => fetch(new URL(f, this.srcUrl)).then((r) => r.text())));
    await Promise.all([this.loadData(), this.loadScenes(), this.loadSources()]);
  }

  /**
   * The game's src/*.ys and plugins/<name>/*.ys files (src/game.rs
   * `sources`), which load before main.ys in this order. sources.json lists them: serve.py,
   * build-artifact.sh and `bundle --web` write it; no file means none.
   */
  async loadSources() {
    this.sources = [];
    try {
      // no-cache: a hot reload (web/host.js) must see the files as saved.
      const r = await fetch(new URL('sources.json', this.gameUrl), { cache: 'no-cache' });
      if (!r.ok) {
        if (r.status !== 404) this.log(`sources.json: HTTP ${r.status} ${r.statusText}`);
        return;
      }
      const names = await r.json();
      this.sources = await Promise.all(names.map(async (name) => {
        const f = await fetch(new URL(name, this.gameUrl), { cache: 'no-cache' });
        if (!f.ok) throw new Error(`${name}: HTTP ${f.status}`);
        return { name, text: await f.text() };
      }));
    } catch (e) {
      this.sources = [];
      this.log(`sources.json: ${e.message}`);
    }
  }

  /** data/*.json, joined into one data.json by serve.py and build-artifact.sh. */
  async loadData() {
    try {
      const r = await fetch(new URL('data.json', this.gameUrl));
      // 404 means no data folder (a plain static host); anything else is worth a note.
      if (!r.ok && r.status !== 404) this.log(`data.json: HTTP ${r.status} ${r.statusText}`);
      this.data = r.ok ? await r.json() : {};
    } catch (e) {
      this.data = {};
      this.log(`data.json: ${e.message}`);
    }
  }

  /**
   * scenes/, prefabs/, animations/, tilesets/ and particles/*.yaml plus input.yaml (src/scenes.rs), as one scenes.json:
   * parsed by `gay-engine bundle --web`, or YAML text under "yaml" from
   * serve.py and build-artifact.sh, parsed here.
   */
  async loadScenes() {
    const none = { scenes: {}, prefabs: {}, animations: {}, tilesets: {}, particles: {}, vfx: {}, input: {}, lang: {} };
    this.sceneError = null;
    try {
      const r = await fetch(new URL('scenes.json', this.gameUrl));
      if (!r.ok && r.status !== 404) this.log(`scenes.json: HTTP ${r.status} ${r.statusText}`);
      const got = r.ok ? await r.json() : none;
      this.sceneTexts = got.yaml ?? null;   // for the in-memory folder (see fs.js)
      if (!got.yaml) {
        // A bundle's scenes.json, already parsed (and checked) by the engine.
        this.scenes = { ...none, ...got };
        return;
      }
      const out = { scenes: {}, prefabs: {}, animations: {}, tilesets: {}, particles: {}, vfx: {}, input: {}, lang: {} };
      // lang/<locale>.yaml: string tables, each a map (src/scenes.rs read_lang).
      for (const [name, text] of Object.entries(got.yaml.lang ?? {})) {
        let v;
        try {
          v = loadYaml(text) ?? {};
        } catch (e) {
          throw new Error(`lang/${name}.yaml: ${e.message}`);
        }
        if (typeof v !== 'object' || Array.isArray(v)) {
          this.sceneError = `[scene] lang/${name}: a string table must be a map of keys to text`;
          throw new Error(this.sceneError.slice(8));
        }
        out.lang[name] = v;
      }
      if (typeof got.yaml.input === 'string') {
        // input.yaml: a map, {} when empty, its format checked like the rest.
        let v;
        try {
          v = loadYaml(got.yaml.input) ?? {};
        } catch (e) {
          throw new Error(`input.yaml: ${e.message}`);
        }
        try {
          if (typeof v !== 'object' || Array.isArray(v)) throw new Error('input.yaml: the input actions file must be a map (format, deadzone, actions)');
          checkFormat('input.yaml', v);
        } catch (e) {
          this.sceneError = `[scene] ${e.message}`;
          throw e;
        }
        out.input = v;
      }
      for (const kind of SCENE_KINDS) {
        for (const [name, text] of Object.entries(got.yaml[kind] ?? {})) {
          try {
            out[kind][name] = loadYaml(text) ?? null;
          } catch (e) {
            throw new Error(`${kind}/${name}.yaml: ${e.message}`);
          }
          try {
            checkFormat(`${kind}/${name}.yaml`, out[kind][name]);
          } catch (e) {
            // As on the desktop, the game doesn't start without the file.
            this.sceneError = `[scene] ${e.message}`;
            throw e;
          }
        }
      }
      this.scenes = out;
    } catch (e) {
      this.scenes = none;
      this.log(`scenes.json: ${e.message}`);
    }
  }

  /** Every save slot of this game, as {slot: data}. */
  saves() {
    const out = {};
    const prefix = `${SAVE_PREFIX}${this.name}:`;
    try {
      for (let i = 0; i < localStorage.length; i++) {
        const k = localStorage.key(i);
        if (k?.startsWith(prefix)) {
          try { out[k.slice(prefix.length)] = JSON.parse(localStorage.getItem(k)); } catch {}
        }
      }
    } catch {}
    return out;
  }

  /** The "save" effect: write a slot, or delete it when the data is null.
   *  Slots that start with _ are the engine's and the prelude's, written
   *  with "_save" (src/save.rs apply). */
  save(fx) {
    const reserved = '_save' in fx;
    const key = reserved ? '_save' : 'save';
    const slot = fx.slot ?? (reserved ? null : 'main');
    if (typeof slot !== 'string' || !SLOT_RE.test(slot)) {
      this.log(`${key}: bad slot name ${JSON.stringify(slot)} (use letters, digits, - and _)`);
      return;
    }
    if (reserved !== slot.startsWith('_')) {
      this.log(reserved
        ? `_save: slot ${JSON.stringify(slot)} must start with _ (use save for the game's own slots)`
        : `save: slot ${JSON.stringify(slot)} starts with _, which is kept for the engine; pick another name`);
      return;
    }
    const at = `${SAVE_PREFIX}${this.name}:${slot}`;
    try {
      if (fx[key] == null) localStorage.removeItem(at);
      else localStorage.setItem(at, JSON.stringify(fx[key]));
    } catch (e) {
      this.log(`${key}: ${e.message}`);
    }
  }

  /** Run fn with nothing else touching the state. The update loop, reloads,
   *  restarts and the REPL all go through this so they don't race. */
  exclusive(fn) {
    const p = this.lock.then(fn);
    this.lock = p.catch(() => {});
    return p;
  }

  /** (Re)load main.ys. Keeps the state when there is one: hot reload. */
  load(text, opts) { return this.exclusive(() => this.loadNow(text, opts)); }

  // Hot reload of only the changed files on ysc (Game::try_incremental_reload).
  // Returns { ok, changed, mergeInit } when done in place, { reload: true } when
  // the whole game must compile again (a file added or removed, a removed
  // definition still in use; the state is kept), or null when a macro changed
  // and the game must start over.
  async tryIncrementalReload(files) {
    if (!this.loadedFiles || !this.fileDefs || !this.ys?.evalFile) return { reload: true };
    if (files.length !== this.loadedFiles.size) return { reload: true };
    for (const f of files) {
      if (!this.loadedFiles.has(f.name)) return { reload: true };
    }
    const changed = files.filter((f) => this.loadedFiles.get(f.name) !== f.text);
    if (!changed.length) return { ok: true, changed: false };

    const inspected = [];
    let mergeInit = false;
    for (const f of changed) {
      const r = await this.ys.inspectDefs(f.text);
      if (r.error) {
        return { ok: false, error: r.error };
      }
      const info = r.data;
      const prevDefs = this.fileDefs.get(f.name);
      // A changed init keeps the state; its new keys are merged in (finishLoad).
      if (info.initShape != null && JSON.stringify(this.initShape) !== JSON.stringify(info.initShape)) {
        mergeInit = true;
      }
      const oldMacros = prevDefs?.macros ?? {};
      if (JSON.stringify(oldMacros) !== JSON.stringify(info.macros ?? {})) {
        this.log(`[reload] full restart: macro changed in ${f.name}`);
        return null;
      }
      inspected.push({ file: f, info });
    }

    for (const { file, info } of inspected) {
      const oldDefs = this.fileDefs.get(file.name)?.defs ?? [];
      const newSet = new Set(info.defs ?? []);
      const removed = oldDefs.filter((d) => {
        if (newSet.has(d)) return false;
        for (const [otherName, otherInfo] of this.fileDefs) {
          if (otherName !== file.name && (otherInfo.defs ?? []).includes(d)) return false;
        }
        return true;
      });
      if (removed.length) {
        const refs = await this.ys.findVarReferences(removed);
        if (!refs.error && refs.data?.length) {
          const [caller, target] = refs.data[0];
          this.log(`[reload] full reload: removed ${target} still referenced by ${caller}`);
          return { reload: true };
        }
      }
      const ev = await this.ys.evalFile(file.name, file.text);
      if (ev.error) {
        return { ok: false, error: ev.error };
      }
      if (removed.length) {
        await this.ys.unbindVars(removed);
      }
      if (info.initShape != null) this.initShape = info.initShape;
      this.fileDefs.set(file.name, info);
      this.loadedFiles.set(file.name, file.text);
    }
    return { ok: true, changed: true, mergeInit };
  }

  async loadNow(text, { keepState = true } = {}) {
    this.sourceText = text;
    const files = [...(this.sources ?? []), { name: 'main.ys', text }];
    const t0 = performance.now();

    const oldInit = JSON.stringify(this.initShape ?? null);
    if (keepState && this.hasState && !this.loadFailed && this.ys?.kind === 'ysc' && this.loadedFiles) {
      const inc = await this.tryIncrementalReload(files);
      if (inc?.reload) {
        // Compile the whole game again below, keeping the state.
      } else if (inc) {
        this.stats.loadMs = performance.now() - t0;
        if (!inc.ok) {
          this.error = inc.error;
          this.loadFailed = true;
          this.render();
          return false;
        }
        this.error = this.sceneError ?? null;
        this.loadFailed = false;
        this.reported = new Set();
        return await this.finishLoad({ keepState: true, mergeInit: inc.mergeInit });
      } else {
        // A macro changed: reset the ysc instance and do a full restart.
        const FreshYsc = this.ys.constructor;
        const nextYs = new FreshYsc(this.ys.wasmUrl);
        nextYs.onLog = this.ys.onLog;
        nextYs.onStderr = this.ys.onStderr;
        this.ys.stop('restarting');
        this.ys = nextYs;
        this.hasState = false;
        this.kept = [];
        this.loadedFiles = null;
        this.fileDefs = null;
        this.initShape = null;
        keepState = false;
      }
    }

    // The prelude loads first, as its own program, through the compiled
    // Clojure cache (web/codecache.js); then the plugins line, the game's
    // files and the driver. The editor's own code is cached too.
    const prelude = `!ys-0\n${this.prelude.replace(/\n?$/, '\n')}=>: nil\n`;
    this.langSet = false;   // the prelude's engine-lang starts empty again
    const p = await evalCached(this.ys, 'prelude', prelude, new URL('prelude.clj', this.srcUrl));
    const pre = pluginsLine(files);
    const first = 1 + pre.replace(/\n$/, '').split('\n').length;
    const { body, map } = joinSources(first, files);
    const src = `!ys-0\n${pre}${body}${this.driver}\n=>: nil\n`;
    const r = p.error ? { error: `prelude: ${p.error}` }
      : this.edit ? await evalCached(this.ys, 'editor', src) : await this.ys.eval(src);
    this.stats.loadMs = performance.now() - t0;
    if (r.error) {
      this.error = fixLines(r.error, map);
      this.loadFailed = true;   // a restart keeps this error (web/host.js)
      this.render();
      return false;
    }
    this.error = this.sceneError ?? null;
    this.loadFailed = false;
    this.sourceMap = map;   // names the file of an error during a tick
    // The debugger's breakpoints follow the files to their new lines.
    if (this.ys.debugPaused && (await this.ys.debugState()).data?.on) {
      await this.ys.debug({ places: map.map((m) => ['ys', m.name, m.start, m.len, m.header]) });
    }
    this.reported = new Set();   // draw problems: report again after an edit
    if (this.ys?.kind === 'ysc' && this.ys?.inspectDefs) {
      this.loadedFiles = new Map(files.map((f) => [f.name, f.text]));
      this.fileDefs = new Map();
      this.initShape = null;
      for (const f of files) {
        const info = await this.ys.inspectDefs(f.text);
        if (!info.error && info.data) {
          if (info.data.initShape != null) this.initShape = info.data.initShape;
          this.fileDefs.set(f.name, info.data);
        }
      }
    }
    // ysc only: libys keeps no init shape, and its reloads only redraw.
    const mergeInit = this.initShape != null && JSON.stringify(this.initShape) !== oldInit;
    return await this.finishLoad({ keepState, mergeInit });
  }

  // After a load: start the game, or with a kept state render it with the new
  // view(); when init changed, first add the keys a fresh init(env) has that
  // the state lacks (driver.ys engine-merge-init).
  async keepOrStart(keepState, mergeInit) {
    if (!(keepState && this.hasState)) return this.startNow();
    if (mergeInit) return this.step('engine-merge-init', [this.initEnv()], 'init');
    return this.step('engine-redraw', [], 'view');
  }

  /** For checkRequires: why this page lacks each capability in `need`
   *  (a sync lookup, after probing what has to be loaded to know). A hosted
   *  game draws with its host's renderer (`hostRenderer`, set by web/host.js),
   *  so it checks that one; a headless game with no host (tests) checks none. */
  async missingCapabilities(need) {
    const why = {};
    const wants = (n) => Array.isArray(need) && need.includes(n);
    if (!this.headless || this.hostRenderer !== undefined) {
      const r = this.headless ? this.hostRenderer : this.renderer;
      // The wgpu renderer has shaders and 3D on WebGPU and WebGL2 alike.
      if (r?.backend === 'Gl') why.webgpu = 'drawing with WebGL2';
    }
    if (wants('physics')) {
      try { await loadPhysics(); } catch { why.physics = 'web/physics is not built'; }
    }
    if (typeof navigator !== 'undefined') {
      if (wants('gamepad') && !navigator.getGamepads) why.gamepad = 'no Gamepad API';
      if (wants('clipboard') && !navigator.clipboard) why.clipboard = 'no clipboard API (it needs https)';
    }
    if (wants('audio') && !globalThis.AudioContext) why.audio = 'no Web Audio';
    return (n) => why[n] ?? null;
  }

  async finishLoad({ keepState, mergeInit = false }) {
    const cfg = await this.ys.eval('=>: (if (resolve (quote config)) (config) {})');
    const need = cfg.error ? null : checkEngine(cfg.data?.engine);
    if (cfg.error) this.error = `config(): ${cfg.error}`;
    else if (need?.error) this.error = `config(): ${need.error}`;
    if (need?.warning) this.log(`warning: ${need.warning}`);
    if (!this.error) {
      const req = checkRequires(cfg.data?.requires, await this.missingCapabilities(cfg.data?.requires));
      if (req) this.error = `config(): ${req.error}`;
    }
    if (!cfg.error) {
      this.config = { ...this.config, ...cfg.data };
      this.hasConfig = true;
      this.configRate = this.config['tick-rate'];
      // A tick-rate effect outlasts a reload, as on the desktop.
      if (this.rateOverride != null) this.config['tick-rate'] = this.rateOverride;
    }
    const sh = await this.ys.eval('=>: deref(engine-shaders)');
    this.shaders = sh.data ?? {};
    this.sentShaders = null;
    if (!this.error) await this.refreshParticles();
    if (this.headless) {
      // A hosted game: its host's renderer draws it (see web/host.js).
      if (!this.error) await this.loadFonts();
      if (!this.error) await this.applyLang();
      if (!this.error) await this.keepOrStart(keepState, mergeInit);
      return !this.error;
    }
    // The page's game sets the memory limit (`memory-limit` MB in its config);
    // its hosted games share it.
    if (!cfg.error) {
      const mb = this.config['memory-limit'];
      if (mb != null && !(Number.isInteger(mb) && mb > 0)) this.log(`config: memory-limit wants a whole number of MB, more than 0: ${JSON.stringify(mb)}`);
      await this.ys.setMemoryLimit?.(mb);
    }
    // A hosted game's shaders reach the renderer through its host's (hosts.shaders).
    this.syncShaders();
    if (!this.error) await this.loadFonts();
    if (!this.error) await this.applyLang();
    this.renderer?.setScaling(String(this.config.scale ?? 'fit'));
    const filter = this.config.filter;
    if (filter != null && filter !== 'nearest' && filter !== 'linear') this.log(`config: unknown filter ${JSON.stringify(filter)} (use nearest or linear)`);
    this.renderer?.setFilter?.(String(filter ?? 'nearest'));
    if (this.nativeRes) this.layout();   // the drawing buffer follows the CSS size
    else {
      this.canvas.width = this.logical().width;
      this.canvas.height = this.logical().height;
    }
    if (!this.error) await this.keepOrStart(keepState, mergeInit);
    this.render();
    return !this.error;
  }

  start(seed) { return this.exclusive(() => this.startNow(seed)); }

  // What init(env) sees.
  initEnv(seed = this.seed ?? 1) {
    const env = {
      seed: seed % 2147483648, engine: ENGINE_VERSION, width: this.config.width, height: this.config.height,
      // Online, every machine starts with no save slots, so init sees the same env.
      saves: this.net || this.headless ? {} : this.saves(), data: this.data,
      scenes: { ...this.scenes.scenes, ...this.sceneOverrides?.scenes },
      prefabs: { ...this.scenes.prefabs, ...this.sceneOverrides?.prefabs },
      animations: { ...this.scenes.animations, ...this.sceneOverrides?.animations },
      tilesets: { ...this.scenes.tilesets, ...this.sceneOverrides?.tilesets },
      particles: { ...this.scenes.particles, ...this.sceneOverrides?.particles },
      vfx: { ...this.scenes.vfx, ...this.sceneOverrides?.vfx },
      input: this.sceneOverrides?.input ?? this.scenes.input ?? {},
    };
    if (this.net) env.net = net.netEnv(this.net.lock.me, this.net.lock.players, this.net.start);
    if (this.lobbyEnv) env.lobby = this.lobbyEnv;
    if (this.edit) env.edit = this.edit;
    return env;
  }

  async startNow(seed = this.seed ?? 1) {
    this.tick = 0;
    const env = this.initEnv(seed);
    this.physics?.reset();
    this.physicsFx = [];
    this.picks = [];
    if (this.rateOverride != null) {
      this.rateOverride = null;
      this.config['tick-rate'] = this.configRate;
    }
    this.fsRequests = [];
    this.fsEvents = {};
    this.watches.clear();
    this.http.reset();
    this.audio.stopVoices(); // a restart stops the game's voices
    this.particleEdits = {};
    await this.refreshParticles();
    await this.step('engine-start', [env], 'init');
    this.render();
  }

  /** The current state, fetched from the runtime (a JSON round trip). */
  async getState() {
    if (!this.hasState) return null;
    const r = await this.ys.call('engine-get-state');
    return r.error ? null : r.data;
  }

  /** Parts of the state, {name: path} -> {name: value} (engine-get-paths). */
  async getStatePaths(paths) {
    if (!this.hasState) return null;
    const r = await this.ys.call('engine-get-paths', paths);
    return r.error ? null : r.data;
  }

  /** Call a driver function (see src/driver.ys) and take the view and fx. */
  async step(fn, args, what) {
    const t0 = performance.now();
    // On ysc with the wgpu renderer the view comes packed, and the renderer
    // reads the bytes as they are. Hosted games' viewports read the view in
    // JS, where the browser's own JSON.parse is quicker than unpacking it.
    const packed = this.ys.callView && this.renderer && !this.hosts.used;
    const r = packed ? await this.ys.callView(fn, ...args) : await this.ys.call(fn, ...args);
    this.stats.lastMs = performance.now() - t0;
    this.take(r, what);
    await this.applyPhysics();
    await this.applyLocaleFx();
  }

  /** Apply the physics effects the last step returned, as src/game.rs does. */
  async applyPhysics() {
    if (!this.physicsFx.length) return;
    const fx = this.physicsFx;
    this.physicsFx = [];
    try {
      this.physics ??= await newPhysicsWorld();
    } catch (e) {
      this.error = `physics: ${e.message}`;
      return;
    }
    for (const p of this.physics.apply(JSON.stringify(fx))) this.log(p);
  }

  /** The view's draw commands. On ysc the view arrives packed
   *  (`viewBytes`) and becomes JS values only when something reads it here
   *  (viewports, hosted games); the wgpu renderer reads the bytes. The
   *  engine's module unpacks it (src/packed.rs): a packed view only comes
   *  with the renderer, so the module is loaded. */
  get view() {
    this._view ??= this.packed?.length ? JSON.parse(loadedEngine().unpackView(this.packed)) : [];
    return this._view;
  }

  set view(v) {
    this._view = v;
    this.packed = null;
  }

  set viewBytes(bytes) {
    this.packed = bytes;
    this._view = undefined;
  }

  /** Take the {view, fx} a driver step returned. */
  take(r, what) {
    if (r.error) {
      // ysc names the line of each function an error passed through, as a
      // line of the loaded source: name the game file and its own line.
      this.error = `${what}(): ${fixSites(r.error, this.sourceMap)}`;
      return;
    }
    const d = r.data || {};
    this.hasState = true;
    if (r.viewBytes) {
      this.viewBytes = r.viewBytes;
    } else {
      this.view = Array.isArray(d.view) ? d.view : d.view == null ? [] : [d.view];
    }
    for (const fx of d.fx || []) {
      if (typeof fx.physics === 'string') this.physicsFx.push(fx);
      else if (isLocaleEffect(fx)) this.localeFx.push(fx);
      // Picks from update are answered in the next input (as on the desktop,
      // not from init).
      else if ('pick' in fx && !('sound' in fx)) { if (what === 'update') this.picks.push(fx); }
      // fs requests, from init too, are answered in the next input.
      else if (typeof fx.fs === 'string') this.fsRequests.push(fx);
      // http requests go out now; an input after the answer came brings it.
      else if (isHttpEffect(fx)) this.httpEffect(fx);
      else if ('game' in fx) { if (!this.headless) this.gameFx.push(fx); }
      else this.effect(fx);
    }
  }

  /** Send an http effect (http.js). Online games and hosted games drop
   *  them, as on the desktop: every machine would get its own answer. */
  httpEffect(fx) {
    if (this.net) { this.log('[http] requests are off in online games: 1 dropped'); return; }
    if (this.headless) return;
    this.http.request(fx, httpList(this.config.http), (m) => this.log(m));
  }

  effect(fx) {
    if ('log' in fx) this.log(String(fx.log));
    // Catching up plays no one-shots from the past; voices still follow.
    if ('sound' in fx && !(this.quiet && isOneShot(fx)) && !this.muted) this.audio.sound(fx);
    if ('sound-stop' in fx) this.audio.stop(fx);
    if ('music' in fx && !this.muted) this.audio.music(fx);
    if (isVolumeEffect(fx)) this.audio.volume(fx);
    if ('tick-rate' in fx) {
      const n = fx['tick-rate'];
      if (Number.isInteger(n) && n >= 0 && n <= 1000) this.config['tick-rate'] = this.rateOverride = n;
      else this.log(`tick-rate wants a whole number from 0 to 1000: ${JSON.stringify(fx)}`);
    }
    // A hosted game can't retitle, save to, quit or fullscreen its host's
    // page, or change its clipboard or cursor.
    if (this.headless) return;
    if ('title' in fx) document.title = fx.title;
    if ('save' in fx || '_save' in fx) this.save(fx);
    if ('quit' in fx) { this.running = false; this.log('quit'); }
    if ('ask-close' in fx) this.askClose(fx['ask-close'] === true);
    if ('fullscreen' in fx) this.setFullscreen(fx.fullscreen);
    if ('lobby' in fx) this.lobbyEffect(fx);
    if ('copy' in fx) {
      const t = typeof fx.copy === 'string' ? fx.copy : JSON.stringify(fx.copy);
      navigator.clipboard?.writeText(t).catch((e) => this.log(`copy: ${e.message}`));
    }
    if ('cursor' in fx) this.setCursor(fx);
    if ('content-scale' in fx) this.setContentScale(fx['content-scale']);
    // Like sounds, no rumbles from the past while catching up.
    if ('rumble' in fx && !this.quiet) this.rumble(fx);
  }

  /** The `content-scale` effect: a resizable game's zoom, 0.5 to 4. Its
   *  logical size becomes the room over this, and the canvas is scaled up. */
  setContentScale(k) {
    if (typeof k !== 'number' || !(k >= 0.5 && k <= 4)) {
      this.log(`content-scale wants a number from 0.5 to 4, not ${JSON.stringify(k)}`);
      return;
    }
    if (k === (this.contentScale ?? 1)) return;
    this.contentScale = k;
    this.layout();
  }

  /** The `cursor` effect: a CSS cursor, or `lock`, which hides the pointer
   *  and locks it to the canvas. Browsers lock it only right after a click
   *  or key press, so when it can't lock now the next click on the canvas
   *  locks it; Escape lets it go (the browser's own rule) until the next click. */
  setCursor(fx) {
    if (fx.cursor === 'lock') {
      this.wantLock = true;
      this.canvas.style.cursor = 'none';
      this.requestLock();
      return;
    }
    if (this.wantLock) {
      this.wantLock = false;
      if (document.pointerLockElement === this.canvas) document.exitPointerLock();
    }
    const css = cursorCss(fx.cursor, (name) => new URL(`assets/${name}.png`, this.gameUrl).href);
    if (css) this.canvas.style.cursor = css;
    else this.log(`unknown cursor ${JSON.stringify(fx.cursor)} (use none, lock, ${[...CURSORS].join(' ')}, or {"image" name "hot" [x y]})`);
  }

  requestLock() {
    if (!this.wantLock || this.locked || !this.canvas.requestPointerLock) return;
    try {
      // A promise in current browsers; a refusal without a click is expected.
      this.canvas.requestPointerLock()?.catch?.(() => {});
    } catch { /* older browsers throw instead */ }
  }

  /** The `rumble` effect: the Gamepad API's dual-rumble on one pad (by its
   *  id, input.pads[i].id) or on "all". Pads without it do nothing. */
  rumble(fx) {
    const r = parseRumble(fx);
    if (!r) { this.log(`rumble wants a pad id or "all", and numbers: ${JSON.stringify(fx)}`); return; }
    for (const gp of navigator.getGamepads?.() ?? []) {
      if (!gp || (r.pad !== 'all' && gp.index !== r.pad)) continue;
      const act = gp.vibrationActuator;
      if (!act?.playEffect) continue;
      const on = r.secs > 0 && (r.strong > 0 || r.weak > 0);
      // A new effect replaces the one playing; reset() stops it.
      const p = on
        ? act.playEffect('dual-rumble', { duration: r.secs * 1000, strongMagnitude: r.strong, weakMagnitude: r.weak })
        : act.reset?.();
      p?.catch?.(() => {});
    }
  }

  /** The `ask-close` effect: while there is unsaved work, leaving or
   *  reloading the page shows the browser's "leave site?" prompt. (A page
   *  can't ask the game, so input.close never comes in the browser.) */
  askClose(on) {
    if (!this.onBeforeUnload) {
      this.onBeforeUnload = (e) => {
        if (!this.unsaved || this.error) return;
        e.preventDefault();
        e.returnValue = '';
      };
      addEventListener('beforeunload', this.onBeforeUnload);
    }
    this.unsaved = on;
  }

  /** Fullscreen the page (true, false, or anything else to toggle). Browsers
   *  only allow entering it right after a key press or click. */
  setFullscreen(on) {
    const active = !!document.fullscreenElement;
    const want = typeof on === 'boolean' ? on : !active;
    if (want && !active) {
      document.documentElement.requestFullscreen?.().catch((e) => this.log(`fullscreen: ${e.message}`));
    } else if (!want && active) {
      document.exitFullscreen?.();
    }
  }

  /** The game's own size: config width x height, or the screen size a
   *  resizable game was given. */
  logical() {
    return this.config.resizable && this.screen ? this.screen
      : { width: this.config.width, height: this.config.height };
  }

  /** Size the canvas for `aw` x `ah` CSS pixels of room, following config
   *  `scale` (fit, integer or stretch) and `resizable`. With no arguments it
   *  lays out again in the room it was last given.
   *
   *  The wgpu renderer draws into a buffer of the canvas's size in device
   *  pixels, as the desktop engine draws into its window, so text, CRT
   *  scanlines and shapes stay sharp at any zoom (nativeRes). With ?res=game
   *  (or software rendering) it draws at the game's size and lets the
   *  browser scale it up. */
  layout(aw = this.room?.[0], ah = this.room?.[1]) {
    if (aw === undefined) return;
    this.room = [aw, ah];
    const cfg = this.config;
    const mode = cfg.scale === 'pixel' || cfg.scale === 'pixel-perfect' ? 'integer' : cfg.scale;
    aw = Math.max(1, Math.floor(aw)); ah = Math.max(1, Math.floor(ah));
    if (cfg.resizable) {
      // content-scale zooms a resizable game (not in integer mode, as on the desktop).
      const k = mode === 'integer' ? Math.max(1, Math.floor(Math.min(aw / cfg.width, ah / cfg.height))) : this.contentScale ?? 1;
      const w = Math.max(1, Math.floor(aw / k)), h = Math.max(1, Math.floor(ah / k));
      if (!this.screen || this.screen.width !== w || this.screen.height !== h) {
        this.screen = { width: w, height: h };
        this.resized = true;
      }
      if (!this.nativeRes && (this.canvas.width !== w || this.canvas.height !== h)) {
        this.canvas.width = w; this.canvas.height = h;
        this.render();
      }
    }
    const { width: lw, height: lh } = this.logical();
    if (this.nativeRes) return this.layoutDevice(aw, ah, lw, lh, mode);
    let sw = aw / lw, sh = ah / lh;
    if (mode !== 'stretch') {
      sw = sh = Math.min(sw, sh);
      if (mode === 'integer' && sw >= 1) sw = sh = Math.floor(sw);
    }
    this.canvas.style.width = `${Math.max(1, Math.floor(lw * sw))}px`;
    this.canvas.style.height = `${Math.max(1, Math.floor(lh * sh))}px`;
  }

  /** layout() for the wgpu renderer: size the drawing buffer in device
   *  pixels. Integer zoom is a whole number of device pixels per game pixel,
   *  as on the desktop, so pixel art stays crisp on a 1.5x display too. */
  layoutDevice(aw, ah, lw, lh, mode) {
    const dpr = globalThis.devicePixelRatio || 1;
    const dw = Math.max(1, Math.floor(aw * dpr)), dh = Math.max(1, Math.floor(ah * dpr));
    let w = dw, h = dh;
    if (mode !== 'stretch') {
      let k = Math.min(dw / lw, dh / lh);
      if (mode === 'integer' && k >= 1) k = Math.floor(k);
      w = Math.max(1, Math.round(lw * k)); h = Math.max(1, Math.round(lh * k));
    }
    this.canvas.style.width = `${w / dpr}px`;
    this.canvas.style.height = `${h / dpr}px`;
    if (this.canvas.width !== w || this.canvas.height !== h) {
      this.canvas.width = w; this.canvas.height = h;
      this.render();
    }
  }

  /** Read the gamepads (the browser has no gamepad events for buttons). */
  pollPads() {
    const seen = new Set();
    for (const gp of navigator.getGamepads?.() ?? []) {
      if (!gp || !gp.connected) continue;
      seen.add(gp.index);
      let p = this.pads.get(gp.index);
      if (!p) {
        p = { name: gp.id, held: new Set(), pressed: new Set(), released: new Set(), axes: [0, 0, 0, 0, 0, 0] };
        this.pads.set(gp.index, p);
        this.log(`gamepad ${gp.index}: ${gp.id}`);
      }
      const before = new Set([...p.held, ...stickKeys(p.axes)]);
      p.held = new Set(PAD_BUTTONS.filter((_, i) => gp.buttons[i]?.pressed));
      p.axes = [gp.axes[0] ?? 0, gp.axes[1] ?? 0, gp.axes[2] ?? 0, gp.axes[3] ?? 0,
        gp.buttons[6]?.value ?? 0, gp.buttons[7]?.value ?? 0].map((v) => Math.max(-1, Math.min(1, v)));
      const after = new Set([...p.held, ...stickKeys(p.axes)]);
      for (const k of after) if (!before.has(k)) p.pressed.add(k);
      for (const k of before) if (!after.has(k)) p.released.add(k);
      if (p.pressed.size) this.audio.unlock();
    }
    for (const i of [...this.pads.keys()]) if (!seen.has(i)) this.pads.delete(i);
  }

  /** Something a turn-based game (tick-rate 0) updates on. */
  hasEdge() {
    return this.latched || Object.keys(this.pressed).length > 0 || Object.keys(this.repeated).length > 0 ||
      this.typed !== '' || this.pasted !== '' || this.resized || [...this.pads.values()].some((p) => p.pressed.size) ||
      [...this.touches.values()].some((t) => t.pressed || t.released);
  }

  /** hasEdge, plus with config `wake: [mouse-move]` the mouse moving or a
   *  mouse button let go (as Input::wakes in src/input.rs). */
  wakes() {
    const mouseMove = Array.isArray(this.config.wake) && this.config.wake.includes('mouse-move');
    return this.hasEdge() ||
      (mouseMove && (this.moved || Object.keys(this.released).some((k) => k.startsWith('mouse-'))));
  }

  /** The input map for update(); the same shape as src/input.rs. */
  takeInput(dt) {
    this.pollPads();
    const keys = { ...this.held }, pressed = { ...this.pressed }, released = { ...this.released };
    const pads = [...this.pads.entries()].sort((a, b) => a[0] - b[0]).map(([id, p]) => {
      for (const k of [...p.held, ...stickKeys(p.axes)]) keys[`pad-${k}`] = true;
      for (const k of p.pressed) pressed[`pad-${k}`] = true;
      for (const k of p.released) released[`pad-${k}`] = true;
      return {
        id, name: p.name,
        buttons: trueMap([...p.held, ...stickKeys(p.axes)]),
        pressed: trueMap(p.pressed), released: trueMap(p.released),
        axes: Object.fromEntries(PAD_AXES.map((k, i) => [k, Math.round(p.axes[i] * 1000) / 1000])),
      };
    });
    const input = {
      dt, tick: this.tick, keys, pressed, released, repeated: this.repeated,
      mouse: {
        x: this.mouse.x, y: this.mouse.y,
        down: !!this.held['mouse-left'], pressed: !!this.pressed['mouse-left'],
        released: !!this.released['mouse-left'], wheel: this.wheelY, 'wheel-x': this.wheelX,
        clicks: this.clicks, dx: this.mouseDx, dy: this.mouseDy, locked: this.locked,
      },
      text: this.typed, pads,
      touches: [...this.touches.entries()].sort((a, b) => a[0] - b[0])
        .map(([id, t]) => ({ id, x: t.x, y: t.y, pressed: t.pressed, released: t.released })),
    };
    if (this.config.resizable && this.screen) input.screen = { ...this.screen };
    if (this.pasted) input.paste = this.pasted;
    this.pressed = {}; this.released = {}; this.repeated = {}; this.typed = '';
    this.pasted = ''; this.clicks = 0; this.moved = false;
    this.wheelX = 0; this.wheelY = 0; this.mouseDx = 0; this.mouseDy = 0;
    for (const p of this.pads.values()) { p.pressed.clear(); p.released.clear(); }
    for (const [id, t] of this.touches) {
      if (t.released) this.touches.delete(id);
      else t.pressed = false;
    }
    this.resized = false;
    // The events held back for this update come now, up to the next one
    // that has to wait again.
    const later = this.later;
    this.later = [];
    this.latched = later.length > 0;
    for (const [apply, key] of later) this.edge(apply, key);
    return input;
  }

  /**
   * Carry out a key or button event now, or hold it back for the next
   * input when it lets go of `key` before an update saw the press: a click
   * or tap quicker than an update then still gives the game one update
   * with the button down and the next with it released, as a slower one
   * does (a game that waits for the press to land, such as the editor's
   * pick, would miss it otherwise). Several quick presses of a key land in
   * as many updates instead of one. Events after a held one wait too, so
   * the order stays. A long backlog (nothing updating, e.g. paused) is
   * carried out at once, as before.
   */
  edge(apply, key) {
    if (this.later.length >= 64) {
      for (const [f] of this.later) f();
      this.later = [];
    }
    if (this.later.length || (key && this.pressed[key])) this.later.push([apply, key]);
    else apply();
  }

  /** Answer the last update's pick effects as input.picks: which draw ids
   *  are under each point, topmost first, by the desktop's code
   *  (src/draw.rs) in the wgpu renderer. */
  answerPicks(input) {
    if (!this.picks.length) return;
    const picks = this.picks;
    this.picks = [];
    // Answered by the renderer (src/draw.rs answer_picks), as on the
    // desktop; picks through a viewport ask the hosted game's view.
    // Without a renderer (a headless game) nothing is drawn, so nothing is hit.
    input.picks = {};
    if (!this.renderer) return;
    const { width, height } = this.logical();
    if (this.hosts.used) this.hosts.syncRenderer(this.renderer);
    try {
      input.picks = JSON.parse(this.packed
        ? this.renderer.pickPacked(this.packed, width, height, JSON.stringify(picks))
        : this.renderer.pick(JSON.stringify(this.view), width, height, JSON.stringify(picks)));
    } catch (e) {
      this.log(`pick: ${e.message ?? e}`);
    }
  }

  /** Where fs effects work: the folder given to the constructor or to
   *  useFolder, else the game's folder through serve.py, else the game's
   *  files in memory. */
  async getFolder() {
    if (!this.folder) {
      this.folder = await ServerFolder.probe(this.gameUrl);
      if (!this.folder) {
        this.folder = new MemoryFolder(this.memoryFiles());
        this.log('fs: files are kept in memory here (game.folder.download() saves what was written)');
      }
    }
    // fs "code" requests (the editor's Code tool) are worked out by ysc,
    // with this page's prelude.
    this.folder.codeIntel ??= (r, files) =>
      codeRequest(r, files, this.prelude ?? '', this.ys?.kind === 'ysc' ? this.ys.wasmUrl : undefined);
    if (this.folder.user === undefined) this.folder.user = await this.userFolder(this.folder);
    return this.folder;
  }

  /** Where user:// paths are (src/files.rs Files::user): the game's user/
   *  folder through serve.py, like `gay-engine run`; else the page's
   *  private storage (OPFS), under gay-engine/<game>/user, which stays
   *  across visits like the save slots; else memory. The editor game has
   *  none; a hosted game without serve.py keeps them in memory, like its
   *  saves. */
  async userFolder(folder) {
    if (this.edit) return null;
    if (folder.kind === 'server') return new ServerFolder(new URL('user/', folder.base));
    if (!this.headless) {
      try {
        // Safari before 26 has OPFS without createWritable on the page.
        if (!globalThis.FileSystemFileHandle?.prototype?.createWritable) throw new Error('no createWritable');
        let d = await navigator.storage.getDirectory();
        for (const p of ['gay-engine', this.name, 'user']) d = await d.getDirectoryHandle(p, { create: true });
        navigator.storage.persist?.().catch(() => {});
        return new HandleFolder(d);
      } catch (e) {
        this.log(`fs: user:// files are kept in memory here (${e.message ?? e})`);
      }
    }
    return new MemoryFolder();
  }

  /** fs effects work in this folder from now on (see fs.js). */
  useFolder(folder) { this.folder = folder; }  // getFolder gives it a user:// folder

  /** The game's files as the page has them, for an in-memory folder. */
  memoryFiles() {
    const files = {};
    for (const { name, text } of this.sources ?? []) files[name] = text;
    if (this.sourceText != null) files['main.ys'] = this.sourceText;
    for (const [name, d] of Object.entries(this.data ?? {})) files[`data/${name}.json`] = toJson(d);
    for (const kind of SCENE_KINDS) {
      for (const [name, d] of Object.entries(this.scenes[kind] ?? {})) {
        files[`${kind}/${name}.yaml`] = this.sceneTexts?.[kind]?.[name] ?? toYaml(d);
      }
    }
    for (const [name, d] of Object.entries(this.scenes.lang ?? {})) {
      files[`lang/${name}.yaml`] = this.sceneTexts?.lang?.[name] ?? toYaml(d);
    }
    if (typeof this.sceneTexts?.input === 'string') files['input.yaml'] = this.sceneTexts.input;
    else if (Object.keys(this.scenes.input ?? {}).length) files['input.yaml'] = toYaml(this.scenes.input);
    return files;
  }

  /** Answer the last update's fs requests as input.fs. The update waits
   *  for them, so the answer comes with the very next input, as on the
   *  desktop. */
  async answerFs(input) {
    const events = this.fsEvents;
    if (!this.fsRequests.length && !Object.keys(events).length) return;
    const reqs = this.fsRequests;
    this.fsRequests = [];
    this.fsEvents = {};
    try {
      input.fs = await (await this.getFolder()).answer(reqs, this.watches);
    } catch (e) {
      input.fs = Object.fromEntries(reqs.map((r) => [r.id == null ? 'fs' : String(r.id), { error: `fs: ${e.message ?? e}` }]));
    }
    // A change wins over the watch's own "ok" in the same input.
    Object.assign(input.fs, events);
    // Code written (the editor's Code tool): hosted games hot reload, as a
    // hosted game on the desktop notices its files changing.
    const code = reqs.some((r) => r.fs === 'write' && /\.ys$/.test(String(r.path))
      && !input.fs?.[r.id == null ? 'fs' : String(r.id)]?.error);
    if (code && this.hosts.used) this.hosts.sourcesChanged();
    // An asset written (the editor sliced a sheet): the renderer loads
    // sprites and atlases again, as the desktop's renderer forgets them.
    const assets = reqs.some((r) => ['write', 'rename', 'delete'].includes(r.fs)
      && [r.path, r.to].some((p) => typeof p === 'string' && p.startsWith('assets/'))
      && !input.fs?.[r.id == null ? 'fs' : String(r.id)]?.error);
    if (assets) this.assetsChanged();
  }

  /** Forget the renderer's loaded assets (this game's and its hosted
   *  games'), so changed files are fetched again. */
  assetsChanged() {
    this.fetching = new Set();
    this.renderer?.clearAssets();
  }

  /** Look at the watched files (about once a second): changes wait for
   *  the next input, and wake a turn-based game. Code changed from outside
   *  hot reloads hosted games too. */
  async pollWatches() {
    const now = performance.now();
    if (!this.watches.size || now - this.lastWatchPoll < 1000) return;
    this.lastWatchPoll = now;
    let events = null;
    try {
      events = await this.watches.poll(await this.getFolder());
    } catch (e) {
      this.log(`fs: watch: ${e.message ?? e}`);
    }
    if (!events) return;
    Object.assign(this.fsEvents, events);
    const code = Object.values(events).some((ev) => ev.changed.some((p) => /\.ys$/.test(p)));
    if (code && this.hosts.used) this.hosts.sourcesChanged();
  }

  async update(dt) {
    if (this.error || !this.hasState || this.ys.debugPaused?.()) return;
    const input = this.takeInput(dt);
    const places = await this.hostBefore(input);
    this.answerPicks(input);
    await this.answerFs(input);
    this.http.answer(input);
    if (this.lobby) input.lobby = this.lastLobby = this.lobby.snapshot();
    // Physics steps first, and update sees the result (see src/physics/mod.rs).
    const report = this.physics?.tick(dt);
    if (report) input.physics = JSON.parse(report);
    await this.step('engine-tick', [input], 'update');
    if (!this.error) this.tick++;
    await this.hostAfter(input, dt, places);
  }

  /** Before an update (main.rs host_before): carry out init's game
   *  effects, put input.games in the input, and say where the view on
   *  screen shows each hosted game. */
  async hostBefore(input) {
    if (this.gameFx.length && !this.net) {
      const fx = this.gameFx;
      this.gameFx = [];
      for (const e of fx) await this.hosts.effect(e);
    }
    if (!this.hosts.used) return [];
    input.games ??= this.hosts.status();
    return viewports(this.view, this.hosts.shapes());
  }

  /** After it: its game effects, then the playing games advance by dt. */
  async hostAfter(input, dt, places) {
    const fx = this.gameFx;
    this.gameFx = [];
    if (fx.length && this.net) { this.log('[host] online games can\'t host games'); return; }
    for (const e of fx) await this.hosts.effect(e);
    if (!this.hosts.used) return;
    await this.hosts.advance(input, dt, places, (id, picks) => this.pickHosted(id, picks));
    if (this.renderer) this.syncShaders();
  }

  /** One update of a hosted game, on the input its host routed to it
   *  (web/host.js; Game.update takes the page's input instead). */
  async hostedUpdate(input) {
    if (this.error || !this.hasState || this.ys.debugPaused?.()) return;
    await this.noteParticleEdit(input['scene-edit']);
    const report = this.physics?.tick(input.dt);
    if (report) input.physics = JSON.parse(report);
    await this.step('engine-tick', [input], 'update');
    if (!this.error) this.tick++;
  }

  /** ysc's debugger (crates/ysc-host/src/debug.rs): turn it on, change it
   *  or off with cfg ({on, breakpoints, "break-next"}), then step ("into",
   *  "over", "out", "back", "continue", "pause") and ask for a value
   *  ({name, path}); answers {state, value}. Game::debug in src/game.rs. */
  async debugRequest({ step, value, ...cfg } = {}) {
    if (!this.ys.debug) return { state: { on: false, paused: false, problem: 'the debugger needs the ysc runtime' } };
    const places = (this.sourceMap ?? []).map((m) => ['ys', m.name, m.start, m.len, m.header]);
    let st = await this.ys.debugState();
    if (Object.keys(cfg).length || !st.data?.on) st = await this.ys.debug({ ...cfg, places });
    if (step) st = await this.ys.debugStep(step);
    const out = { state: st.data ?? { on: false, paused: false, problem: st.error } };
    if (value) {
      const v = await this.ys.debugValue(value.name ?? '', value.path ?? []);
      out.value = { name: value.name ?? '', path: value.path ?? [], value: v.data ?? null };
    }
    return out;
  }

  /** ysc's profiler: {on} turns it on or off, {take} answers the rows
   *  (places in the runtime's files, as ysc-host gives them). */
  async profileRequest({ on, take } = {}) {
    if (!this.ys.profile) return { problem: 'the profiler needs the ysc runtime' };
    let rows;
    if (take) rows = (await this.ys.profileTake()).data ?? [];
    if (typeof on === 'boolean') await this.ys.profile(on);
    return { rows: rows?.map((r) => this.profilePlace(r)) };
  }

  /** A profile row with its place in the game's files (src/profiler.rs). */
  profilePlace(r) {
    if (r.file === 'ys') {
      const m = mapSourceLine(r.line, this.sourceMap);
      return m ? { ...r, file: m.name, line: m.line } : { ...r, file: 'engine', line: 0 };
    }
    return r.file === 'prelude' ? r : { ...r, file: 'engine', line: 0 };
  }

  /** Hand particles/ (with overrides and live edits, and the frame clips
   *  in animations/) to the prelude's particle-registry, when they changed
   *  (src/game.rs refresh_particles). */
  async refreshParticles() {
    const from = {};
    for (const kind of ['particles', 'animations', 'vfx']) {
      const files = { ...this.scenes[kind], ...this.sceneOverrides?.[kind] };
      for (const [k, v] of Object.entries(this.particleEdits[kind] ?? {})) {
        if (v == null) delete files[k]; else files[k] = v;
      }
      from[kind] = files;
    }
    const json = JSON.stringify(from);
    if (json === this.particlesFrom) return;
    this.particlesFrom = json;
    let systems = {};
    if (Object.keys(from.particles).length || Object.keys(from.vfx).length) {
      const r = await this.ys.eval(`!ys-0\nengine-particles-in =:: ${json}\n=>: engine-particle-files(engine-particles-in)\n`);
      if (r.error) {
        for (const k of Object.keys(from.particles)) systems[k] = { error: `particle-registry: ${r.error}` };
      } else {
        systems = r.data?.systems ?? {};
        // Warnings (unknown keys, which the files ignore) go to the console, once per change.
        const say = (dir, name, w) => console.warn(`warning: ${dir}/${name}.yaml: ${String(w).replace(/^warning: /, '')}`);
        for (const [name, ws] of Object.entries(r.data?.['vfx-warnings'] ?? {})) for (const w of ws) say('vfx', name, w);
        for (const [name, sys] of Object.entries(systems)) {
          for (const w of sys?.warnings ?? []) say('particles', name, w);
          if (sys) delete sys.warnings;
        }
      }
    }
    this.particles = systems;
    this.particlesVersion++;
  }

  /** Note particles/, animations/ and vfx/ files an input.scene-edit changes. */
  async noteParticleEdit(edit) {
    if (!edit) return;
    let changed = false;
    for (const kind of ['particles', 'animations', 'vfx']) {
      const m = edit[kind];
      if (m && Object.keys(m).length) {
        this.particleEdits[kind] = { ...this.particleEdits[kind], ...m };
        changed = true;
      }
    }
    if (changed) await this.refreshParticles();
  }

  /** The renderer's particle systems (this game's and its hosted games',
   *  scoped) and quality. */
  syncParticles() {
    if (!this.renderer) return;
    const all = this.hosts.used ? this.hosts.particles(this.particles) : this.particles;
    const key = this.hosts.used ? JSON.stringify(all) : this.particlesVersion;
    if (key !== this.sentParticles) this.renderer.setParticles?.(JSON.stringify(all));
    this.renderer.setVfxQuality?.(vfxQuality(this.config));
    this.sentParticles = key;
  }

  /** The renderer's shaders: this game's and its hosted games' (scoped). */
  syncShaders() {
    if (!this.renderer) return;
    const all = this.hosts.used ? this.hosts.shaders(this.shaders) : this.shaders ?? {};
    const json = JSON.stringify(all);
    if (json === this.sentShaders) return;
    this.sentShaders = json;
    for (const p of this.renderer.setShaders(json)) this.log(p);
  }

  /** A hosted game's own picks, against its view (draw::pick_hosted). */
  pickHosted(id, picks) {
    if (!this.renderer) return {};
    this.hosts.syncRenderer(this.renderer);
    try { return JSON.parse(this.renderer.pickHosted(id, JSON.stringify(picks))); } catch (e) { this.log(`pick: ${e.message ?? e}`); }
    return {};
  }

  /** Play online (see src/net.rs): join the room at the relay `url`, wait for
   *  the other players, and restart the game with the room's seed and
   *  env.net. run() then plays in lockstep. */
  async goOnline(url, { players = 2, delay = net.DEFAULT_DELAY, say = () => {} } = {}) {
    const title = this.config.title ?? 'GAY Engine';
    // A seat this browser held in the room (the tab closed or reloaded
    // mid-game) is taken back.
    const secrets = new net.Secrets(url, title);
    const joined = await net.join(url, title, players, delay, say, secrets.all());
    this.net = this.netPlay(joined, { url, secrets });
    this.seed = joined.start.seed;
    const n = this.net.lock;
    if (this.catchingUp()) this.log(`back online as player ${n.me + 1}: catching up to tick ${this.net.catchUp}`);
    else this.log(`online: player ${n.me + 1} of ${n.players}, ${n.delay} ticks of input delay`);
    await this.start(joined.start.seed);
  }

  /** The state of an online game (as src/main.rs NetPlay). */
  netPlay({ client, start, me, welcome }, { url, room = null, secrets = null }) {
    const secret = typeof welcome?.rejoin === 'string' ? welcome.rejoin : null;
    if (secret && secrets) secrets.keep(me, secret);
    return {
      client, lock: new net.Lockstep(me, start.players ?? 2, start.delay ?? net.DEFAULT_DELAY, net.NEUTRAL),
      gone: null, stalledAt: null, room, check: new net.DesyncCheck(), hashes: new net.HashBatch(), desync: null, start,
      // To come back after a drop: the room, our seat's secret, and our
      // recent inputs (to send again whatever the old connection lost).
      url, title: this.config.title ?? 'GAY Engine', secret, secrets, sent: [],
      // After rejoining: the first tick of ours the relay did not have;
      // until then the game replays the relay's log, fast and silent.
      confirmed: false,
      catchUp: welcome?.rejoined ? (welcome.resume ?? 0) : 0,
      away: new Map(), reconnect: null,
    };
  }

  /** Replaying the relay's log after rejoining. */
  catchingUp() {
    const n = this.net;
    return !!n && n.lock.next + n.lock.delay < n.catchUp;
  }

  /** The online game cannot go on: say why, and forget our seat. */
  netEnd(why) {
    const n = this.net;
    if (n.gone) return;
    n.secrets?.forget(n.lock.me);
    n.gone = why;
  }

  /** Get our seat back over a new connection (the old one dropped). */
  netReconnect() {
    const n = this.net;
    const now = performance.now();
    const since = n.reconnect?.since ?? now;
    if (now - since > 60000) { this.netEnd('lost the relay'); return; }
    if (since === now) this.log('lost the relay; reconnecting');
    n.reconnect = { since, next: now + 1000 };
    n.client.close();
    n.client = net.openClient(n.url);
    n.client.send(net.rejoinHello(n.url, n.title, n.secret, n.lock.next));
  }

  /** Back in our seat: send again the inputs the relay never got. */
  netReconnected(welcome) {
    const n = this.net;
    if (n.reconnect) this.log(`back in the room after ${((performance.now() - n.reconnect.since) / 1000).toFixed(1)} s`);
    n.reconnect = null;
    for (const [tick, input] of n.sent) if (tick >= (welcome.resume ?? 0)) n.client.send({ type: 'input', tick, input });
  }

  /** Start in the lobby of the relay at `url` (see src/net.rs Lobby): the
   *  game lists and joins rooms with `lobby` effects and sees input.lobby. */
  async openLobby(url) {
    this.lobby = new net.Lobby(url, this.config.title ?? 'GAY Engine');
    this.lobbyEnv = this.lobby.env();
    this.log(`lobby: relay ${this.lobby.shownRelay()}`);
    await this.start(this.seed);
  }

  lobbyEffect(fx) {
    if (!this.lobby) { this.log('this game has no relay: open it with ?relay=ws://HOST:PORT (or set relay in config)'); return; }
    if (this.net) {
      // Online, every machine leaves together (they ran the same update).
      if (fx.lobby === 'leave' && this.net.room) this.net.leaving = true;
      return;
    }
    this.lobby.effect(fx);
  }

  /** The room the lobby joined started: restart the game online. */
  async lobbyStarted(joined) {
    const { start, me, room } = joined;
    this.lobby.close();
    this.lobbyEnv = this.lobby.env(room);
    this.net = this.netPlay(joined, { url: net.roomUrl(this.lobby.relay, room), room });
    this.seed = start.seed;
    this.log(`room ${room} started: player ${me + 1} of ${this.net.lock.players}, ${this.net.lock.delay} ticks of input delay`);
    await this.startNow(start.seed);
  }

  /** Leave the online game and restart in the lobby, saying why. */
  async backToLobby(notice = null) {
    this.net?.client.close();
    this.net = null;
    this.lobby.notice = notice;
    this.lobbyEnv = this.lobby.env();
    this.seed = crypto.getRandomValues(new Uint32Array(1))[0] % 2147483648;
    await this.startNow(this.seed);
  }

  /** What the online game is waiting on, if anything. */
  netProblem() {
    const n = this.net;
    if (!n) return null;
    // "[net] " gives it the online heading in the GPU renderer's overlay.
    const secs = (t) => ((performance.now() - t) / 1000).toFixed(0);
    if (n.gone) return `[net] ${n.gone}`;
    if (n.desync) return `[net] ${n.desync}`;
    if (n.reconnect) return `[net] lost the relay; reconnecting (${secs(n.reconnect.since)} s)`;
    if (this.catchingUp()) return `[net] catching up: tick ${n.lock.next} of ${n.catchUp}`;
    if (n.stalledAt == null || performance.now() - n.stalledAt < 500) return null;
    const waiting = n.lock.waitingFor();
    const away = waiting.filter((p) => n.away.has(p));
    if (away.length) {
      const since = Math.min(...away.map((p) => n.away.get(p)));
      return `[net] waiting for player ${away.map((p) => p + 1).join(', ')} to come back (${secs(since)} s)`;
    }
    return `[net] waiting for player ${waiting.map((p) => p + 1).join(', ')} (${secs(n.stalledAt)} s)`;
  }

  /** One network tick, if every player's input for it is here: send ours
   *  for the tick `delay` ahead, then run this one. Returns false while waiting. */
  async netTick() {
    const n = this.net;
    for (const m of n.client.drain()) {
      if (m.type === 'input' && m.input) n.lock.receive(m.player, m.tick, m.input);
      else if (m.type === 'hash') {
        for (const [t, h] of net.hashesIn(m)) {
          const d = n.check.theirs(m.player, t, h);
          if (d) await this.desyncFound(d);
        }
      } else if (m.type === 'state') await this.theirState(m.player, m.tick, m.state);
      else if (m.type === 'away') {
        this.log(`player ${m.player + 1} dropped out; the relay holds their seat for ${m.seconds} s`);
        n.away.set(m.player, performance.now());
      } else if (m.type === 'back') {
        this.log(`player ${m.player + 1} is back`);
        n.away.delete(m.player);
      } else if (m.type === 'welcome' && m.rejoined) this.netReconnected(m);
      // A plain welcome while reconnecting: the relay no longer has our
      // game (it restarted) and seated us in a new room of the same name.
      else if (m.type === 'welcome' && n.reconnect) this.netEnd('the relay lost the room');
      else if (m.type === 'leave') this.netEnd(`player ${m.player + 1} left the game`);
      else if (m.type === 'error') this.netEnd(`relay: ${m.message}`);
    }
    if (n.catchUp && !n.confirmed && n.check.matched != null && n.check.matched + n.lock.delay >= n.catchUp) {
      n.confirmed = true;
      this.log(`caught up: the state hash matches the others' at tick ${n.check.matched}`);
    }
    // A dropped connection: try to get our seat back (now, then once a
    // second), playing on with the inputs that are here meanwhile.
    if (!n.gone && n.client.closed) {
      if (!n.secret) this.netEnd(`lost the relay: ${n.client.closed}`);
      else if (!n.reconnect || performance.now() >= n.reconnect.next) this.netReconnect();
    }
    if (this.error || !this.hasState) return false;
    // After a player leaves, the ticks whose inputs are all here still run,
    // so every machine sees the same last ticks (one of them may be
    // everybody going back to the lobby).
    if (!n.lock.ready()) {
      if (!n.gone) n.stalledAt ??= performance.now();
      else if (n.room) {
        // A game from the lobby goes back there after a moment.
        n.goneAt ??= performance.now();
        if (performance.now() - n.goneAt > 3000) await this.exclusive(() => this.backToLobby(n.gone));
      }
      return false;
    }
    n.stalledAt = null;
    const rate = this.config['tick-rate'];
    const mine = net.playerInput(this.takeInput(0));
    const tick = n.lock.local(mine);
    if (tick != null) {
      if (!n.reconnect) n.client.send({ type: 'input', tick, input: mine });
      n.sent.push([tick, mine]);
      if (n.sent.length > 600) n.sent.shift();
    }
    const catching = this.catchingUp();
    const players = n.lock.take();
    // Turn-based games update only when somebody pressed something.
    if (rate !== 0 || players.some(net.hasEdge)) {
      const dt = rate > 0 ? 1 / rate : 0;
      await this.exclusive(async () => {
        const input = { dt, players, tick: this.tick };
        // Online, picks go unanswered: each machine's view and mouse differ,
        // so an answer in the shared input would desync the players.
        this.picks = [];
        if (this.fsRequests.length) {
          this.log(`fs: files are off in online games: ${this.fsRequests.length} request(s) dropped`);
          this.fsRequests = [];
        }
        const report = this.physics?.tick(dt);
        if (report) input.physics = JSON.parse(report);
        // A game catching up after rejoining plays no sounds from the past.
        this.quiet = catching;
        try { await this.step('engine-tick', [input], 'update'); } finally { this.quiet = false; }
        if (!this.error) this.tick++;
        if (n.leaving) await this.backToLobby();
      });
    }
    // Every HASH_EVERY ticks (every tick on ysc), compare state hashes
    // with the others (unless that tick took the game back to the lobby).
    if (this.net !== n) return true;
    const t = n.lock.next;
    // While the log replays, only the ticks the others still remember.
    const recent = t + net.HASH_EVERY * net.HASHES_KEPT >= n.catchUp;
    const every = this.ys.kind === 'ysc' ? 1 : net.HASH_EVERY;
    if (net.DesyncCheck.dueEvery(t, every) && !n.desync && !this.error && recent) {
      const r = await this.exclusive(() => this.ys.call('engine-hash', t, net.DesyncCheck.forget(t)));
      if (typeof r.data === 'number') {
        // On ysc every tick is hashed, sent HASH_BATCH at a time.
        for (const msg of n.hashes.push(t, r.data, every, every === 1 ? net.HASH_BATCH : 1)) {
          if (!n.reconnect) n.client.send(msg);
        }
        const d = n.check.mine(t, r.data);
        if (d) await this.desyncFound(d);
      } else if (r.error && !n.hashFailed) {
        n.hashFailed = true;
        this.log(`hashing the state: ${r.error}`);
      }
    }
    return true;
  }

  /** The state hashed at `tick` (see engine-hash in src/driver.ys). */
  async hashedState(tick) {
    const r = await this.exclusive(() => this.ys.call('engine-hashed-state', tick));
    return r.error ? null : r.data;
  }

  /** The hashes disagree: say so, keep our state at that tick in
   *  `game.desync`, and send it to the others so both sides can compare. */
  async desyncFound(d) {
    const n = this.net;
    const mine = await this.hashedState(d.tick);
    n.desync = `${net.desyncText(d)}; see the console`;
    this.desync = { ...d, me: n.lock.me, mine: mine, theirs: null };
    console.warn(`[net] ${net.desyncText(d)}: hash ${d.mine} here, ${d.theirs} there. ` +
      'This machine\'s state is game.desync.mine; the other player\'s arrives as game.desync.theirs.');
    // Our hashes still waiting go first, so the others find it too.
    const waiting = n.hashes.flush();
    if (waiting && !n.reconnect) n.client.send(waiting);
    const msg = { type: 'state', tick: d.tick, state: mine };
    if (net.encode(msg).length <= net.MAX_STATE_BYTES) n.client.send(msg);
    else console.warn('[net] the state is too big to send to the other players');
  }

  /** Another player's state, sent when the hashes disagreed. */
  async theirState(player, tick, state) {
    const mine = this.desync?.tick === tick ? this.desync.mine : await this.hashedState(tick);
    this.desync = { ...(this.desync ?? { tick, player }), mine, theirs: state };
    const diff = mine == null ? [] : net.stateDiff(mine, state);
    console.warn(`[net] player ${player + 1}'s state at tick ${tick} is game.desync.theirs` +
      (diff.length ? `; where they differ (here vs there):\n  ${diff.join('\n  ')}`
        : '; they look the same in JSON, so they differ in number types (2 vs 2.0) or in something JSON cannot show'));
  }

  /** The lockstep loop: a fixed rate, catching up a few ticks when behind.
   *  It returns when the game goes back to the lobby. */
  async runOnline() {
    let due = performance.now();
    let last = due;
    while (this.running && this.net) {
      const rate = this.config['tick-rate'];
      const period = 1000 / (rate > 0 ? rate : net.TURN_RATE);
      const now = performance.now();
      if (now - due > 250) due = now;   // far behind: drop time rather than spiral
      let ran = false;
      if (this.catchingUp()) {
        // After rejoining, the log replays as fast as the game runs, a bit
        // at a time so the page stays responsive.
        while (this.net && this.catchingUp() && performance.now() - now < 50 && await this.netTick()) ran = true;
        due = performance.now();
        this.render();
      } else if (now >= due) {
        ran = await this.netTick();
        if (ran) {
          due += period;
          this.stats.fps = 1000 / Math.max(1, performance.now() - last);
          last = performance.now();
        }
        if (ran || this.netProblem()) this.render();
      }
      // Waiting for someone's input: look again in a couple of milliseconds.
      await new Promise((r) => setTimeout(r, ran ? Math.max(0, due - performance.now()) : Math.max(2, Math.min(4, due - performance.now()))));
    }
  }

  /** Real-time loop for tick-rate > 0; turn-based games update on input. */
  async run() {
    this.running = true;
    while (this.running) {
      if (this.net) await this.runOnline();
      else await this.runOffline();
    }
  }

  /** The local loop. It returns when a room the lobby joined starts. */
  async runOffline() {
    let last = performance.now();
    while (this.running && !this.net) {
      const started = this.lobby?.poll();
      if (started) {
        await this.exclusive(() => this.lobbyStarted(started));
        this.render();
        return;
      }
      const rate = this.config['tick-rate'];
      // Turn-based games look for input every frame, so a wake on mouse
      // moves keeps up with the pointer.
      const period = rate > 0 ? 1000 / rate : 16;
      const now = performance.now();
      const lobbyMoved = this.lobby && JSON.stringify(this.lobby.snapshot()) !== JSON.stringify(this.lastLobby);
      if (this.watches.size) await this.exclusive(() => this.pollWatches());
      const fsWaiting = this.fsRequests.length || Object.keys(this.fsEvents).length || this.http.waiting();
      if (rate > 0 && !this.paused) {
        await this.exclusive(() => this.update(1 / rate));
        this.render();
      } else if (rate === 0 && (this.pollPads(), this.wakes() || lobbyMoved || this.picks.length || fsWaiting || (this.hosts.used && this.hosts.answered()))) {
        await this.exclusive(() => this.update(0));
        this.render();
      } else if (rate === 0 && this.hosts.used && this.hosts.dirty) {
        // A hosted game's answer came after the last update (they don't
        // wait for each other): show its new view.
        this.render();
      }
      const wait = Math.max(0, period - (performance.now() - now));
      await new Promise((r) => setTimeout(r, wait));
      this.stats.fps = 1000 / (performance.now() - last);
      last = performance.now();
    }
  }

  keyDown(e) {
    if (e.key === 'Enter' && e.altKey) {  // Alt+Enter toggles fullscreen, as on desktop
      if (!e.repeat) this.setFullscreen('toggle');
      return true;
    }
    // Typed text: one character, not a shortcut.
    const typed = [...e.key].length === 1 && !e.ctrlKey && !e.metaKey;
    const k = keyName(e);
    // Text keeps its place among the held-back key presses (see edge).
    if (typed) this.edge(() => { this.typed += e.key; });
    if (!k) return typed;
    // Ctrl+V / Cmd+V still presses v, but the browser must see the key to
    // send the paste event (see attachInput).
    const paste = k === 'v' && (e.ctrlKey || e.metaKey) && !e.repeat;
    this.audio.unlock();
    const repeat = e.repeat;
    this.edge(() => {
      if (repeat) {
        this.repeated[k] = true;
        // Turn-based games take a held key's repeats as presses, as on the desktop.
        if (this.config['tick-rate'] === 0) this.pressed[k] = true;
      } else if (!this.held[k]) this.pressed[k] = true;
      this.held[k] = true;
    });
    return !paste;
  }
  /** Clipboard text from Ctrl+V / Cmd+V, for input.paste. */
  paste(text) {
    this.pasted += text;
    return true;
  }
  keyUp(e) {
    const k = keyName(e);
    if (!k) return false;
    this.edge(() => {
      if (this.held[k]) this.released[k] = true;
      delete this.held[k];
    }, k);
    return true;
  }
  mouseMove(e, down) {
    const r = this.canvas.getBoundingClientRect();
    const { width: lw, height: lh } = this.logical();
    // Motion in canvas pixels; while locked the position stays where it was.
    const dx = (e.movementX ?? 0) * lw / r.width, dy = (e.movementY ?? 0) * lh / r.height;
    if (dx || dy) { this.mouseDx += dx; this.mouseDy += dy; this.moved = true; }
    if (!this.locked) {
      const x = (e.clientX - r.left) * lw / r.width, y = (e.clientY - r.top) * lh / r.height;
      if (x !== this.mouse.x || y !== this.mouse.y) this.moved = true;
      this.mouse.x = x;
      this.mouse.y = y;
    }
    const { x, y } = this.mouse;
    const b = MOUSE_BUTTONS[e.button];
    if (down === undefined || !b) return;
    if (down) {
      if (this.wantLock && !this.locked) this.requestLock();
      // Double clicks count by the time between the real presses.
      const l = this.lastClick, t = performance.now();
      const again = l && l.b === b && t - l.t <= CLICK_TIME && Math.abs(x - l.x) <= CLICK_SLOP && Math.abs(y - l.y) <= CLICK_SLOP;
      const n = again ? Math.min(l.n + 1, 3) : 1;
      this.lastClick = { b, t, x, y, n };
      this.audio.unlock();
      this.edge(() => {
        if (!this.held[b]) {
          this.pressed[b] = true;
          this.clicks = n;
        }
        this.held[b] = true;
      });
    } else {
      this.edge(() => {
        if (!this.held[b]) return;
        delete this.held[b];
        this.released[b] = true;
      }, b);
    }
  }
  /** A touch pointer went down ('start'), moved ('move') or came up or was
   *  cancelled ('end'): input.touches, as Input::touch in src/input.rs.
   *  Games see small ids, the lowest free one, kept until the touch is gone.
   *  The mouse follows the browser's own emulation, not this. */
  touch(e, phase) {
    const r = this.canvas.getBoundingClientRect();
    const { width: lw, height: lh } = this.logical();
    const x = (e.clientX - r.left) * lw / r.width, y = (e.clientY - r.top) * lh / r.height;
    let id = this.touchIds.get(e.pointerId);
    if (phase === 'start' && id === undefined) {
      id = 0;
      while (this.touches.has(id)) id++;
      this.touchIds.set(e.pointerId, id);
      this.touches.set(id, { x, y, pressed: true, released: false });
      this.moved = true;
      this.audio.unlock();
      return;
    }
    const t = this.touches.get(id);
    if (!t) return;
    if (t.x !== x || t.y !== y) this.moved = true;
    t.x = x; t.y = y;
    if (phase === 'end') {
      t.released = true;
      this.touchIds.delete(e.pointerId);
    }
  }
  /** Focus left the canvas (Input::release_all in src/input.rs): every
   *  held key and button is released and every touch ends, in order after
   *  the events still held back, and a press the game has not seen yet
   *  still gets its update first (see edge). */
  releaseAll() {
    const quick = Object.keys(this.held).find((k) => this.pressed[k]);
    this.edge(() => {
      for (const k of Object.keys(this.held)) this.released[k] = true;
      this.held = {};
      for (const t of this.touches.values()) t.released = true;
      this.touchIds.clear();
    }, quick);
  }
  /** Wheel, in lines with +y down (as on the desktop). */
  wheel(e) {
    const per = e.deltaMode === 1 ? 1 : e.deltaMode === 2 ? 20 : 1 / 100;
    const x = e.deltaX * per, y = e.deltaY * per;
    this.wheelX += x; this.wheelY += y;
    if (y < 0) this.pressed['wheel-up'] = true;
    if (y > 0) this.pressed['wheel-down'] = true;
    if (x < 0) this.pressed['wheel-left'] = true;
    if (x > 0) this.pressed['wheel-right'] = true;
    return true;
  }

  /** Load the fonts listed in config().fonts from assets/<name>.ttf (or
   *  .otf) and hand their metrics to the prelude as engine-fonts, like
   *  src/game.rs does for every font in assets/. A page can't list a folder,
   *  so the browser needs the list. */
  async loadFonts() {
    const names = Array.isArray(this.config.fonts) ? this.config.fonts.map(String) : [];
    for (const name of names) {
      if (this.fonts.has(name)) continue;
      try {
        let bytes = null;
        for (const ext of ['ttf', 'otf']) {
          const r = await fetch(new URL(`assets/${name}.${ext}`, this.gameUrl));
          if (r.ok) { bytes = await r.arrayBuffer(); break; }
        }
        if (!bytes) throw new Error(`no assets/${name}.ttf`);
        // src/fonts.rs's metrics, through the engine's module: the same
        // numbers the desktop hands the prelude. The renderer loads the
        // font itself when text uses it.
        this.fonts.set(name, JSON.parse((await loadEngine()).fontMetrics(new Uint8Array(bytes))));
      } catch (e) {
        this.log(`font ${name}: ${e.message ?? e}`);
      }
    }
    if (!this.fonts.size) return;
    const metrics = JSON.stringify(Object.fromEntries(this.fonts));
    const r = await this.ys.eval(`!ys-0\nengine-fonts =:: ${metrics}\n=>: nil\n`);
    if (r.error) this.error = `font metrics: ${r.error}`;
  }

  /** Hand lang/*.yaml, the wanted languages and config's default-locale to
   *  the prelude as engine-lang, as src/game.rs apply_lang does. */
  async applyLang() {
    const files = this.scenes.lang ?? {};
    if (!Object.keys(files).length && !this.langSet) return;
    this.langSet = true;
    const want = [...(this.localeChoice ? [this.localeChoice] : []), ...playerLocales()];
    const arg = JSON.stringify({ files, want, fallback: this.config['default-locale'] ?? null });
    const r = await this.ys.eval(`!ys-0\nengine-lang-in =:: ${arg}\nengine-lang =: lang-impl-load(engine-lang-in)\n=>: nil\n`);
    if (r.error) this.error = `lang: ${r.error}`;
  }

  /** Carry out the locale effects the last step returned: the last wins. */
  async applyLocaleFx() {
    if (!this.localeFx.length) return;
    const code = this.localeFx.at(-1).locale || null;
    this.localeFx = [];
    if (code === this.localeChoice) return;
    this.localeChoice = code;
    await this.applyLang();
  }

  /** Game time in seconds for shaders, from the tick count as in src/game.rs. */
  time() {
    const rate = this.config['tick-rate'];
    return rate ? this.tick / rate : 0;
  }

  render() {
    if (this.headless || !this.renderer) return;
    this.hosts.dirty = false;
    this.syncParticles();
    this.renderGpu();
  }

  /** GPU ms per frame: a number, null when the renderer can't time frames
   * (WebGL2), undefined before the first timed frame. */
  gpuMs() {
    if (!this.renderer?.gpuTiming) return null;
    return this.stats.gpuMs;
  }

  renderGpu() {
    const { renderer, canvas } = this;
    let problems = [];
    try {
      const { width: lw, height: lh } = this.logical();
      if (this.hosts.used) this.hosts.syncRenderer(renderer);
      const args = [lw, lh, canvas.width, canvas.height,
        JSON.stringify(this.config.background ?? null), this.time(), this.error ?? this.netProblem() ?? undefined];
      problems = this.packed
        ? renderer.renderPacked(this.packed, ...args)
        : renderer.render(JSON.stringify(this.view), ...args);
      // GPU ms per frame (timestamp queries; WebGPU only), smoothed.
      const gpu = renderer.gpuMs;
      if (gpu != null) this.stats.gpuMs = this.stats.gpuMs == null ? gpu : this.stats.gpuMs * 0.9 + gpu * 0.1;
    } catch (e) {
      problems = [String(e?.message ?? e)];
    }
    // Report each problem once, not every frame.
    this.reported ??= new Set();
    for (const p of problems) {
      if (this.reported.has(p)) continue;
      this.reported.add(p);
      this.log(`draw: ${p}`);
    }
    // The renderer asks for assets/<file> as it meets them; fetch each once
    // and draw again when it arrives.
    for (const file of renderer.takeWanted()) {
      if (this.fetching.has(file)) continue;
      const fetching = this.fetching;
      fetching.add(file);
      // A hosted game's asset (a scoped name) comes from its own folder. A
      // file fetched before assetsChanged is dropped: it may be the old one.
      const fresh = () => fetching === this.fetching;
      fetch(this.hosts.assetUrl(file) ?? new URL(`assets/${file}`, this.gameUrl))
        .then(async (r) => {
          const bytes = r.ok ? new Uint8Array(await r.arrayBuffer()) : null;
          if (!fresh()) return;
          if (bytes) renderer.addFile(file, bytes); else renderer.addMissing(file);
        })
        .catch(() => { if (fresh()) renderer.addMissing(file); })
        .finally(() => { fetching.delete(file); this.render(); });
    }
  }
}

// The line after the prelude that names the game's plugins, the folders
// its plugins/<name>/*.ys files are in (src/game.rs plugins_line).
export function pluginsLine(files) {
  const names = [...new Set(files.map((f) => /^plugins\/([^/]+)\//.exec(f.name)?.[1]).filter(Boolean))].sort();
  return `engine-plugins =:: ${JSON.stringify(names)}\n`;
}

// The game's files joined without their `!ys` headers, the first body line
// at joined line first + 1, and where each one landed (src/game.rs
// join_sources).
function joinSources(first, files) {
  let body = '';
  let line = first + 1;
  const map = [];
  for (const { name, text } of files) {
    const t = text.replace(/^\uFEFF/, '');
    const b = t.replace(/^\s*!ys[^\n]*\n/, '');
    const count = (x) => (x === '' ? 0 : x.replace(/\n$/, '').split('\n').length);
    const n = count(b);
    map.push({ name, start: line, len: n, header: Math.max(0, count(t) - n) });
    body += b.endsWith('\n') || b === '' ? b : `${b}\n`;
    line += n;
  }
  return { body, map };
}

function mapSourceLine(n, map) {
  const f = (map ?? []).find((m) => n >= m.start && n < m.start + m.len);
  return f ? { name: f.name, line: n - f.start + 1 + f.header } : null;
}

function fixSpanned(msg, map) {
  let hadYs = false;
  let snippetWidth = null;
  // A snippet belongs to the header line just before it: only one under a
  // `ys:` header has a game line (under `prelude:87:3` it stays as it is).
  let afterYsHeader = false;
  const out = String(msg).split('\n').map((line) => {
    const followsYs = afterYsHeader;
    afterYsHeader = false;
    if (line.startsWith('  ') && line.includes(' (ys:')) {
      snippetWidth = null;
      return line.replace(/ \(ys:(\d+)(?::(\d+))?\)/g, (_, d, c) => {
        const m = mapSourceLine(Number(d), map);
        if (!m) return '';
        return c ? ` (${m.name}:${m.line}:${c})` : ` (${m.name}:${m.line})`;
      });
    }
    const snip = followsYs ? line.match(/^  (\d+) \| (.*)$/) : null;
    if (snip) {
      const m = mapSourceLine(Number(snip[1]), map);
      if (m) {
        const mStr = String(m.line);
        snippetWidth = [snip[1].length, mStr.length];
        return `  ${mStr} | ${snip[2]}`;
      }
    } else if (snippetWidth) {
      const [oldW, newW] = snippetWidth;
      snippetWidth = null;
      const prefix = `  ${' '.repeat(oldW)} | `;
      if (line.startsWith(prefix)) {
        return `  ${' '.repeat(newW)} | ${line.slice(prefix.length)}`;
      }
    } else {
      snippetWidth = null;
    }
    const hdr = line.match(/^ys:(\d+)(.*)$/);
    if (hdr) {
      const m = mapSourceLine(Number(hdr[1]), map);
      if (m) {
        hadYs = true;
        afterYsHeader = true;
        return `${m.name}:${m.line}${hdr[2]}`;
      }
    }
    return line;
  });
  return { text: out.join('\n'), hadYs };
}

// Turn each call site's "(L<n>)" or "(ys:<n>:<col>)" in a ysc error into
// "(file L<m>)" or "(file:<m>:<col>)", and drop those outside the game's files
// (prelude, driver): SourceMap::fix_sites.
export function fixSites(msg, map) {
  const { text } = fixSpanned(msg, map);
  return text.replace(/ \(L(\d+)\)/g, (_, d) => {
    const m = mapSourceLine(Number(d), map);
    return m ? ` (${m.name} L${m.line})` : '';
  });
}

// Turn "L<n>" or "ys:<n>:<col>" positions in errors into the line numbers of
// the game file they fall in, named after the first one (SourceMap::fix in game.rs).
function fixLines(msg, map) {
  const { text, hadYs } = fixSpanned(msg, map);
  if (hadYs) return text;
  let file = null;
  const out = text.replace(/L(\d+)/g, (_, d) => {
    const m = mapSourceLine(Number(d), map);
    if (!m) return `L${d}`;
    file ??= m.name;
    return `L${m.line}`;
  });
  return `${file ?? 'main.ys'}: ${out}`;
}
