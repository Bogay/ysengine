// @ts-check
// The browser side of GAY Engine: the same protocol as crates/gay-core/src/game/ (prelude +
// main.ys + driver loaded into one persistent YS runtime, then direct calls to
// the driver's engine-start/engine-tick). The state stays in the runtime
// between ticks, as in crates/gay-core/src/game/. Drawing goes to the engine's own wgpu
// renderer (gpu.js) on WebGPU or WebGL2, which draws what the desktop draws.

import { GameAudio } from './audio.js';
import { hostMeshEffect } from './host-meshes.js';
import * as net from './net.js';
import { Hosts, viewports } from './host.js';
import { load as loadYaml } from './vendor/js-yaml.mjs';
import { keepLog, reports } from './report.js';
import { MemoryFolder, ServerFolder, Watches, gameFile, isLater, laterAnswer, opfsFolder, pictures, shippedFiles } from './fs.js';
import { Http, isHttpEffect } from './http.js';
import { GamePacks } from './game-packs.js';
import { Passkey, SecretVault } from './secrets.js';
import { Notifier, checkNotify } from './notify.js';
import { gameVideoEffect, gameVideoTick } from './video.js';
import { codeRequest } from './ysc.js';
import { flatConfig, loadEngine, loadedEngine } from './wasm.js';
import { fallbackRasterizer, fallbackStyle } from './fallback-font.js';
import { feedCanvases, rememberWebGpuLost } from './gpu.js';
import { Desk, MAIN as MAIN_WINDOW } from './desk.js';
import { PerfOverlay } from './perf.js';
import { FramePace } from './pace.js';

/** Is fx a `source` effect (#490)? `{source: NAME, ...}`, or `{source: null,
 *  close: ID}` (crates/gay-core/src/plugin_sources.rs is_effect). */
export const isSourceEffect = (fx) => typeof fx?.source === 'string' || (fx?.source === null && 'close' in fx);

// The engine's rules for versions, file formats, config requires:, joined
// sources and their errors, and save slots are src/ code in the engine's wasm
// module (web/engine/src/rules.rs). A game's loading awaits the module once;
// everything after that calls it directly.
let rules = null;
const loadRules = async () => (rules ??= await loadEngine());

/** The page's `?server.NAME=URL` parameters, as `[[name url] ..]`: config
 *  servers pointed elsewhere (the desktop's --server NAME=URL). */
export const serverOverrides = (search) => [...new URLSearchParams(search ?? '')]
  .filter(([k, v]) => k.startsWith('server.') && k.length > 7 && v)
  .map(([k, v]) => [k.slice(7), v]);

/** A data file's `format` (missing is 1), or throws naming `what` when it is
 *  newer than this engine reads or not a whole number (crates/gay-formats/src/version.rs). */
const checkFormat = (what, data) => rules.checkFormat(what, JSON.stringify(data?.format ?? null));

const KEY_NAMES = {
  ArrowLeft: 'left', ArrowRight: 'right', ArrowUp: 'up', ArrowDown: 'down',
  ' ': 'space', Enter: 'enter', Escape: 'escape', Tab: 'tab', Backspace: 'backspace',
  Shift: 'shift', Control: 'ctrl', Alt: 'alt', Delete: 'delete', Home: 'home', End: 'end',
  PageUp: 'pageup', PageDown: 'pagedown', Insert: 'insert',
  F1: 'f1', F2: 'f2', F3: 'f3', F4: 'f4', F5: 'f5', F6: 'f6', F7: 'f7', F8: 'f8', F9: 'f9', F10: 'f10', F11: 'f11', F12: 'f12',
  ',': ',', '.': '.', '/': '/', '-': '-', '=': '=', '[': '[', ']': ']', ';': ';', "'": "'", '`': '`', '\\': '\\',
};
// Punctuation by physical key, so Shift+, (e.key '<') is still ',' and its release matches, as on the desktop.
const CODE_NAMES = {
  Comma: ',', Period: '.', Slash: '/', Minus: '-', Equal: '=', BracketLeft: '[', BracketRight: ']',
  Semicolon: ';', Quote: "'", Backquote: '`', Backslash: '\\',
};
// Games see these, but the browser keeps them too (reload, fullscreen, dev tools).
const BROWSER_KEYS = new Set(['F5', 'F11', 'F12']);
export const keyName = (e) => KEY_NAMES[e.key] ?? CODE_NAMES[e.code] ??
  (/^[a-z0-9]$/i.test(e.key) ? e.key.toLowerCase() : null);

const MOUSE_BUTTONS = ['mouse-left', 'mouse-middle', 'mouse-right', 'mouse-back', 'mouse-forward'];
// Presses of the same button this close (ms, logical px) are a double or
// triple click: input.mouse.clicks, as in crates/gay-core/src/input.rs.
const CLICK_TIME = 500, CLICK_SLOP = 4;
// Ticks the local loop runs in one go to catch up before it drops time (crates/gay/src/app/ step).
const MAX_CATCH_UP = 5;
// update-again updates in a row at most this often (ms), and the longest
// wake-in (s), as crates/gay/src/app/ AGAIN_EVERY and MAX_WAKE_IN.
const AGAIN_EVERY_MS = 16, MAX_WAKE_IN = 86400;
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

/** The `open` effect's address, checked as the desktop does (crates/gay-desktop/src/opener.rs):
 *  http, https or mailto, no spaces or control characters, at most 2048
 *  bytes. Else {error}. */
export function openUrl(v) {
  if (typeof v !== 'string') return { error: `open wants an address (http, https or mailto), not ${JSON.stringify(v)}` };
  if (new TextEncoder().encode(v).length > 2048) return { error: 'open: the address is longer than 2048 bytes' };
  if (/[\s\p{Cc}]/u.test(v)) return { error: `open: the address has a space or a control character: ${JSON.stringify(v)}` };
  if (!/^(https?:\/\/.|mailto:.)/i.test(v)) return { error: `open takes http, https and mailto addresses only, not ${JSON.stringify(v)}` };
  return v;
}

/** A `rumble` effect as {pad, strong, weak, secs} (pad a number or 'all'),
 *  clamped as on the desktop (crates/gay-desktop/src/gamepad.rs), or null when it is not one. */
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
// The browser's "standard" gamepad layout, named as in crates/gay-desktop/src/gamepad.rs.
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
  const keyDown = (e) => {
    // Keys an IME is handling belong to it (its text arrives as composition events).
    if (e.isComposing || e.keyCode === 229) return;
    if (game()?.keyDown(e)) e.preventDefault();
  };
  const keyUp = (e) => { if (!e.isComposing && e.keyCode !== 229 && game()?.keyUp(e)) e.preventDefault(); };
  const pasteIn = (e) => { if (game()?.paste(e.clipboardData?.getData('text/plain') ?? '')) e.preventDefault(); };
  canvas.addEventListener('keydown', keyDown);
  canvas.addEventListener('keyup', keyUp);
  canvas.addEventListener('mousemove', (e) => game()?.mouseMove(e));
  canvas.addEventListener('mousedown', (e) => { canvas.focus(); game()?.mouseMove(e, true); e.preventDefault(); });
  canvas.addEventListener('mouseup', (e) => game()?.mouseMove(e, false));
  // A drag let go outside the canvas (but on the page): its mouseup goes to
  // whatever is under the pointer, so catch it on the window too. A button
  // the game does not hold is ignored (see mouseMove).
  // A frame of the game's own (web/desk.js) hands on its own mouseups.
  window.addEventListener('mouseup', (e) => {
    const el = /** @type {Element | null} */ (e.target);
    if (el !== canvas && !el?.closest?.('.gay-window')) game()?.mouseMove(e, false);
  });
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
  canvas.addEventListener('paste', pasteIn);
  attachIme(canvas, game, { keyDown, keyUp, pasteIn, letGo });
}

/** IME (input method) text: while the game's `ime` effect is on, a hidden
 *  <textarea> sits at the caret and has the focus, so the browser's IME
 *  works there. Its composition becomes input.preedit and the text it
 *  commits becomes input.text; typed keys, shortcuts and paste are forwarded
 *  to the game as from the canvas (a typed key is prevented, so the textarea
 *  never types it too). It is created on the first `ime` effect and hidden
 *  (blurred, the canvas focused again) on `ime false`. */
function attachIme(canvas, game, h) {
  let ta = null;
  const show = (g) => {
    if (!ta) {
      ta = document.createElement('textarea');
      ta.setAttribute('aria-hidden', 'true');
      ta.autocapitalize = 'off'; ta.autocomplete = 'off'; ta.spellcheck = false;
      ta.tabIndex = -1;
      // Transparent and tiny but really there: IMEs place their window by it.
      ta.style.cssText = 'position:fixed;margin:0;padding:0;border:0;outline:0;resize:none;overflow:hidden;' +
        'opacity:0;background:transparent;color:transparent;caret-color:transparent;z-index:-1;';
      ta.addEventListener('keydown', h.keyDown);
      ta.addEventListener('keyup', h.keyUp);
      ta.addEventListener('paste', h.pasteIn);
      ta.addEventListener('blur', h.letGo);
      ta.addEventListener('compositionstart', () => game()?.imePreedit('', null));
      ta.addEventListener('compositionupdate', (e) => { const n = [...(e.data ?? '')].length; game()?.imePreedit(e.data ?? '', [n, n]); });
      ta.addEventListener('compositionend', (e) => { game()?.imeCommit(e.data ?? ''); ta.value = ''; });
      // Text that arrived without a key we forwarded (a phone's keyboard). Composition text
      // came through compositionend already, whatever order the browser sends them in
      // (Safari's input after compositionend says insertFromComposition).
      ta.addEventListener('input', (e) => {
        if (!/Composition/.test(e.inputType ?? '') && !e.isComposing && e.data) game()?.imeCommit(e.data, true);
        if (!e.isComposing) ta.value = '';
      });
      document.body.append(ta);
      // Clicking the canvas takes the focus; give it back while the IME is on.
      canvas.addEventListener('focus', () => { if (ta.style.display !== 'none') ta.focus({ preventScroll: true }); });
    }
    ta.style.display = '';
    const r = canvas.getBoundingClientRect();
    const { width: lw, height: lh } = g.logical();
    const k = r.width / lw, l = r.height / lh;
    ta.style.left = `${r.left + g.ime.x * k}px`;
    ta.style.top = `${r.top + g.ime.y * l}px`;
    ta.style.width = `${Math.max(1, g.ime.w * k)}px`;
    ta.style.height = `${Math.max(1, g.ime.h * l)}px`;
    ta.style.fontSize = `${Math.max(1, g.ime.h * l * 0.8)}px`;
    if (document.activeElement !== ta) ta.focus({ preventScroll: true });
  };
  const hide = () => {
    if (!ta || ta.style.display === 'none') return;
    ta.style.display = 'none';
    ta.value = '';
    game()?.imePreedit('', null);
    if (document.activeElement === ta || document.activeElement === document.body) canvas.focus({ preventScroll: true });
  };
  // Game.setIme calls this with the game, after storing the effect's rect (or null).
  canvas.imeSync = (g) => (g.ime ? show(g) : hide());
}

// Physics (crates/gay-physics compiled to wasm by scripts/build-web.sh physics),
// loaded the first time a game returns a `physics` effect.
let physicsModule = null;
async function loadPhysics() {
  // @ts-ignore: scripts/build-web.sh physics builds it (and its types), so it may be missing.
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

/** `?particles=cpu` or `?particles=gpu`: where particle files are worked
 *  out; null leaves it to the renderer (the GPU, unless it is a software one). */
export function gpuParticles(search = globalThis.location?.search ?? '') {
  const p = new URLSearchParams(search).get('particles');
  return p === 'cpu' ? false : p === 'gpu' ? true : null;
}

// The folders of scene data files, as in crates/gay-core/src/scenes.rs KINDS.
const SCENE_KINDS = ['scenes', 'prefabs', 'animations', 'tilesets', 'particles', 'vfx'];

/** The config's `fonts` list: the names of every font it names, fallbacks
 *  included (the fonts the page loads), and each `{name, fallback}`
 *  entry's fallback list, as crates/gay-render/src/fonts.rs fallbacks reads it (#507). */
export function fontList(fonts) {
  const names = [], fallbacks = {};
  const add = (n) => { if (typeof n === 'string' && n && !names.includes(n)) names.push(n); };
  for (const e of Array.isArray(fonts) ? fonts : []) {
    if (typeof e === 'string') add(e);
    else if (e && typeof e === 'object' && typeof e.name === 'string' && e.name) {
      add(e.name);
      const list = (Array.isArray(e.fallback) ? e.fallback : []).filter((f) => typeof f === 'string' && f !== e.name);
      list.forEach(add);
      fallbacks[e.name] = list;
    }
  }
  return { names, fallbacks };
}

// The player's languages, best first: ?locale=es,fr on the page, else the
// browser's. The desktop uses --locale or the system's (crates/gay-core/src/game/).
export function playerLocales() {
  try {
    const q = new URLSearchParams(globalThis.location?.search ?? '').get('locale');
    if (q) return q.split(',').map((l) => l.trim()).filter(Boolean);
  } catch {}
  const nav = globalThis.navigator;
  return [...(nav?.languages ?? (nav?.language ? [nav.language] : []))];
}

// {"locale": code-or-null}, from set-locale (crates/gay-core/prelude/76-lang.ys).
export function isLocaleEffect(fx) {
  const keys = Object.keys(fx ?? {});
  return keys.length === 1 && keys[0] === 'locale' && (fx.locale === null || typeof fx.locale === 'string');
}

//------------------------------------------------------------ rollback

/** How an effect is handled when ticks may run more than once (crates/gay/src/network/net.rs
 *  fx_class): 'state', 'offline', 'one-shot', 'voice' or 'commit'. The audio
 *  rules (which sounds are voices) are the engine module's (`engine`, loaded
 *  with the game; crates/gay-formats/src/audio_rules.rs). */
export function fxClass(fx, engine = rules) {
  if (typeof fx.physics === 'string' || 'tick-rate' in fx || isLocaleEffect(fx) || 'video' in fx) return 'state';
  if (typeof fx.fs === 'string' || isHttpEffect(fx) || 'game' in fx || 'open' in fx || 'update-again' in fx || 'wake-in' in fx || 'secret' in fx || typeof fx.notify === 'string' || ('pick' in fx && !('sound' in fx))) return 'offline';
  if ('rumble' in fx || 'log' in fx) return 'one-shot';
  if ('mesh-make' in fx || 'mesh-free' in fx) return 'commit';
  const audio = 'sound' in fx || 'sound-stop' in fx || 'music' in fx || 'volume' in fx || 'bus' in fx || 'sound-make' in fx || 'listener' in fx ? engine.audioFxKind(JSON.stringify(fx)) : '';
  return audio || 'commit';
}

/** What a rollback game keeps besides net.Rollback. */
function newRollbackPlay() {
  return {
    frames: new Map(),    // id (network tick) -> what the YS frame doesn't hold
    commits: new Map(),   // tick -> its last run's effects held until it settles
    ranTo: 0,             // ticks below it ran at least once
    committed: 0,         // ticks below it had their held effects carried out
    hashed: 0,            // frames up to it were hashed
    heard: [],            // the newest tick heard from each player
    sentAt: new Map(),    // our input's tick -> when it went out
    rtt: [],              // recent round trips (ms), from `ack` in hash messages
    stats: { rollbacks: [], skips: 0, advantage: 0 },
  };
}

/** The first tick a rejoin asks the relay's log for. */
function netFrom(n) {
  return n.rollback ? n.lock.confirmed() : n.lock.next;
}

function rollbackHeard(n, player, tick) {
  const h = n.rollback.heard;
  if (Number.isInteger(tick) && !(h[player] >= tick)) h[player] = tick;
}

/** A hash message's `ack`: the sender had every input up to that tick,
 *  ours included, so our input went there and theirs came back since we
 *  sent it: a round trip (at most a tick long too). */
function rollbackAck(n, ack) {
  const sent = n.rollback.sentAt.get(ack);
  if (sent == null) return;
  const r = n.rollback;
  r.rtt.push(performance.now() - sent);
  if (r.rtt.length > 16) r.rtt.shift();
}

/** The round trip (ms): the median of the recent samples (their minimum
 *  is the luckiest jitter both ways, too short), or null before any. */
function rollbackRtt(n) {
  const a = [...n.rollback.rtt].sort((x, y) => x - y);
  return a.length ? a[a.length >> 1] : null;
}

function rollbackRttTicks(n, rate) {
  const rtt = rollbackRtt(n);
  return rtt != null && rate > 0 ? rtt * rate / 1000 : 0;
}

/** How many ticks we run ahead of the slowest other player, about. */
function rollbackAdvantage(n, rate) {
  const lock = n.lock;
  const others = [...Array(lock.players).keys()].filter((p) => p !== lock.me).map((p) => n.rollback.heard[p]);
  if (!others.length || others.some((h) => h == null)) return 0;
  return lock.next - (Math.min(...others) - lock.delay + rollbackRttTicks(n, rate) / 2);
}

// Save slots live in localStorage under "gay-engine:<game>:<slot>", the
// browser's version of <game>/saves/<slot>.json. Storage can be missing or
// full (private windows, sandboxed frames), so every access is guarded.
const SAVE_PREFIX = 'gay-engine:';
// A game's secrets (the `secret` effect, crates/gay-http/src/lib.rs) are one localStorage
// entry, "gay-engine-secrets:<game>", sealed with a key in IndexedDB
// (web/secrets.js), never in the state or a save.

export class Game {
  constructor({ ys, canvas, gameUrl, srcUrl, log, name = 'game', renderer = null, res = 'auto', folder = null, headless = false, rootUrl = null, edit = null, pageEnv = null }) {
    // The relay keeps players on other YS runtimes out of the room (web/net.js).
    if (!headless) net.setRuntime(() => ys.version ?? 'ysc');
    // A game with `netcode: rollback` asks rooms for it (crates/gay/src/network/net.rs, D7).
    if (!headless) net.setNetcode(() => (this.rollbackWanted() ? 'rollback' : null));
    // And one with packages, which ones (plugins.lock; loadPacks).
    if (!headless) net.setPacks(() => this.packs ?? null);
    // And one with open seats (#485), how many at most.
    if (!headless) net.setSeats(() => this.openSeats());
    // Closing the tab of an open room's game leaves it (netLeave).
    if (!headless && typeof addEventListener === 'function') addEventListener('pagehide', () => { this.netLeave(); this.desk?.closeAll(); });
    this.ys = ys;
    this.canvas = canvas;
    this.gameUrl = gameUrl;
    /** @type {ReturnType<typeof shippedFiles> | null} files.json's files, once asked for */
    this.shipped = /** @type {ReturnType<typeof shippedFiles> | null} */ (null);
    this.srcUrl = srcUrl;
    this.log = keepLog(this, log);
    this.name = name;
    this.renderer = renderer;
    this.headless = headless;
    // Set later, some from outside: declared here so tsc knows them (web/README.md).
    /** @type {any} */ this.prelude = undefined;      // the prelude's sources (load)
    /** @type {any} */ this.driver = undefined;       // the driver's source (load)
    /** @type {any} */ this.sourceSet = undefined;    // the source plugins' SourceSet, once a source is opened
    /** @type {Notifier | undefined} */ this.notifier = undefined;
    /** @type {SecretVault | undefined} */ this.secretVault = undefined;
    /** @type {any} */ this.videos = undefined;       // PageVideos, once a video plays (web/video.js)
    /** @type {Set<string> | undefined} */ this.renamedWarned = undefined;
    /** @type {Set<string> | undefined} */ this.overrideWarned = undefined;
    // A hosted game's, from its host (web/host.js): the host's renderer, muted,
    // files kept in memory and its to-host messages.
    /** @type {any} */ this.hostRenderer = undefined;
    /** @type {boolean | undefined} */ this.muted = undefined;
    /** @type {any} */ this.memFiles = undefined;
    /** @type {any[] | undefined} */ this.toHost = undefined;
    // Set by the page: to-host messages (the studio), log effects (web/remote.js),
    // paused (web/remote.js) and ?netcode= (web/play.js).
    /** @type {((msg: any) => void) | undefined} */ this.onToHost = undefined;
    /** @type {((text: string) => void) | undefined} */ this.onLogEffect = undefined;
    /** @type {boolean | undefined} */ this.paused = undefined;
    /** @type {string | undefined} */ this.netcodeOverride = undefined;
    this.edit = edit;   // env.edit: {dir}, for the editor game (web/edit.js)
    this.pageEnv = pageEnv;   // more env keys from the page, not online: env.sketch (web/sketch.js), env.params (web/play.js)
    // Where a hosted game's `dir` starts from (web/host.js): the folder holding
    // examples/games/ (three up from the game), like the desktop's cwd.
    this.rootUrl = rootUrl ?? new URL('../../../', gameUrl);
    this.hosts = new Hosts(this);   // games this one hosts (web/host.js)
    this.gameFx = [];               // game effects not carried out yet
    this.sceneOverrides = null;     // a hosted game's scenes from its editor
    // Edited files, path -> text, over the game's own as the page fetches
    // them: code, scene files and data (a hosted game's, web/host.js).
    this.overlay = null;
    this.sceneEditPending = null;   // input.scene-edit for the next update (filesEdited)
    // Editor commands from the page (command(), as `gay edit --cmd`
    // sends them): one at a time in input.cmd, answered by a cmd-reply effect.
    this.cmds = [];
    this.cmdSent = false;
    // The studio and the sketch (web/edit.js, web/sketch.js): url -> {path: text}
    // of the edits a game hosted from that folder sees, or null.
    this.hostOverlay = null;
    // Binary files of the game's own (a zip's): path -> blob: URL (assetUrl),
    // and the same for a game hosted from a folder (hostFileUrls(url)).
    this.fileUrls = null;
    this.inMemory = false;   // a game package (host.js): it has no folder on the server (fs.js gameFile)
    this.hostFileUrls = null;
    this.particles = {};            // particle-registry: the systems the renderer draws
    this.particlesFrom = null;      // what it was made from (JSON)
    this.particleEdits = {};        // particles/, animations/ and vfx/ live edits since the start
    this.particlesVersion = 0;
    this.memorySaves = {};          // a hosted game's saves (never stored)
    /** @type {import('./remote.js').Kept | null} */ this.far = null;   // set while the game is kept for the other end of a remote link
    this.starts = 0;                // how many times init ran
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
    this.fonts = new Map();   // name -> metrics per 1px em (see crates/gay-render/src/fonts.rs)
    this.audio = new GameAudio({ gameUrl, log, assetUrl: (file) => this.assetUrl(file) });
    /** @type {Record<string, boolean>} */ this.held = {};
    /** @type {Record<string, boolean>} */ this.pressed = {};
    /** @type {Record<string, boolean>} */ this.released = {};
    this.repeated = {}; this.typed = ''; this.wheelX = 0; this.wheelY = 0;
    this.pasted = ''; this.clicks = 0; this.moved = false;
    this.preedit = null;      // the IME's text being composed, {text, cursor}, until it changes (a level)
    this.preeditChanged = false;
    this.ime = null;          // the ime effect's caret rect {x, y, w, h} while a text field has the focus
    // A new game on the page's canvas starts with the IME off, whatever the last one left on.
    if (!headless) canvas?.imeSync?.(this);
    this.lastClick = null;    // {b, t, x, y, n}: the last mouse press, for clicks
    this.later = [];          // [apply, key]: input events held for a later update (see edge)
    this.latched = false;     // the next input has events that were held back
    this.rateOverride = null; // the rate a tick-rate effect set, until the next init
    this.mouse = { x: 0, y: 0 };
    // The game's other windows (web/desk.js): popups or frames on the page.
    this.desk = !headless && typeof document !== 'undefined' ? new Desk(this) : null;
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
    /** @type {Promise<unknown>} */
    this.lock = Promise.resolve();
    // frames: each kept tick's times (frameHistory(), docs/performance.md#spikes-each-ticks-time).
    this.stats = { lastMs: 0, frames: null };
    this.perf = new PerfOverlay(this);   // the F1 overlay
    this.viewLate = false;   // the last update left its view for later (freshView)
    this.lateMs = 0;         // what such views took since the last tick was timed
    // The loop's draws.
    this.pace = new FramePace(async () => {
      if (this.viewLate) await this.exclusive(() => this.freshView());
      this.render();
    });
    this.mem = null;          // the memory profiler's samples (memoryWatch())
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
    this.loadRequests = [];   // slots the last update's (or init's) load effects asked for, answered in the next input.load
    this.fsEvents = {};       // watched files that changed, for the next input.fs
    this.lastWatchPoll = 0;
    // http effects (http.js), answered in a later input; pictures go to the renderer.
    this.http = new Http(undefined, undefined, (status, name, bytes) => {
      if (!this.renderer) return JSON.stringify({ ok: false, status: 0, error: 'http: this page draws no images (no renderer)' });
      return this.renderer.addImage(status, name, bytes);
    }, (status, name, hash, bytes, game, current) => (game ? this.keptGames.load(status, name, hash, bytes, undefined, current) : this.loadPack(status, name, hash, bytes)));
    this.keptGames = new GamePacks(this); // game packages ("game" true), kept in memory (web/game-packs.js)
    // Asset packs loaded with http "as" "pack": name -> {hash, urls: Map
    // assets path -> blob: URL}, read by assetUrl before the game's own
    // packages (crates/gay-core/src/packs.rs mount). They last until the page closes.
    this.runtimePacks = new Map();
  }

  /** Check an `"as" "pack"` response in the engine (crates/gay-core/src/pack_check.rs, the
   *  desktop's check) and serve its files as pack://<name>/...: the game's
   *  answer as JSON text. A name the game already has a package of is
   *  refused, as on the desktop (crates/gay-packages/src/runtime_packs.rs mount). */
  async loadPack(status, name, hash, bytes) {
    const mine = this.runtimePacks.get(name);
    if (!mine && status >= 200 && status < 300 && this.assetUrl(`pack://${name}/x`)) {
      return JSON.stringify({ ok: false, status, error: `http: the pack: pack://${name}/ is already one of the game's packages: load the pack by another name` });
    }
    const out = (await loadEngine()).httpPack(status, name, hash, bytes);
    const answer = JSON.parse(out.answer);
    if (!answer.ok) return out.answer;
    if (mine?.hash === answer.hash) return out.answer;
    const urls = new Map();
    for (const [path, b] of out.files) {
      if (!path.startsWith('assets/')) continue;
      urls.set(path.slice('assets/'.length), URL.createObjectURL(new Blob([b])));
    }
    if (!mine?.game) for (const u of mine?.urls.values() ?? []) URL.revokeObjectURL(u);
    this.runtimePacks.set(name, { hash: answer.hash, urls });
    // Files drawn from the old copy of this pack are stale now.
    if (mine) this.assetsChanged?.();
    return out.answer;
  }

  async init() {
    await loadRules();
    [this.prelude, this.driver] = await Promise.all(
      ['prelude.ys', 'driver.ys'].map((f) => fetch(new URL(f, this.srcUrl)).then((r) => r.text())));
    await Promise.all([this.loadData(), this.loadScenes(), this.loadSources().then(() => this.loadPacks())]);
    this.joinDataYaml();
  }

  /**
   * The game's src/*.ys and plugins/<name>/*.ys files (crates/gay-core/src/game/
   * `sources`), which load before main.ys (in load order: orderSources). sources.json lists them: serve.py,
   * build-artifact.sh and `bundle --web` write it; no file means none.
   */
  /**
   * The URL of assets/<file>, or for a `pack://<pack>/<path>` address
   * (crates/gay-core/src/packs.rs) the file under that package's assets/: the game's
   * plugins/<pack>/ or the built-in plugins/<pack>/ it requires, whichever
   * sources.json lists. Null for a package the game doesn't have.
   */
  assetUrl(file) {
    // The game's override first, else the package's rename, which the
    // game's override of the new address still applies to (crates/gay-core/src/pack_override.rs redirect).
    const over = redirect(this.packOverrides, file);
    let moved = file;
    if (over === file) {
      const m = renamedFrom(this.packRenamed, file);
      if (m) {
        moved = redirect(this.packOverrides, m.file);
        if (!(this.renamedWarned ??= new Set()).has(m.old)) {
          this.renamedWarned.add(m.old);
          const pack = m.old.match(/^pack:\/\/([^/]+)\//)?.[1];
          this.log(`warning: ${m.old} was renamed in ${pack}'s plugin.yaml (renamed:): reading ${m.file}; use the new address`);
        }
      }
    } else moved = over;
    file = moved;
    // A pack loaded at run time (loadPack) comes first, as on the desktop.
    const run = /^pack:\/\/([^/]+)\/(.+)$/.exec(file);
    const mounted = run && this.runtimePacks?.get(run[1]);
    if (mounted) {
      const url = mounted.urls.get(run[2]);
      // A file the pack doesn't have: a URL that answers 404, so it draws as missing.
      return new URL(url ?? `plugins/${run[1]}/assets/${run[2]}`, this.gameUrl);
    }
    const dir = packDir(file, [...(this.sources ?? []), ...(this.pluginManifests ?? [])].map((f) => f.name));
    // A file the studio has as bytes of its own (a zip it opened): its blob: URL.
    if (dir === undefined) return new URL(this.fileUrls?.get(`assets/${file}`) ?? `assets/${file}`, this.gameUrl);
    return dir && new URL(dir, this.gameUrl);
  }

  /** Why a pack address has no file (see assetUrl). */
  packProblem(file) {
    const m = /^pack:\/\/([^/]+)\//.exec(file);
    return m ? `${file}: the game has no plugin ${JSON.stringify(m[1])} (plugins/${m[1]}/, or a built-in one in config's requires:)`
      : `${JSON.stringify(file)}: a pack address is pack://<package>/<path>`;
  }

  /** The id of the game's package files, from its plugins.lock (none: null),
   *  for the relay's check that everyone in a room has the same ones. After
   *  loadSources, which says whether the game has plugins at all. */
  async loadPacks() {
    this.packs = null;
    if (this.headless) return;
    try {
      let text = this.memFiles?.['plugins.lock'];
      if (text == null) {
        // Packages live in plugins/<name>/ (crates/gay-packages/src/pkg.rs), each with a .ys
        // file or a plugin.yaml there: without one, don't ask for a lock
        // most games don't have (#502).
        const named = [...this.sources, ...this.pluginManifests];
        if (!named.some((f) => f.name.startsWith('plugins/'))) return;
        const r = await gameFile(this, 'plugins.lock', { cache: 'no-cache' });
        text = r.ok ? await r.text() : '';
      }
      // Over the plugins it loads: sources.json lists only those.
      const loaded = [...new Set([...this.sources, ...this.pluginManifests].map((f) => /^plugins\/([^/]+)\//.exec(f.name)?.[1]).filter(Boolean))];
      this.packs = await net.packsId(text, loaded);
    } catch { this.packs = null; }
  }

  /** Load the modules of the game's kind: wasm plugins (#489) into its
   *  runtime, before its code: each from the page's own folder when it has
   *  one, else the server. Answers the error that stops the game, if any. */
  async loadWasmPlugins() {
    const manifests = (this.pluginManifests ?? []).filter((f) => f.name.startsWith('plugins/'))
      .map(({ name, text }) => ({ name: name.split('/')[1], text }));
    const wasm = JSON.parse(rules.wasmPlugins(JSON.stringify(manifests)));
    for (const p of wasm) {
      const file = `plugins/${p.name}/${p.module}`;
      let bytes = null;
      if (this.folder && this.folder.kind !== 'server') {
        bytes = await this.folder.readBytes(file.split('/')).catch(() => null);
      }
      if (!bytes) {
        try {
          const r = await gameFile(this, file, { cache: 'no-cache' });
          if (!r.ok) return `${file}: HTTP ${r.status} ${r.statusText}`;
          bytes = new Uint8Array(await r.arrayBuffer());
        } catch (e) {
          return `${file}: ${e.message}`;
        }
      }
      if (!this.ys.loadWasm) return `${file}: this runtime has no WebAssembly plugins`;
      const r = await this.ys.loadWasm(p.name, bytes, p.functions);
      if (r.error) return `${file}: ${r.error.replace(`${p.name}.wasm: `, '')}`;
    }
    await this.ys.keepWasm?.(wasm.map((p) => p.name));
    return null;
  }

  async loadSources() {
    this.sources = [];
    this.pluginManifests = [];
    try {
      // no-cache: a hot reload (web/host.js) must see the files as saved.
      const r = await gameFile(this, 'sources.json', { cache: 'no-cache' });
      if (!r.ok && r.status !== 404) this.log(`sources.json: HTTP ${r.status} ${r.statusText}`);
      const listed = r.ok ? await r.json() : [];
      // A hosted game's files in memory (web/host.js) lie over what the
      // server lists: theirs by name, and any they add.
      // The studio's edits (overlay) lie over them the same way.
      const mem = this.overlay || this.memFiles ? { ...this.overlay, ...this.memFiles } : null;
      const names = mergeSourceNames(listed, Object.keys(mem ?? {}));
      const files = await Promise.all(names.map(async (name) => {
        if (mem && name in mem) return { name, text: mem[name] };
        const f = await gameFile(this, name, { cache: 'no-cache' });
        if (!f.ok) throw new Error(`${name}: HTTP ${f.status}`);
        return { name, text: await f.text() };
      }));
      // The plugins' manifests come last; they are read apart from the code.
      this.sources = files.filter((f) => !isManifest(f.name));
      this.pluginManifests = files.filter((f) => isManifest(f.name));
    } catch (e) {
      this.sources = [];
      this.pluginManifests = [];
      this.log(`sources.json: ${e.message}`);
    }
  }

  /** data/*.yaml and .yml (the texts in scenes.json, by file name) join env.data beside
   *  data/*.json, as crates/gay-core/src/save.rs read_data reads them; a name in two files is an error. */
  joinDataYaml() {
    this.dataYamlFiles = {};   // name -> its file, for memoryFiles
    try {
      for (const [file, text] of Object.entries(this.sceneTexts?.data ?? {})) {
        const name = file.replace(/\.ya?ml$/, '');
        if (name in this.data) {
          const first = this.dataYamlFiles[name] ?? `${name}.json`;
          throw new Error(`data/${first} and data/${file} both give data "${name}": keep one`);
        }
        try {
          this.data[name] = loadYaml(text) ?? null;
        } catch (e) {
          throw new Error(`data/${file}: ${e.message}`);
        }
        this.dataYamlFiles[name] = file;
      }
    } catch (e) {
      this.sceneError = `[data] ${e.message}`;
      this.log(`data: ${e.message}`);
    }
  }

  /** data/*.json, joined into one data.json by serve.py and build-artifact.sh. */
  async loadData() {
    try {
      const r = await gameFile(this, 'data.json');
      // 404 means no data folder (a plain static host); anything else is worth a note.
      if (!r.ok && r.status !== 404) this.log(`data.json: HTTP ${r.status} ${r.statusText}`);
      this.data = r.ok ? await r.json() : {};
    } catch (e) {
      this.data = {};
      this.log(`data.json: ${e.message}`);
    }
    // The studio's edited data/*.json (overlay).
    for (const [path, text] of Object.entries(this.overlay ?? {})) {
      const m = /^data\/([^/]+)\.json$/.exec(path);
      if (!m) continue;
      try {
        this.data[m[1]] = JSON.parse(text);
      } catch (e) {
        this.log(`data/${m[1]}.json: ${e.message}`);
      }
    }
  }

  /**
   * scenes/, prefabs/, animations/, tilesets/ and particles/*.yaml plus input.yaml (crates/gay-core/src/scenes.rs), as one scenes.json:
   * parsed by `gay bundle --web`, or YAML text under "yaml" from
   * serve.py and build-artifact.sh, parsed here.
   */
  async loadScenes() {
    await loadRules();
    const none = { scenes: {}, prefabs: {}, animations: {}, tilesets: {}, particles: {}, vfx: {}, input: {}, lang: {}, dialogue: {}, story: {} };
    this.sceneError = null;
    try {
      const r = await gameFile(this, 'scenes.json');
      if (!r.ok && r.status !== 404) this.log(`scenes.json: HTTP ${r.status} ${r.statusText}`);
      let got = r.ok ? await r.json() : none;
      if (got.yaml && this.overlay) got.yaml = overlayYaml(got.yaml, this.overlay);
      this.sceneTexts = got.yaml ?? null;   // for the in-memory folder (see fs.js)
      // A bundle's scenes.json (or none), already parsed (and checked) by the
      // engine. The studio's edited scene files go over it, parsed below.
      let parsed = null;
      if (!got.yaml) {
        const edited = overlayYaml({}, this.overlay ?? {});
        // A bundle's data.json has its data/*.yaml in it already.
        if (r.ok) delete edited.data;
        if (!Object.keys(edited).length) {
          this.scenes = { ...none, ...got };
          return;
        }
        parsed = { ...none, ...got };
        got = { yaml: edited };
      }
      // dialogue/*.yarn and story/*.ir.json stay text: their plugins read them (crates/gay-core/src/scenes.rs).
      const out = { scenes: {}, prefabs: {}, animations: {}, tilesets: {}, particles: {}, vfx: {}, input: {}, lang: {}, dialogue: { ...got.yaml.dialogue }, story: { ...got.yaml.story } };
      // lang/<locale>.yaml: string tables, each a map (crates/gay-core/src/scenes.rs read_lang).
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
      // Packages' string tables go under the game's: the game's keys win
      // (crates/gay-core/src/scenes.rs). serve.py sends them as [{locale: text}] per package.
      for (const tables of got.yaml['pack-lang'] ?? []) {
        for (const [name, text] of Object.entries(tables)) {
          let v;
          try {
            v = loadYaml(text) ?? {};
          } catch (e) {
            throw new Error(`a plugin's lang/${name}.yaml: ${e.message}`);
          }
          if (typeof v === 'object' && !Array.isArray(v)) out.lang[name] = { ...v, ...(out.lang[name] ?? {}) };
        }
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
      if (parsed) {
        this.sceneTexts = got.yaml;
        for (const k of Object.keys(none)) out[k] = k === 'input' ? ('input' in got.yaml ? out.input : parsed.input) : { ...parsed[k], ...out[k] };
      }
      this.scenes = out;
      this.scenesProblem = null;
    } catch (e) {
      this.scenes = none;
      this.scenesProblem = e.message;   // for filesEdited
      this.log(`scenes.json: ${e.message}`);
    }
  }

  /** Scene files changed in the overlay (remote.js): read them again, and
   *  send what changed to the game as input.scene-edit in its next update
   *  (scene-edited, as `gay run` does when the files change on disk).
   *  Answers that edit, or null when nothing changed. */
  async filesEdited() {
    return this.exclusive(async () => {
      const old = this.scenes;
      const oldTexts = this.sceneTexts;
      await this.loadScenes();
      if (this.scenesProblem) {
        // A file that doesn't parse: the game keeps the scenes it has.
        [this.scenes, this.sceneTexts] = [old, oldTexts];
        throw new Error(this.scenesProblem);
      }
      const edit = sceneDiff(old, this.scenes);
      if (edit) this.sceneEditPending = mergeSceneEdit(this.sceneEditPending, edit);
      return edit;
    });
  }

  /** Every save slot of this game, as {slot: data}. */
  saves() {
    if (this.far) return structuredClone(this.far.saves);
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
   *  with "_save" (crates/gay-formats/src/save_slot.rs checks the effect). */
  save(fx) {
    let key, slot;
    try {
      ({ key, slot } = JSON.parse(rules.saveTarget(JSON.stringify(fx))));
    } catch (e) {
      this.log(e.message);
      return;
    }
    if (this.far) { this.far.save(slot, fx[key]); return; }
    const at = `${SAVE_PREFIX}${this.name}:${slot}`;
    try {
      if (fx[key] == null) localStorage.removeItem(at);
      else localStorage.setItem(at, JSON.stringify(fx[key]));
    } catch (e) {
      this.log(`${key}: ${e.message}`);
    }
  }

  /** Run fn with nothing else touching the state. The update loop, reloads,
   *  restarts and the REPL all go through this so they don't race.
   *  @template T @param {() => T | PromiseLike<T>} fn @returns {Promise<T>} */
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
    // A changed plugin manifest changes what the whole game sees.
    if (JSON.stringify(this.pluginManifests ?? []) !== this.loadedManifests) return { reload: true };
    if (files.length !== this.loadedFiles.size) return { reload: true };
    for (const f of files) {
      if (!this.loadedFiles.has(f.name)) return { reload: true };
    }
    const changed = files.filter((f) => this.loadedFiles.get(f.name) !== f.text);
    if (!changed.length) return { ok: true, changed: false };
    // A file without its `!ys-0` line is code only as part of the whole game.
    if (changed.some((f) => !/^\uFEFF?\s*!ys/.test(f.text))) return { reload: true };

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
    await loadRules();
    this.sourceText = text;
    const files = [...orderSources(this.sources ?? [], this.pluginManifests ?? [], text), { name: 'main.ys', text }];
    const t0 = performance.now();

    const oldInit = JSON.stringify(this.initShape ?? null);
    if (keepState && this.hasState && !this.loadFailed && this.loadedFiles) {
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

    // The prelude loads first, as its own program under its own name (an
    // error inside a prelude function names the prelude's line); then the
    // plugins line, the game's files and the driver.
    const prelude = `!ys-0\n${this.prelude.replace(/\n?$/, '\n')}=>: nil\n`;
    this.langSet = false;   // the prelude's engine-lang starts empty again
    const p = await this.ys.evalFile('prelude', prelude);
    let plugins;
    try {
      plugins = pluginSetup(files, this.pluginManifests ?? []);
    } catch (e) {
      this.error = e.message;
      this.loadFailed = true;   // as a bad scene file: the game doesn't start
      this.render();
      return false;
    }
    for (const w of plugins.warnings) this.log(`warning: ${w}`);
    this.plugins = plugins.names;
    const wasmError = await this.loadWasmPlugins();
    if (wasmError) {
      this.error = wasmError;
      this.loadFailed = true;
      this.render();
      return false;
    }
    this.loadedManifests = JSON.stringify(this.pluginManifests ?? []);
    const pre = plugins.line;
    const first = 1 + pre.replace(/\n$/, '').split('\n').length;
    const joined = rules.Sources.join(first, JSON.stringify(files.map(({ name, text }) => ({ name, text }))));
    const src = `!ys-0\n${pre}${joined.body}${this.driver}\n=>: nil\n`;
    const r = p.error ? { error: `prelude: ${p.error}` }
      : await this.ys.eval(src);
    this.stats.loadMs = performance.now() - t0;
    if (r.error) {
      this.error = joined.fixLines(r.error);
      joined.free();
      this.loadFailed = true;   // a restart keeps this error (web/host.js)
      this.render();
      return false;
    }
    this.error = this.sceneError ?? null;
    this.loadFailed = false;
    this.sourceMap?.free();
    this.sourceMap = joined;   // names the file of an error during a tick
    // The debugger's breakpoints follow the files to their new lines.
    if (this.ys.debugPaused && (await this.ys.debugState()).data?.on) {
      await this.ys.debug({ places: JSON.parse(joined.places()) });
    }
    this.reported = new Set();   // draw problems: report again after an edit
    if (this.ys?.inspectDefs) {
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
    const mergeInit = this.initShape != null && JSON.stringify(this.initShape) !== oldInit;
    return await this.finishLoad({ keepState, mergeInit });
  }

  // After a load: start the game, or with a kept state render it with the new
  // view(); when init changed, first add the keys a fresh init(env) has that
  // the state lacks (driver.ys engine-merge-init).
  async keepOrStart(keepState, mergeInit) {
    if (!(keepState && this.hasState)) return this.startNow();
    // The -env forms also keep env as engine-env, as the desktop does (crates/gay-core/src/game/).
    if (mergeInit) return this.step('engine-merge-init-env', [this.initEnv()], 'init');
    return this.step('engine-redraw', [], 'view');
  }

  /** For config requires: why this page lacks each capability in `need`,
   *  {name: why} (after probing what has to be loaded to know). A hosted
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
    return why;
  }

  /** Package files the game's config replaces (crates/gay-core/src/pack_override.rs): assetUrl
   *  and the data in env follow the map. Answers the warnings. */
  readOverrides(config) {
    const names = [...(this.sources ?? []), ...(this.pluginManifests ?? [])].map((f) => f.name);
    const packs = [...new Set(names.map((n) => n.match(/^plugins\/([^/]+)\//)?.[1]).filter(Boolean))];
    // Each plugin's manifest (plugins/<p>/plugin.yaml), for its renamed:.
    const manifests = (this.pluginManifests ?? []).map(({ name, text }) => ({ name: name.split('/')[1], text }));
    const o = JSON.parse(rules.packOverrides(JSON.stringify(config ?? null), JSON.stringify(packs), JSON.stringify(manifests)));
    this.packOverrides = o.map;
    this.packRenamed = o.renamed;
    return o.warnings;
  }

  async finishLoad({ keepState, mergeInit = false }) {
    await loadRules();
    const cfg = flatConfig(await this.ys.eval('=>: (if (resolve (quote config)) (config) {})'));
    if (cfg.error) this.error = `config(): ${cfg.error}`;
    else {
      try {
        const warning = rules.checkEngine(JSON.stringify(cfg.data?.engine ?? null));
        if (warning) this.log(`warning: ${warning}`);
      } catch (e) {
        this.error = `config(): ${e.message}`;
      }
    }
    if (!cfg.error) for (const w of pluginConfigWarnings(cfg.data, this.plugins ?? [])) this.log(`warning: ${w}`);
    if (!cfg.error) {
      for (const w of this.readOverrides(cfg.data)) {
        if (!this.overrideWarned?.has(w)) this.log(`warning: config: ${w}`);
        (this.overrideWarned ??= new Set()).add(w);
      }
    }
    if (!this.error) {
      const need = cfg.data?.requires ?? null;
      // The capabilities the loaded plugins' manifests require, [[cap, plugin]].
      const ms = (this.pluginManifests ?? []).map(({ name, text }) => ({ name: name.split('/')[1], text }));
      const needs = JSON.parse(rules.pluginCapabilities(JSON.stringify(ms), JSON.stringify(this.plugins ?? [])));
      const why = await this.missingCapabilities([...(Array.isArray(need) ? need : []), ...needs.map(([c]) => c)]);
      // The built-in plugins loaded and the game's own plugins (one stands
      // in for the built-in of its name), as on the desktop.
      const req = rules.checkRequires(JSON.stringify(need), JSON.stringify(why), JSON.stringify(this.plugins ?? []), JSON.stringify(needs));
      if (req) this.error = `config(): ${req}`;
    }
    if (!cfg.error) {
      this.config = { ...this.config, ...cfg.data };
      this.writtenConfig = cfg.written;
      this.audio.buses(cfg.data.buses ?? null); // the audio buses, built or changed (web/audio.js)
      this.configRate = this.config['tick-rate'];
      if (this.desk && this.config['window-moves'] === true) this.desk.used = true;
      // A tick-rate effect outlasts a reload, as on the desktop.
      if (this.rateOverride != null) this.config['tick-rate'] = this.rateOverride;
      // config servers with ?server.NAME= in place (crates/gay-http/src/lib.rs servers):
      // env.servers, and their hosts join the http allow-list.
      const sv = JSON.parse(rules.httpServers(JSON.stringify(this.config.servers ?? null),
        JSON.stringify(serverOverrides(globalThis.location?.search))));
      for (const w of sv.warnings) {
        if (!this.overrideWarned?.has(w)) this.log(`warning: ${w}`);
        (this.overrideWarned ??= new Set()).add(w);
      }
      this.servers = sv.servers;
      this.serverHosts = sv.hosts;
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
    const hdr = this.renderer?.setHdr?.(this.config.hdr === true);
    if (hdr) this.log(`config: ${hdr}`);
    const see = this.renderer?.setTransparent?.(this.config.transparent === true);
    if (see) this.log(`config: ${see}`);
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
      seed: seed % 2147483648, engine: rules.engineVersion(), platform: 'web', mode: 'run', width: this.config.width, height: this.config.height,
      // Online, every machine starts with no save slots, so init sees the same env.
      saves: this.net || this.headless ? {} : this.saves(), data: this.data,
      scenes: overrideData(this.packOverrides, this.packRenamed, { ...this.scenes.scenes, ...this.sceneOverrides?.scenes }),
      prefabs: overrideData(this.packOverrides, this.packRenamed, { ...this.scenes.prefabs, ...this.sceneOverrides?.prefabs }),
      animations: overrideData(this.packOverrides, this.packRenamed, { ...this.scenes.animations, ...this.sceneOverrides?.animations }),
      tilesets: overrideData(this.packOverrides, this.packRenamed, { ...this.scenes.tilesets, ...this.sceneOverrides?.tilesets }),
      particles: overrideData(this.packOverrides, this.packRenamed, { ...this.scenes.particles, ...this.sceneOverrides?.particles }),
      vfx: overrideData(this.packOverrides, this.packRenamed, { ...this.scenes.vfx, ...this.sceneOverrides?.vfx }),
      input: this.sceneOverrides?.input ?? this.scenes.input ?? {},
    };
    // config servers, only when the game lists some (crates/gay-core/src/game/ env).
    if (Object.keys(this.servers ?? {}).length) env.servers = this.servers;
    // dialogue/*.yarn as text, only when there are some (crates/gay-core/src/game/ env).
    if (Object.keys(this.scenes.dialogue ?? {}).length) env.dialogue = this.scenes.dialogue;
    // story/*.ir.json the same way, for the avg plugin.
    if (Object.keys(this.scenes.story ?? {}).length) env.story = this.scenes.story;
    if (this.net) env.net = net.netEnv(this.net.lock.me, this.net.lock.players, this.net.start);
    if (this.lobbyEnv) env.lobby = this.lobbyEnv;
    if (this.pageEnv && !this.net) Object.assign(env, this.pageEnv);
    if (this.edit) env.edit = this.edit;
    else if (this.sceneOverrides?.edit) env.edit = this.sceneOverrides.edit;   // a hosted game under the scene editor
    return env;
  }

  async startNow(seed = this.seed ?? 1) {
    this.starts++;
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
    this.loadRequests = [];
    this.fsEvents = {};
    this.watches.clear();
    this.http.reset();
    this.sourceSet?.reset();
    this.notifier?.reset();
    this.videos?.reset();
    this.audio.stopVoices(); // a restart stops the game's voices
    this.particleEdits = {};
    await this.refreshParticles();
    await this.step('engine-start-env', [env], 'init');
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

  /** Call a driver function (see crates/gay-core/src/driver.ys) and take the view and fx. */
  async step(fn, args, what) {
    const t0 = performance.now();
    // On ysc with the wgpu renderer the view comes packed, and the renderer
    // and hosted games' viewports (web/host.js) read the bytes as they are.
    const packed = this.ys.callView && this.renderer && fn !== 'engine-advance';
    const r = packed ? await this.ys.callView(fn, ...args) : await this.ys.call(fn, ...args);
    this.stats.lastMs = performance.now() - t0;
    if (what === 'update') await this.traceTick(t0, 'tick');
    // A window's size comes from its canvas in the view, which may be new this tick.
    if (fn === 'engine-advance' && r.data?.fx?.some((fx) => 'window' in fx)) {
      this.viewLate = true;
      await this.freshView();
    }
    this.take(r, what);
    await this.applyPhysics();
    await this.applyLocaleFx();
  }

  /** Apply the physics effects the last step returned, as crates/gay-core/src/game/ does. */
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
   *  (the page's own code); the wgpu renderer and viewports() read the
   *  bytes. The engine's module unpacks it (crates/gay-render/src/packed.rs): a packed view
   *  only comes with the renderer, so the module is loaded. */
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
      this.error = `${what}(): ${this.sourceMap ? this.sourceMap.fixSites(r.error) : r.error}`;
      return;
    }
    const d = r.data || {};
    this.hasState = true;
    this.viewLate = !r.viewBytes && !('view' in d);   // engine-advance has none
    if (r.viewBytes) {
      this.viewBytes = r.viewBytes;
    } else if (!this.viewLate) {
      this.view = Array.isArray(d.view) ? d.view : d.view == null ? [] : [d.view];
    }
    for (const fx of d.fx || []) {
      if (typeof fx.physics === 'string') this.physicsFx.push(fx);
      else if (isLocaleEffect(fx)) this.localeFx.push(fx);
      // Picks from init and update are answered in the next input (as on the
      // desktop).
      else if ('pick' in fx && !('sound' in fx)) { if (what !== 'view') this.picks.push(fx); }
      // fs requests, from init too, are answered in the next input.
      else if (typeof fx.fs === 'string') this.fsRequests.push(fx);
      // load requests are answered in the next input, from the slots as saved
      // now (online and hosted games have none: init sees no saves there).
      else if ('load' in fx) this.loadEffect(fx);
      // http requests go out now; an input after the answer came brings it.
      else if (isHttpEffect(fx)) this.httpEffect(fx);
      else if (isSourceEffect(fx)) this.sourceEffect(fx);
      else if ('video' in fx) this.videoEffect(fx);
      else if (typeof fx.notify === 'string') this.notifyEffect(fx);
      else if ('secret' in fx) this.secretEffect(fx);
      else if ('game' in fx) { if (!this.headless) this.gameFx.push(fx); }
      else if ('pack-forget' in fx) { if (!this.headless) this.keptGames.forget(fx['pack-forget']); }
      // A hosted game's messages to its host (web/host.js), else to a page that listens (the studio's onToHost).
      else if ('to-host' in fx) { if (what === 'update') { if (this.headless) (this.toHost ??= []).push(fx['to-host']); else this.onToHost?.(fx['to-host']); } }
      else this.effect(fx);
    }
  }

  /** The "load" effect: keep the slot name for the next input's load. */
  loadEffect(fx) {
    if (this.net || this.headless) {
      this.log('load: saves are off in online and hosted games: request dropped');
    } else if (typeof fx.load === 'string' && /^[A-Za-z0-9_-]+$/.test(fx.load)) {
      this.loadRequests.push(fx.load);
    } else {
      this.log(`load: wants a slot name (letters, digits, - and _), got ${JSON.stringify(fx.load)}`);
    }
  }

  /** Answer the last update's load requests as input.load, {slot: data}
   *  (null for an empty slot), unless the input already has one. */
  answerLoad(input) {
    if (!this.loadRequests.length) return;
    const slots = this.loadRequests;
    this.loadRequests = [];
    if (input.load !== undefined) return;
    const saved = this.saves();
    input.load = Object.fromEntries(slots.map((n) => [n, saved[n] ?? null]));
  }

  /** Send an http effect (http.js; the engine's module checks it). Online games and hosted games drop
   *  them, as on the desktop: every machine would get its own answer. */
  httpEffect(fx) {
    if (this.net) { this.log('[http] requests are off in online games: 1 dropped'); return; }
    if (this.headless || this.far?.silent) return;
    const allow = this.serverHosts?.length ? [...[].concat(this.config.http ?? []), ...this.serverHosts] : this.config.http;
    this.http.request(fx, allow, (m) => this.log(m), () => this.secrets().all());
  }

  /** Run a `source` effect (#490, crates/gay-core/src/plugin_sources.rs in the engine's
   *  module): a compiled-in plugin's source answers in a later input's
   *  `sources`. Online and hosted games drop them, as on the desktop. */
  sourceEffect(fx) {
    if (this.net) { this.log('[source] sources are off in online games: 1 dropped'); return; }
    if (this.headless || this.far?.silent) return;
    const m = loadedEngine();
    if (!m) { this.log('[source] the engine\'s module is not loaded: 1 dropped'); return; }
    this.sourceSet ??= new m.SourceSet();
    this.sourceSet.setManifests(JSON.stringify((this.pluginManifests ?? []).map(({ name, text }) => ({ name: name.split('/')[1], text }))));
    this.sourceSet.take(JSON.stringify(fx), JSON.stringify(this.config ?? null));
  }

  /** The `video` effect and the videos' tick: web/video.js. */
  videoEffect(fx) { gameVideoEffect(this, fx); }
  videoTick(input, dt) { gameVideoTick(this, input, dt); }

  /** The `notify` effect (web/notify.js; crates/gay-core/src/notify.rs on the desktop): the
   *  Notification API, `ask` answered in a later input's `notify`. Online
   *  games drop it and hosted games print it, as on the desktop. */
  notifyEffect(fx) {
    if (this.net) { this.log('[notify] notifications are off in online games: 1 dropped'); return; }
    let op;
    try { op = checkNotify(fx); } catch (e) { this.log(e.message); return; }
    if (this.headless || this.far?.silent) {
      if (op.op === 'show') this.log(`[notify] ${op.id}${op.inSecs > 0 ? ` in ${op.inSecs}s` : ''}: ${op.title} | ${op.body}`);
      else if (op.op === 'cancel') this.log(`[notify] cancel ${op.id ?? 'all'}`);
      else if (op.op === 'login') this.log(`[notify] login ${op.on ? 'on' : 'off'}`);
      return;
    }
    this.notifier ??= new Notifier({ log: (m) => this.log(m) });
    this.notifier.take(op, this.config?.title ?? this.name);
  }

  /** Put `ask`'s answer into input.notify (an input that has one keeps it). */
  answerNotify(input) {
    this.notifier?.answerInto(input);
  }

  /** Put the sources' answers and stream events into input.sources (an
   *  input that has some already keeps them). */
  answerSources(input) {
    const a = this.sourceSet?.answer();
    if (a !== undefined && input.sources === undefined) input.sources = JSON.parse(a);
  }

  /** The game's secrets (web/secrets.js), opened the first time one is
   *  needed. */
  secrets() {
    // `secrets: passkey` in config: unlocked with a passkey (WebAuthn PRF).
    this.secretVault ??= new SecretVault(this.name, {
      log: (m) => this.log(m),
      passkey: this.config?.secrets === 'passkey' ? new Passkey(this.name) : null,
    });
    return this.secretVault;
  }

  /** The `secret` effect: keep, make or forget one secret in page storage. Off
   *  in online and hosted games, as on the desktop. */
  secretEffect(fx) {
    if (this.net) { this.log('[secret] secrets are off in online games: 1 dropped'); return; }
    if (this.headless) return;
    const r = JSON.parse(rules.secretSet(JSON.stringify(fx)));
    if (r.error) { this.log(`[secret] ${r.error}`); return; }
    const kept = r.make ? this.secrets().make(r.name, r.most) : this.secrets().set(r.name, r.value, r.most);
    kept.then((err) => { if (err) this.log(`[secret] ${err}`); });
  }

  /** Send the editor game a command (crates/gay/src/tools/editcmd.rs; docs/editor.md,
   *  "Commands for agents and scripts"): resolves with its cmd-reply. */
  command(c) {
    return new Promise((resolve) => { this.cmds.push({ c, resolve }); });
  }

  /** A message from the page (the studio, web/edit.js) in the next update's input.from-host. */
  toPage(msg) { (this.pageInbox ??= []).push(msg); }

  effect(fx) {
    if ('log' in fx) { const t = typeof fx.log === 'string' ? fx.log : JSON.stringify(fx.log); this.log(t); this.onLogEffect?.(t); /* web/remote.js */ }
    if ('cmd-reply' in fx && this.cmdSent) {
      this.cmdSent = false;
      this.cmds.shift()?.resolve(fx['cmd-reply']);
    }
    // sound, sound-stop, music, volume and bus. Catching up plays no one-shots
    // from the past (voices still follow); a muted hosted game plays nothing.
    // A sound's `at` counts from the nominal time of the tick that made it.
    const rate = this.config['tick-rate'];
    this.audio.effect(fx, this.quiet, !!this.muted, rate ? this.tick / rate : undefined);
    if ('tick-rate' in fx) {
      const n = fx['tick-rate'];
      if (Number.isInteger(n) && n >= 0 && n <= 1000) this.config['tick-rate'] = this.rateOverride = n;
      else this.log(`tick-rate wants a whole number from 0 to 1000: ${JSON.stringify(fx)}`);
    }
    // A hosted game can't retitle, save to, quit or fullscreen its host's
    // page, or change its clipboard or cursor. Its host's renderer makes its meshes.
    if (this.headless) { if ('update-again' in fx || 'wake-in' in fx) this.schedule(fx); return hostMeshEffect(this, fx); }
    if ('mesh-make' in fx || 'mesh-free' in fx) this.renderer?.meshEffect(JSON.stringify(fx));
    if (typeof fx['image-drop'] === 'string') this.renderer?.dropImage(fx['image-drop']);
    if ('title' in fx) document.title = fx.title;
    if ('save' in fx || '_save' in fx) this.save(fx);
    if ('quit' in fx && this.far) this.far.end();
    else if ('quit' in fx) { this.running = false; this.videos?.pause(); this.log('quit'); }
    if ('ask-close' in fx) this.askClose(fx['ask-close'] === true);
    if ('fullscreen' in fx) this.setFullscreen(fx.fullscreen);
    if ('lobby' in fx) this.lobbyEffect(fx);
    if ('copy' in fx) {
      const t = typeof fx.copy === 'string' ? fx.copy : JSON.stringify(fx.copy);
      navigator.clipboard?.writeText(t).catch((e) => this.log(`copy: ${e.message}`));
    }
    if ('open' in fx) this.openEffect(fx.open);
    if ('update-again' in fx || 'wake-in' in fx) this.schedule(fx);
    if ('cursor' in fx) this.setCursor(fx);
    if ('ime' in fx) this.setIme(fx.ime);
    if (this.desk && ('window' in fx || 'window-close' in fx)) this.desk.effect(fx);
    if ('window-drag' in fx) this.desk?.dragUnderMouse(this.lastMouse, fx['window-drag']);
    if ('content-scale' in fx) this.setContentScale(fx['content-scale']);
    if ('font-fallback' in fx) this.setFontFallback(fx['font-fallback']);
    // Like sounds, no rumbles from the past while catching up.
    if ('rumble' in fx && !this.quiet) this.rumble(fx);
  }

  /** `update-again` and `wake-in` (#477, #492): one more update of a
   *  turn-based game straight away, or after some seconds, as on the
   *  desktop (crates/gay/src/app/ schedule). Online games run in turns: not there. */
  schedule(fx) {
    if (this.config['tick-rate'] !== 0 || this.net) return;
    if ('update-again' in fx && fx['update-again'] !== false) this.again = true;
    if ('wake-in' in fx) {
      const v = fx['wake-in'];
      if (typeof v === 'number' && Number.isFinite(v) && v >= 0) {
        const secs = Math.min(v, MAX_WAKE_IN);
        // A hosted game's is counted down by its host's time (web/host.js advance).
        if (this.headless) this.wakeIn = secs; else this.wakeAt = performance.now() + secs * 1000;
      } else if (v == null || v === false) this.wakeAt = this.wakeIn = null;
      else this.log(`wake-in wants seconds (0 or more), or null to cancel, not ${JSON.stringify(v)}`);
    }
  }

  againDue(now) { return !!this.again && (this.againLast == null || now - this.againLast >= AGAIN_EVERY_MS); }
  timerDue(now) { return this.wakeAt != null && now >= this.wakeAt; }

  /** The `open` effect: an http, https or mailto address in a new tab. Not
   *  while catching up or online (every machine runs every player's update).
   *  A browser opens a tab only soon after a click or key press, so when it
   *  blocks this one the next press on the page opens it. */
  openEffect(v) {
    const url = openUrl(v);
    if (typeof url !== 'string') { this.log(url.error); return; }
    if (this.net) { this.log(`[open] ${url}: off in online games`); return; }
    if (this.quiet) return;
    this.log(`[open] ${url}`);
    // Not the `noopener` feature: with it, window.open says null even when
    // it opened the tab, so a blocked one could not be told apart.
    const w = window.open(url, '_blank');
    if (w) { w.opener = null; return; }
    if (this.pendingOpen === undefined) {
      const go = () => {
        const u = this.pendingOpen;
        this.pendingOpen = undefined;
        removeEventListener('pointerdown', go, true);
        removeEventListener('keydown', go, true);
        const w = u ? window.open(u, '_blank') : null;
        if (w) w.opener = null;
      };
      addEventListener('pointerdown', go, true);
      addEventListener('keydown', go, true);
    }
    this.pendingOpen = url;
  }

  /** The `ime` effect: {x y w h}, the text caret in canvas pixels, allows the
   *  IME there (see attachIme); false ends it. */
  setIme(v) {
    const n = (k) => (v && typeof v === 'object' && Number.isFinite(v[k]) ? v[k] : null);
    const rect = n('x') !== null && n('y') !== null && n('w') !== null && n('h') !== null ? { x: n('x'), y: n('y'), w: n('w'), h: n('h') } : null;
    if (!rect && v !== false && v !== null) this.log(`ime wants {"x" 0 "y" 0 "w" 2 "h" 12} or false, not ${JSON.stringify(v)}`);
    this.ime = rect;
    this.canvas.imeSync?.(this);
  }

  /** IME composition text (input.preedit): `cursor` is [from to] in characters or null;
   *  empty text ends it. */
  imePreedit(text, cursor) {
    const next = text ? { text, cursor } : null;
    if (JSON.stringify(next) === JSON.stringify(this.preedit)) return;
    this.preedit = next;
    this.preeditChanged = true;
  }
  /** Text an IME committed: typed text, and the composition is over. `keepPreedit` for
   *  text that came with no composition. */
  imeCommit(text, keepPreedit = false) {
    const t = [...text].filter((c) => c >= ' ' && c !== '\x7f').join('');
    if (t) this.edge(() => { this.typed += t; });
    if (!keepPreedit) this.imePreedit('', null);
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

  /** The `font-fallback` effect: draw the CJK characters a font lacks with
   *  the browser's fonts in a style (auto, zh-hans, zh-hant, ja, ko), or off
   *  (web/fallback-font.js). The same style again does nothing. */
  setFontFallback(v) {
    const style = fallbackStyle(v);
    if (style === undefined) {
      this.log(`font-fallback wants auto, zh-hans, zh-hant, ja, ko or off, not ${JSON.stringify(v)}`);
      return;
    }
    if (style === this.fontFallback) return;
    this.fontFallback = style;
    this.renderer?.setFontFallback?.(style ? fallbackRasterizer(style) : null);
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
    const css = cursorCss(fx.cursor, (name) => this.assetUrl(`${name}.png`)?.href ?? '');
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
      this.typed !== '' || this.pasted !== '' || this.preeditChanged || this.resized || !!this.desk?.changed || [...this.pads.values()].some((p) => p.pressed.size) ||
      [...this.touches.values()].some((t) => t.pressed || t.released);
  }

  /** hasEdge, plus with config `wake: [mouse-move]` the mouse moving or a
   *  mouse button let go (as Input::wakes in crates/gay-core/src/input.rs). */
  wakes() {
    const mouseMove = Array.isArray(this.config.wake) && this.config.wake.includes('mouse-move');
    return this.hasEdge() ||
      (mouseMove && (this.moved || Object.keys(this.released).some((k) => k.startsWith('mouse-'))));
  }

  /** The input map for update(); the same shape as crates/gay-core/src/input.rs. */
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
    // windows, monitors, window-moves, window-closed (as crates/gay-desktop/src/desk.rs).
    const desk = this.desk?.input();
    if (desk) {
      Object.assign(input, desk);
      if (this.desk.mouseIn) input.mouse.window = this.desk.mouseIn;
    }
    if (this.pasted) input.paste = this.pasted;
    if (this.woke) input.woke = this.woke;
    this.woke = null;
    if (this.preedit) input.preedit = { text: this.preedit.text, cursor: this.preedit.cursor };
    this.audio.fill(input);
    this.pressed = {}; this.released = {}; this.repeated = {}; this.typed = '';
    this.pasted = ''; this.clicks = 0; this.moved = false; this.preeditChanged = false;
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
   *  (crates/gay-render/src/draw/) in the wgpu renderer. */
  answerPicks(input) {
    if (!this.picks.length) return;
    const picks = this.picks;
    this.picks = [];
    // Answered by the renderer (crates/gay-render/src/draw/ answer_picks), as on the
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

  /** Where the view's viewport commands show its hosted games (web/host.js). */
  viewports() {
    if (!this.hosts.used) return [];   // no hosted game, nothing shown
    const shapes = this.hosts.shapes();
    return this.packed ? viewports(null, shapes, this.packed) : viewports(this.view, shapes);
  }

  /** Where fs effects work: the folder given to the constructor or to
   *  useFolder, else the game's folder through serve.py, else the game's
   *  files in memory. */
  async getFolder() {
    if (!this.folder) {
      this.folder = await ServerFolder.probe(this.gameUrl);
      if (!this.folder) {
        this.folder = new MemoryFolder(this.memoryFiles(await loadEngine(), await this.shippedFiles()));
        this.log('fs: files are kept in memory here (game.folder.download() saves what was written)');
      }
    }
    // fs "code" requests (the editor's Code tool) are worked out by ysc,
    // with this page's prelude.
    this.folder.codeIntel ??= (r, files) =>
      codeRequest(r, files, this.prelude ?? '', this.ys?.wasmUrl);
    // fs write and save-as of a canvas (#688), and of the screen: read back from the renderer.
    Object.assign(this.folder, reports(this), this.folder.canvasPng ? null : pictures(this));
    if (this.folder.user === undefined) this.folder.user = await this.userFolder(this.folder);
    return this.folder;
  }

  /** Where user:// paths are (crates/gay-core/src/files.rs Files::user): the game's user/
   *  folder through serve.py, like `gay run`; else the page's
   *  private storage (OPFS), under gay-engine/<game>/user, which stays
   *  across visits like the save slots; else memory. The editor game has
   *  none; a hosted game without serve.py keeps them in memory, like its
   *  saves. */
  async userFolder(folder) {
    if (this.edit) return null;
    if (folder.kind === 'server') return new ServerFolder(new URL('user/', folder.base));
    if (!this.headless && !this.far) {
      try {
        return await opfsFolder(['gay-engine', this.name, 'user']);
      } catch (e) {
        this.log(`fs: user:// files are kept in memory here (${e.message ?? e})`);
      }
    }
    return new MemoryFolder();
  }

  /** fs effects work in this folder from now on (see fs.js). */
  useFolder(folder) { this.folder = folder; }  // getFolder gives it a user:// folder

  /** The game's files as the page has them, for an in-memory folder; data
   *  the page has no text of is written by the engine's writer
   *  (crates/gay-formats/src/yaml_out.rs, through `m`, the engine's module). */
  memoryFiles(m, shipped = {}) {
    const toYaml = (v) => m.yamlDump(JSON.stringify(v));
    const toJson = (v) => m.jsonDump(JSON.stringify(v));
    const files = {};
    // A data file the export ships keeps its own name: data/x.yaml is not also data/x.json (#495).
    const shippedData = new Set(Object.keys(shipped).filter((f) => /^data\/[^/]+\.(json|ya?ml)$/.test(f)).map((f) => f.slice(5).replace(/\.[^.]+$/, '')));
    for (const { name, text } of [...(this.sources ?? []), ...(this.pluginManifests ?? [])]) files[name] = text;
    if (this.sourceText != null) files['main.ys'] = this.sourceText;
    for (const [name, d] of Object.entries(this.data ?? {})) {
      const file = this.dataYamlFiles?.[name];
      if (file) files[`data/${file}`] = this.sceneTexts.data[file];
      else if (!shippedData.has(name)) files[`data/${name}.json`] = toJson(d);
    }
    // A package's data file (pack://<pack>/<name>) is in its own folder.
    const names = Object.keys(files);
    const where = (kind, name) => {
      const m = /^pack:\/\/([^/]+)\/(.+)$/.exec(name);
      if (!m) return `${kind}/${name}.yaml`;
      return packDir(`pack://${m[1]}/x`, names)?.replace(/assets\/x$/, `${kind}/${m[2]}.yaml`) ?? null;
    };
    for (const kind of SCENE_KINDS) {
      for (const [name, d] of Object.entries(this.scenes[kind] ?? {})) {
        const file = where(kind, name);
        if (file) files[file] = this.sceneTexts?.[kind]?.[name] ?? toYaml(d);
      }
    }
    for (const [name, d] of Object.entries(this.scenes.lang ?? {})) {
      // Tables that only packages have aren't the game's files.
      if (this.sceneTexts && !(name in (this.sceneTexts.lang ?? {}))) continue;
      files[`lang/${name}.yaml`] = this.sceneTexts?.lang?.[name] ?? toYaml(d);
    }
    if (typeof this.sceneTexts?.input === 'string') files['input.yaml'] = this.sceneTexts.input;
    else if (Object.keys(this.scenes.input ?? {}).length) files['input.yaml'] = toYaml(this.scenes.input);
    for (const [name, text] of Object.entries(this.scenes.dialogue ?? {})) files[`dialogue/${name}.yarn`] = text;
    for (const [name, text] of Object.entries(this.scenes.story ?? {})) files[`story/${name}.ir.json`] = text;
    // The files themselves, where the export ships them, in place of the
    // ones written from parsed data above (and the folders only they have).
    for (const [name, f] of Object.entries(shipped)) {
      if (name !== 'main.ys' && !this.sources?.some((s) => s.name === name) && !this.pluginManifests?.some((s) => s.name === name)) files[name] = f;
    }
    return files;
  }

  /** The game folder's files that `gay bundle --web` ships (fs.js
   *  shippedFiles), asked for once. None where there is no files.json. */
  shippedFiles() {
    return this.shipped ??= shippedFiles(this).catch((e) => (this.log(`files.json: ${e.message}`), {}));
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
    // The id each request is answered under (crates/gay-core/src/fs_check.rs request_id).
    const m = await loadEngine();
    const ids = reqs.map((r) => m.fsId(JSON.stringify(r)));
    // save-as, offer and open-file ask the player, and a bus takes time to record: answered in a later input.
    const plain = reqs.filter((r) => !isLater(r));
    for (const r of reqs) if (isLater(r)) this.answerLater(m, r);
    try {
      input.fs = plain.length ? await (await this.getFolder()).answer(plain, this.watches) : {};
    } catch (e) {
      input.fs = Object.fromEntries(plain.map((r) => [m.fsId(JSON.stringify(r)), { error: `fs: ${e.message ?? e}` }]));
    }
    // A change wins over the watch's own "ok" in the same input.
    Object.assign(input.fs, events);
    if (!Object.keys(input.fs).length) delete input.fs;
    // Code written (the editor's Code tool): hosted games hot reload, as a
    // hosted game on the desktop notices its files changing.
    const code = reqs.some((r, i) => r.fs === 'write' && /\.ys$/.test(String(r.path))
      && !input.fs?.[ids[i]]?.error);
    if (code && this.hosts.used) this.hosts.sourcesChanged();
    // An asset written (the editor sliced a sheet), its own or a hosted game's (play/assets/): the
    // renderer loads sprites and atlases again, as the desktop's renderer forgets them.
    const assets = reqs.some((r, i) => ['write', 'rename', 'delete', 'copy'].includes(r.fs)
      && [r.path, r.to].some((p) => typeof p === 'string' && /(^|\/)assets\//.test(p))
      && !input.fs?.[ids[i]]?.error);
    if (assets) this.assetsChanged();
  }

  /** Ask the player for a file, or record a bus (web/fs.js
   *  laterAnswer), and put the answer in a later input's fs, as a watched
   *  file's change. A hosted game can't. */
  async answerLater(m, r) {
    const id = m.fsId(JSON.stringify(r));
    let answer;
    try {
      if (this.headless) throw new Error(`${r.fs}: a hosted game can't ask the player for files or record`);
      const folder = await this.getFolder();
      const req = JSON.parse(m.fsCheck(JSON.stringify(r), !!folder.user));
      if (req.error != null) throw new Error(req.error);
      answer = await laterAnswer(this, m, folder, req);
    } catch (e) {
      answer = { error: e.message ?? String(e) };
    }
    if (answer) this.fsEvents[id] = answer;
  }

  /** Forget the renderer's loaded assets (this game's and its hosted
   *  games'), so changed files are fetched again. */
  assetsChanged() {
    this.fetching = new Set();
    this.renderer?.reloadAssets();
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

  /** One update. `sent` is an input to run it on in place of the page's own
   *  (a remote link's step, web/remote.js): it gets the answers the page
   *  owes the game (picks, files, http) as the page's own input would.
   *  `shown` false: no frame will show it as it is, so its view waits
   *  (freshView). */
  async update(dt, sent, shown = true) {
    if (this.error || !this.hasState || this.ys.debugPaused?.()) return;
    if (this.viewLate && this.viewWanted()) {
      await this.freshView();
      if (this.error) return;
    }
    feedCanvases(this);
    const t0 = performance.now();
    const input = sent ?? this.takeInput(dt);
    if (this.sceneEditPending) {
      // Scene files changed in the overlay (filesEdited), as the desktop's watch sends them.
      input['scene-edit'] = this.sceneEditPending;
      this.sceneEditPending = null;
      await this.noteParticleEdit(input['scene-edit']);
    }
    if (this.pageInbox?.length) { input['from-host'] = this.pageInbox; this.pageInbox = []; }
    if (this.cmds.length && !this.cmdSent) {
      input.cmd = this.cmds[0].c;
      this.cmdSent = true;
    }
    const places = await this.hostBefore(input);
    this.answerPicks(input);
    await this.answerFs(input);
    this.answerLoad(input);
    this.http.answer(input);
    this.answerSources(input);
    this.answerNotify(input);
    if (this.lobby) input.lobby = this.lastLobby = this.lobby.snapshot();
    this.far?.input(input);
    // Physics steps first, and update sees the result (see crates/gay-physics/src/lib.rs).
    const report = this.physics?.tick(dt);
    if (report) input.physics = JSON.parse(report);
    this.videoTick(input, dt);
    // A scene edit goes through engine-tick only.
    await this.step(shown || input['scene-edit'] ? 'engine-tick' : 'engine-advance', [input], 'update');
    if (!this.error) this.tick++;
    await this.watchMemory();
    await this.hostAfter(input, dt, places);
    this.timedTick(t0);
  }

  /** The view of the state as it is, when the last update left it for later. */
  async freshView() {
    if (!this.viewLate || this.error) return;
    await this.step('engine-redraw', [], 'view');
    this.lateMs += this.stats.lastMs;
  }

  /** Whether the next update reads the last one's view, shown or not: to
   *  answer picks and fs requests, to place hosted games and to feed `feedback` canvases.
   *  Other windows draw from it when they like. */
  viewWanted() {
    return this.picks.length > 0 || this.fsRequests.length > 0 || this.hosts.used || !!this.desk?.windows.size
      || (!this.gpuLost && !!this.renderer?.feeding?.(this.tick));
  }

  /** The update that started at t0 is done: keep its times, with those of a
   *  late view, which would have been in the tick before. */
  timedTick(t0) {
    const { lateMs } = this;
    this.lateMs = 0;
    this.frameHistory()?.tick(this.tick, performance.now() - t0 + lateMs, this.stats.lastMs + lateMs);
  }

  /** `stats.frames` (crates/gay-ys-host/src/frames.rs), once the engine module is loaded. */
  frameHistory() {
    if (!this.stats.frames && loadedEngine()) this.stats.frames = new (loadedEngine().FrameHistory)();
    this.stats.frames?.setRate(this.config['tick-rate'] || 0);
    return this.stats.frames;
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
    return this.viewports();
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
    const t0 = performance.now();
    await this.noteParticleEdit(input['scene-edit']);
    const report = this.physics?.tick(input.dt);
    if (report) input.physics = JSON.parse(report);
    this.videoTick(input, input.dt);
    await this.step('engine-tick', [input], 'update');
    if (!this.error) this.tick++;
    await this.watchMemory();
    this.timedTick(t0);
  }

  /** ysc's debugger (crates/gay-ys-host/src/debug.rs): turn it on, change it
   *  or off with cfg ({on, breakpoints, "break-next"}), then step ("into",
   *  "over", "out", "back", "continue", "pause") and ask for a value
   *  ({name, path}); answers {state, value}. Game::debug in crates/gay-core/src/game/.
   *  @param {{step?: string, value?: {name?: string, path?: any}, [cfg: string]: any}} [req] */
  async debugRequest({ step, value, ...cfg } = {}) {
    if (!this.ys.debug) return { state: { on: false, paused: false, problem: 'the debugger needs the ysc runtime' } };
    const places = this.sourceMap ? JSON.parse(this.sourceMap.places()) : [];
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

  /** While the profiler records a timeline, mark the update that started
   *  at t0 on it as `tick N` (crates/gay-core/src/game/ trace_tick). */
  async traceTick(t0, what) {
    if (this.profileTracing && this.ys.profileSpan) await this.ys.profileSpan(`${what} ${this.tick + 1}`, t0);
  }

  /** While the profiler is on, a memory sample once a game second (every
   *  tick-rate ticks), as crates/gay-core/src/memprof.rs sample does on the desktop. */
  async watchMemory() {
    if (!this.mem?.on || this.error || this.tick % Math.max(1, this.config['tick-rate'] || 0)) return;
    const s = await this.memorySample();
    this.mem.push(s.tick, s.stateBytes, s.heapBytes);
  }

  /** The state's size and the page's wasm memory now. */
  async memorySample() {
    const [b, m] = await Promise.all([this.ys.stateBytes(), this.ys.memory()]);
    return { tick: this.tick, stateBytes: b.data ?? 0, heapBytes: m.used };
  }

  /** The memory profiler's samples (crates/gay-ys-host/src/memory.rs). */
  memoryWatch() { return (this.mem ??= new (loadedEngine().MemoryWatch)()); }

  /** The report's `memory` section: a sample taken now, the samples so
   *  far, the state's largest parts and the growth check. */
  async memorySection() {
    const n = await this.memorySample();
    const state = JSON.stringify((await this.ys.stateMemory()).data ?? null);
    return JSON.parse(this.memoryWatch().section(n.tick, n.stateBytes, n.heapBytes, state, this.config['tick-rate'] || 0));
  }

  /** ysc's profiler: {on} turns it on or off, {take} answers the rows
   *  (places in the game's files), frames, each update's times since it
   *  was turned on, and memory; with {report: true} also the report (call
   *  tree too, its keys in the desktop's order), folded stacks and trace events
   *  (crates/gay-ys-host/src/profile.rs), and with {trace} it records a timeline (or stops).
   *  @param {{on?: boolean, take?: boolean, report?: boolean, trace?: boolean}} [req] */
  async profileRequest({ on, take, report, trace } = {}) {
    const frames = take && this.frameHistory() ? JSON.parse(this.stats.frames.report()) : undefined;
    if (on === true) { this.frameHistory()?.clear(); this.profileTick = this.tick; }
    if (!this.ys.profile) return { problem: 'the profiler needs the ysc runtime', frames };
    const m = loadedEngine();
    let files, memory;
    if (take) {
      if (this.ys.stateMemory) memory = await this.memorySection();
      const all = this.ys.profileTakeAll
        ? (await this.ys.profileTakeAll()).data
        : { functions: (await this.ys.profileTake()).data };
      files = JSON.parse(m.profileFiles(JSON.stringify(all ?? null), (file, line) => this.profilePlace({ file, line }),
        Math.max(0, this.tick - (this.profileTick ?? 0)), !!report, this.stats.gpuMs ?? undefined, this.config.title ?? 'GAY Engine'));
      this.profileTick = this.tick;
    }
    if (typeof on === 'boolean') {
      await this.ys.profile(on);
      if (this.ys.stateBytes) this.memoryWatch().set((this.profiling = on) || this.perf.shown);
    }
    if (typeof trace === 'boolean' && this.ys.profileTrace) {
      this.profileTracing = !!(await this.ys.profileTrace(trace ? m.traceCalls() : 0)).data;
    }
    if (on === false) this.profileTracing = false;
    if (!files?.report) return { rows: files?.rows, frames, memory };
    const { functions, stacks, gpu, ...sums } = files.report;
    return { ...files, frames, memory, report: { ...sums, frames, memory, gpu, functions, stacks } };
  }

  /** A profile row with its place in the game's files (crates/gay-core/src/game/debug.rs profile_take_all). */
  profilePlace(r) {
    if (r.file === 'ys') {
      const m = JSON.parse(this.sourceMap?.mapLine(r.line) ?? 'null');
      return m ? { ...r, file: m.name, line: m.line } : { ...r, file: 'engine', line: 0 };
    }
    // A hot reload compiles each changed file under its own name: the place is the file's already.
    if (r.file !== 'prelude') return this.loadedFiles?.has(r.file) || this.sources?.some((f) => f.name === r.file) ? r : { ...r, file: 'engine', line: 0 };
    if (!this.preludeModules()) return r;   // prelude:LINE
    const p = loadedEngine().preludePlace(r.line);
    return p ? { ...r, ...p } : { ...r, file: 'engine', line: 0 };
  }

  /** The prelude's modules ([[file, lines], ...]) when the engine module's
   *  list matches the prelude this page loaded, else null: a page served
   *  from crates/gay-core/prelude/ after a module changed, with the wasm not built
   *  again, would name the wrong modules. */
  preludeModules() {
    if (this.preludeModulesFor !== this.prelude) {
      this.preludeModulesFor = this.prelude;
      let modules = null;
      try { modules = JSON.parse(loadedEngine()?.prelude_modules?.() ?? 'null'); } catch { /* an older module */ }
      const lines = (this.prelude ?? '').replace(/\n?$/, '\n').split('\n').length - 1;
      this.preludeModulesList = modules && modules.reduce((a, m) => a + m[1], 0) === lines ? modules : null;
    }
    return this.preludeModulesList;
  }

  /** Hand particles/ (with overrides and live edits, and the frame clips
   *  in animations/) to the prelude's particle-registry, when they changed
   *  (crates/gay-core/src/game/ refresh_particles). */
  async refreshParticles() {
    const from = {};
    for (const kind of ['particles', 'animations', 'vfx']) {
      const files = { ...this.scenes[kind], ...this.sceneOverrides?.[kind] };
      for (const [k, v] of Object.entries(this.particleEdits[kind] ?? {})) {
        if (v == null) delete files[k]; else files[k] = v;
      }
      from[kind] = overrideData(this.packOverrides, this.packRenamed, files);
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
    const gp = gpuParticles();
    if (gp != null) this.renderer.setGpuParticles?.(gp);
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

  /** Play online (see crates/gay/src/network/net.rs): join the room at the relay `url`, wait for
   *  the other players, and restart the game with the room's seed and
   *  env.net. run() then plays in lockstep, or rollback (rollbackTick). */
  async goOnline(url, { players = 2, delay = null, say = () => {}, watch = false } = {}) {
    await net.ready();
    delay ??= net.defaultDelay();
    const title = this.config.title ?? 'GAY Engine';
    // A seat this browser held in the room (the tab closed or reloaded
    // mid-game) is taken back. A spectator has none.
    const secrets = watch ? null : new net.Secrets(url, title);
    const joined = await net.join(url, title, players, delay, say, secrets?.all() ?? [], { watch });
    this.net = this.netPlay(joined, { url, secrets });
    this.seed = joined.start.seed;
    const n = this.net.lock;
    if (watch) this.log(`watching ${n.players} players${this.catchingUp() ? `: catching up to tick ${this.net.catchUp}` : ''}`);
    else if (this.catchingUp()) this.log(`${joined.welcome?.joined ? 'in' : 'back online'} as player ${n.me + 1}: catching up to tick ${this.net.catchUp}`);
    else this.log(`online: player ${n.me + 1} of ${n.players}, ${n.delay} ticks of input delay${this.net.rollback ? ', rollback' : ''}`);
    await this.start(joined.start.seed);
  }

  /** The state of an online game (as crates/gay/src/app/ NetPlay). */
  netPlay({ client, start, me, welcome }, { url, room = null, secrets = null }) {
    const secret = typeof welcome?.rejoin === 'string' ? welcome.rejoin : null;
    if (secret && secrets) secrets.keep(me, secret);
    const players = start.players ?? 2;
    const delay = start.delay ?? net.DEFAULT_DELAY;
    const rollback = this.rollbackRoom(start);
    // A spectator never guesses: it runs the ticks every player's input is
    // in for (a window of 0 plays lockstep).
    const watching = welcome?.watching === true;
    // Either: the code asks n.rollback before using what only Rollback has.
    /** @type {any} */
    const lock = rollback ? new net.Rollback(me, players, delay, watching ? 0 : this.rollbackWindow(), net.neutral())
      : new net.Lockstep(me, players, delay, net.neutral());
    // An open room's seats (#485): who sits now, and players come and go.
    lock.seat(start, watching ? null : welcome?.resume);
    return {
      // `lock` is the bookkeeping: net.Lockstep, or net.Rollback in a
      // rollback room (both have me, players, delay, next, waitingFor).
      lock,
      open: start.seats === 'open',
      // We only watch: no seat, nothing sent (net.NetClient drops it).
      watching,
      rollback: rollback ? newRollbackPlay() : null,
      misses: 0,   // rollbacks since the start (a guessed input was wrong)
      client,
      gone: null, stalledAt: null, room, check: new net.DesyncCheck(), hashes: new net.HashBatch(), desync: null, start,
      // To come back after a drop: the room, our seat's secret, and our
      // recent inputs (to send again whatever the old connection lost).
      url, title: this.config.title ?? 'GAY Engine', secret, secrets, sent: [],
      // After rejoining: the first tick of ours the relay did not have;
      // until then the game replays the relay's log, fast and silent.
      confirmed: false,
      // (A player who joined an open room's game catches up the same way.)
      // (And a spectator of a game that plays already.)
      catchUp: welcome?.rejoined || welcome?.joined || watching ? (welcome.resume ?? 0) : 0,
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
    n.client.watching = n.watching;
    // A spectator asks for the log from where they are.
    n.client.send(n.watching ? net.watchHello(n.url, n.title, netFrom(n)) : net.rejoinHello(n.url, n.title, n.secret, netFrom(n)));
  }

  /** Back in our seat: send again the inputs the relay never got. */
  netReconnected(welcome) {
    const n = this.net;
    if (n.reconnect) this.log(`back in the room after ${((performance.now() - n.reconnect.since) / 1000).toFixed(1)} s`);
    n.reconnect = null;
    for (const [tick, input] of n.sent) if (tick >= (welcome.resume ?? 0)) n.client.send({ type: 'input', tick, input });
  }

  /** Start in the lobby of the relay at `url` (see crates/gay/src/network/net.rs Lobby): the
   *  game lists and joins rooms with `lobby` effects and sees input.lobby. */
  async openLobby(url) {
    await net.ready();
    this.lobby = new net.Lobby(url, this.config.title ?? 'GAY Engine');
    this.lobbyEnv = this.lobby.env();
    this.log(`lobby: relay ${this.lobby.shownRelay()}`);
    await this.start(this.seed);
  }

  lobbyEffect(fx) {
    if (!this.lobby) { this.log('this game has no relay: open it with ?relay=ws://HOST:PORT (or set online: {relay: ..} in config)'); return; }
    if (this.net) {
      // Online, every machine leaves together (they ran the same update),
      // or with `player`, that player alone: the relay frees their seat (an
      // open room goes on without them).
      const alone = Number.isInteger(fx.player);
      if (fx.lobby === 'leave' && this.net.room && (!alone || fx.player === this.net.lock.me)) {
        if (alone) this.net.client.send({ type: 'leave' });
        this.net.leaving = true;
      }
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
    if (this.net.watching) this.log(`watching room ${room}: ${this.net.lock.players} players; Escape goes back to the lobby`);
    else this.log(`room ${room} started: player ${me + 1} of ${this.net.lock.players}, ${this.net.lock.delay} ticks of input delay${this.net.rollback ? ', rollback' : ''}`);
    await this.startNow(start.seed);
  }

  /** Leave the online game and restart in the lobby, saying why. */
  async backToLobby(notice = null) {
    this.netLeave();
    this.net?.client.close();
    if (this.net?.rollback) await this.rollbackForget();
    this.net = null;
    this.lobby.notice = notice;
    this.lobbyEnv = this.lobby.env();
    this.seed = crypto.getRandomValues(new Uint32Array(1))[0] % 2147483648;
    await this.startNow(this.seed);
  }

  /** Quitting an open room's game is leaving it (crates/gay/src/app/ NetPlay's
   *  drop): the relay frees the seat at once and the others play on. In a
   *  room with fixed seats the seat is held, so a closed tab can come back. */
  netLeave() {
    const n = this.net;
    if (n?.open && !n.gone && !n.watching) n.client.send({ type: 'leave' });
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
    // A spectator's own input goes nowhere: in a game they came to from
    // the lobby, Escape takes them back there (crates/gay/src/app/ net_step).
    if (n.watching) {
      const own = this.takeInput(0);
      if (n.room && own.pressed?.escape) {
        await this.exclusive(() => this.backToLobby('you stopped watching'));
        return false;
      }
    }
    for (const m of n.client.drain()) {
      if (m.type === 'input' && m.input) {
        n.lock.receive(m.player, m.tick, m.input);
        if (n.rollback) rollbackHeard(n, m.player, m.tick);
      } else if (m.type === 'hash') {
        if (n.rollback) rollbackAck(n, m.ack);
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
      // Watching again: the log goes on from where we were.
      else if (m.type === 'welcome' && m.watching && m.resume != null && n.reconnect) this.netReconnected(m);
      // A plain welcome while reconnecting: the relay no longer has our
      // game (it restarted) and seated us in a new room of the same name.
      else if (m.type === 'welcome' && n.reconnect) this.netEnd('the relay lost the room');
      else if (m.type === 'leave') this.netEnd(`player ${m.player + 1} left the game`);
      // An open room: someone came in or left, on a tick every machine
      // runs with the new seats.
      else if (m.type === 'joined' || m.type === 'left') {
        if (m.player !== n.lock.me) this.log(`player ${m.player + 1} ${m.type === 'joined' ? 'joins' : 'left'} (tick ${m.tick})`);
        n.away.delete(m.player);
        try { n.lock.change(m); } catch (e) { this.netEnd(e.message ?? String(e)); }
      } else if (m.type === 'error') this.netEnd(`relay: ${m.message}`);
    }
    if (n.catchUp && !n.confirmed && n.check.matched != null && n.check.matched + n.lock.delay >= n.catchUp) {
      n.confirmed = true;
      this.log(`caught up: the state hash matches the others' at tick ${n.check.matched}`);
    }
    // A dropped connection: try to get our seat back (now, then once a
    // second), playing on with the inputs that are here meanwhile.
    if (!n.gone && n.client.closed) {
      if (!n.secret && !n.watching) this.netEnd(`lost the relay: ${n.client.closed}`);
      else if (!n.reconnect || performance.now() >= n.reconnect.next) this.netReconnect();
    }
    if (this.error || !this.hasState) return false;
    if (n.rollback) return this.rollbackTick();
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
    const changes = n.lock.changes();
    const players = n.lock.take();
    // Turn-based games update only when somebody pressed something (or
    // came or went).
    if (rate !== 0 || changes || players.some(net.hasEdge)) {
      const dt = rate > 0 ? 1 / rate : 0;
      await this.exclusive(async () => {
        feedCanvases(this);
        const input = { dt, players, tick: this.tick, ...changes };
        // Online, picks go unanswered: each machine's view and mouse differ,
        // so an answer in the shared input would desync the players.
        this.picks = [];
        if (this.fsRequests.length) {
          this.log(`fs: files are off in online games: ${this.fsRequests.length} request(s) dropped`);
          this.fsRequests = [];
        }
        const report = this.physics?.tick(dt);
        if (report) input.physics = JSON.parse(report);
        this.videoTick(input, dt);
        // A game catching up after rejoining plays no sounds from the past.
        this.quiet = catching;
        try { await this.step('engine-tick', [input], 'update'); } finally { this.quiet = false; }
        if (!this.error) this.tick++;
        if (n.leaving) await this.backToLobby();
      });
    }
    // Every tick, compare state hashes
    // with the others (unless that tick took the game back to the lobby).
    if (this.net !== n) return true;
    const t = n.lock.next;
    // While the log replays, only the ticks the others still remember.
    const recent = t + net.HASH_EVERY * net.HASHES_KEPT >= n.catchUp;
    const every = 1;
    if (net.DesyncCheck.dueEvery(t, every) && !n.desync && !this.error && recent) {
      const r = await this.exclusive(() => this.ys.call('engine-hash', t, net.DesyncCheck.forget(t)));
      if (typeof r.data === 'number') {
        // Every tick is hashed, sent HASH_BATCH at a time.
        for (const msg of n.hashes.push(t, r.data, every, net.HASH_BATCH)) {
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

  //------------------------------------------------------------ rollback
  // A game with `netcode: rollback` (ysc, tick-rate > 0) runs the next tick
  // at once, guessing the inputs that are not here yet, keeps a frame of
  // every tick, and when a real input turns out different, loads the frame
  // of the first wrong tick and runs the ticks again, quietly and without
  // view (the plan in docs/multiplayer.md; crates/gay/src/app/ does the same on the
  // desktop). The bookkeeping is net.Rollback.

  /** The most players of a game with `seats: open` (#485; `max-players`,
   *  8 when not set), or null for fixed seats (crates/gay-core/src/game/ open_seats). */
  openSeats() {
    if (this.config?.seats !== 'open') return null;
    const max = this.config['max-players'];
    return Number.isInteger(max) ? Math.min(Math.max(max, 1), 16) : 8;
  }

  /** Does this game ask for rollback netcode? It needs ysc and a tick-rate
   *  (plan D1, D2); otherwise it plays lockstep. */
  rollbackWanted() {
    return this.netcode() === 'rollback' && (this.configRate ?? this.config['tick-rate']) > 0;
  }

  /** The netcode the game asks for: play.html's ?netcode= (for tests), or
   *  config's `netcode`. */
  netcode() {
    return this.netcodeOverride ?? this.config?.netcode ?? 'lockstep';
  }

  /** Does the room that just started play rollback? The relay says so in
   *  `start` (the first player's choice, plan D7). A relay from before
   *  rollback says nothing, and then everyone plays lockstep, as the
   *  desktop does (crates/gay/src/network/rollplay.rs), so a mixed room never splits. */
  rollbackRoom(start) {
    const wanted = this.rollbackWanted();
    if (this.netcode() === 'rollback' && !wanted && !this.saidLockstep) {
      this.saidLockstep = true;
      this.log(`[net] netcode: rollback needs the ysc runtime and a tick-rate; this game plays lockstep`);
    }
    return net.startsRollback(start) && wanted;
  }

  /** How many ticks may run on guessed inputs (config rollback-window). */
  rollbackWindow() {
    const w = this.config?.['rollback-window'];
    if (w == null) return net.ROLLBACK_WINDOW;
    if (Number.isInteger(w) && w >= 0 && w <= 60) return w;
    this.log(`rollback-window wants a whole number from 0 to 60, not ${JSON.stringify(w)}`);
    return net.ROLLBACK_WINDOW;
  }

  /** One network tick of a rollback game: correct the past if an input
   *  came that differs from the guess, then run the next tick unless it
   *  would get too far ahead of the inputs that are here. Returns false
   *  while waiting. */
  async rollbackTick() {
    const n = this.net;
    const out = await this.exclusive(() => this.rollbackStep()).catch((e) => {
      this.error = `rollback: ${e.message ?? e}`;
      return { ran: false, stalled: false, desyncs: [] };
    });
    for (const d of out.desyncs) await this.desyncFound(d);
    if (out.stalled) {
      if (!n.gone) n.stalledAt ??= performance.now();
      else if (n.room) {
        n.goneAt ??= performance.now();
        if (performance.now() - n.goneAt > 3000) await this.exclusive(() => this.backToLobby(n.gone));
      }
      return false;
    }
    n.stalledAt = null;
    if (n.leaving && this.net === n) await this.exclusive(() => this.backToLobby());
    return out.ran;
  }

  async rollbackStep() {
    const n = this.net;
    const r = n.rollback;
    const lock = n.lock;
    const out = { ran: false, stalled: false, desyncs: [] };
    if (!r.frames.size && lock.next === 0) await this.rollbackSnap(0);
    // A real input differs from the guess a tick ran on: go back to the
    // first such tick and run up to now again.
    const back = lock.rollbackTo();
    if (back != null && back < lock.next && !this.error) {
      const to = lock.next;
      await this.rollbackLoad(back);
      for (let t = back; t < to && !this.error; t++) await this.rollbackRun(t, true);
      const now = performance.now();
      r.stats.rollbacks.push([now, to - back]);
      // Only the last second is shown (rollbackStats); a page that never
      // shows it doesn't keep them all.
      while (now - r.stats.rollbacks[0][0] > 1000) r.stats.rollbacks.shift();
      n.misses++;
      out.redraw = true;
    }
    if (this.error) return out;
    // Catching up after rejoining runs only ticks with every input (no
    // guesses about the past); otherwise stall past the window.
    const catching = this.catchingUp();
    if (catching ? lock.confirmed() <= lock.next : !lock.canAdvance()) {
      out.stalled = true;
      await this.rollbackSettle(out);
      if (out.redraw) await this.step('engine-redraw', [], 'view');
      return out;
    }
    out.ran = true;
    // Ahead of the others on average: let them catch up by a tick.
    if (!catching && !n.watching && lock.shouldSkip(rollbackRttTicks(n, this.config['tick-rate']))) {
      r.stats.skips++;
      return out;
    }
    const mine = net.playerInput(this.takeInput(0));
    const tick = lock.local(mine);
    if (tick != null) {
      if (!n.reconnect) n.client.send({ type: 'input', tick, input: mine });
      n.sent.push([tick, mine]);
      if (n.sent.length > 600) n.sent.shift();
      r.sentAt.set(tick, performance.now());
      if (r.sentAt.size > 600) r.sentAt.delete(r.sentAt.keys().next().value);
    }
    // Online, picks go unanswered and files are off (as in lockstep).
    this.picks = [];
    if (this.fsRequests.length) {
      this.log(`fs: files are off in online games: ${this.fsRequests.length} request(s) dropped`);
      this.fsRequests = [];
    }
    // A game catching up after rejoining plays no sounds from the past.
    await this.rollbackRun(lock.next, catching);
    if (!this.error) await this.rollbackSettle(out);
    r.stats.advantage = rollbackAdvantage(n, this.config['tick-rate']);
    // The ticks ran without view: draw the newest state once (not while
    // the log replays, which draws once at the end of each burst).
    if (!this.error && (!catching || !this.catchingUp())) await this.step('engine-redraw', [], 'view');
    return out;
  }

  /** Run tick `t` without view and take its effects by kind (net::fx_class
   *  in crates/gay/src/network/net.rs): state ones (physics, tick-rate, locale) at once, as
   *  they roll back with the frame; one-shots (sounds, rumble, log) only the
   *  first time the tick runs; voices every run, so they follow the last;
   *  the rest (save, lobby, copy, window...) once the tick is settled, from
   *  its last run. Then keep the frame after it, as t + 1. */
  async rollbackRun(t, quiet = false) {
    const n = this.net;
    const r = n.rollback;
    const step = n.lock.run(t);
    const rate = this.config['tick-rate'];
    const dt = rate > 0 ? 1 / rate : 0;
    // The seat changes come with the step: running a tick that every
    // input is here for settles it, and forgets them.
    const input = { dt, players: step.inputs, tick: this.tick, ...step.changes };
    const report = this.physics?.tick(dt);
    if (report) input.physics = JSON.parse(report);
    this.videoTick(input, dt);
    const t0 = performance.now();
    const res = await this.ys.call('engine-advance', input);
    this.stats.lastMs = performance.now() - t0;
    await this.traceTick(t0, 'advance');
    this.frameHistory()?.tick(this.tick + 1, this.stats.lastMs, this.stats.lastMs);
    if (res.error) {
      this.error = `update(): ${this.sourceMap ? this.sourceMap.fixSites(res.error) : res.error}`;
      return;
    }
    const first = t >= r.ranTo;
    if (first) r.ranTo = t + 1;
    const commit = [];
    for (const fx of res.data?.fx ?? []) {
      switch (fxClass(fx)) {
        case 'state':
          if (typeof fx.physics === 'string') this.physicsFx.push(fx);
          else if (isLocaleEffect(fx)) this.localeFx.push(fx);
          else if ('video' in fx) this.videoEffect(fx);
          else this.effect(fx);
          break;
        case 'one-shot': if (first && !quiet) this.effect(fx); break;
        case 'voice': this.effect(fx); break;
        case 'commit': commit.push(fx); break;
        default: break; // files, http, hosted games and picks are off online
      }
    }
    r.commits.set(t, commit);
    await this.applyPhysics();
    await this.applyLocaleFx();
    if (this.error) return;
    this.tick++;
    await this.watchMemory();
    await this.rollbackSnap(t + 1);
  }

  /** Keep the current state as frame `id`, with what the next update
   *  depends on outside YS (crates/gay-core/src/game/ Game::snap). */
  async rollbackSnap(id) {
    const r = this.net.rollback;
    const res = await this.ys.call('engine-snap', id);
    if (res.error) { this.error = `rollback: ${res.error}`; return; }
    r.frames.get(id)?.physics?.free?.();
    r.frames.get(id)?.videos?.free?.();
    r.frames.set(id, {
      tick: this.tick, physics: this.physics?.copy() ?? null, rateOverride: this.rateOverride,
      tickRate: this.config['tick-rate'], localeChoice: this.localeChoice, videos: this.videos?.snapshot() ?? null,
    });
  }

  /** Make frame `id` current again, without drawing it (Game::load). */
  async rollbackLoad(id) {
    const f = this.net.rollback.frames.get(id);
    if (!f) { this.error = `rollback: frame ${id} is not kept`; return; }
    const res = await this.ys.call('engine-load', id);
    if (res.error) { this.error = `rollback: ${res.error}`; return; }
    this.tick = f.tick;
    this.physics?.free?.();
    this.physics = f.physics?.copy() ?? null;
    this.physicsFx = [];
    if (f.videos) this.videos?.restore(f.videos);
    else this.videos?.reset();
    this.rateOverride = f.rateOverride;
    this.config['tick-rate'] = f.tickRate;
    if (f.localeChoice !== this.localeChoice) {
      this.localeChoice = f.localeChoice;
      await this.applyLang();
    }
  }

  /** The ticks below Rollback.settled() ran on every real input and never
   *  run again: carry out their held effects, hash them for the desync
   *  check (the state after tick u as u + 1, as lockstep does), and forget
   *  the frames before them. */
  async rollbackSettle(out) {
    const n = this.net;
    const r = n.rollback;
    const lock = n.lock;
    const s = lock.settled();
    for (; r.committed < s; r.committed++) {
      for (const fx of r.commits.get(r.committed) ?? []) this.effect(fx);
      r.commits.delete(r.committed);
    }
    // While the log replays, only the ticks the others still remember.
    const recent = n.catchUp - net.HASH_EVERY * net.HASHES_KEPT;
    for (; r.hashed < s; r.hashed++) {
      const k = r.hashed + 1;
      if (n.desync || this.error || k < recent || n.leaving) continue;
      const h = await this.ys.call('engine-hash-frame', k, k, net.DesyncCheck.forget(k));
      if (typeof h.data === 'number') {
        for (const msg of n.hashes.push(k, h.data, 1, net.HASH_BATCH)) {
          // `ack`: the newest tick with everyone's input here, which tells
          // the others how long ours took to come back (their rtt).
          if (lock.confirmed() > 0) msg.ack = lock.confirmed() - 1;
          if (!n.reconnect) n.client.send(msg);
        }
        const d = n.check.mine(k, h.data);
        if (d) out.desyncs.push(d);
      } else if (h.error && !n.hashFailed) {
        n.hashFailed = true;
        this.log(`hashing the state: ${h.error}`);
      }
    }
    const drop = [...r.frames.keys()].filter((id) => id < s);
    if (drop.length) {
      for (const id of drop) {
        r.frames.get(id).physics?.free?.();
        r.frames.get(id).videos?.free?.();
        r.frames.delete(id);
      }
      const res = await this.ys.call('engine-drop-frames', drop);
      if (res.error) this.log(`forgetting rollback frames: ${res.error}`);
    }
  }

  /** Forget every frame (the online game is over). */
  async rollbackForget() {
    const r = this.net.rollback;
    for (const f of r.frames.values()) { f.physics?.free?.(); f.videos?.free?.(); }
    const ids = [...r.frames.keys()];
    r.frames.clear();
    if (ids.length) await this.ys.call('engine-drop-frames', ids);
  }

  /** Rollback's numbers over the last second, for the status line:
   *  {rollbacks, rerun, misses, skips, advantage, rttMs}, or null when not
   *  playing rollback. */
  rollbackStats() {
    const r = this.net?.rollback;
    if (!r) return null;
    const now = performance.now();
    while (r.stats.rollbacks.length && now - r.stats.rollbacks[0][0] > 1000) r.stats.rollbacks.shift();
    return {
      rollbacks: r.stats.rollbacks.length,
      rerun: r.stats.rollbacks.reduce((a, [, k]) => a + k, 0),
      misses: this.net.misses,
      skips: r.stats.skips,
      advantage: r.stats.advantage,
      rttMs: rollbackRtt(this.net),
    };
  }

  /** The same as one line, as the desktop's F1 overlay shows it. */
  rollbackText() {
    const s = this.rollbackStats();
    if (!s) return null;
    return `rollback: ${s.rollbacks}/s, re-run ${s.rerun} ticks/s, misses ${s.misses}, advantage ${s.advantage.toFixed(1)}` +
      (s.rttMs != null ? `, rtt ${s.rttMs.toFixed(0)} ms` : '');
  }

  /** The state hashed at `tick` (see engine-hash in crates/gay-core/src/driver.ys). */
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
        this.pace.due = true;
      } else if (now >= due) {
        ran = await this.netTick();
        if (ran) due += period;
        if (ran || this.netProblem()) this.pace.due = true;
      }
      // Waiting for someone's input: look again in a couple of milliseconds.
      const wait = () => (ran ? Math.max(0, due - performance.now()) : Math.max(2, Math.min(4, due - performance.now())));
      if (await this.pace.draw(wait())) {
        this.stats.fps = 1000 / Math.max(1, performance.now() - last);
        this.stats.frames?.frame(performance.now() - last);
        last = performance.now();
      }
      await new Promise((r) => setTimeout(r, wait()));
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
    // Real time not yet run as ticks, in seconds: as on the desktop
    // (crates/gay/src/app/ step), up to 5 ticks run in one go to catch up, and then
    // one render, so a slow frame doesn't slow the game down (#475).
    let acc = 0;
    let prev = last;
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
      acc += (now - prev) / 1000;
      prev = now;
      const lobbyMoved = this.lobby && JSON.stringify(this.lobby.snapshot()) !== JSON.stringify(this.lastLobby);
      if (this.watches.size) await this.exclusive(() => this.pollWatches());
      const fsWaiting = this.fsRequests.length || this.loadRequests.length || Object.keys(this.fsEvents).length || this.http.waiting() || this.sourceSet?.waiting() || this.notifier?.pending();
      let steps = 0;
      if (rate > 0 && !this.paused) {
        const dt = 1 / rate;
        // paused is checked each step: catching up awaits each update, and a
        // pause (or a restart) can come in between.
        while (acc >= dt && steps < MAX_CATCH_UP && this.running && !this.net && !this.paused) {
          acc -= dt;
          steps++;
          // Only the last of a few is drawn, and that one once the browser is free.
          const shown = (acc < dt || steps === MAX_CATCH_UP) && this.pace.free();
          await this.exclusive(() => this.update(dt, undefined, shown));
        }
        if (steps === MAX_CATCH_UP) acc = 0;   // falling behind: drop time rather than spiral
        if (steps) this.pace.due = true;
      } else if (rate === 0 && !this.paused && (this.pollPads(), this.wakes() || lobbyMoved || (this.cmds.length && !this.cmdSent) || this.pageInbox?.length || this.picks.length || fsWaiting || (this.hosts.used && this.hosts.answered()) || this.againDue(now) || this.timerDue(now))) {
        // update-again (at most about 60 a second in a row) and wake-in say why in input.woke.
        const again = this.againDue(now), timer = this.timerDue(now);
        this.woke = again ? 'again' : timer ? 'timer' : null;
        if (timer) this.wakeAt = null;
        this.againLast = again ? now : null;
        this.again = false;
        await this.exclusive(() => this.update(0));
        this.pace.due = true;
      } else if (rate === 0 && this.hosts.used && this.hosts.dirty) {
        // A hosted game's answer came after the last update (they don't
        // wait for each other): show its new view.
        this.pace.due = true;
      }
      if (rate === 0 || this.paused) acc = 0;
      if (this.paused) this.videos?.pause();
      // Until the next tick is due (the time left of a frame, turn-based).
      const wait = () => Math.max(0, (rate > 0 && !this.paused ? (1 / rate - acc) * 1000 : period) - (performance.now() - now));
      const drew = await this.pace.draw(wait());
      await new Promise((r) => setTimeout(r, wait()));
      if (rate > 0 && !this.paused) await this.pace.settle(now + (1 / rate - acc) * 1000, period);
      if (drew || rate === 0 || this.paused) {
        this.stats.fps = 1000 / (performance.now() - last);
        if (drew && rate > 0) this.stats.frames?.frame(performance.now() - last);
        last = performance.now();
      }
    }
  }

  keyDown(e) {
    if (this.perf.keyDown(e)) return true;   // the engine's own keys
    if (e.key === 'Enter' && e.altKey) {  // Alt+Enter toggles fullscreen, as on desktop
      if (!e.repeat) this.setFullscreen('toggle');
      return true;
    }
    // Typed text: one character (Enter is "\n", #522), not a shortcut (#505).
    const text = e.key === 'Enter' ? '\n' : e.key;
    const typed = [...text].length === 1 && typesWith(e);
    const k = keyName(e);
    // Text keeps its place among the held-back key presses (see edge).
    if (typed) this.edge(() => { this.typed += text; });
    if (!k) return typed;
    const browser = BROWSER_KEYS.has(e.key);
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
    return !paste && !browser;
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
    return !BROWSER_KEYS.has(e.key);
  }
  /** The mouse moved or a button went down or up, over the main canvas or
   *  (`over`, from web/desk.js) another window's: `{id, el, width, height}`,
   *  whose positions are in its canvas's pixels. */
  mouseMove(e, down, over) {
    const r = (over?.el ?? this.canvas).getBoundingClientRect();
    const { width: lw, height: lh } = over ?? this.logical();
    this.lastMouse = e;
    if (this.desk && !over && e.target === this.canvas) this.desk.mouseIn = MAIN_WINDOW;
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
   *  cancelled ('end'): input.touches, as Input::touch in crates/gay-core/src/input.rs.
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
  /** Focus left the canvas (Input::release_all in crates/gay-core/src/input.rs): every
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
   *  crates/gay-core/src/game/ does for every font in assets/. A page can't list a folder,
   *  so the browser needs the list. */
  async loadFonts() {
    const { names, fallbacks } = fontList(this.config.fonts);
    for (const name of names) {
      if (this.fonts.has(name)) continue;
      try {
        let bytes = null;
        for (const ext of ['ttf', 'otf']) {
          const url = this.assetUrl(`${name}.${ext}`);
          if (!url) throw new Error(this.packProblem(name));
          const r = await fetch(url);
          if (r.ok) { bytes = await r.arrayBuffer(); break; }
        }
        if (!bytes) throw new Error(`no ${name.startsWith('pack://') ? name : `assets/${name}`}.ttf`);
        // crates/gay-render/src/fonts.rs's metrics, through the engine's module: the same
        // numbers the desktop hands the prelude, and the file for shaping (shaping.rs). The
        // renderer loads the font itself when text uses it.
        const engine = await loadEngine();
        const m = JSON.parse(engine.fontMetrics(new Uint8Array(bytes)));
        try { m.shaper = engine.registerShaper(new Uint8Array(bytes)); } catch { /* measured by its table */ }
        this.fonts.set(name, m);
      } catch (e) {
        this.log(`font ${name}: ${e.message ?? e}`);
      }
    }
    // Each font's fallback fonts, for the renderer and text-width (crates/gay-render/src/fonts.rs add_fallbacks).
    this.renderer?.setFontFallbacks?.(JSON.stringify(fallbacks));
    if (!this.fonts.size) return;
    const withFallbacks = [...this.fonts].map(([name, m]) => {
      const { fallback: _, ...own } = m;
      const list = fallbacks[name]?.filter((f) => this.fonts.has(f));
      return [name, list ? { ...own, fallback: list } : own];
    });
    const metrics = JSON.stringify(Object.fromEntries(withFallbacks));
    const r = await this.ys.eval(`!ys-0\nengine-fonts =:: ${metrics}\nreset!: rich-impl-cache {}\n=>: nil\n`);
    if (r.error) this.error = `font metrics: ${r.error}`;
  }

  /** Hand lang/*.yaml, the wanted languages and config's default-locale to
   *  the prelude as engine-lang, as crates/gay-core/src/game/ apply_lang does. */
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

  /** Game time in seconds for shaders, from the tick count as in crates/gay-core/src/game/. */
  time() {
    const rate = this.config['tick-rate'];
    return rate ? this.tick / rate : 0;
  }

  render() {
    // After the GPU stopped (a lost device, or a renderer that trapped and
    // so stays borrowed: any call on it throws), nothing calls it again.
    if (this.headless || !this.renderer || this.gpuLost) return;
    this.hosts.dirty = false;
    this.syncParticles();
    this.videos?.draw(this.renderer);
    this.perf.draw();
    this.renderGpu();
  }

  /** GPU ms per frame: a number, null when the renderer can't time frames
   * (WebGL2), undefined before the first timed frame. */
  gpuMs() {
    if (!this.renderer?.gpuTiming) return null;
    return this.stats.gpuMs;
  }

  /** The GPU device was lost, or the renderer broke: nothing draws any
   *  more. Say so once; after a WebGPU loss the tab's next load uses WebGL2. */
  gpuStopped(why) {
    this.gpuLost = why;
    let webgpu = false;
    try { webgpu = this.renderer.backend === 'BrowserWebGpu'; } catch { webgpu = true; }
    if (webgpu) rememberWebGpuLost();
    this.log(`draw: the GPU stopped drawing (${why}). Reload the page to ${webgpu ? 'draw on WebGL2' : 'try again'}.`);
  }

  renderGpu() {
    const { renderer, canvas } = this;
    if (this.gpuLost) return;
    let problems = [];
    try {
      const { width: lw, height: lh } = this.logical();
      if (this.hosts.used) this.hosts.syncRenderer(renderer);
      renderer.setTick?.(this.tick);
      const args = [lw, lh, canvas.width, canvas.height,
        JSON.stringify(this.config.background ?? null), this.time(), this.error ?? this.netProblem() ?? undefined];
      problems = this.packed
        ? renderer.renderPacked(this.packed, ...args)
        : renderer.render(JSON.stringify(this.view), ...args);
      // GPU ms per frame (timestamp queries; WebGPU only), smoothed.
      const gpu = renderer.gpuMs;
      if (gpu != null) this.stats.gpuMs = this.stats.gpuMs == null ? gpu : this.stats.gpuMs * 0.9 + gpu * 0.1;
      if (gpu != null) this.stats.frames?.gpu(gpu);
    } catch (e) {
      problems = [String(e?.message ?? e)];
      // A panic in the renderer (a wasm trap) leaves it unusable.
      if (e instanceof WebAssembly.RuntimeError) return this.gpuStopped(`the renderer crashed: ${e.message}; the console has more`);
    }
    let lost;
    try { lost = renderer.lost; } catch (e) { lost = String(e?.message ?? e); }
    if (lost) return this.gpuStopped(lost);
    if (this.desk?.windows.size) this.desk.present(renderer);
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
      // A file the game wrote under assets/ (fs effect) is in the page's own
      // folder, not on the server: look there first (not in serve.py's folder,
      // where a write is already what HTTP serves).
      const own = this.folder && this.folder.kind !== 'server' && !file.startsWith('pack://')
        && !file.startsWith('\u0001') && !file.split('/').includes('..');
      const written = own ? this.folder.readBytes(['assets', ...file.split('/')]).catch(() => null) : Promise.resolve(null);
      const url = this.hosts.assetUrl(file) ?? this.assetUrl(file);
      if (!url && !own) {
        this.log(`draw: ${this.packProblem(file)}`);
        renderer.addMissing(file);
        fetching.delete(file);
        continue;
      }
      // A web export lists the game's files, so one it doesn't have (a mesh
      // name's .glb and .gltf, tried before its .obj) is missing without a request.
      // A hosted game package has every file it has in the page already.
      const unlisted = own && !this.fileUrls?.has(`assets/${file}`)
        ? this.shippedFiles().then((all) => Object.keys(all).length > 0 && !(`assets/${file}` in all)) : Promise.resolve(this.hosts.lacks(file));
      Promise.all([written, unlisted])
        .then(async ([mine, gone]) => {
          if (mine) return mine;
          if (!url || gone) return null;
          const r = await fetch(url);
          return r.ok ? new Uint8Array(await r.arrayBuffer()) : null;
        })
        .then(async (bytes) => {
          if (!fresh()) return;
          if (bytes) renderer.addFile(file, bytes); else renderer.addMissing(file);
        })
        .catch(() => { if (fresh()) renderer.addMissing(file); })
        .finally(() => { fetching.delete(file); this.render(); });
    }
  }
}

/**
 * For a `pack://<pack>/<path>` file name, its path under the game folder
 * (`plugins/<pack>/assets/<path>`, the game's own or a built-in plugin's),
 * given the names sources.json listed; null when the game has no
 * such package or the address is bad; undefined for a plain name.
 */
export function packDir(file, names) {
  if (!file.startsWith('pack://')) return undefined;
  const m = /^pack:\/\/([A-Za-z0-9][A-Za-z0-9._-]{0,63})\/(.+)$/.exec(file);
  if (!m || /[\\:%?#]/.test(m[2]) || m[2].split('/').some((s) => s === '' || s === '.' || s === '..')) return null;
  const dir = [`plugins/${m[1]}/`].find((d) => names.some((n) => n.startsWith(d)));
  return dir ? `${dir}assets/${m[2]}` : null;
}

/** The endings an asset's file name gets (crates/gay-core/src/pack_override.rs ENDINGS). */
const ENDINGS = ['.png', '.atlas.json', '.wav', '.ogg', '.mp3', '.ttf', '.otf', '.glb', '.gltf', '.obj'];

/**
 * The file to fetch for `file` under the override map `map` ([[address,
 * replacement]], longest address first, from rules.packOverrides): the
 * replacement with the same ending, or `file` (crates/gay-core/src/pack_override.rs redirect).
 */
export function redirect(map, file) {
  return renamedFrom(map, file)?.file ?? file;
}

/** The entry of `map` that `file` uses: {old: its address, file: the
 *  replacement with the same ending}, or undefined (crates/gay-core/src/pack_override.rs step). */
export function renamedFrom(map, file) {
  if (!map?.length || !file.startsWith('pack://')) return undefined;
  for (const [from, to] of map) {
    if (!file.startsWith(from)) continue;
    const rest = file.slice(from.length);
    if (rest === '' || ENDINGS.includes(rest)) return { old: from, file: to + rest };
  }
  return undefined;
}

/** One kind's data files with the overridden ones replaced, when the kind
 *  has the replacement, and renamed ones also under their old address
 *  (crates/gay-core/src/pack_override.rs data). */
export function overrideData(map, renamed, files) {
  const moved = (renamed ?? []).filter(([old, now]) => !(old in files) && now in files);
  for (const [old, now] of moved) files[old] = files[now];
  for (const [from, to] of map ?? []) {
    if (from in files && to in files) files[from] = files[to];
  }
  // As the new address reads after the overrides, unless the game overrides the old one.
  for (const [old, now] of moved) {
    const to = (map ?? []).find(([f]) => f === old)?.[1];
    if (to === undefined || !(to in files)) files[old] = files[now];
  }
  return files;
}

/** Folders of text the page parses (crates/gay-core/src/scenes.rs), by the file name ending they take. */
const TEXT_KINDS = { dialogue: '.yarn', story: '.ir.json' };

/**
 * scenes.json's "yaml" texts with the studio's edited files laid over
 * them (files: path -> text): scenes/<name>.yaml and the other scene kinds,
 * lang/, data/*.yaml, input.yaml, dialogue/*.yarn and story/*.ir.json,
 * each where web/sources.py game_scenes puts it. Other paths are left out.
 */
export function overlayYaml(yaml, files) {
  const out = { ...yaml };
  for (const [path, text] of Object.entries(files)) {
    if (typeof text !== 'string') continue;
    if (path === 'input.yaml' || path === 'input.yml') { out.input = text; continue; }
    const m = /^([a-z]+)\/([^/]+)$/.exec(path);
    if (!m) continue;
    const [, kind, file] = m;
    if (kind === 'data') {
      if (/\.ya?ml$/.test(file)) out.data = { ...out.data, [file]: text };
    } else if (SCENE_KINDS.includes(kind) || kind === 'lang') {
      const y = /^(.+)\.ya?ml$/.exec(file);
      if (y) out[kind] = { ...out[kind], [y[1]]: text };
    } else if (kind in TEXT_KINDS && file.endsWith(TEXT_KINDS[kind]) && file.length > TEXT_KINDS[kind].length) {
      out[kind] = { ...out[kind], [file.slice(0, -TEXT_KINDS[kind].length)]: text };
    }
  }
  return out;
}

/** What changed from scenes `a` to `b` (Game.scenes), as an input.scene-edit
 *  (crates/gay-core/src/scenes.rs diff): per kind the changed files, null for a gone one;
 *  "input" only when input.yaml changed; dialogue and story only with
 *  changes. Null when nothing did. */
export function sceneDiff(a, b) {
  const same = (x, y) => JSON.stringify(x) === JSON.stringify(y);
  const files = (kind) => {
    const old = a?.[kind] ?? {}, now = b?.[kind] ?? {};
    const m = {};
    for (const [n, v] of Object.entries(now)) if (!same(old[n], v)) m[n] = v;
    for (const n of Object.keys(old)) if (!(n in now)) m[n] = null;
    return m;
  };
  const edit = {};
  let any = false;
  for (const kind of SCENE_KINDS) {
    edit[kind] = files(kind);
    any ||= Object.keys(edit[kind]).length > 0;
  }
  if (!same(a?.input ?? {}, b?.input ?? {})) { edit.input = b?.input ?? {}; any = true; }
  for (const kind of Object.keys(TEXT_KINDS)) {
    const m = files(kind);
    if (Object.keys(m).length) { edit[kind] = m; any = true; }
  }
  return any ? edit : null;
}

/** Two scene edits in a row as one: the later file wins. */
export function mergeSceneEdit(a, b) {
  if (!a) return b;
  const out = { ...a };
  for (const [k, v] of Object.entries(b)) {
    out[k] = k === 'input' ? v : { ...a[k], ...v };
  }
  return out;
}

const isManifest = (name) => /^plugins\/[^/]+\/plugin\.yaml$/.test(name);

/**
 * The source file names of a game that sources.json lists plus the ones a
 * hosted game gives in memory (src/*.ys, plugins/<name>/*.ys and plugin.yaml):
 * code by file name, src/ first on a tie, then the manifests. loadNow puts
 * the code in load order once the manifests are in (orderSources).
 */
export function mergeSourceNames(listed, memory) {
  const own = memory.filter((n) => /^(src|plugins\/[^/]+)\/[^/]+\.ys$/.test(n) || /^plugins\/[^/]+\/plugin\.yaml$/.test(n));
  const all = [...new Set([...listed, ...own])];
  const base = (n) => n.slice(n.lastIndexOf('/') + 1);
  const code = all.filter((n) => !isManifest(n)).sort((a, b) =>
    (base(a) < base(b) ? -1 : base(a) > base(b) ? 1 : 0)
    || (a.startsWith('src/') === b.startsWith('src/') ? 0 : a.startsWith('src/') ? -1 : 1)
    || (a < b ? -1 : a > b ? 1 : 0));
  return [...code, ...all.filter(isManifest)];
}

const OPTION_TYPES = /Mac|iPhone|iPad/.test(globalThis.navigator?.platform ?? '');

/** Whether a key press types, from the modifiers held, as crates/gay-core/src/input.rs
 *  types_with: Ctrl, Alt or Meta with a letter is a shortcut (#505), but
 *  AltGr (Ctrl and Alt together on Windows) and Option on macOS type. */
export function typesWith(e, optionTypes = OPTION_TYPES) {
  if (e.metaKey) return false;
  if (e.getModifierState?.('AltGraph')) return true;
  return e.ctrlKey === e.altKey || (e.altKey && optionTypes);
}

/** The game's code files ({name, text}) in load order: each plugin after
 *  the plugins it requires, then src/ (crates/gay-formats/src/plugin_manifest.rs
 *  in_load_order, through web/engine/src/rules.rs), given the plugins'
 *  manifests and main.ys's text. */
function orderSources(sources, manifests, main) {
  if (!rules?.sourceOrder || !sources.length) return sources;
  const ms = manifests.map(({ name, text }) => ({ name: name.split('/')[1], text }));
  const order = JSON.parse(rules.sourceOrder(JSON.stringify(sources.map((f) => f.name)), JSON.stringify(ms), main));
  const byName = new Map(sources.map((f) => [f.name, f]));
  return order.map((n) => byName.get(n)).filter(Boolean);
}

/** The game's plugins from its source files and manifests ({name, text}),
 *  checked in Rust (crates/gay-formats/src/plugin_manifest.rs setup, through
 *  web/engine/src/rules.rs): {line, names, warnings}, or throws on a bad
 *  manifest. */
function pluginSetup(files, manifests = []) {
  const ms = manifests.map(({ name, text }) => ({ name: name.split('/')[1], text }));
  return JSON.parse(rules.pluginSetup(JSON.stringify(files.map((f) => f.name)), JSON.stringify(ms)));
}

/** The warnings for config plugins: (crates/gay-formats/src/plugin_manifest.rs config_warnings). */
const pluginConfigWarnings = (config, names) =>
  JSON.parse(rules.pluginConfigWarnings(JSON.stringify(config ?? null), JSON.stringify(names)));
