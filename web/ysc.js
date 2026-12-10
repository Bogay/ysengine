// The engine's own YS runtime in the browser: gay-ys-front + ysc compiled to wasm
// (in the engine's module, web/wasm.js), opened by web/ys.js. eval(source)
// and call(name, ...args) resolve to {data} or {error}.
//
// It runs on the page itself: a tick takes well under a millisecond for most
// games, so there is no worker, no JSPI and no SharedArrayBuffer. The wasm
// module is loaded once per page; every Ysc (the editor and each game it
// hosts) is its own instance in it, with its own names.

import { loadEngine as loadModule, WASM_URL } from './wasm.js';

/** The editor's Code tool: answer a {"fs" "code" ...} request for a game
 *  whose YS files are `files` ({path: text}) with this prelude
 *  (crates/gay-ys-host/src/code.rs). Loads the engine's module if nothing did. */
export async function codeRequest(req, files, prelude, wasmUrl = WASM_URL) {
  const m = await loadModule(wasmUrl);
  const r = JSON.parse(m.code_request(JSON.stringify(req), JSON.stringify(files), prelude));
  if ('err' in r) throw new Error(r.err);
  return r.ok;
}

export class Ysc {
  constructor(wasmUrl = WASM_URL) {
    this.kind = 'ysc';
    this.wasmUrl = wasmUrl;   // a hosted game's runtime (web/host.js) uses the same module
    this.chain = Promise.resolve();
    this.onStderr = (t) => console.warn('[ys]', t);
    this.onLog = (t) => console.log(t);
    // A tick ahead so pages can set onProgress before the download starts.
    this.ready = Promise.resolve().then(() => loadModule(wasmUrl, (g, t) => this.onProgress?.(g, t)))
      .then((m) => {
        this.inst = new m.YsInstance();
        this.mod = m;
        this.version = m.version();
        return { type: 'ready' };
      });
  }

  /** Compile and run YS source in this instance. Calls run one at a time. */
  eval(source) {
    // Headerless source is code mode; ysc needs the header.
    const src = /^﻿?!ys/.test(source) ? source : `!ys-0\n${source}`;
    return this.run((i) => i.eval(src));
  }

  /** Compile and run a single named YS file in this instance. */
  evalFile(file, source) {
    return this.run((i) => i.eval_file(file, source));
  }

  /** Load a kind: wasm plugin's module (bytes, a Uint8Array) with its
   *  functions ([{export, name, args, doc}], rules wasmPlugins); again for
   *  a hot reload, which the functions the game holds then call. */
  loadWasm(plugin, bytes, functions) {
    return this.run((i) => i.load_wasm(plugin, bytes, JSON.stringify(functions)));
  }

  /** Drop the kind: wasm plugins not in names. */
  keepWasm(names) {
    return this.run((i) => i.keep_wasm(JSON.stringify(names)));
  }

  /** Inspect top-level definitions, macros, and `init` shape in a YS file. */
  inspectDefs(source) {
    return this.run((i) => i.inspect_defs(source));
  }

  /** Find bound globals referencing any var in `names`. */
  findVarReferences(names) {
    return this.run((i) => i.find_var_references(JSON.stringify(names)));
  }

  /** Unbind the named vars in `main`. */
  unbindVars(names) {
    return this.run((i) => i.unbind_vars(JSON.stringify(names)));
  }

  /** Call a function defined in the runtime with JSON arguments. */
  call(name, ...args) {
    return this.run((i) => i.call(name, JSON.stringify(args)));
  }

  /** `call` for a driver step that answers {view, fx, ...}: the view comes
   *  as `viewBytes`, packed (src/packed.rs; the engine's unpackView reads it in JS), not in
   *  `data`, so the wgpu renderer reads it without JSON in between. */
  callView(name, ...args) {
    let bytes = null;
    return this.run((i) => {
      const text = i.call_view(name, JSON.stringify(args));
      bytes = i.take_view();
      return text;
    }).then((r) => (r.error ? r : { ...r, viewBytes: bytes }));
  }

  /** How long one call (a tick, an init) may run, in ms, before it stops
   *  with an error (at most 5000, the default): a hosted game's
   *  "time-limit" (web/host.js). */
  setCallLimit(ms) {
    return this.run((i) => { i.set_call_limit(ms); return '{"ok":null}'; });
  }

  /** The profiler (gay_ys_host::Instance::profile): on/off, and the rows
   *  counted since it was turned on or last taken. */
  profile(on) {
    return this.run((i) => { i.profile(on); return '{"ok":null}'; });
  }

  profileTake() {
    return this.run((i) => `{"ok":${i.profile_take()}}`);
  }

  /** The rows, the call tree and the timeline (gay_ys_host::Instance::profile_take_all). */
  profileTakeAll() {
    return this.run((i) => `{"ok":${i.profile_take_all()}}`);
  }

  /** Record each call on a timeline too, the last cap calls (0 stops). */
  profileTrace(cap) {
    return this.run((i) => `{"ok":${i.profile_trace(cap)}}`);
  }

  /** Mark a span (a tick) on the profiler's timeline, from start (a
   *  performance.now() reading: the profiler's clock) to now. */
  profileSpan(name, start) {
    return this.run((i) => { i.profile_span(name, start); return '{"ok":null}'; });
  }

  /** Bytes the game's state retains (the memory profiler's samples). */
  stateBytes() {
    return this.run((i) => `{"ok":${i.state_bytes()}}`);
  }

  /** The state's size, counts and largest parts
   *  (gay_ys_host::Instance::state_memory). */
  stateMemory(top, depth) {
    return this.run((i) => `{"ok":${i.state_memory(top, depth)}}`);
  }

  /** The page's wasm memory: {used, peak, limit} in bytes (limit 0: none),
   *  shared by every runtime on the page; with resetPeak the peak starts
   *  again from now. */
  memory({ resetPeak = false } = {}) {
    return this.ready.then(() => {
      if (resetPeak) this.mod.memory_reset_peak();
      return { used: this.mod.memory_used(), peak: this.mod.memory_peak(), limit: this.mod.memory_limit() };
    });
  }

  /** The debugger (crates/gay-ys-host/src/debug.rs): each answers its state. */
  debug(cfg) {
    return this.run((i) => `{"ok":${i.debug(JSON.stringify(cfg))}}`);
  }

  debugStep(how) {
    return this.run((i) => `{"ok":${i.debug_step(how)}}`);
  }

  debugState() {
    return this.run((i) => `{"ok":${i.debug_state()}}`);
  }

  debugValue(name, path = []) {
    return this.run((i) => `{"ok":${i.debug_value(name, JSON.stringify(path))}}`);
  }

  /** Paused in the debugger (after the calls queued so far): updates wait
   *  for a step or continue. */
  debugPaused() {
    return !this.dead && !!this.inst?.debug_paused();
  }

  /** Set the memory limit for game code, in MB (none: the default, 1024):
   *  past it a call stops with an error instead of the tab running out of
   *  memory. Every runtime on the page shares the one wasm memory, so the
   *  limit is the page's (see crates/gay-ys/src/mem.rs). */
  setMemoryLimit(mb) {
    return this.ready.then(() => {
      this.mod.set_memory_limit(Number.isInteger(mb) && mb > 0 ? Math.min(mb, 4095) : 0);
    });
  }

  /** Run function bodies on ysc's register VM (true) or the tree walker.
   *  Like the memory limit, the setting is the page's: every runtime on it
   *  shares the one wasm module. */
  setVm(on) {
    return this.ready.then(() => this.mod.set_vm(!!on));
  }

  /** End the instance: every call after this answers with an error. */
  stop(why = 'ys runtime closed') {
    this.dead ??= why;
    try { this.inst?.free(); } catch { /* already gone */ }
    this.inst = null;
  }

  run(f) {
    const go = () => {
      if (this.dead) return { error: this.dead };
      let text;
      try {
        text = f(this.inst);
      } catch (e) {
        // A Rust panic (a bug in ysc): the wasm instance can't be trusted after it.
        this.stop(`ys runtime crashed: ${e?.message ?? e}`);
        return { error: this.dead };
      }
      for (const line of this.inst.take_log()) this.onLog(line);
      const r = JSON.parse(text);
      return 'err' in r ? { error: r.err } : { data: r.ok };
    };
    const p = this.chain.then(() => this.ready).then(go);
    this.chain = p.catch(() => {});
    return p;
  }
}
