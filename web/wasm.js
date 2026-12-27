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
const listeners = new Set();
let loaded = null;

/** How often a download that broke off starts again, and how long it waits first. */
const TRIES = 3;
const AGAIN_MS = 1000;

/** The smallest module with a SIMD instruction in it. scripts/build-web.sh builds the engine
 *  with them, and a browser without them can only say that its code is not valid. */
const SIMD = new Uint8Array([0, 97, 115, 109, 1, 0, 0, 0, 1, 5, 1, 96, 0, 1, 123, 3, 2, 1, 0, 10, 10, 1, 8, 0, 65, 0, 253, 15, 253, 98, 11]);

/** The browser is older than the engine's module: `message` is for the player. */
export class OldBrowser extends Error {
  constructor() {
    super('This browser is too old for GAY Engine games. They need Safari or iOS 16.4, '
      + 'Chrome or Edge 91, Firefox 89, or anything newer.');
    this.name = 'OldBrowser';
  }
}

/** A response's bytes, telling `onProgress(got, total)` as they come. `total` is 0 when nobody says
 *  it: Content-Length counts what is sent, so a packed answer has its own (crates/gay/src/remote/web.rs). */
async function read(res, onProgress) {
  if (!res.body?.getReader || !res.headers) return res.arrayBuffer();
  const total = Number(res.headers.get('x-unpacked-length') ?? (res.headers.get('content-encoding') ? 0 : res.headers.get('content-length')));
  const parts = [];
  let got = 0;
  for (const from = res.body.getReader(); ;) {
    const { done, value } = await from.read();
    if (done) break;
    parts.push(value);
    got += value.byteLength;
    onProgress(got, total);
  }
  const all = new Uint8Array(got);
  let at = 0;
  for (const p of parts) { all.set(p, at); at += p.byteLength; }
  return all;
}

/** The bytes at `url`. A phone's connection can break off in the middle of a file this big. */
async function download(url, onProgress) {
  for (let left = TRIES; ; left--) {
    try {
      const res = await fetch(url);
      if (!res.ok) throw Object.assign(new Error(`loading ${url}: HTTP ${res.status}`), { status: res.status });
      return await read(res, onProgress);
    } catch (e) {
      if (e.status) throw e;
      if (left <= 1) throw new Error(`loading ${url}: ${e?.message ?? e} (tried ${TRIES} times)`);
      await new Promise((r) => setTimeout(r, AGAIN_MS));
    }
  }
}

/** The module's exports, once it is loaded from `wasmUrl`. `onProgress(got,
 *  total)` hears about the download, whichever call started it. */
export function loadEngine(wasmUrl = WASM_URL, onProgress) {
  if (onProgress) listeners.add(onProgress);
  if (!modules.has(wasmUrl)) {
    const loading = (async () => {
      // Before the download: it would be megabytes for nothing.
      if (!WebAssembly.validate(SIMD)) throw new OldBrowser();
      const m = await import(new URL('gay_engine_web.js', PKG).href);
      const bytes = await download(wasmUrl, (got, total) => { for (const f of listeners) f(got, total); });
      listeners.clear();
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

/** A config() answer of the YS runtime with the keys of its groups in one
 *  flat map (crates/gay-formats/src/config_keys.rs), and as the game wrote
 *  it (`written`, what a hosting game sees). A key at its place from before
 *  the groups is the answer's error. For web/engine.js, once the module is
 *  loaded; the core flattens its own. */
export function flatConfig(answer) {
  if (answer.error) return answer;
  try {
    const flat = JSON.parse(loadedEngine().flatConfig(JSON.stringify(answer.data ?? null)));
    return { ...answer, data: flat, written: answer.data ?? {} };
  } catch (e) {
    return { ...answer, error: e.message };
  }
}
