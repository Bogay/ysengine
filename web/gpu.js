// Loads the engine's own wgpu renderer (web/render, built to web/render/pkg
// by scripts/build-web-render.sh), so the page draws exactly what the
// desktop engine draws, shaders included. It runs on WebGPU where the
// browser has it and on WebGL2 otherwise. Without a build, or when neither
// works, the page keeps its Canvas 2D renderer (no shaders).
//
// ?renderer=webgpu|webgl|canvas in the page URL picks one by hand, and
// ?res=native|game whether wgpu draws at the screen's resolution or the game's.

/** Resolves to {renderer, canvas, note}. renderer is null for Canvas 2D.
 *  canvas may be a fresh element: a canvas keeps the first kind of
 *  context it is asked for, so a failed attempt leaves it unusable. */
export async function makeRenderer(canvas, choice = 'auto') {
  if (choice === 'canvas') return { renderer: null, canvas, note: 'Canvas 2D (picked)' };
  let mod;
  try {
    mod = await import('./render/pkg/gay_render_web.js');
    await mod.default();
  } catch (e) {
    return { renderer: null, canvas, note: 'Canvas 2D (web/render is not built, so no shaders)' };
  }
  try {
    const renderer = await mod.createRenderer(canvas, choice !== 'webgl');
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
    const fresh = canvas.cloneNode(true);
    canvas.replaceWith(fresh);
    return { renderer: null, canvas: fresh, note: `Canvas 2D (no WebGPU or WebGL2: ${e?.message ?? e})` };
  }
}
