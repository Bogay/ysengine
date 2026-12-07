// The page's YS runtime: ysc, the engine's own (web/ysc.js, in the engine's
// wasm module). Until 0.3.0 a page could also run on libys (ys.wasm in a
// worker, `?runtime=libys`); that is gone.

import { Ysc } from './ysc.js';

/** What a page says when its URL or meta still asks for libys. */
export const LIBYS_REMOVED = 'libys (?runtime=libys, ys.wasm) was removed in gay-engine 0.3.0; ' +
  'pages run on ysc.';

/** Does the page run ysc's register VM? Yes, unless it asks for the tree
 *  evaluator with `?vm=0`, `<meta name="ysweb-vm" content="0">` or
 *  `globalThis.GAY_YSC_VM = '0'` (web/tree-e2e.cjs sets that for the e2e
 *  tests). The tree evaluator goes away in the next release
 *  (docs/performance.md, "The register VM"). */
export function vmWanted() {
  const q = new URLSearchParams(globalThis.location?.search ?? '').get('vm');
  const m = globalThis.document?.querySelector?.('meta[name="ysweb-vm"]')?.content;
  return (globalThis.GAY_YSC_VM ?? q ?? m) !== '0';
}

/** A new runtime instance. `wasmUrl` is the engine module's URL (default:
 *  web/wasm.js's). A page that still asks for libys says it is gone, once. */
export function openYs({ wasmUrl } = {}) {
  const q = new URLSearchParams(globalThis.location?.search ?? '').get('runtime');
  const m = globalThis.document?.querySelector?.('meta[name="ysweb-runtime"]')?.content;
  if ((q === 'libys' || m === 'libys') && !openYs.warned) {
    openYs.warned = true;
    console.warn(LIBYS_REMOVED);
  }
  const ys = new Ysc(wasmUrl);
  ys.setVm(vmWanted());
  return ys;
}
