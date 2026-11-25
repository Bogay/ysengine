// The browser side of GAY Engine: the same protocol as src/game.rs (prelude +
// main.ys + driver loaded into one persistent YS runtime, then direct calls to
// the driver's engine-start/engine-tick), with a Canvas 2D renderer instead
// of wgpu. The state stays in the runtime between ticks, as in src/game.rs.
// Drawing goes to the engine's own wgpu renderer when the page has one (see
// gpu.js), so shaders work; otherwise to the Canvas 2D renderer below.

import { GameAudio } from './audio.js';
import * as net from './net.js';
import { Hosts, viewports, viewportTransform, placementContains, toGame } from './host.js';
import { load as loadYaml } from './vendor/js-yaml.mjs';
import { HandleFolder, MemoryFolder, ServerFolder, Watches } from './fs.js';
import { Http, isHttpEffect } from './http.js';
import { codeRequest } from './ysc.js';
import { loadEngine } from './wasm.js';
import { rememberWebGpuLost } from './gpu.js';
import { evalCached } from './codecache.js';
import { unpackView } from './packed.js';

// The engine's rules for versions, file formats, config requires:, joined
// sources and their errors, and save slots are src/ code in the engine's wasm
// module (web/engine/src/rules.rs). A game's loading awaits the module once;
// everything after that calls it directly.
let rules = null;
const loadRules = async () => (rules ??= await loadEngine());

/** A data file's `format` (missing is 1), or throws naming `what` when it is
 *  newer than this engine reads or not a whole number (src/version.rs). */
const checkFormat = (what, data) => rules.checkFormat(what, JSON.stringify(data?.format ?? null));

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

const NAMED = {
  white: [1, 1, 1, 1], black: [0, 0, 0, 1], red: [0.9, 0.2, 0.2, 1],
  green: [0.2, 0.8, 0.3, 1], blue: [0.25, 0.45, 0.95, 1], yellow: [0.95, 0.85, 0.2, 1],
  gray: [0.5, 0.5, 0.5, 1], grey: [0.5, 0.5, 0.5, 1], transparent: [0, 0, 0, 0],
};
/** A sprite's [x y w h] before its pivot: w h default to the image's (or
 *  region's) size sw sh; with fit, the image keeps its shape inside the
 *  w x h box, centred, as in src/draw.rs. */
export function fitSprite(cmd, sw, sh) {
  let [x, y, w, h] = [cmd.x ?? 0, cmd.y ?? 0, cmd.w ?? sw, cmd.h ?? sh];
  if (cmd.fit && sw > 0 && sh > 0) {
    const k = Math.min(w / sw, h / sh);
    [x, y, w, h] = [x + (w - sw * k) / 2, y + (h - sh * k) / 2, sw * k, sh * k];
  }
  return [x, y, w, h];
}

const MAX_SPRITE_PIECES = 16384;

/** One axis of a sliced or repeated sprite, as axis_runs in src/draw.rs:
 *  [box start, box length, sheet start, sheet length] runs. */
function tileRuns(out, start, span, src, len, off) {
  if (span <= 0) return;
  if (!(len > 0) || !Number.isFinite(len) || !Number.isFinite(off)) { out.push([start, span, src, Math.max(len, 0)]); return; }
  if (span / len > MAX_SPRITE_PIECES) throw new Error(`${Math.ceil(span / len)} repeats of a ${len} px image is too many (at most ${MAX_SPRITE_PIECES})`);
  let pos = -(((off % len) + len) % len);
  for (; pos < span; pos += len) {
    const [a, b] = [Math.max(pos, 0), Math.min(pos + len, span)];
    if (b > a) out.push([start + a, b - a, src + (a - pos), b - a]);
  }
}

function axisRuns(boxLen, src, len, border, tile, repeat, off) {
  const out = [];
  if (!border) {
    if (repeat) tileRuns(out, 0, boxLen, src, len, off);
    else out.push([0, boxLen, src, len]);
    return out;
  }
  const [lead, trail] = border;
  if (lead < 0 || trail < 0 || lead + trail > len) throw new Error(`slice borders ${lead} + ${trail} don't fit in ${len} px`);
  const k = lead + trail > boxLen ? boxLen / (lead + trail) : 1;
  const [dl, dt] = [lead * k, trail * k];
  const mid = Math.max(boxLen - dl - dt, 0);
  if (dl > 0) out.push([0, dl, src, lead]);
  if (mid > 0) {
    if (tile) tileRuns(out, dl, mid, src + lead, len - lead - trail, 0);
    else out.push([dl, mid, src + lead, len - lead - trail]);
  }
  if (dt > 0) out.push([boxLen - dt, dt, src + len - trail, trail]);
  return out;
}

/** The pieces a sprite with `slice` or `repeat` draws, as sprite_pieces in
 *  src/draw.rs: [[x y w h] in the w x h box (before flips), [x y w h] in the
 *  sheet] pairs. Throws for borders that don't fit or too many pieces. */
export function spritePieces(src, [w, h], slice, tile, repeat, offset) {
  const [sx, sy, sw, sh] = src;
  if (!(w > 0 && h > 0)) return [];
  const xs = axisRuns(w, sx, sw, slice && [slice[0], slice[2]], tile, repeat[0], offset[0]);
  const ys = axisRuns(h, sy, sh, slice && [slice[1], slice[3]], tile, repeat[1], offset[1]);
  if (xs.length * ys.length > MAX_SPRITE_PIECES) throw new Error(`${xs.length * ys.length} pieces is too many (at most ${MAX_SPRITE_PIECES})`);
  return ys.flatMap((y) => xs.map((x) => [[x[0], y[0], x[1], y[1]], [x[2], y[2], x[3], y[3]]]));
}

/** A sprite command's slice, repeat axes, tiling and offset, or null for a
 *  plain sprite. Throws for bad values, like src/draw.rs. */
export function spriteLayout(cmd, region) {
  const slice = cmd.slice ?? region?.slice ?? null;
  if (slice != null && !(Array.isArray(slice) && slice.length === 4)) throw new Error('sprite slice needs [left top right bottom]');
  const r = cmd.repeat;
  let repeat;
  if (r == null || r === false) repeat = [false, false];
  else if (r === true) repeat = [true, true];
  else if (r === 'x') repeat = [true, false];
  else if (r === 'y') repeat = [false, true];
  else throw new Error('sprite repeat needs true, false, "x" or "y"');
  if (!slice && !repeat[0] && !repeat[1]) return null;
  const offset = cmd.offset ?? [0, 0];
  if (!(Array.isArray(offset) && offset.length === 2)) throw new Error('sprite offset needs [u v]');
  const mode = cmd['slice-mode'] ?? 'stretch';
  if (mode !== 'stretch' && mode !== 'tile') throw new Error(`sprite slice-mode "${mode}": use stretch or tile`);
  return { slice, repeat, tile: mode === 'tile', offset };
}

/** A color as [r g b a] in 0..1 (sRGB, as written), or null: the colors
 *  src/draw.rs reads. */
export function colorRgba(v) {
  let c = null;
  if (Array.isArray(v)) c = [v[0] ?? 0, v[1] ?? 0, v[2] ?? 0, v[3] ?? 1];
  else if (typeof v === 'string') {
    c = NAMED[v];
    const h = v.startsWith('#') ? v.slice(1) : null;
    if (!c && h && /^[0-9a-f]+$/i.test(h)) {
      const d = h.length <= 4 ? [...h].map((x) => x + x) : h.match(/../g);
      if ([3, 4, 6, 8].includes(h.length)) {
        c = d.map((x) => parseInt(x, 16) / 255);
        if (c.length === 3) c.push(1);
      }
    }
  }
  return c ?? null;
}

export function cssColor(v, fallback = 'white') {
  const c = colorRgba(v);
  if (!c) return fallback;
  const [r, g, b, a] = c;
  return `rgba(${r * 255},${g * 255},${b * 255},${a})`;
}

/** A command's `blend:` as a Canvas 2D composite operation (`add` is
 *  `lighter`), or null when it has none. Throws for a bad one, like
 *  Blend::of in src/draw.rs. */
export function blendOp(cmd) {
  const b = cmd.blend;
  if (b == null) return null;
  if (b === 'alpha') return 'source-over';
  if (b === 'add') return 'lighter';
  throw new Error(`blend is alpha or add, not ${JSON.stringify(b)}`);
}

/** Tint levels per channel for Canvas 2D sprites: a tint is rounded to one
 *  of 16 levels a channel, so a fading color reuses a few cached copies. */
export const TINT_LEVELS = 16;

/** A sprite color's tint rounded to TINT_LEVELS a channel, or null for
 *  white (no tint needed). */
export function quantizeTint([r, g, b]) {
  const k = TINT_LEVELS - 1;
  const q = [r, g, b].map((c) => Math.round(Math.min(1, Math.max(0, c)) * k));
  return q.every((c) => c === k) ? null : q;
}

/** Tinted copies of sprite images for Canvas 2D, which can't tint a
 *  drawImage: least recently used first out, past `max` copies or `pixels`
 *  pixels in all (8M pixels is 32 MB). `max` is every tint of one image
 *  (TINT_LEVELS cubed): a frame that draws more tints than the cache holds
 *  misses on every one of them, as least-recently-used goes round in a
 *  circle, so small images are held back by `pixels` alone.
 *  `make(w, h)` returns a canvas (a test passes its own). */
export class TintCache {
  constructor({ max = TINT_LEVELS ** 3, pixels = 8 << 20, make = null } = {}) {
    this.max = max;
    this.pixels = pixels;
    this.used = 0;
    this.map = new Map();
    this.make = make ?? ((w, h) => {
      if (typeof OffscreenCanvas !== 'undefined') return new OffscreenCanvas(w, h);
      const c = document.createElement('canvas');
      c.width = w;
      c.height = h;
      return c;
    });
  }

  /** The `rect` [x y w h] of `img`, multiplied by tint `q` (from
   *  quantizeTint), as a canvas of that size; null when it is empty. */
  get(img, name, rect, q) {
    const [sx, sy, sw, sh] = rect.map((v) => Math.round(v));
    if (!(sw > 0 && sh > 0)) return null;
    const key = `${name}|${sx},${sy},${sw},${sh}|${q.join(',')}`;
    const hit = this.map.get(key);
    if (hit && hit.img === img) {
      this.map.delete(key);
      this.map.set(key, hit);
      return hit.canvas;
    }
    if (hit) this.drop(key);
    const canvas = this.make(sw, sh);
    const t = canvas.getContext('2d');
    t.drawImage(img, sx, sy, sw, sh, 0, 0, sw, sh);
    t.globalCompositeOperation = 'multiply';
    const k = TINT_LEVELS - 1;
    t.fillStyle = `rgb(${q.map((c) => Math.round((c / k) * 255)).join(',')})`;
    t.fillRect(0, 0, sw, sh);
    // multiply filled the see-through parts too: keep the image's alpha.
    t.globalCompositeOperation = 'destination-in';
    t.drawImage(img, sx, sy, sw, sh, 0, 0, sw, sh);
    this.map.set(key, { img, canvas, size: sw * sh });
    this.used += sw * sh;
    while (this.map.size > 1 && (this.map.size > this.max || this.used > this.pixels)) this.drop(this.map.keys().next().value);
    return canvas;
  }

  drop(key) {
    const e = this.map.get(key);
    if (!e) return;
    this.used -= e.size;
    this.map.delete(key);
  }

  clear() {
    this.map.clear();
    this.used = 0;
  }
}

const NO_TEXT_FX = { outline: null, shadow: null, bold: false, italic: false };

/** src/draw.rs ITALIC_SLANT: `italic` moves x this much right per pixel above the baseline. */
export const ITALIC_SLANT = 0.2;

/** A text command's `outline: [width color]` and `shadow: [dx dy color]`
 *  (colour black when left out), as src/draw.rs reads them; a bad one is
 *  left out here, where desktop reports it. Also its faux `bold` and `italic`. */
export function textFx(cmd) {
  const part = (v, n) => {
    if (!Array.isArray(v) || v.length < n || v.length > n + 1) return null;
    const nums = v.slice(0, n);
    if (!nums.every((x) => typeof x === 'number' && Number.isFinite(x))) return null;
    const c = v.length > n ? cssColor(v[n], null) : 'rgba(0,0,0,1)';
    return c == null ? null : [...nums, c];
  };
  const outline = part(cmd.outline, 1);
  return { outline: outline && outline[0] > 0 ? outline : null, shadow: part(cmd.shadow, 2), bold: cmd.bold === true, italic: cmd.italic === true };
}

/** Offsets of a bitmap-font outline's copies: Builder's bitmap_ring in src/draw.rs. */
export function bitmapRing(w, size) {
  const n = Math.min(4, Math.max(1, Math.ceil(w / Math.max(size, 0.01))));
  const step = w / n;
  const out = [];
  for (let j = -n; j <= n; j++) for (let i = -n; i <= n; i++) if (i || j) out.push([i * step, j * step]);
  return out;
}

/** A batch command's flat numbers (`rects`, `circles`), checked as src/draw.rs does. */
export function batchNums(a, per, what) {
  if (!Array.isArray(a)) throw new Error(`${what} needs a flat list of numbers`);
  if (a.length % per) throw new Error(`${what} needs ${per} numbers per item, got ${a.length} numbers`);
  for (const x of a) if (typeof x !== 'number') throw new Error(`${what}: ${JSON.stringify(x)} is not a number`);
  return a;
}

/** A batch command's `colors` as CSS colors, one per item, or null to use `color`. */
export function batchColors(cmd, n, what) {
  if (cmd.colors == null) return null;
  if (!Array.isArray(cmd.colors)) throw new Error(`${what}: colors needs a list`);
  if (cmd.colors.length !== n) throw new Error(`${what}: ${n} items but ${cmd.colors.length} colors`);
  return cmd.colors.map((c) => {
    const css = cssColor(c, null);
    if (css == null) throw new Error(`${what}: bad color ${JSON.stringify(c)}`);
    return css;
  });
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

// The particle evaluator for Canvas 2D (crates/gay-particles, in the
// engine's module, web/wasm.js), used the first time a game drawn with
// Canvas 2D has particle files. The wgpu renderer has it built in.
async function newParticles() {
  try {
    return new (await loadEngine()).Particles();
  } catch (e) {
    throw new Error('web/engine is not built (scripts/build-web.sh)');
  }
}

/** The share of cosmetic particles drawn (`vfx-quality`, 0..1): `?vfx-quality=`
 *  on the page, else the game's config. Canvas 2D draws at most half (the
 *  VFX design's D10); the wgpu renderers draw them all. */
export function vfxQuality(config, canvas2d, search = globalThis.location?.search ?? '') {
  const q = new URLSearchParams(search).get('vfx-quality');
  if (q != null && q !== '' && Number.isFinite(Number(q))) return Math.min(1, Math.max(0, Number(q)));
  const c = Number.isFinite(config?.['vfx-quality']) ? Math.min(1, Math.max(0, config['vfx-quality'])) : 1;
  return canvas2d ? Math.min(c, 0.5) : c;
}

/** `?particles=cpu` or `?particles=gpu`: where particle files are worked
 *  out; null leaves it to the renderer (the GPU, unless it is a software one). */
export function gpuParticles(search = globalThis.location?.search ?? '') {
  const p = new URLSearchParams(search).get('particles');
  return p === 'cpu' ? false : p === 'gpu' ? true : null;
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

//------------------------------------------------------------ rollback

/** A one-shot `sound` (no id, not looping), as src/audio_rules.rs
 *  is_one_shot: a string or number id, or loop: true, makes it a voice. */
const isOneShot = (fx) => typeof fx.sound === 'string'
  && !(typeof fx.id === 'string' || typeof fx.id === 'number') && fx.loop !== true;

/** A `volume` effect, not a sound or music with a volume (is_volume_effect). */
const isVolumeEffect = (fx) => 'volume' in fx && !('sound' in fx) && !('music' in fx);

/** How an effect is handled when ticks may run more than once (src/net.rs
 *  fx_class): 'state', 'offline', 'one-shot', 'voice' or 'commit'. */
export function fxClass(fx) {
  if (typeof fx.physics === 'string' || 'tick-rate' in fx || isLocaleEffect(fx)) return 'state';
  if (typeof fx.fs === 'string' || isHttpEffect(fx) || 'game' in fx || ('pick' in fx && !('sound' in fx))) return 'offline';
  if (isOneShot(fx) || 'rumble' in fx || 'log' in fx) return 'one-shot';
  if (typeof fx.sound === 'string' || 'sound-stop' in fx || 'music' in fx || isVolumeEffect(fx)) return 'voice';
  return 'commit';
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

export class Game {
  constructor({ ys, canvas, gameUrl, srcUrl, log, name = 'game', renderer = null, res = 'auto', folder = null, headless = false, rootUrl = null, edit = null }) {
    // The relay keeps players on other YS runtimes out of the room (web/net.js).
    if (!headless) net.setRuntime(() => (ys.kind === 'ysc' ? ys.version ?? 'ysc' : 'libys'));
    // A game with `netcode: rollback` asks rooms for it (src/net.rs, D7).
    if (!headless) net.setNetcode(() => (this.rollbackWanted() ? 'rollback' : null));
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
    this.ctx = renderer || headless ? null : canvas.getContext('2d');
    this.fetching = new Set();   // asset files on their way to the renderer
    renderer?.clearAssets();
    this.config = { title: 'GAY Engine', width: 800, height: 600, 'tick-rate': 60 };
    this.hasState = false;   // the state itself lives in YS: see getState()
    this.view = [];
    this.tick = 0;
    this.error = null;
    this.sprites = new Map();
    this.tints = new TintCache();
    this.atlases = new Map();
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
    await loadRules();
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
    this.pluginManifests = [];
    try {
      // no-cache: a hot reload (web/host.js) must see the files as saved.
      const r = await fetch(new URL('sources.json', this.gameUrl), { cache: 'no-cache' });
      if (!r.ok) {
        if (r.status !== 404) this.log(`sources.json: HTTP ${r.status} ${r.statusText}`);
        return;
      }
      const names = await r.json();
      const files = await Promise.all(names.map(async (name) => {
        const f = await fetch(new URL(name, this.gameUrl), { cache: 'no-cache' });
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
    await loadRules();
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
   *  with "_save" (src/save_slot.rs checks the effect). */
  save(fx) {
    let key, slot;
    try {
      ({ key, slot } = JSON.parse(rules.saveTarget(JSON.stringify(fx))));
    } catch (e) {
      this.log(e.message);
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
    // A changed plugin manifest changes what the whole game sees.
    if (JSON.stringify(this.pluginManifests ?? []) !== this.loadedManifests) return { reload: true };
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
    await loadRules();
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
    this.loadedManifests = JSON.stringify(this.pluginManifests ?? []);
    const pre = plugins.line;
    const first = 1 + pre.replace(/\n$/, '').split('\n').length;
    const joined = rules.Sources.join(first, JSON.stringify(files.map(({ name, text }) => ({ name, text }))));
    const src = `!ys-0\n${pre}${joined.body}${this.driver}\n=>: nil\n`;
    const r = p.error ? { error: `prelude: ${p.error}` }
      : this.edit ? await evalCached(this.ys, 'editor', src) : await this.ys.eval(src);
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

  /** For config requires: why this page lacks each capability in `need`,
   *  {name: why} (after probing what has to be loaded to know). A hosted
   *  game draws with its host's renderer (`hostRenderer`, set by web/host.js),
   *  so it checks that one; a headless game with no host (tests) checks none. */
  async missingCapabilities(need) {
    const why = {};
    const wants = (n) => Array.isArray(need) && need.includes(n);
    if (!this.headless || this.hostRenderer !== undefined) {
      const r = this.headless ? this.hostRenderer : this.renderer;
      if (!r) for (const n of ['webgpu', 'shaders', '3d']) why[n] = 'drawing with Canvas 2D';
      else if (r.backend === 'Gl') why.webgpu = 'drawing with WebGL2';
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

  async finishLoad({ keepState, mergeInit = false }) {
    await loadRules();
    const cfg = await this.ys.eval('=>: (if (resolve (quote config)) (config) {})');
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
    if (!this.error) {
      const need = cfg.data?.requires ?? null;
      const why = await this.missingCapabilities(need);
      const req = rules.checkRequires(JSON.stringify(need), JSON.stringify(why));
      if (req) this.error = `config(): ${req}`;
    }
    if (!cfg.error) {
      this.config = { ...this.config, ...cfg.data };
      this.hasConfig = true;
      this.configRate = this.config['tick-rate'];
      // A tick-rate effect outlasts a reload, as on the desktop.
      if (this.rateOverride != null) this.config['tick-rate'] = this.rateOverride;
    }
    const sh = await this.ys.eval('=>: deref(engine-shaders)');
    const shaders = sh.data && Object.keys(sh.data).length ? sh.data : null;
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
    if (this.renderer) {
      this.syncShaders();
    } else if (shaders) {
      this.log(`note: shaders (${Object.keys(shaders).join(', ')}) need the wgpu renderer; drawing without them`);
    }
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
      seed: seed % 2147483648, engine: rules.engineVersion(), width: this.config.width, height: this.config.height,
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
    // and hosted games' viewports (web/host.js) read the bytes as they are.
    // Canvas 2D reads the view in JS, where the browser's own JSON.parse is
    // quicker than unpacking it (web/packed.js).
    const packed = this.ys.callView && this.renderer;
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
   *  (Canvas 2D, hosted games); the wgpu renderer and viewports() read the bytes. */
  get view() {
    this._view ??= unpackView(this.packed);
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

  /** Send an http effect (http.js; the engine's module checks it). Online games and hosted games drop
   *  them, as on the desktop: every machine would get its own answer. */
  httpEffect(fx) {
    if (this.net) { this.log('[http] requests are off in online games: 1 dropped'); return; }
    if (this.headless) return;
    this.http.request(fx, this.config.http, (m) => this.log(m));
  }

  effect(fx) {
    if ('log' in fx) this.log(String(fx.log));
    // sound, sound-stop, music and volume. Catching up plays no one-shots
    // from the past (voices still follow); a muted hosted game plays nothing.
    this.audio.effect(fx, this.quiet, !!this.muted);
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
   *  scanlines and shapes stay sharp at any zoom (nativeRes). Canvas 2D,
   *  and wgpu with ?res=game, draw at the game's size and let the browser
   *  scale it up. */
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
   *  are under each point, topmost first. The wgpu renderer runs the
   *  desktop's code (src/draw.rs); Canvas 2D has its own copy (pick2d). */
  answerPicks(input) {
    if (!this.picks.length) return;
    const picks = this.picks;
    this.picks = [];
    if (this.renderer) {
      const { width, height } = this.logical();
      if (this.hosts.used) this.hosts.syncRenderer(this.renderer);
      try {
        input.picks = JSON.parse(this.packed
          ? this.renderer.pickPacked(this.packed, width, height, JSON.stringify(picks))
          : this.renderer.pick(JSON.stringify(this.view), width, height, JSON.stringify(picks)));
        return;
      } catch (e) {
        this.log(`pick: ${e.message ?? e}`);
      }
    }
    // Canvas 2D: picks through a viewport ask the hosted game's own shapes.
    const through = picks.filter((e) => typeof e.viewport === 'string');
    input.picks = answerPicks(this.idShapes(), picks.filter((e) => typeof e.viewport !== 'string'));
    if (!through.length) return;
    const places = this.viewports();
    for (const e of through) {
      const tag = e.tag == null ? 'pick' : typeof e.tag === 'string' ? e.tag : JSON.stringify(e.tag);
      const place = [...places].reverse().find((p) => p.id === e.viewport);
      const g = this.hosts.games.get(e.viewport)?.game;
      const at = Array.isArray(e.pick) && e.pick.length === 2 ? e.pick : null;
      input.picks[tag] = place && g && at && placementContains(place, at)
        ? answerPicks(g.idShapes(), [{ pick: toGame(place, at) }]).pick ?? [] : [];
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
        this.folder = new MemoryFolder(this.memoryFiles(await loadEngine()));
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

  /** The game's files as the page has them, for an in-memory folder; data
   *  the page has no text of is written by the engine's writer
   *  (src/yaml_out.rs, through `m`, the engine's module). */
  memoryFiles(m) {
    const toYaml = (v) => m.yamlDump(JSON.stringify(v));
    const toJson = (v) => m.jsonDump(JSON.stringify(v));
    const files = {};
    for (const { name, text } of [...(this.sources ?? []), ...(this.pluginManifests ?? [])]) files[name] = text;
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
    // The id each request is answered under (src/fs_check.rs request_id).
    const m = await loadEngine();
    const ids = reqs.map((r) => m.fsId(JSON.stringify(r)));
    try {
      input.fs = await (await this.getFolder()).answer(reqs, this.watches);
    } catch (e) {
      input.fs = Object.fromEntries(ids.map((id) => [id, { error: `fs: ${e.message ?? e}` }]));
    }
    // A change wins over the watch's own "ok" in the same input.
    Object.assign(input.fs, events);
    // Code written (the editor's Code tool): hosted games hot reload, as a
    // hosted game on the desktop notices its files changing.
    const code = reqs.some((r, i) => r.fs === 'write' && /\.ys$/.test(String(r.path))
      && !input.fs?.[ids[i]]?.error);
    if (code && this.hosts.used) this.hosts.sourcesChanged();
    // An asset written (the editor sliced a sheet): sprites and atlases are
    // loaded again, as the desktop's renderer forgets them.
    const assets = reqs.some((r, i) => ['write', 'rename', 'delete'].includes(r.fs)
      && [r.path, r.to].some((p) => typeof p === 'string' && p.startsWith('assets/'))
      && !input.fs?.[ids[i]]?.error);
    if (assets) this.assetsChanged();
  }

  /** Forget the loaded sprites and atlases, this game's and its hosted
   *  games', so changed files are fetched again. */
  assetsChanged() {
    for (const g of [this, ...[...(this.hosts?.games.values() ?? [])].map((h) => h.game)]) {
      if (!g) continue;
      g.sprites = new Map();
      g.atlases = new Map();
      g.tints?.clear();
    }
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
      const m = JSON.parse(this.sourceMap?.mapLine(r.line) ?? 'null');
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
   *  scoped) and quality; for Canvas 2D, the wasm evaluator's. */
  syncParticles() {
    const all = this.hosts.used ? this.hosts.particles(this.particles) : this.particles;
    const key = this.hosts.used ? JSON.stringify(all) : this.particlesVersion;
    const q = vfxQuality(this.config, !this.renderer);
    if (this.renderer) {
      if (key !== this.sentParticles) this.renderer.setParticles?.(JSON.stringify(all));
      this.renderer.setVfxQuality?.(q);
      const gp = gpuParticles();
      if (gp != null) this.renderer.setGpuParticles?.(gp);
    } else if (Object.keys(all).length) {
      if (!this.particlesEval && !this.particlesLoading) {
        this.particlesLoading = newParticles()
          .then((p) => { this.particlesEval = p; this.sentParticles = null; this.render(); })
          .catch((e) => this.log(`note: ${e.message}; Canvas 2D draws no particle files`));
      }
      if (this.particlesEval && key !== this.sentParticles) this.particlesEval.setSystems(JSON.stringify(all));
      if (!this.particlesEval) return;
    }
    this.sentParticles = key;
    this.particleQuality = q;
  }

  /** `{particles ...}` with Canvas 2D: the same evaluator, through wasm. */
  drawParticles(cmd) {
    // A hosted game in a Canvas 2D viewport draws with its own systems.
    if (this.headless) this.syncParticles();
    if (!this.particlesEval) return;
    const cmds = JSON.parse(this.particlesEval.expand(JSON.stringify(cmd), this.particleQuality ?? 0.5));
    const op = blendOp(cmd);
    this.ctx.save();
    try {
      if (op) this.ctx.globalCompositeOperation = op;
      for (const c of cmds) this.draw(c);
    } finally { this.ctx.restore(); }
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
    if (this.renderer) {
      this.hosts.syncRenderer(this.renderer);
      try { return JSON.parse(this.renderer.pickHosted(id, JSON.stringify(picks))); } catch (e) { this.log(`pick: ${e.message ?? e}`); }
    }
    const g = this.hosts.games.get(id)?.game;
    return g ? answerPicks(g.idShapes(), picks) : {};
  }

  /** Play online (see src/net.rs): join the room at the relay `url`, wait for
   *  the other players, and restart the game with the room's seed and
   *  env.net. run() then plays in lockstep, or rollback (rollbackTick). */
  async goOnline(url, { players = 2, delay = null, say = () => {} } = {}) {
    await net.ready();
    delay ??= net.defaultDelay();
    const title = this.config.title ?? 'GAY Engine';
    // A seat this browser held in the room (the tab closed or reloaded
    // mid-game) is taken back.
    const secrets = new net.Secrets(url, title);
    const joined = await net.join(url, title, players, delay, say, secrets.all());
    this.net = this.netPlay(joined, { url, secrets });
    this.seed = joined.start.seed;
    const n = this.net.lock;
    if (this.catchingUp()) this.log(`back online as player ${n.me + 1}: catching up to tick ${this.net.catchUp}`);
    else this.log(`online: player ${n.me + 1} of ${n.players}, ${n.delay} ticks of input delay${this.net.rollback ? ', rollback' : ''}`);
    await this.start(joined.start.seed);
  }

  /** The state of an online game (as src/main.rs NetPlay). */
  netPlay({ client, start, me, welcome }, { url, room = null, secrets = null }) {
    const secret = typeof welcome?.rejoin === 'string' ? welcome.rejoin : null;
    if (secret && secrets) secrets.keep(me, secret);
    const players = start.players ?? 2;
    const delay = start.delay ?? net.DEFAULT_DELAY;
    const rollback = this.rollbackRoom(start);
    return {
      // `lock` is the bookkeeping: net.Lockstep, or net.Rollback in a
      // rollback room (both have me, players, delay, next, waitingFor).
      lock: rollback ? new net.Rollback(me, players, delay, this.rollbackWindow(), net.NEUTRAL)
        : new net.Lockstep(me, players, delay, net.NEUTRAL),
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
    n.client.send(net.rejoinHello(n.url, n.title, n.secret, netFrom(n)));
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
    await net.ready();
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
    this.log(`room ${room} started: player ${me + 1} of ${this.net.lock.players}, ${this.net.lock.delay} ticks of input delay${this.net.rollback ? ', rollback' : ''}`);
    await this.startNow(start.seed);
  }

  /** Leave the online game and restart in the lobby, saying why. */
  async backToLobby(notice = null) {
    this.net?.client.close();
    if (this.net?.rollback) await this.rollbackForget();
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

  //------------------------------------------------------------ rollback
  // A game with `netcode: rollback` (ysc, tick-rate > 0) runs the next tick
  // at once, guessing the inputs that are not here yet, keeps a frame of
  // every tick, and when a real input turns out different, loads the frame
  // of the first wrong tick and runs the ticks again, quietly and without
  // view (the plan in docs/multiplayer.md; src/main.rs does the same on the
  // desktop). The bookkeeping is net.Rollback.

  /** Does this game ask for rollback netcode? It needs ysc and a tick-rate
   *  (plan D1, D2); otherwise it plays lockstep. */
  rollbackWanted() {
    return this.netcode() === 'rollback' && this.ys.kind === 'ysc' && (this.configRate ?? this.config['tick-rate']) > 0;
  }

  /** The netcode the game asks for: play.html's ?netcode= (for tests), or
   *  config's `netcode`. */
  netcode() {
    return this.netcodeOverride ?? this.config?.netcode ?? 'lockstep';
  }

  /** Does the room that just started play rollback? The relay says so in
   *  `start` (the first player's choice, plan D7). A relay from before
   *  rollback says nothing, and then everyone plays lockstep, as the
   *  desktop does (src/rollplay.rs), so a mixed room never splits. */
  rollbackRoom(start) {
    const wanted = this.rollbackWanted();
    if (this.netcode() === 'rollback' && !wanted && !this.saidLockstep) {
      this.saidLockstep = true;
      this.log(`[net] netcode: rollback needs the ysc runtime and a tick-rate; this game plays lockstep`);
    }
    return start.netcode === 'rollback' && wanted;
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
    if (!catching && lock.shouldSkip(rollbackRttTicks(n, this.config['tick-rate']))) {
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
   *  in src/net.rs): state ones (physics, tick-rate, locale) at once, as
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
    const input = { dt, players: step.inputs, tick: this.tick };
    const report = this.physics?.tick(dt);
    if (report) input.physics = JSON.parse(report);
    const t0 = performance.now();
    const res = await this.ys.call('engine-advance', input);
    this.stats.lastMs = performance.now() - t0;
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
    await this.rollbackSnap(t + 1);
  }

  /** Keep the current state as frame `id`, with what the next update
   *  depends on outside YS (src/game.rs Game::snap). */
  async rollbackSnap(id) {
    const r = this.net.rollback;
    const res = await this.ys.call('engine-snap', id);
    if (res.error) { this.error = `rollback: ${res.error}`; return; }
    r.frames.get(id)?.physics?.free?.();
    r.frames.set(id, {
      tick: this.tick, physics: this.physics?.copy() ?? null, rateOverride: this.rateOverride,
      tickRate: this.config['tick-rate'], localeChoice: this.localeChoice,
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
        r.frames.delete(id);
      }
      const res = await this.ys.call('engine-drop-frames', drop);
      if (res.error) this.log(`forgetting rollback frames: ${res.error}`);
    }
  }

  /** Forget every frame (the online game is over). */
  async rollbackForget() {
    const r = this.net.rollback;
    for (const f of r.frames.values()) f.physics?.free?.();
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

  /** A host's own command may name a hosted game's asset as "id:name"
   *  (prelude host-asset, Builder::sc in src/draw.rs): [that game, name]. */
  hostedAsset(name) {
    const i = typeof name === 'string' ? name.indexOf(':') : -1;
    const g = i > 0 ? this.hosts?.games.get(name.slice(0, i))?.game : null;
    return g ? [g, name.slice(i + 1)] : null;
  }

  sprite(name) {
    const h = this.hostedAsset(name);
    if (h) return h[0].sprite(h[1]);
    let s = this.sprites.get(name);
    if (!s) {
      s = new Image();
      s.onload = () => (this.onAsset ? this.onAsset() : this.render());
      s.src = new URL(`assets/${name}.png`, this.gameUrl).href;
      this.sprites.set(name, s);
    }
    return s.complete && s.naturalWidth ? s : null;
  }

  /** The parsed regions of assets/<name>.atlas.json: a Map, null while
   *  loading, or an Error. Same format as parse_atlas in src/draw.rs. */
  atlas(name) {
    const h = this.hostedAsset(name);
    if (h) return h[0].atlas(h[1]);
    if (!this.atlases.has(name)) {
      // Set into this map: after assetsChanged a late answer is dropped.
      const atlases = this.atlases;
      atlases.set(name, null);
      fetch(new URL(`assets/${name}.atlas.json`, this.gameUrl))
        .then((r) => (r.ok ? r.json() : Promise.reject(new Error(`assets/${name}.atlas.json: ${r.status}`))))
        .then((a) => {
          if (!a || typeof a.regions !== 'object') throw new Error(`${name}.atlas.json needs a "regions" map`);
          const m = new Map();
          for (const [k, r] of Object.entries(a.regions)) {
            const rect = Array.isArray(r) ? r : r.rect;
            if (!Array.isArray(rect) || rect.length !== 4) throw new Error(`region ${k} needs [x y w h]`);
            const slice = Array.isArray(r) ? null : r.slice ?? null;
            if (slice != null && !(Array.isArray(slice) && slice.length === 4)) throw new Error(`region ${k}: slice needs [left top right bottom]`);
            m.set(k, { rect, pivot: Array.isArray(r) ? null : r.pivot ?? null, slice });
          }
          return m;
        })
        .catch((e) => { this.log?.(`sprite ${name}: ${e.message}`); return e; })
        .then((v) => { atlases.set(name, v); this.onAsset ? this.onAsset() : this.render(); });
    }
    const a = this.atlases.get(name);
    return a instanceof Map ? a : null;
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
        const face = new FontFace(fontFamily(name), bytes);
        await face.load();
        document.fonts.add(face);
        this.fonts.set(name, fontMetrics(bytes));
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
    if (this.headless) return;
    this.hosts.dirty = false;
    if (this.renderer) {
      this.syncParticles();
      return this.renderGpu();
    }
    this.syncParticles();
    const { ctx, canvas } = this;
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.fillStyle = cssColor(this.config.background, '#0d0d14');
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    for (const cmd of this.view) {
      if (cmd && typeof cmd === 'object' && ('mesh' in cmd || 'camera3d' in cmd || 'light3d' in cmd)) {
        // 3D needs the wgpu renderer (web/engine); Canvas 2D draws only the 2D layers.
        if (!this.warned3d) this.log('draw: 3D commands need the wgpu renderer (WebGPU or WebGL2); Canvas 2D skips them');
        this.warned3d = true;
        continue;
      }
      try { this.draw(cmd); } catch (e) { /* skip a bad command */ }
    }
    const problem = this.error ?? this.netProblem();
    if (problem) this.overlay(problem);
  }

  /** GPU ms per frame: a number, null when the renderer can't time frames
   * (WebGL2, Canvas 2D), undefined before the first timed frame. */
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
      // A panic in the renderer (a wasm trap) leaves it unusable.
      if (e instanceof WebAssembly.RuntimeError) return this.gpuStopped(`the renderer crashed: ${e.message}; the console has more`);
    }
    let lost;
    try { lost = renderer.lost; } catch (e) { lost = String(e?.message ?? e); }
    if (lost) return this.gpuStopped(lost);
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

  // save/restore around every command, even one that throws: inside a
  // group, a leaked save would make the group's restore pop the wrong state.
  draw(cmd) {
    if ('group' in cmd) return this.group(cmd);
    if ('viewport' in cmd) return this.viewport(cmd);
    if ('particles' in cmd) return this.drawParticles(cmd);
    this.ctx.save();
    try {
      const op = blendOp(cmd);
      if (op) this.ctx.globalCompositeOperation = op;
      this.shape(cmd);
    } finally { this.ctx.restore(); }
  }

  /** Draw the `rect` [x y w h] of sprite `name` (image `img`) into the box
   *  at dx dy dw dh, tinted and faded by `rgba` ([r g b a] in 0..1, sRGB)
   *  as the GPU renderers do: alpha through globalAlpha, the tint through a
   *  cached tinted copy (quantized, see quantizeTint). */
  drawTinted(img, name, rect, rgba, dx, dy, dw, dh) {
    const { ctx } = this;
    const [sx, sy, sw, sh] = rect;
    const [r, g, b, a] = rgba ?? [1, 1, 1, 1];
    if (!(a > 0)) return;
    const q = quantizeTint([r, g, b]);
    const tinted = q && this.tints.get(img, name, rect, q);
    const alpha = ctx.globalAlpha;
    if (a < 1) ctx.globalAlpha = alpha * a;
    if (tinted) ctx.drawImage(tinted, 0, 0, tinted.width, tinted.height, dx, dy, dw, dh);
    else ctx.drawImage(img, sx, sy, sw, sh, dx, dy, dw, dh);
    ctx.globalAlpha = alpha;
  }

  /** `{sprites: [x y w h ...], sprite: name}` (Builder::sprites in
   *  src/draw.rs): each placed like a plain sprite, with its own `rots`,
   *  `regions` and `colors` if given. */
  spriteBatch(cmd) {
    const { ctx } = this;
    const a = batchNums(cmd.sprites, 4, 'sprites');
    const n = a.length / 4;
    if (typeof cmd.sprite !== 'string') throw new Error('sprites needs sprite: name');
    const colors = cmd.colors == null ? null : batchColors(cmd, n, 'sprites') && cmd.colors.map(colorRgba);
    const each = (k, what) => {
      const v = cmd[k];
      if (v == null) return null;
      if (!Array.isArray(v)) throw new Error(`sprites: ${k} needs a list`);
      if (v.length !== n) throw new Error(`sprites: ${n} items but ${v.length} ${what}`);
      return v;
    };
    const rots = each('rots', 'rots');
    const regions = each('regions', 'regions');
    const img = this.sprite(cmd.sprite);
    if (!img) return;
    const atlas = cmd.region != null || regions ? this.atlas(cmd.sprite) : null;
    const whole = { rect: [0, 0, img.naturalWidth, img.naturalHeight], pivot: null };
    const shared = cmd.region != null ? atlas?.get?.(cmd.region) : whole;
    const color = colorRgba(cmd.color) ?? [1, 1, 1, 1];
    const [fx, fy] = [!!cmd['flip-x'], !!cmd['flip-y']];
    this.smoothing(cmd);
    for (let i = 0; i < n; i++) {
      const region = regions ? atlas?.get?.(regions[i]) : shared;
      if (!region) continue;
      let [x, y, w, h] = [a[4 * i], a[4 * i + 1], a[4 * i + 2], a[4 * i + 3]];
      const pivot = cmd.pivot ?? region.pivot;
      let [px, py] = pivot ?? [0.5, 0.5];
      if (!pivot) { x += w / 2; y += h / 2; }
      if (fx) px = 1 - px;
      if (fy) py = 1 - py;
      const rot = rots ? rots[i] : cmd.rot;
      ctx.save();
      ctx.translate(x, y);
      if (rot) ctx.rotate(rot);
      ctx.translate(-px * w + w / 2, -py * h + h / 2);
      if (fx || fy) ctx.scale(fx ? -1 : 1, fy ? -1 : 1);
      this.drawTinted(img, cmd.sprite, region.rect, colors ? colors[i] : color, -w / 2, -h / 2, w, h);
      ctx.restore();
    }
  }

  shape(cmd) {
    const { ctx } = this;
    const color = cssColor(cmd.color);
    const fill = cmd.fill ?? true;
    const lw = cmd.line ?? 2;
    ctx.fillStyle = ctx.strokeStyle = color;
    ctx.lineWidth = lw;
    const rotate = (x, y, w, h) => {
      if (cmd.rot) {
        ctx.translate(x + w / 2, y + h / 2);
        ctx.rotate(cmd.rot);
        ctx.translate(-(x + w / 2), -(y + h / 2));
      }
    };
    if (cmd.rect) {
      const [x, y, w, h] = cmd.rect;
      rotate(x, y, w, h);
      fill ? ctx.fillRect(x, y, w, h) : ctx.strokeRect(x, y, w, h);
    } else if (cmd.rects || cmd.circles) {
      // Batches, as src/draw.rs: [x y w h ...] or [x y r ...], each item in
      // its own `colors` entry if given.
      const rects = !!cmd.rects;
      const per = rects ? 4 : 3;
      const a = batchNums(rects ? cmd.rects : cmd.circles, per, rects ? 'rects' : 'circles');
      const colors = batchColors(cmd, a.length / per, rects ? 'rects' : 'circles');
      const rots = rects && cmd.rots != null ? batchNums(cmd.rots, 1, 'rects rots') : null;
      if (rots && rots.length !== a.length / 4) throw new Error(`rects: ${a.length / 4} items but ${rots.length} rots`);
      for (let i = 0; i < a.length; i += per) {
        if (colors) ctx.fillStyle = ctx.strokeStyle = colors[i / per];
        if (rects) {
          const [x, y, w, h] = [a[i], a[i + 1], a[i + 2], a[i + 3]];
          const rot = rots ? rots[i / 4] : cmd.rot;
          if (rot) {
            ctx.save();
            ctx.translate(x + w / 2, y + h / 2);
            ctx.rotate(rot);
            ctx.translate(-(x + w / 2), -(y + h / 2));
          }
          fill ? ctx.fillRect(x, y, w, h) : ctx.strokeRect(x, y, w, h);
          if (rot) ctx.restore();
        } else {
          ctx.beginPath();
          ctx.arc(a[i], a[i + 1], a[i + 2], 0, Math.PI * 2);
          fill ? ctx.fill() : ctx.stroke();
        }
      }
    } else if (cmd.circle) {
      const [x, y, r] = cmd.circle;
      ctx.beginPath();
      ctx.arc(x, y, r, 0, Math.PI * 2);
      fill ? ctx.fill() : ctx.stroke();
    } else if (Array.isArray(cmd.line)) {
      // (A number is the outline width of a `poly`, below.)
      const [x1, y1, x2, y2] = cmd.line;
      ctx.lineWidth = cmd.width ?? 2;
      ctx.beginPath(); ctx.moveTo(x1, y1); ctx.lineTo(x2, y2); ctx.stroke();
    } else if (cmd.sprites) {
      this.spriteBatch(cmd);
    } else if (cmd.poly) {
      ctx.beginPath();
      cmd.poly.forEach(([x, y], i) => (i ? ctx.lineTo(x, y) : ctx.moveTo(x, y)));
      ctx.closePath();
      fill ? ctx.fill() : ctx.stroke();
    } else if (cmd.polyline) {
      this.polyline(cmd);
    } else if ('text' in cmd) {
      const s = typeof cmd.text === 'string' ? cmd.text : JSON.stringify(cmd.text);
      const fx = textFx(cmd);
      if (cmd.font != null) this.fontText(s, String(cmd.font), cmd.x ?? 0, cmd.y ?? 0, cmd.size ?? 16, cmd.align, fx);
      else this.text(s, cmd.x ?? 0, cmd.y ?? 0, cmd.size ?? 2, cmd.align, fx);
    } else if (cmd.tilemap) {
      this.tilemap(cmd);
    } else if (cmd.sprite) {
      const img = this.sprite(cmd.sprite);
      let region = { rect: [0, 0, img?.naturalWidth, img?.naturalHeight], pivot: null };
      if (cmd.region != null) region = this.atlas(cmd.sprite)?.get(cmd.region);
      if (img && region) {
        const [sx, sy, sw, sh] = region.rect;
        const [fx, fy] = [!!cmd['flip-x'], !!cmd['flip-y']];
        let [x, y, w, h] = fitSprite(cmd, sw, sh);
        // Same placement as src/draw.rs: x y is where the pivot lands, and
        // flipping mirrors around the pivot. No pivot (or fit): x y is the
        // top-left corner and rot turns around the centre.
        const pivot = cmd.fit ? null : cmd.pivot ?? region.pivot;
        let [px, py] = pivot ?? [0.5, 0.5];
        if (!pivot) { x += w / 2; y += h / 2; }
        if (fx) px = 1 - px;
        if (fy) py = 1 - py;
        ctx.translate(x, y);
        if (cmd.rot) ctx.rotate(cmd.rot);
        ctx.translate(-px * w + w / 2, -py * h + h / 2);
        ctx.scale(fx ? -1 : 1, fy ? -1 : 1);
        this.smoothing(cmd);
        const rgba = colorRgba(cmd.color);
        const layout = spriteLayout(cmd, region);
        if (!layout) this.drawTinted(img, cmd.sprite, [sx, sy, sw, sh], rgba, -w / 2, -h / 2, w, h);
        else {
          for (const [[dx, dy, dw, dh], [px0, py0, pw, ph]] of spritePieces(region.rect, [w, h], layout.slice, layout.tile, layout.repeat, layout.offset)) {
            if (pw > 0 && ph > 0) this.drawTinted(img, cmd.sprite, [px0, py0, pw, ph], rgba, -w / 2 + dx, -h / 2 + dy, dw, dh);
          }
        }
      }
    }
  }

  // A sprite or tilemap's `filter:` (nearest or linear), else the game's
  // `config: filter`: linear turns on the browser's image smoothing (at high
  // quality, which also averages when an image is drawn much smaller).
  smoothing(cmd) {
    const smooth = (cmd.filter ?? this.config.filter) === 'linear';
    this.ctx.imageSmoothingEnabled = smooth;
    if (smooth) this.ctx.imageSmoothingQuality = 'high';
  }

  // Same as Builder::tilemap in src/draw.rs: a cell is a sheet index (rows
  // of tile-sized cells), [col row] in sheet tiles, an atlas region name, or
  // nil / negative / "" for none. [col row flip] and {region, flip} mirror
  // the cell: bit 1 in X, bit 2 in Y.
  /** A `polyline` in Canvas 2D: one color is the browser's own stroke (with
   *  the same joints, caps and miter limit); a color per point fills the
   *  pieces src/draw.rs draws, each segment with a gradient along it (their
   *  edges can show faint seams). */
  polyline(cmd) {
    const { ctx } = this;
    const t = ctx.getTransform();
    const line = polylineOf(cmd, Math.sqrt(Math.abs(t.a * t.d - t.b * t.c)));
    if (!line.pieces.length) return;
    if (!line.colors) {
      ctx.lineWidth = Math.abs(line.width);
      ctx.lineJoin = line.joint;
      ctx.lineCap = line.cap;
      ctx.miterLimit = MITER_LIMIT;
      ctx.beginPath();
      line.pts.forEach(([x, y], i) => (i ? ctx.lineTo(x, y) : ctx.moveTo(x, y)));
      if (line.closed) ctx.closePath();
      ctx.stroke();
      return;
    }
    const colors = line.colors.map((c) => cssColor(c));
    for (const piece of line.pieces) {
      const a = piece[0][1];
      const b = piece.find(([, i]) => i !== a)?.[1];
      if (b == null) ctx.fillStyle = colors[a];
      else {
        const [p, q] = [line.pts[a], line.pts[b]];
        const g = ctx.createLinearGradient(p[0], p[1], q[0], q[1]);
        g.addColorStop(0, colors[a]);
        g.addColorStop(1, colors[b]);
        ctx.fillStyle = g;
      }
      ctx.beginPath();
      piece.forEach(([[x, y]], i) => (i ? ctx.lineTo(x, y) : ctx.moveTo(x, y)));
      ctx.closePath();
      ctx.fill();
    }
  }

  tilemap(cmd) {
    const { ctx } = this;
    const img = this.sprite(cmd.sheet);
    if (!img || !Array.isArray(cmd.tilemap)) return;
    const pair = (v) => (Array.isArray(v) ? v : v == null ? null : [v, v]);
    const tile = pair(cmd.tile);
    const cell = pair(cmd.size) ?? tile;
    if (!cell) return;
    const [cw, ch] = cell;
    const cols = tile ? Math.max(1, Math.floor(img.naturalWidth / tile[0])) : 1;
    const named = (c) => (typeof c === 'string' && c) || (c && typeof c === 'object' && !Array.isArray(c) && c.region);
    const atlas = cmd.tilemap.some((r) => Array.isArray(r) && r.some(named)) ? this.atlas(cmd.sheet) : null;
    const [x0, y0] = [cmd.x ?? 0, cmd.y ?? 0];
    this.smoothing(cmd);
    // `color` tints and fades every cell, as on the GPU: one tinted copy of
    // the whole sheet (see drawTinted).
    const [cr, cg, cb, ca] = colorRgba(cmd.color) ?? [1, 1, 1, 1];
    if (!(ca > 0)) return;
    if (ca < 1) ctx.globalAlpha *= ca;
    const q = quantizeTint([cr, cg, cb]);
    const sheet = (q && this.tints.get(img, cmd.sheet, [0, 0, img.naturalWidth, img.naturalHeight], q)) || img;
    cmd.tilemap.forEach((row, r) => {
      if (!Array.isArray(row)) return;
      row.forEach((cell, c) => {
        let src = null;
        let flip = 0;
        if (typeof cell === 'number' && cell >= 0 && tile) {
          const i = Math.trunc(cell);
          src = [(i % cols) * tile[0], Math.floor(i / cols) * tile[1], tile[0], tile[1]];
        } else if (Array.isArray(cell) && (cell.length === 2 || cell.length === 3) && tile) {
          src = [Math.floor(cell[0]) * tile[0], Math.floor(cell[1]) * tile[1], tile[0], tile[1]];
          flip = cell[2] ?? 0;
        } else if (typeof cell === 'string' && cell) src = atlas?.get(cell)?.rect;
        else if (named(cell)) {
          src = atlas?.get(cell.region)?.rect;
          flip = cell.flip ?? 0;
        }
        if (!src) return;
        const [x, y] = [x0 + c * cw, y0 + r * ch];
        if (!(flip & 3)) {
          ctx.drawImage(sheet, ...src, x, y, cw, ch);
          return;
        }
        const [fx, fy] = [flip & 1 ? -1 : 1, flip & 2 ? -1 : 1];
        ctx.save();
        ctx.translate(x + cw / 2, y + ch / 2);
        ctx.scale(fx, fy);
        ctx.drawImage(sheet, ...src, -cw / 2, -ch / 2, cw, ch);
        ctx.restore();
      });
    });
  }

  // Same transform as src/draw.rs: p -> (x, y) + origin + R*S*(p - origin).
  // `clip: [x y w h]` (parent coordinates) clips to that rect's screen box.
  group(cmd) {
    const { ctx } = this;
    if (!Array.isArray(cmd.group)) return;
    const [ox, oy] = Array.isArray(cmd.origin) ? cmd.origin : [0, 0];
    const [sx, sy] = Array.isArray(cmd.scale) ? cmd.scale : [cmd.scale ?? 1, cmd.scale ?? 1];
    // A group's blend is its children's, unless they name their own.
    const op = blendOp(cmd);
    ctx.save();
    if (op) ctx.globalCompositeOperation = op;
    if (Array.isArray(cmd.clip) && cmd.clip.length === 4) {
      const m = ctx.getTransform();
      const [x0, y0, x1, y1] = clipBox([m.a, m.b, m.c, m.d, m.e, m.f], cmd.clip, null);
      ctx.setTransform(1, 0, 0, 1, 0, 0);
      ctx.beginPath();
      ctx.rect(x0, y0, x1 - x0, y1 - y0);
      ctx.clip();
      ctx.setTransform(m);
    }
    ctx.translate((cmd.x ?? 0) + ox, (cmd.y ?? 0) + oy);
    ctx.rotate(cmd.rot ?? 0);
    ctx.scale(sx, sy);
    ctx.translate(-ox, -oy);
    for (const c of cmd.group) {
      try { this.draw(c); } catch (e) { /* skip a bad command */ }
    }
    ctx.restore();
  }

  // A hosted game's last view in a rect, clipped to it (Builder::viewport in
  // src/draw.rs). The hosted game draws with its own sprites and fonts.
  viewport(cmd) {
    const { ctx } = this;
    const h = this.hosts.games.get(cmd.viewport);
    if (!h || !Array.isArray(cmd.rect) || cmd.rect.length !== 4) return;
    const v = h.hostedView();
    const [x, y, w, hh] = cmd.rect;
    const m = viewportTransform(cmd.rect, v.size, v.scale, cmd.camera);
    ctx.save();
    // The hosted game draws as in its own window: normal blending.
    ctx.globalCompositeOperation = 'source-over';
    ctx.beginPath();
    ctx.rect(x, y, w, hh);
    ctx.clip();
    ctx.transform(...m);
    ctx.fillStyle = cssColor(v.background, '#0d0d14');
    ctx.fillRect(0, 0, v.size[0], v.size[1]);
    const g = h.game;
    if (g) {
      const own = g.ctx;
      g.ctx = ctx;
      try {
        for (const c of v.view) {
          if (!c || typeof c !== 'object' || 'mesh' in c || 'camera3d' in c || 'light3d' in c || 'post' in c) continue;
          try { g.draw(c); } catch { /* skip a bad command */ }
        }
      } finally { g.ctx = own; }
    }
    ctx.restore();
    if (v.error) {
      ctx.save();
      ctx.fillStyle = 'rgba(153,5,5,0.9)';
      ctx.fillRect(x, y, w, 14);
      ctx.restore();
      ctx.save();
      ctx.fillStyle = 'white';
      this.text(String(v.error).split('\n')[0].slice(0, Math.max(0, Math.floor((w - 8) / 8))), x + 4, y + 3, 1);
      ctx.restore();
    }
  }

  // Same metrics as the 8x8 bitmap font in src/draw.rs: 8*size px per glyph.
  // An outline and a shadow are offset copies, as on desktop (textFx).
  text(s, x, y, size, align, fx = NO_TEXT_FX) {
    const { ctx } = this;
    const g = 8 * size;
    const lines = s.split('\n');
    const width = Math.max(...lines.map((l) => l.length)) * g;
    if (align === 'center') x -= width / 2;
    else if (align === 'right') x -= width;
    ctx.font = `bold ${g}px ui-monospace, Menlo, Consolas, monospace`;
    ctx.textBaseline = 'top';
    // Bold draws each glyph again one font pixel right; italic slants the
    // line about the cells' bottom (as styled_text in src/draw.rs).
    const copies = fx.bold ? [0, size] : [0];
    const draw = (ox, oy) => lines.forEach((line, row) => {
      const top = y + oy + row * g * 1.25;
      ctx.save();
      if (fx.italic) ctx.transform(1, 0, -ITALIC_SLANT, 1, ITALIC_SLANT * (top + g), 0);
      [...line].forEach((ch, i) => {
        for (const b of copies) ctx.fillText(ch, x + ox + b + i * g + g * 0.1, top, g);
      });
      ctx.restore();
    });
    const ink = ctx.fillStyle;
    const ring = fx.outline ? bitmapRing(fx.outline[0], size) : [];
    if (fx.shadow) {
      const [dx, dy, c] = fx.shadow;
      ctx.fillStyle = c;
      for (const [ox, oy] of [...ring, [0, 0]]) draw(dx + ox, dy + oy);
    }
    if (fx.outline) {
      ctx.fillStyle = fx.outline[1];
      for (const [ox, oy] of ring) draw(ox, oy);
    }
    ctx.fillStyle = ink;
    draw(0, 0);
  }

  // A TTF font: size is the em size in px, y the top of the first line.
  // Same layout as Builder::font_text in src/draw.rs: each character at the
  // pen, which moves by its advance (no kerning or ligatures), lines the
  // font's line height apart, the block aligned by its widest line. Placing
  // characters one by one keeps the canvas from shaping "fi" into a ligature
  // and drawing narrower than text-width measures. An outline is strokeText
  // twice its width with round joins; the whole shadow, then the whole
  // outline, then the text, as on desktop.
  fontText(s, name, x, y, size, align, fx = NO_TEXT_FX) {
    const { ctx } = this;
    const m = this.fonts.get(name);
    if (!m) return;
    ctx.font = `${size}px "${fontFamily(name)}"`;
    ctx.textBaseline = 'alphabetic';
    ctx.textAlign = 'left';
    const adv = (c) => fontAdvance(m, c) * size;
    const lines = s.split('\n').map((l) => [...l]);
    const width = Math.max(...lines.map((l) => l.reduce((w, c) => w + adv(c), 0)));
    if (align === 'center') x -= width / 2;
    else if (align === 'right') x -= width;
    // Bold draws each glyph again size/16 px right; italic slants the line
    // about its baseline (as font_text in src/draw.rs).
    const copies = fx.bold ? [0, size / 16] : [0];
    const draw = (ox, oy, stroke) => lines.forEach((line, row) => {
      let pen = x + ox;
      const base = y + oy + (m.ascent + row * m.line) * size;
      ctx.save();
      if (fx.italic) ctx.transform(1, 0, -ITALIC_SLANT, 1, ITALIC_SLANT * base, 0);
      for (const c of line) {
        if (c !== ' ') {
          for (const b of copies) {
            if (stroke) ctx.strokeText(c, pen + b, base);
            ctx.fillText(c, pen + b, base);
          }
        }
        pen += adv(c);
      }
      ctx.restore();
    });
    const ink = ctx.fillStyle;
    if (fx.outline) {
      ctx.lineWidth = 2 * fx.outline[0];
      ctx.lineJoin = 'round';
    }
    if (fx.shadow) {
      const [dx, dy, c] = fx.shadow;
      ctx.fillStyle = ctx.strokeStyle = c;
      draw(dx, dy, !!fx.outline);
    }
    if (fx.outline) {
      ctx.fillStyle = ctx.strokeStyle = fx.outline[1];
      draw(0, 0, true);
    }
    ctx.fillStyle = ink;
    draw(0, 0, false);
  }

  /** Where the view's commands with an `id` land, bottom first, as
   *  [{id, hull}] in logical pixels: the same shapes as Builder in
   *  src/draw.rs makes, for Canvas 2D (which draws no 3D, so no meshes). */
  idShapes() {
    const out = [];
    // clip: the enclosing groups' clip box [x0 y0 x1 y1], or null.
    const top = (cmd, m, clip) => {
      if (!cmd || typeof cmd !== 'object') return [];
      const id = typeof cmd.id === 'string' ? cmd.id : null;
      const slot = id == null ? -1 : out.push(null) - 1;   // a group comes below its children
      let pts = [];
      try { pts = this.cmdPoints(cmd, m, top, clip); } catch { pts = []; }
      if (slot >= 0) out[slot] = { id, hull: clipHull(convexHull(pts), clip), tris: pickTris(cmd, m) };
      return pts;
    };
    for (const cmd of this.view) top(cmd, [1, 0, 0, 1, 0, 0], null);
    return out.filter((s) => s.hull.length);
  }

  /** The points a command draws (after the transform m), as src/draw.rs;
   *  a group's children go through `top`, which records their ids. */
  cmdPoints(cmd, m, top, clip) {
    const ap = ([x, y]) => [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
    const box = (x, y, w, h) => [[x, y], [x + w, y], [x + w, y + h], [x, y + h]].map(ap);
    const quad = (a, b, w) => {
      const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
      const len = Math.max(Math.hypot(dx, dy), 1e-6);
      const [nx, ny] = [-dy / len * w / 2, dx / len * w / 2];
      return [[a[0] + nx, a[1] + ny], [b[0] + nx, b[1] + ny], [b[0] - nx, b[1] - ny], [a[0] - nx, a[1] - ny]];
    };
    const outline = (pts, w) => pts.flatMap((p, i) => quad(p, pts[(i + 1) % pts.length], w));
    const pivoted = ([ax, ay], [w, h], [px, py], rot) => {
      const [s, c] = [Math.sin(rot), Math.cos(rot)];
      const [l, t] = [-px * w, -py * h];
      return [[l, t], [l + w, t], [l + w, t + h], [l, t + h]].map(([dx, dy]) => [ax + dx * c - dy * s, ay + dx * s + dy * c]);
    };
    const fill = cmd.fill ?? true;
    const lw = cmd.line ?? 2;
    const rot = cmd.rot ?? 0;
    if ('group' in cmd) {
      if (!Array.isArray(cmd.group)) return [];
      const [ox, oy] = Array.isArray(cmd.origin) ? cmd.origin : [0, 0];
      const [sx, sy] = Array.isArray(cmd.scale) ? cmd.scale : [cmd.scale ?? 1, cmd.scale ?? 1];
      const [s, c] = [Math.sin(rot), Math.cos(rot)];
      const [a, b, cc, d] = [c * sx, s * sx, -s * sy, c * sy];
      const [tx, ty] = [(cmd.x ?? 0) + ox, (cmd.y ?? 0) + oy];
      const g = [a, b, cc, d, tx - (a * ox + cc * oy), ty - (b * ox + d * oy)];
      const mm = [m[0] * g[0] + m[2] * g[1], m[1] * g[0] + m[3] * g[1], m[0] * g[2] + m[2] * g[3],
        m[1] * g[2] + m[3] * g[3], m[0] * g[4] + m[2] * g[5] + m[4], m[1] * g[4] + m[3] * g[5] + m[5]];
      if (Array.isArray(cmd.clip) && cmd.clip.length === 4) {
        // What a clipped group draws is cut to its clip box.
        const inner = clipBox(m, cmd.clip, clip);
        return clipHull(convexHull(cmd.group.flatMap((c) => top(c, mm, inner))), inner);
      }
      return cmd.group.flatMap((c) => top(c, mm, clip));
    }
    if (typeof cmd.viewport === 'string') {
      // Its own id covers the rect, if the game is open (src/draw.rs).
      if (!this.hosts.games.has(cmd.viewport) || !Array.isArray(cmd.rect)) return [];
      const [x, y, w, h] = cmd.rect;
      return box(x, y, w, h);
    }
    if (cmd.rect) {
      const [x, y, w, h] = cmd.rect;
      const pts = pivoted([x + w / 2, y + h / 2], [w, h], [0.5, 0.5], rot);
      return (fill ? pts : outline(pts, lw)).map(ap);
    }
    if (cmd.rects) {
      const a = cmd.rects;
      const out = [];
      for (let i = 0; i + 3 < a.length; i += 4) {
        const pts = pivoted([a[i] + a[i + 2] / 2, a[i + 1] + a[i + 3] / 2], [a[i + 2], a[i + 3]], [0.5, 0.5], rot);
        out.push(...(fill ? pts : outline(pts, lw)).map(ap));
      }
      return out;
    }
    if (cmd.circles) {
      const a = cmd.circles;
      const k = Math.sqrt(Math.abs(m[0] * m[3] - m[1] * m[2]));
      const out = [];
      for (let j = 0; j + 2 < a.length; j += 3) {
        const [x, y, r] = [a[j], a[j + 1], a[j + 2]];
        const n = Math.min(64, Math.max(12, Math.trunc(r * k * 0.8)));
        const pts = [...Array(n)].map((_, i) => [x + r * Math.cos(i / n * 2 * Math.PI), y + r * Math.sin(i / n * 2 * Math.PI)]);
        out.push(...(fill ? pts : outline(pts, lw)).map(ap));
      }
      return out;
    }
    if (cmd.circle) {
      const [x, y, r] = cmd.circle;
      const k = Math.sqrt(Math.abs(m[0] * m[3] - m[1] * m[2]));
      const n = Math.min(64, Math.max(12, Math.trunc(r * k * 0.8)));
      const pts = [...Array(n)].map((_, i) => [x + r * Math.cos(i / n * 2 * Math.PI), y + r * Math.sin(i / n * 2 * Math.PI)]);
      return (fill ? pts : outline(pts, lw)).map(ap);
    }
    if (Array.isArray(cmd.line)) {
      const [x1, y1, x2, y2] = cmd.line;
      return quad([x1, y1], [x2, y2], cmd.width ?? 2).map(ap);
    }
    if (cmd.poly) {
      const pts = cmd.poly.filter((p) => Array.isArray(p) && p.length === 2);
      if (pts.length < 2) return [];
      return (fill && pts.length >= 3 ? pts : outline(pts, lw)).map(ap);
    }
    if (cmd.polyline) {
      const k = Math.sqrt(Math.abs(m[0] * m[3] - m[1] * m[2]));
      return polylineOf(cmd, k).pieces.flat().map(([p]) => ap(p));
    }
    if ('text' in cmd) {
      const s = typeof cmd.text === 'string' ? cmd.text : JSON.stringify(cmd.text);
      const lines = s.split('\n');
      let [x, y] = [cmd.x ?? 0, cmd.y ?? 0];
      let width, height;
      if (cmd.font != null) {
        const f = this.fonts.get(String(cmd.font));
        if (!f) return [];
        const size = cmd.size ?? 16;
        width = Math.max(...lines.map((l) => [...l].reduce((w, c) => w + fontAdvance(f, c) * size, 0)));
        height = lines.length * f.line * size;
      } else {
        const g = 8 * (cmd.size ?? 2);
        width = Math.max(...lines.map((l) => [...l].length)) * g;
        height = g * (1 + 1.25 * (lines.length - 1));
      }
      if (cmd.align === 'center') x -= width / 2;
      else if (cmd.align === 'right') x -= width;
      return box(x, y, width, height);
    }
    if (cmd.tilemap) {
      if (!this.sprite(cmd.sheet) || !Array.isArray(cmd.tilemap)) return [];
      const pair = (v) => (Array.isArray(v) ? v : v == null ? null : [v, v]);
      const cell = pair(cmd.size) ?? pair(cmd.tile);
      if (!cell) return [];
      const cols = Math.max(0, ...cmd.tilemap.map((r) => (Array.isArray(r) ? r.length : 0)));
      return box(cmd.x ?? 0, cmd.y ?? 0, cols * cell[0], cmd.tilemap.length * cell[1]);
    }
    if (cmd.sprites) {
      // Each sprite's corners, as the plain sprite below (no fit).
      const img = this.sprite(cmd.sprite);
      const a = cmd.sprites;
      if (!img || !Array.isArray(a)) return [];
      const atlas = cmd.region != null || Array.isArray(cmd.regions) ? this.atlas(cmd.sprite) : null;
      const out = [];
      for (let i = 0; i + 3 < a.length; i += 4) {
        const name = Array.isArray(cmd.regions) ? cmd.regions[i / 4] : cmd.region;
        const region = name != null ? atlas?.get?.(name) : { pivot: null };
        if (!region) continue;
        const [x, y, w, h] = [a[i], a[i + 1], a[i + 2], a[i + 3]];
        const r = Array.isArray(cmd.rots) ? cmd.rots[i / 4] ?? 0 : rot;
        const pivot = cmd.pivot ?? region.pivot;
        if (!pivot) out.push(...pivoted([x + w / 2, y + h / 2], [w, h], [0.5, 0.5], r).map(ap));
        else {
          const px = cmd['flip-x'] ? 1 - pivot[0] : pivot[0];
          const py = cmd['flip-y'] ? 1 - pivot[1] : pivot[1];
          out.push(...pivoted([x, y], [w, h], [px, py], r).map(ap));
        }
      }
      return out;
    }
    if (cmd.sprite) {
      const img = this.sprite(cmd.sprite);
      if (!img) return [];
      let region = { rect: [0, 0, img.naturalWidth, img.naturalHeight], pivot: null };
      if (cmd.region != null) region = this.atlas(cmd.sprite)?.get(cmd.region);
      if (!region) return [];
      const [x, y, w, h] = fitSprite(cmd, region.rect[2], region.rect[3]);
      const pivot = cmd.fit ? null : cmd.pivot ?? region.pivot;
      if (!pivot) return pivoted([x + w / 2, y + h / 2], [w, h], [0.5, 0.5], rot).map(ap);
      const px = cmd['flip-x'] ? 1 - pivot[0] : pivot[0];
      const py = cmd['flip-y'] ? 1 - pivot[1] : pivot[1];
      return pivoted([x, y], [w, h], [px, py], rot).map(ap);
    }
    return [];
  }

  overlay(msg) {
    const { ctx, canvas } = this;
    ctx.fillStyle = 'rgba(20,0,0,0.85)';
    ctx.fillRect(0, 0, canvas.width, canvas.height);
    ctx.fillStyle = '#ff8080';
    ctx.font = '13px ui-monospace, Menlo, Consolas, monospace';
    ctx.textBaseline = 'top';
    const lines = msg.replace(/^\[net\] /, '').split('\n').flatMap((l) => l.match(/.{1,80}/g) || ['']);
    lines.slice(0, 30).forEach((l, i) => ctx.fillText(l, 12, 12 + i * 16));
  }
}

const fontFamily = (name) => `gay-font-${name}`;

/** The clip box [x0 y0 x1 y1] of a group's `clip: [x y w h]` under the
 *  parent transform m, within `outer` (a box or null), as src/draw.rs. */
export function clipBox(m, [x, y, w, h], outer) {
  const pts = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
    .map(([px, py]) => [m[0] * px + m[2] * py + m[4], m[1] * px + m[3] * py + m[5]]);
  let b = [Math.min(...pts.map((p) => p[0])), Math.min(...pts.map((p) => p[1])),
    Math.max(...pts.map((p) => p[0])), Math.max(...pts.map((p) => p[1]))];
  if (outer) b = [Math.max(b[0], outer[0]), Math.max(b[1], outer[1]), Math.min(b[2], outer[2]), Math.min(b[3], outer[3])];
  return [b[0], b[1], Math.max(b[0], b[2]), Math.max(b[1], b[3])];
}

/** A convex hull cut to a clip box (null: as it is), as clip_hull in src/draw.rs. */
export function clipHull(hull, clip) {
  if (!clip) return hull;
  const [x0, y0, x1, y1] = clip;
  if (x1 <= x0 || y1 <= y0) return [];
  let pts = hull;
  for (const [axis, bound, below] of [[0, x0, false], [0, x1, true], [1, y0, false], [1, y1, true]]) {
    if (!pts.length) break;
    const inside = (p) => (below ? p[axis] <= bound : p[axis] >= bound);
    const cut = (a, b) => {
      const t = (bound - a[axis]) / (b[axis] - a[axis]);
      const p = [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
      p[axis] = bound;
      return p;
    };
    const out = [];
    pts.forEach((cur, i) => {
      const prev = pts[(i + pts.length - 1) % pts.length];
      if (inside(prev) && inside(cur)) out.push(cur);
      else if (inside(prev)) out.push(cut(prev, cur));
      else if (inside(cur)) out.push(cut(prev, cur), cur);
    });
    pts = out;
  }
  return convexHull(pts);
}

// Picking, the same as src/draw.rs: convex hulls of what each id drew.
export function convexHull(pts) {
  pts = pts.filter(([x, y]) => Number.isFinite(x) && Number.isFinite(y))
    .sort((a, b) => a[0] - b[0] || a[1] - b[1])
    .filter((p, i, a) => i === 0 || p[0] !== a[i - 1][0] || p[1] !== a[i - 1][1]);
  if (pts.length < 3) return pts;
  const cross = (o, a, b) => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
  const hull = [];
  for (const seq of [pts, [...pts].reverse()]) {
    const start = hull.length;
    for (const p of seq) {
      while (hull.length >= start + 2 && cross(hull[hull.length - 2], hull[hull.length - 1], p) <= 0) hull.pop();
      hull.push(p);
    }
    hull.pop();
  }
  return hull;
}

export function hullContains(hull, [px, py]) {
  const near = (a, b) => {
    const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
    const len2 = dx * dx + dy * dy;
    const t = len2 > 0 ? Math.min(1, Math.max(0, ((px - a[0]) * dx + (py - a[1]) * dy) / len2)) : 0;
    return (a[0] + t * dx - px) ** 2 + (a[1] + t * dy - py) ** 2 <= 0.25;
  };
  if (hull.length === 0) return false;
  if (hull.length === 1) return near(hull[0], hull[0]);
  if (hull.length === 2) return near(hull[0], hull[1]);
  return hull.every((a, i) => {
    const b = hull[(i + 1) % hull.length];
    return (b[0] - a[0]) * (py - a[1]) - (b[1] - a[1]) * (px - a[0]) >= -1e-3;
  });
}

/** Triangles (index triples into pts) that fill a polygon, as triangulate in
 *  src/draw.rs: the fan from the first point when every corner turns the
 *  same way, else ear clipping. */
export function triangulate(pts) {
  const n = pts.length;
  if (n < 3) return [];
  const cross = (o, a, b) => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
  const same = (a, b) => a[0] === b[0] && a[1] === b[1];
  let pos = false, neg = false;
  for (let i = 0; i < n; i++) {
    const c = cross(pts[i], pts[(i + 1) % n], pts[(i + 2) % n]);
    pos ||= c > 0;
    neg ||= c < 0;
  }
  if (!(pos && neg)) return [...Array(n - 2)].map((_, i) => [0, i + 1, i + 2]);
  let idx = [...Array(n).keys()].filter((i) => !same(pts[i], pts[(i + n - 1) % n]));
  let area = 0;
  idx.forEach((a, i) => {
    const [p, q] = [pts[a], pts[idx[(i + 1) % idx.length]]];
    area += p[0] * q[1] - q[0] * p[1];
  });
  if (area < 0) idx.reverse();
  const inside = (p, a, b, c) => cross(a, b, p) >= 0 && cross(b, c, p) >= 0 && cross(c, a, p) >= 0;
  const out = [];
  let i = 0, misses = 0;
  while (idx.length > 3) {
    const m = idx.length;
    const [a, b, c] = [idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]];
    const [pa, pb, pc] = [pts[a], pts[b], pts[c]];
    const ear = cross(pa, pb, pc) > 0 && !idx.some((j) => {
      const p = pts[j];
      return !same(p, pa) && !same(p, pb) && !same(p, pc) && inside(p, pa, pb, pc);
    });
    if (ear || misses >= m) {
      out.push([a, b, c]);
      idx.splice(i, 1);
      if (i >= idx.length) i = 0;
      misses = 0;
    } else {
      i = (i + 1) % m;
      misses++;
    }
  }
  if (idx.length === 3) out.push([idx[0], idx[1], idx[2]]);
  return out;
}

/** A miter longer than this many half widths is cut to a bevel (MITER_LIMIT in src/draw.rs). */
export const MITER_LIMIT = 4;

/** The pieces of a thick polyline, as polyline_pieces in src/draw.rs: convex
 *  polygons (fans from their first corner) of [[x, y], point index] corners. */
export function polylinePieces(pts, width, joint, cap, closed, k) {
  const keep = [];
  pts.forEach((p, i) => {
    if (!Number.isFinite(p[0]) || !Number.isFinite(p[1])) return;
    const last = keep.length ? pts[keep[keep.length - 1]] : null;
    if (!last || last[0] !== p[0] || last[1] !== p[1]) keep.push(i);
  });
  if (closed && keep.length > 1) {
    const [f, l] = [pts[keep[0]], pts[keep[keep.length - 1]]];
    if (f[0] === l[0] && f[1] === l[1]) keep.pop();
  }
  const n = keep.length;
  const hw = Math.abs(width) / 2;
  if (n < 2 || !(hw > 0)) return [];
  closed = closed && n >= 3;
  const at = (i) => pts[keep[i % n]];
  const add = (a, b, s) => [a[0] + b[0] * s, a[1] + b[1] * s];
  const seg = (s) => {
    const [a, b] = [at(s), at(s + 1)];
    const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
    const len = Math.hypot(dx, dy);
    return [[dx / len, dy / len], len];
  };
  const normal = (d) => [-d[1] * hw, d[0] * hw];
  const full = Math.min(64, Math.max(12, Math.trunc(hw * k * 0.8)));
  const fan = (c, v0, sweep) => {
    const m = Math.max(1, Math.ceil(full * Math.abs(sweep) / (2 * Math.PI)));
    return [...Array(m + 1)].map((_, j) => {
      const [s, co] = [Math.sin(sweep * j / m), Math.cos(sweep * j / m)];
      return [c[0] + v0[0] * co - v0[1] * s, c[1] + v0[0] * s + v0[1] * co];
    });
  };
  const ends = [], starts = [], extra = [];
  for (let v = 0; v < n; v++) {
    const c = at(v);
    const tag = (q) => q.map((p) => [p, keep[v]]);
    if (closed || (v > 0 && v < n - 1)) {
      const [d0, l0] = seg((v + n - 1) % n);
      const [d1, l1] = seg(v);
      const [n0, n1] = [normal(d0), normal(d1)];
      const cr = d0[0] * d1[1] - d0[1] * d1[0];
      const dt = d0[0] * d1[0] + d0[1] * d1[1];
      if (Math.abs(cr) < 1e-6 && dt > 0) {
        ends[v] = [add(c, n0, 1), add(c, n0, -1)];
        starts[v] = [add(c, n1, 1), add(c, n1, -1)];
        continue;
      }
      const s = Math.abs(cr) < 1e-6 || cr < 0 ? 1 : -1;
      const [o0, o1] = [add(c, n0, s), add(c, n1, s)];
      const along = 1 + dt > 1e-6 ? hw * Math.abs(cr) / (1 + dt) : Infinity;
      const [ux, uy] = [n0[0] + n1[0], n0[1] + n1[1]];
      const ul = Math.hypot(ux, uy);
      const u = [ux / ul, uy / ul];
      const dist = 1 + dt > 1e-6 ? hw / Math.sqrt((1 + dt) / 2) : Infinity;
      const inner = along <= Math.min(l0, l1) / 2 ? add(c, u, -s * dist) : null;
      const hub = inner ?? c;
      const [a0, a1] = [inner ?? add(c, n0, -s), inner ?? add(c, n1, -s)];
      if (s > 0) [ends[v], starts[v]] = [[o0, a0], [o1, a1]];
      else [ends[v], starts[v]] = [[a0, o0], [a1, o1]];
      let piece;
      if (joint === 'miter' && dist <= MITER_LIMIT * hw) piece = [hub, o0, add(c, u, s * dist), o1];
      else if (joint === 'round') {
        const [v0, v1] = [[o0[0] - c[0], o0[1] - c[1]], [o1[0] - c[0], o1[1] - c[1]]];
        const sweep = Math.abs(cr) < 1e-6 ? -Math.PI * s
          : Math.atan2(v0[0] * v1[1] - v0[1] * v1[0], v0[0] * v1[0] + v0[1] * v1[1]);
        piece = [hub, ...fan(c, v0, sweep)];
      } else piece = [hub, o0, o1];
      extra.push(tag(piece));
    } else {
      const first = v === 0;
      const [d] = seg(first ? 0 : n - 2);
      const nn = normal(d);
      const e = first ? [-d[0] * hw, -d[1] * hw] : [d[0] * hw, d[1] * hw];
      const base = cap === 'square' ? add(c, e, 1) : c;
      const side = [add(base, nn, 1), add(base, nn, -1)];
      [ends[v], starts[v]] = [side, side];
      if (cap === 'round') extra.push(tag([c, ...fan(c, nn, first ? Math.PI : -Math.PI)]));
    }
  }
  const out = [];
  for (let s = 0; s < (closed ? n : n - 1); s++) {
    const [a, b] = [s, (s + 1) % n];
    out.push([[starts[a][0], keep[a]], [ends[b][0], keep[b]], [ends[b][1], keep[b]], [starts[a][1], keep[a]]]);
  }
  return out.concat(extra);
}

/** Is p inside (or on the edge of) a triangle, either way round (tri_contains in src/draw.rs)? */
export function triContains([a, b, c], [px, py]) {
  const area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
  if (area === 0) return false;
  const s = Math.sign(area);
  return [[a, b], [b, c], [c, a]].every(([o, q]) => ((q[0] - o[0]) * (py - o[1]) - (q[1] - o[1]) * (px - o[0])) * s >= -1e-3);
}

/** A `polyline` command checked as src/draw.rs checks it, with its pieces
 *  (polylinePieces; k is how much a transform scales it up). */
export function polylineOf(cmd, k = 1) {
  if (!Array.isArray(cmd.polyline)) throw new Error('polyline needs [[x y] ...]');
  const pts = cmd.polyline.map((q) => {
    if (!Array.isArray(q) || q.length !== 2 || !q.every((v) => typeof v === 'number')) {
      throw new Error(`polyline: ${JSON.stringify(q)} is not [x y]`);
    }
    return q;
  });
  let colors = null;
  if (cmd.colors != null) {
    if (!Array.isArray(cmd.colors)) throw new Error('polyline: colors needs a list');
    if (cmd.colors.length !== pts.length) throw new Error(`polyline: ${pts.length} points but ${cmd.colors.length} colors`);
    colors = cmd.colors;
  }
  const joint = cmd.joint ?? 'miter';
  if (!['miter', 'round', 'bevel'].includes(joint)) throw new Error(`polyline joint is miter, round or bevel, not ${JSON.stringify(joint)}`);
  const cap = cmd.cap ?? 'butt';
  if (!['butt', 'square', 'round'].includes(cap)) throw new Error(`polyline cap is butt, square or round, not ${JSON.stringify(cap)}`);
  const closed = cmd.closed === true;
  const width = typeof cmd.width === 'number' ? cmd.width : 2;
  return { pts, colors, joint, cap, closed, width, pieces: polylinePieces(pts, width, joint, cap, closed, k) };
}

/** The triangles a `poly` or `polyline` covers after the transform m, for
 *  picking (pick_tris in src/draw.rs); [] for any other command. */
export function pickTris(cmd, m) {
  const keys = ['group', 'viewport', 'camera3d', 'light3d', 'mesh', 'post', 'rect', 'circle', 'rects', 'circles', 'sprites', 'line', 'poly', 'polyline'];
  const first = keys.find((k) => cmd[k] !== undefined && (k !== 'line' || Array.isArray(cmd.line)));
  if (first !== 'poly' && first !== 'polyline') return [];
  const ap = ([x, y]) => [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
  const fans = (pieces) => pieces.flatMap((q) => q.slice(1, -1).map((_, i) => [q[0], q[i + 1], q[i + 2]]));
  if (first === 'polyline') {
    try {
      const k = Math.sqrt(Math.abs(m[0] * m[3] - m[1] * m[2]));
      return fans(polylineOf(cmd, k).pieces.map((q) => q.map(([p]) => ap(p))));
    } catch { return []; }
  }
  if (!Array.isArray(cmd.poly)) return [];
  const local = cmd.poly.filter((p) => Array.isArray(p) && p.length === 2);
  if (local.length < 2) return [];
  const pts = local.map(ap);
  const inside = triangulate(pts).map((t) => t.map((i) => pts[i]));
  if ((cmd.fill ?? true) && pts.length >= 3) return inside;
  // An outline: its edges (as wide as `line`), and the inside too.
  const w = cmd.line ?? 2;
  const edges = local.map((a, i) => {
    const b = local[(i + 1) % local.length];
    const [dx, dy] = [b[0] - a[0], b[1] - a[1]];
    const len = Math.max(Math.hypot(dx, dy), 1e-6);
    const [nx, ny] = [-dy / len * w / 2, dx / len * w / 2];
    return [[a[0] + nx, a[1] + ny], [b[0] + nx, b[1] + ny], [b[0] - nx, b[1] - ny], [a[0] - nx, a[1] - ny]].map(ap);
  });
  return fans(edges).concat(inside);
}

/** {tag: [id ...]} for pick effects, topmost first, each id once. */
export function answerPicks(shapes, picks) {
  const out = {};
  for (const e of picks) {
    const tag = e.tag == null ? 'pick' : typeof e.tag === 'string' ? e.tag : JSON.stringify(e.tag);
    const ids = [];
    const p = e.pick;
    if (Array.isArray(p) && p.length === 2 && p.every((v) => typeof v === 'number')) {
      for (let i = shapes.length - 1; i >= 0; i--) {
        const s = shapes[i];
        if (!ids.includes(s.id) && hullContains(s.hull, p)
          && (!s.tris?.length || s.tris.some((t) => triContains(t, p)))) ids.push(s.id);
      }
    }
    out[tag] = ids;
  }
  return out;
}

// Per-em metrics in the shape src/fonts.rs gives the prelude, read from the
// font file the way ab_glyph reads it: vertical metrics from hhea (or OS/2
// when the font sets USE_TYPO_METRICS), advances from cmap and hmtx. So
// text-width measures the same characters with the same widths as natively.
const MAX_METRIC_CHARS = 1024;   // as in src/fonts.rs

export function fontMetrics(bytes) {
  const v = new DataView(bytes);
  const tables = {};
  for (let i = 0, n = v.getUint16(4); i < n; i++) {
    const at = 12 + i * 16;
    const tag = String.fromCharCode(...new Uint8Array(bytes, at, 4));
    tables[tag] = v.getUint32(at + 8);
  }
  const upem = tables.head != null ? v.getUint16(tables.head + 18) : 1000;
  const hh = tables.hhea, os2 = tables['OS/2'];
  let [asc, desc, gap] = hh != null ? [v.getInt16(hh + 4), v.getInt16(hh + 6), v.getInt16(hh + 8)] : [0, 0, 0];
  if (os2 != null && v.getUint16(os2) >= 1 && ((v.getUint16(os2 + 62) & 0x80) || (!asc && !desc))) {
    [asc, desc, gap] = [v.getInt16(os2 + 68), v.getInt16(os2 + 70), v.getInt16(os2 + 72)];
  }
  // Advance of glyph g: hmtx lists numberOfHMetrics advances, and glyphs
  // past the list repeat the last one.
  const nh = hh != null ? v.getUint16(hh + 34) : 0;
  const advance = (g) => (tables.hmtx != null && nh ? v.getUint16(tables.hmtx + 4 * Math.min(g, nh - 1)) : upem / 2) / upem;
  const chars = [...cmap(v, tables.cmap)].filter(([c]) => !(c < 32 || (c >= 127 && c < 160)));
  chars.sort((a, b) => a[0] - b[0]);
  const big = chars.length > MAX_METRIC_CHARS;
  const adv = {};
  const runs = [];
  for (const [c, g] of chars) {
    const a = round6(advance(g));
    if (!big || c < 256) adv[String.fromCodePoint(c)] = a;
    else {
      const r = runs[runs.length - 1];
      if (r && r[1] + 1 === c && r[2] === a) r[1] = c;
      else runs.push([c, c, a]);
    }
  }
  const out = { ascent: asc / upem, descent: desc / upem, line: (asc - desc + gap) / upem, missing: advance(0), adv };
  if (big) {
    // As blocks() in src/fonts.rs: entry k is the first run that ends at or
    // after code point k * 256.
    const n = runs.length ? (runs[runs.length - 1][1] >> 8) + 1 : 0;
    out.blocks = [];
    for (let k = 0, i = 0; k < n; k++) {
      while (runs[i][1] < k * 256) i++;
      out.blocks.push(i);
    }
    out.runs = runs;
  }
  return out;
}

// Rounded like src/fonts.rs, so neighbouring characters with the same
// advance join one run the same way.
const round6 = (x) => Math.round(Math.fround(x) * 1e6) / 1e6;

/** The advance per em of character c (a one-character string) in font
 *  metrics m: from adv, else from the runs of a big font (binary search
 *  in the runs its block can hold), else the missing glyph's. The prelude's text-impl-adv does the same. */
export function fontAdvance(m, c) {
  const a = m.adv[c];
  if (a !== undefined) return a;
  const { runs, blocks } = m;
  const n = c.codePointAt(0);
  const k = n >> 8;
  if (runs && k < blocks.length) {
    // Only runs blocks[k] up to blocks[k + 1] can hold n.
    let [lo, hi] = [blocks[k], Math.min(k + 1 < blocks.length ? blocks[k + 1] : runs.length, runs.length - 1)];
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      const r = runs[mid];
      if (n < r[0]) hi = mid - 1;
      else if (n > r[1]) lo = mid + 1;
      else return r[2];
    }
  }
  return m.missing;
}

// Code point -> glyph id from the font's Unicode cmap (format 4 or 12).
function cmap(v, at) {
  const out = new Map();
  if (at == null) return out;
  let best = null;
  for (let i = 0, n = v.getUint16(at + 2); i < n; i++) {
    const [pid, eid, off] = [v.getUint16(at + 4 + i * 8), v.getUint16(at + 6 + i * 8), v.getUint32(at + 8 + i * 8)];
    const fmt = v.getUint16(at + off);
    const unicode = pid === 0 || (pid === 3 && (eid === 1 || eid === 10));
    if (unicode && (fmt === 12 || (fmt === 4 && best?.fmt !== 12))) best = { fmt, t: at + off };
  }
  if (best?.fmt === 4) {
    const t = best.t, segs = v.getUint16(t + 6) / 2;
    const ends = t + 14, starts = ends + segs * 2 + 2, deltas = starts + segs * 2, ranges = deltas + segs * 2;
    for (let s = 0; s < segs; s++) {
      const [end, start, delta, ro] = [v.getUint16(ends + s * 2), v.getUint16(starts + s * 2), v.getInt16(deltas + s * 2), v.getUint16(ranges + s * 2)];
      for (let c = start; c <= end && c !== 0xffff; c++) {
        let g = ro ? v.getUint16(ranges + s * 2 + ro + (c - start) * 2) : c;
        if (ro && !g) continue;
        g = (g + delta) & 0xffff;
        if (g) out.set(c, g);
      }
    }
  } else if (best?.fmt === 12) {
    const t = best.t;
    for (let i = 0, n = v.getUint32(t + 12); i < n; i++) {
      const [start, end, g0] = [v.getUint32(t + 16 + i * 12), v.getUint32(t + 20 + i * 12), v.getUint32(t + 24 + i * 12)];
      for (let c = start; c <= end; c++) out.set(c, g0 + c - start);
    }
  }
  return out;
}

const isManifest = (name) => /^plugins\/[^/]+\/plugin\.yaml$/.test(name);

/** The game's plugins from its source files and manifests ({name, text}),
 *  checked in Rust (src/plugin_manifest.rs setup, through
 *  web/engine/src/rules.rs): {line, names, warnings}, or throws on a bad
 *  manifest. */
function pluginSetup(files, manifests = []) {
  const ms = manifests.map(({ name, text }) => ({ name: name.split('/')[1], text }));
  return JSON.parse(rules.pluginSetup(JSON.stringify(files.map((f) => f.name)), JSON.stringify(ms)));
}

/** The warnings for config plugins: (src/plugin_manifest.rs config_warnings). */
const pluginConfigWarnings = (config, names) =>
  JSON.parse(rules.pluginConfigWarnings(JSON.stringify(config ?? null), JSON.stringify(names)));
