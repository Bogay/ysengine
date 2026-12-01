// The JavaScript side of wasm/src/lib.rs: one ysc runtime in a wasm module
// with no imports, called with JSON. Works in a Worker (where importing a
// .wasm file gives a WebAssembly.Module) and in node.

const enc = new TextEncoder();
const dec = new TextDecoder();

export class Ys {
  /** @param {WebAssembly.Module} module */
  constructor(module) {
    this.x = new WebAssembly.Instance(module, {}).exports;
  }

  #put(text) {
    const bytes = enc.encode(text);
    const ptr = this.x.ys_alloc(bytes.length);
    new Uint8Array(this.x.memory.buffer, ptr, bytes.length).set(bytes);
    return [ptr, bytes.length];
  }

  #out(code, what) {
    const text = dec.decode(new Uint8Array(this.x.memory.buffer, this.x.ys_out_ptr(), this.x.ys_out_len()));
    if (code !== 0) throw new Error(`${what}: ${text}`);
    return text;
  }

  /** Run a program: YS when the name ends in .ys, else the Clojure it compiles to. */
  load(name, source) {
    return this.#out(this.x.ys_load(...this.#put(name), ...this.#put(source)), name);
  }

  /** Call a YS function with JSON-able arguments; gives its value as JSON-able data. */
  call(name, ...args) {
    return JSON.parse(this.#out(this.x.ys_call(...this.#put(name), ...this.#put(JSON.stringify(args))), name));
  }
}
