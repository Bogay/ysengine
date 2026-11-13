// Runs the YAMLScript CLI (ys.wasm, WASI build) as a long-lived evaluator.
// The program below reads one JSON-encoded YS source per stdin line, evals it
// in the same runtime (so definitions persist, like libys) and prints
// {"ok": value} or {"err": message} as one JSON line. Its own names start
// with ysweb- so game code can't clobber them.
import { makeWasi } from './wasi.js';

const SERVER = `
ysweb-dump =: ys::v0::json/dump
ysweb-load =: ys::v0::json/load
ysweb-eval =: eval
ysweb-read =: clojure::core/read-line
defn ysweb-fix(v):
  if var?(v): str(v) v
# A JSON string is YS source to compile and eval. A JSON object
# {"call": name, "args": [...]} calls a function directly, skipping the
# ~15 ms it takes to compile even a tiny YS program.
defn ysweb-call(name args):
  v =: resolve(symbol(name))
  when-not v:
    die: str("unknown function " name)
  apply: deref(v) args
defn ysweb-do(req):
  if string?(req):
    ysweb-eval: req
    ysweb-call: get(req "call") get(req "args")
defn ysweb-serve():
  loop []:
    line =: ysweb-read()
    when line:
      out =:
        try:
          =>: ysweb-dump(hash-map("ok" ysweb-fix(ysweb-do(ysweb-load(line)))))
          catch e:
            =>: ysweb-dump(hash-map("err" ex-message(e)))
      say: out
      recur:
=>: ysweb-serve()
`;

// Requests arrive one of two ways (see wasi.js): over postMessage when JSPI
// is available, or through a SharedArrayBuffer when the page is cross-origin
// isolated.
let inbox = [], waiting = null;

onmessage = async ({ data }) => {
  if (data.type === 'req') {
    if (waiting) { waiting(data.bytes); waiting = null; } else inbox.push(data.bytes);
    return;
  }
  const dec = new TextDecoder();
  const partial = { 1: '', 2: '' };
  let readStdin;
  if (data.mode === 'jspi') {
    readStdin = () => inbox.length ? Promise.resolve(inbox.shift())
      : new Promise((r) => { waiting = r; });
  } else {
    const ctl = new Int32Array(data.sab, 0, 2);   // [has-data, length]
    const buf = new Uint8Array(data.sab, 8);
    readStdin = () => {
      Atomics.wait(ctl, 0, 0);                     // block until the page sends a line
      const out = buf.slice(0, ctl[1]);
      Atomics.store(ctl, 0, 0);
      return out;
    };
  }

  const wasi = makeWasi({
    args: ['ys', '-e', SERVER],
    async: data.mode === 'jspi',
    readStdin,
    write(fd, bytes) {
      partial[fd] += dec.decode(bytes, { stream: true });
      let i;
      while ((i = partial[fd].indexOf('\n')) >= 0) {
        postMessage({ type: fd === 1 ? 'line' : 'stderr', text: partial[fd].slice(0, i) });
        partial[fd] = partial[fd].slice(i + 1);
      }
    },
  });

  try {
    const t0 = performance.now();
    const res = await fetch(data.wasmUrl);
    if (!res.ok) throw new Error(`could not load ${data.wasmUrl} (${res.status})`);
    // ys.wasm.gz may arrive still gzipped or already decoded by the server.
    let bytes = new Uint8Array(await res.arrayBuffer());
    if (bytes[0] === 0x1f && bytes[1] === 0x8b) {
      const plain = new Blob([bytes]).stream().pipeThrough(new DecompressionStream('gzip'));
      bytes = new Uint8Array(await new Response(plain).arrayBuffer());
    }
    const module = await WebAssembly.compile(bytes);
    const instance = await WebAssembly.instantiate(module, wasi.imports);
    postMessage({ type: 'ready', mode: data.mode, compileMs: performance.now() - t0 });
    const code = await wasi.start(instance);
    postMessage({ type: 'exit', code });
  } catch (e) {
    postMessage({ type: 'exit', code: -1, error: String(e && e.stack || e) });
  }
};
