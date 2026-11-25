// The engine's wasm module (web/engine, built by scripts/build-web.sh into
// web/engine/pkg): the YS runtime (ysc.js), the wgpu renderer (gpu.js) and
// the engine's own helpers (font metrics, packed views, the YAML writer), in
// one module that compiles src/ code unchanged. Every page needs it to draw.
// A page loads it once, whatever uses it first; physics (web/physics) stays a
// module of its own, loaded by the games that use it.

const PKG = new URL('engine/pkg/', import.meta.url);

/** Where the module's wasm is. */
export const WASM_URL = new URL('gay_engine_web_bg.wasm', PKG).href;

const modules = new Map();
let loaded = null;

/** The module's exports, once it is loaded from `wasmUrl`. `onProgress(got,
 *  total)` hears about the download (only from the call that starts it). */
export function loadEngine(wasmUrl = WASM_URL, onProgress) {
  if (!modules.has(wasmUrl)) {
    const loading = (async () => {
      const m = await import(new URL('gay_engine_web.js', PKG).href);
      const res = await fetch(wasmUrl);
      if (!res.ok) throw new Error(`loading ${wasmUrl}: HTTP ${res.status} (run scripts/build-web.sh)`);
      const bytes = await res.arrayBuffer();
      onProgress?.(bytes.byteLength, bytes.byteLength);
      await m.default({ module_or_path: bytes });
      loaded ??= m;
      return m;
    })();
    modules.set(wasmUrl, loading);
    // A failed load can be tried again (after a build, say).
    loading.catch(() => { if (modules.get(wasmUrl) === loading) modules.delete(wasmUrl); });
  }
  return modules.get(wasmUrl);
}

/** The module's exports once a load has finished, else null: for code that
 *  runs only after the page has its renderer (a packed view, say). */
export function loadedEngine() {
  return loaded;
}
