// Page-side handle to the YS runtime running in ys-worker.js.
// eval(source) resolves to {data} or {error}, like libys's load_ys_to_json.

const BUF = 16 << 20;

export class Ys {
  constructor(wasmUrl = new URL('ys.wasm', import.meta.url).href) {
    if (!crossOriginIsolated) {
      throw new Error('needs a cross-origin isolated page (COOP/COEP headers) for SharedArrayBuffer');
    }
    this.sab = new SharedArrayBuffer(8 + BUF);
    this.ctl = new Int32Array(this.sab, 0, 2);
    this.buf = new Uint8Array(this.sab, 8);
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
        else if (m.type === 'exit') {
          const err = { err: `ys runtime exited (${m.code}) ${m.error || ''}` };
          reject(new Error(err.err));
          while (this.queue.length) this.queue.shift()(err);
        }
      };
    });
    this.worker.postMessage({ sab: this.sab, wasmUrl });
  }

  /** Evaluate YS source in the shared runtime. Calls run one at a time. */
  eval(source) {
    return this.send(source.replace(/^﻿?!ys[^\n]*\n/, ''));
  }

  /** Call a function defined in the runtime with JSON arguments, without
   *  compiling any YS (that costs ~15 ms per eval in ys.wasm). */
  call(name, ...args) {
    return this.send({ call: name, args });
  }

  send(request) {
    const run = () => new Promise((resolve) => {
      const line = this.enc.encode(JSON.stringify(request) + '\n');
      if (line.length > BUF) return resolve({ error: 'source too large' });
      this.queue.push((r) => resolve('err' in r ? { error: cleanError(r.err) } : { data: r.ok }));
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
