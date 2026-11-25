// Starts the engine's own wgpu renderer (in the engine's module, web/wasm.js,
// built by scripts/build-web.sh), so the page draws exactly what the
// desktop engine draws, shaders included. It runs on WebGPU where the
// browser has it and on WebGL2 otherwise. Without a build, or when neither
// works, the page keeps its Canvas 2D renderer (no shaders).
//
// ?renderer=webgpu|webgl|canvas in the page URL picks one by hand
// (webgpu fails instead of falling back), and ?res=native|game whether wgpu
// draws at the screen's resolution or the game's.
// ?offscreen draws into a texture instead of the canvas, so nothing shows: for
// tests in containers whose Chromium loses the WebGPU device on the first
// frame it shows (web/render.e2e.mjs reads the pixels back from the GPU).
//
// WebGPU is used when the browser has it and its device survives the first
// two frames; otherwise WebGL2, and the note says why WebGPU wasn't used. A
// device lost later (Game notices it: renderer.lost) is remembered for the
// tab, so a reload starts on WebGL2.

import { loadEngine } from './wasm.js';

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

/** Resolves to {renderer, canvas, note}. renderer is null for Canvas 2D.
 *  canvas may be a fresh element (see freshCanvas). */
export async function makeRenderer(canvas, choice = 'auto') {
  if (choice === 'canvas') return { renderer: null, canvas, note: 'Canvas 2D (picked)' };
  let mod;
  try {
    mod = await loadEngine();
  } catch (e) {
    return { renderer: null, canvas, note: 'Canvas 2D (web/engine is not built, so no shaders)' };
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
    return { renderer: null, canvas, note: `Canvas 2D (?renderer=webgpu, but no WebGPU: ${why})` };
  }
  if (!renderer) {
    try {
      renderer = await mod.createRenderer(canvas, false, offscreen);
    } catch (e) {
      return { renderer: null, canvas: freshCanvas(canvas), note: `Canvas 2D (no WebGPU or WebGL2: ${e?.message ?? e})` };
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
