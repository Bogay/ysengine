// Starts the engine's own wgpu renderer (in the engine's module, web/wasm.js,
// built by scripts/build-web.sh), so the page draws exactly what the
// desktop engine draws, shaders included. It runs on WebGPU where the
// browser has it and on WebGL2 otherwise. A browser with neither can't run
// GAY Engine games: makeRenderer rejects with a NoRenderer error, and the
// page shows its message (showNoRenderer) instead of a game.
//
// ?renderer=webgpu|webgl in the page URL picks one by hand, and
// ?res=native|game whether wgpu draws at the screen's resolution or the game's.
// ?offscreen draws into a texture instead of the canvas, so nothing shows: for
// tests in containers whose Chromium loses the WebGPU device on the first
// frame it shows (web/render.e2e.mjs reads the pixels back from the GPU).

import { loadEngine } from './wasm.js';

/** Why the page can't draw: the module isn't built, or the browser has
 *  neither WebGPU nor WebGL2. `message` is for the player. */
export class NoRenderer extends Error {
  constructor(message, detail) {
    super(message);
    this.name = 'NoRenderer';
    this.detail = detail;
  }
}

/** Resolves to {renderer, canvas, note}, or rejects with NoRenderer.
 *  canvas may be a fresh element: a canvas keeps the first kind of
 *  context it is asked for, so a failed attempt leaves it unusable. */
export async function makeRenderer(canvas, choice = 'auto') {
  let mod;
  try {
    mod = await loadEngine();
  } catch (e) {
    throw new NoRenderer('The engine\'s module (web/engine/pkg) is not built: run scripts/build-web.sh.', e?.message ?? String(e));
  }
  try {
    const renderer = await mod.createRenderer(canvas, choice !== 'webgl');
    if (new URLSearchParams(globalThis.location?.search ?? '').has('offscreen')) renderer.setOffscreen(true);
    const api = renderer.backend === 'Gl' ? 'wgpu on WebGL2' : 'wgpu on WebGPU';
    // Software rendering draws at the game's size unless ?res says otherwise
    // (see Game's res option); say which resolution is in use.
    const res = new URLSearchParams(globalThis.location?.search ?? '').get('res');
    const at = res === 'native' ? 'screen resolution (?res=native)'
      : res === 'game' ? 'game resolution (?res=game)'
      : renderer.software ? 'game resolution; ?res=native overrides' : null;
    const sw = renderer.software ? 'software rendering, ' : '';
    return { renderer, canvas, note: at ? `${api} (${sw}${at})` : api };
  } catch (e) {
    throw new NoRenderer(
      'This browser can\'t draw GAY Engine games: it has neither WebGPU nor WebGL2 '
      + '(or they are turned off). Try a current Chrome, Edge, Firefox or Safari, '
      + 'and check that hardware acceleration is on.',
      e?.message ?? String(e));
  }
}

/** Put `e`'s message where the game would have been: a box in place of
 *  `canvas`, with the browser's own reason underneath. Returns the box. */
export function showNoRenderer(canvas, e) {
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
