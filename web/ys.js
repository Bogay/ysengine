// Page-side handle to the YS runtime running in ys-worker.js.
// eval(source) resolves to {data} or {error}, like libys's load_ys_to_json.

import { Ysc } from './ysc.js';

const BUF = 16 << 20;

/** What a page says when it runs on libys (ys.wasm), as the desktop does. */
export const LIBYS_DEPRECATED = 'libys (?runtime=libys, ys.wasm) is deprecated and will be removed in ' +
  'gay-engine 0.3.0; pages run on ysc, the default.';

/**
 * Which YS runtime a page uses: `?runtime=ysc|libys` in its URL, else its
 * `<meta name="ysweb-runtime">`, else ysc, the engine's own runtime
 * (web/ysc.js). libys is ys.wasm (needs web/ys.wasm.gz: scripts/build-web.sh
 * --libys), deprecated: it stays in 0.2.0 and is removed in 0.3.0. The
 * desktop's `--runtime` is the same choice.
 */
export function runtimeName(doc = globalThis.document) {
  const q = new URLSearchParams(globalThis.location?.search ?? '').get('runtime');
  const m = doc?.querySelector?.('meta[name="ysweb-runtime"]')?.content;
  return q === 'ysc' || q === 'libys' ? q : m === 'libys' ? 'libys' : 'ysc';
}

/** A new runtime instance: `runtime` 'ysc' or 'libys' (default: runtimeName()).
 *  `wasmUrl` is ys.wasm.gz's URL for libys, the ysc module's for ysc. */
export function openYs({ wasmUrl, runtime = runtimeName() } = {}) {
  return runtime === 'ysc' ? new Ysc(wasmUrl) : new Ys(wasmUrl);
}

/** How the worker can block on stdin: JSPI, else SharedArrayBuffer. */
export function runtimeMode() {
  if (typeof WebAssembly.Suspending === 'function' && typeof WebAssembly.promising === 'function') return 'jspi';
  if (globalThis.crossOriginIsolated) return 'sab';
  return null;
}

export class Ys {
  constructor(wasmUrl = new URL('ys.wasm.gz', import.meta.url).href) {
    this.kind = 'libys';
    if (!Ys.warned) { Ys.warned = true; console.warn(LIBYS_DEPRECATED); }   // once per page
    this.wasmUrl = wasmUrl;   // a hosted game's runtime (web/host.js) loads the same
    this.mode = runtimeMode();
    if (!this.mode) {
      throw new Error('This browser can\'t run ys.wasm here: it needs WebAssembly JSPI ' +
        '(Chrome or Edge 137+) or a cross-origin isolated page.');
    }
    if (this.mode === 'sab') {
      this.sab = new SharedArrayBuffer(8 + BUF);
      this.ctl = new Int32Array(this.sab, 0, 2);
      this.buf = new Uint8Array(this.sab, 8);
    }
    this.enc = new TextEncoder();
    this.queue = [];      // resolvers waiting for a reply, in order
    this.chain = Promise.resolve();
    this.onStderr = (t) => console.warn('[ys]', t);
    this.worker = new Worker(new URL('ys-worker.js', import.meta.url), { type: 'module' });
    this.ready = new Promise((resolve, reject) => {
      this.worker.onmessage = ({ data: m }) => {
        if (m.type === 'ready') resolve(m);
        else if (m.type === 'line') this.queue.shift()?.(JSON.parse(m.text));
        else if (m.type === 'stderr') this.onStderr(m.text);
        else if (m.type === 'progress') this.onProgress?.(m.got, m.total);
        else if (m.type === 'exit') {
          this.stop(`ys runtime exited (${m.code}) ${m.error || ''}`);
          reject(new Error(this.dead));
        }
      };
      this.worker.onerror = (e) => {
        e.preventDefault?.();
        this.stop(`ys runtime crashed: ${e.message || 'worker error'}`);
        reject(new Error(this.dead));
      };
    });
    this.worker.postMessage({ type: 'start', mode: this.mode, sab: this.sab, wasmUrl });
  }

  /** Evaluate YS source in the shared runtime. Calls run one at a time. */
  eval(source) {
    return this.send(source.replace(/^\uFEFF?!ys[^\n]*\n/, ''));
  }

  /** Call a function defined in the runtime with JSON arguments, without
   *  compiling any YS (that costs ~15 ms per eval in ys.wasm). */
  call(name, ...args) {
    return this.send({ call: name, args });
  }

  /** End the runtime: its worker stops, and every call waiting on it (or
   *  made later) answers with an error instead of waiting forever. */
  stop(why = 'ys runtime closed') {
    this.dead ??= why;
    this.worker.terminate();
    const err = { err: this.dead };
    while (this.queue.length) this.queue.shift()(err);
  }

  send(request) {
    const run = () => new Promise((resolve) => {
      if (this.dead) return resolve({ error: this.dead });
      const line = this.enc.encode(JSON.stringify(request) + '\n');
      if (line.length > BUF) return resolve({ error: 'source too large' });
      this.queue.push((r) => resolve('err' in r ? { error: cleanError(r.err) } : { data: r.ok }));
      if (this.mode === 'jspi') {
        this.worker.postMessage({ type: 'req', bytes: line }, [line.buffer]);
        return;
      }
      this.buf.set(line);
      Atomics.store(this.ctl, 1, line.length);
      Atomics.store(this.ctl, 0, 1);
      Atomics.notify(this.ctl, 0);
    });
    const p = this.chain.then(() => this.ready).then(run);
    this.chain = p.catch(() => {});
    return p;
  }
}

function cleanError(e) {
  return String(e).split('\n\nGLJ Stack:')[0].trim();
}
