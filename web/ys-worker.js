// Runs the YAMLScript CLI (ys.wasm, WASI build) as a long-lived evaluator.
// The program below reads one JSON-encoded YS source per stdin line, evals it
// in the same runtime (so definitions persist, like libys) and prints
// {"ok": value} or {"err": message} as one JSON line. Its own names start
// with ysweb- so game code can't clobber them.
import { makeWasi } from './wasi.js';

const SERVER = `
# Glojure caches every .method lookup by the object's address and never
# forgets one, so walking vectors a chunk at a time (for, doseq) leaked a
# little on every loop. No seq is chunked here (see src/ys.rs NO_CHUNKS).
ysweb-nochunks =: alter-var-root(resolve(symbol("clojure.core/chunked-seq?")) constantly(fn([s] false)))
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
    // Go's garbage collector lets the heap grow to twice what is live, and
    // in wasm (one thread) a collection takes seconds while the game keeps
    // allocating. A long physics game (tumble with a few hundred crates)
    // grew ys.wasm's memory past wasm32's 4 GB that way and died with
    // "fatal error: out of memory" at about tick 4000, while what was live
    // stayed under 0.5 GB. The soft limit makes it collect sooner instead:
    // the same game stays at 1.5 GB, just as fast.
    env: { GOMEMLIMIT: '1536MiB' },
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
    const module = await compileWasm(data.wasmUrl);
    const instance = await WebAssembly.instantiate(module, wasi.imports);
    postMessage({ type: 'ready', mode: data.mode, compileMs: performance.now() - t0 });
    const code = await wasi.start(instance);
    postMessage({ type: 'exit', code });
  } catch (e) {
    postMessage({ type: 'exit', code: -1, error: String(e && e.stack || e) });
  }
};

// Download, gunzip and compile ys.wasm as one stream, so compiling starts
// with the first bytes instead of after all 9 MB have arrived (and the 51 MB
// of plain wasm never sit in memory as one buffer). The server may already
// have decoded the gzip (Content-Encoding: gzip, as serve.py sends it); the
// first two bytes tell. Progress goes to the page as {type: 'progress'}.
async function compileWasm(url) {
  const res = await fetch(url);
  if (!res.ok || !res.body) throw new Error(`could not load ${url} (${res.status})`);
  // Content-Length is the compressed size either way; count what arrives.
  const total = Number(res.headers.get('content-length')) || 0;
  const encoded = /gzip/i.test(res.headers.get('content-encoding') || '');
  let got = 0, last = 0;
  const counted = res.body.pipeThrough(new TransformStream({
    transform(chunk, ctl) {
      got += chunk.length;
      const now = performance.now();
      if (now - last > 100) { last = now; postMessage({ type: 'progress', got, total: encoded ? 0 : total }); }
      ctl.enqueue(chunk);
    },
  }));
  const [head, body] = counted.tee();
  const reader = head.getReader();
  const first = (await reader.read()).value || new Uint8Array();
  reader.cancel().catch(() => {});
  const gz = first[0] === 0x1f && first[1] === 0x8b;
  const plain = gz ? body.pipeThrough(new DecompressionStream('gzip')) : body;
  return WebAssembly.compileStreaming(new Response(plain, { headers: { 'Content-Type': 'application/wasm' } }));
}
