// Starts the engine's own wgpu renderer (in the engine's module, web/wasm.js,
// built by scripts/build-web.sh), so the page draws exactly what the
// desktop engine draws, shaders included. It runs on WebGPU where the
// browser has it and on WebGL2 otherwise. A browser with neither can't run
// GAY Engine games: makeRenderer rejects with a NoRenderer error, and the
// page shows its message (showNoRenderer) instead of a game.
//
// ?renderer=webgpu|webgl in the page URL picks one by hand (webgpu says
// it can't draw instead of falling back), and ?res=native|game whether wgpu
// draws at the screen's resolution or the game's.
// ?offscreen draws into a texture instead of the canvas, so nothing shows: for
// tests in containers whose Chromium loses the WebGPU device on the first
// frame it shows (web/render.e2e.mjs reads the pixels back from the GPU).
//
// WebGPU is used when the browser has it and its device survives the first
// two frames; otherwise WebGL2, and the note says why WebGPU wasn't used. A
// device lost later (Game notices it: renderer.lost) is remembered for the
// tab, so a reload starts on WebGL2.

import { loadEngine, OldBrowser } from './wasm.js';

/** Why the page can't draw: the module isn't built, or the browser has
 *  neither WebGPU nor WebGL2. `message` is for the player; `canvas` is the
 *  page's canvas as it now is (a failed attempt may have swapped it). */
export class NoRenderer extends Error {
  constructor(message, detail, canvas) {
    super(message);
    this.name = 'NoRenderer';
    this.detail = detail;
    this.canvas = canvas;
  }
}

const REMEMBER = 'gay-engine-renderer';

/** Remember for this tab that WebGPU failed, so the next load uses WebGL2. */
export function rememberWebGpuLost() {
  try { sessionStorage.setItem(REMEMBER, 'webgl'); } catch { /* no storage: nothing to remember */ }
}

/** Why the page won't try WebGPU, or null if it can. */
async function noWebGpu() {
  let remembered = null;
  try { remembered = sessionStorage.getItem(REMEMBER); } catch { /* no storage */ }
  if (remembered === 'webgl') return 'the GPU was lost earlier in this tab';
  if (!globalThis.navigator?.gpu) return 'this browser has no WebGPU';
  const adapter = await navigator.gpu.requestAdapter().catch(() => null);
  return adapter ? null : 'the browser offers no WebGPU adapter (its GPU or driver may be blocked)';
}

/** A fresh copy of `canvas` in its place: a canvas keeps the first kind of
 *  context it is asked for, so a failed attempt leaves it unusable. */
function freshCanvas(canvas) {
  const fresh = canvas.cloneNode(true);
  canvas.replaceWith(fresh);
  return fresh;
}

/** Resolves to {renderer, canvas, note}, or rejects with NoRenderer.
 *  canvas may be a fresh element (see freshCanvas). */
export async function makeRenderer(canvas, choice = 'auto') {
  let mod;
  try {
    mod = await loadEngine();
  } catch (e) {
    if (e instanceof OldBrowser) throw new NoRenderer(e.message, 'WebAssembly SIMD: not supported', canvas);
    const text = e?.status === 404 ? 'The engine\'s module (web/engine/pkg) is not built: run scripts/build-web.sh.'
      : 'The engine\'s module did not load. Check the connection and reload the page.';
    throw new NoRenderer(text, e?.message ?? String(e), canvas);
  }
  const params = new URLSearchParams(globalThis.location?.search ?? '');
  const offscreen = params.has('offscreen');
  let renderer = null;
  // Why WebGPU isn't in use (null: it is, or WebGL2 was picked).
  let why = choice === 'auto' ? await noWebGpu()
    : choice === 'webgpu' && !globalThis.navigator?.gpu ? 'this browser has no WebGPU' : null;
  if (choice !== 'webgl' && !why) {
    try {
      renderer = await mod.createRenderer(canvas, true, offscreen);
      if (renderer.backend !== 'BrowserWebGpu') why = 'the browser offers no WebGPU adapter (its GPU or driver may be blocked)';
    } catch (e) {
      why = String(e?.message ?? e);
      canvas = freshCanvas(canvas);
    }
  }
  if (choice === 'webgpu' && (why || !renderer)) {
    // A WebGL2 renderer made by the attempt holds the canvas: drop both.
    if (renderer) { renderer.free?.(); canvas = freshCanvas(canvas); }
    throw new NoRenderer('This page was asked to draw with WebGPU (?renderer=webgpu), and WebGPU '
      + 'doesn\'t work here. Leave ?renderer out to fall back to WebGL2.', why ?? 'no WebGPU renderer', canvas);
  }
  if (!renderer) {
    try {
      renderer = await mod.createRenderer(canvas, false, offscreen);
    } catch (e) {
      throw new NoRenderer(
        'This browser can\'t draw GAY Engine games: it has neither WebGPU nor WebGL2 '
        + '(or they are turned off). Try a current Chrome, Edge, Firefox or Safari, '
        + 'and check that hardware acceleration is on.',
        [why && `WebGPU: ${why}`, `WebGL2: ${e?.message ?? e}`].filter(Boolean).join('\n'), canvas);
    }
  }
  const api = renderer.backend === 'Gl' ? 'wgpu on WebGL2' : 'wgpu on WebGPU';
  // Software rendering draws at the game's size unless ?res says otherwise
  // (see Game's res option); say which resolution is in use.
  const res = params.get('res');
  const notes = [
    renderer.software && 'software rendering',
    res === 'native' ? 'screen resolution (?res=native)'
      : res === 'game' ? 'game resolution (?res=game)'
      : renderer.software ? 'game resolution; ?res=native overrides' : null,
    why && `WebGPU: ${why}`,
  ].filter(Boolean);
  return { renderer, canvas, note: notes.length ? `${api} (${notes.join(', ')})` : api };
}

/** Put `e`'s message where the game would have been: a box in place of
 *  `canvas` (or the one `e` names), with the browser's own reason
 *  underneath. Returns the box. */
export function showNoRenderer(canvas, e) {
  canvas = e?.canvas?.isConnected ? e.canvas : canvas;
  const box = document.createElement('div');
  box.className = 'no-renderer';
  box.setAttribute('role', 'alert');
  box.style.cssText = 'max-width: 40em; margin: 2em auto; padding: 1em 1.25em; border: 1px solid #a33; '
    + 'border-radius: 6px; background: #200; color: #fcc; font: 15px/1.5 system-ui, sans-serif; text-align: left';
  const head = document.createElement('p');
  head.textContent = e?.message ?? String(e);
  box.append(head);
  if (e?.detail) {
    const why = document.createElement('p');
    why.className = 'no-renderer-detail';
    why.style.cssText = 'margin-top: 0.75em; opacity: 0.75; font: 12px/1.4 ui-monospace, Menlo, Consolas, monospace; white-space: pre-wrap';
    why.textContent = e.detail;
    box.append(why);
  }
  canvas.replaceWith(box);
  return box;
}

/** Before an update replaces a view that no frame showed (several ticks run
 *  before one): draw `game`'s `feedback` canvases, which take a step each
 *  tick (crates/gay-render/src/gpu/canvases.rs). */
export function feedCanvases(game) {
  const { renderer, packed, tick } = game;
  if (game.headless || !renderer || game.gpuLost) return;
  try {
    if (!renderer.feeding?.(tick)) return;
    const { width, height } = game.logical();
    renderer.advanceCanvases(packed ?? undefined, packed ? undefined : JSON.stringify(game.view), width, height, tick, game.time());
  } catch { /* a renderer that broke: the next render() says so */ }
}
