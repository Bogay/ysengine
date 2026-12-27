// Calling the app's own plugins (`kind: wasm`) for worker.js: they are modules
// of their own, imported by plugins.js. YS calls them through gay-server.wasm
// (pluginImports), and a plugin-file ask gives one files from R2 (pluginFile).

import app from './app.js';
import plugins from './plugins.js';
import { base64, failed, fromBase64, missing, toHex } from './util.js';

const enc = new TextEncoder();
const dec = new TextDecoder();

/**
 * gay-server.wasm's imports for the app's own plugins (workers/wasm/src/plugins.rs):
 * app.js `plugins` says each function's types, plugins.js has the modules in
 * the same order. What a plugin throws (a trap, too deep a recursion) stays
 * here and becomes an error for the app: past gay-server.wasm it would take
 * the whole runtime down. `own()` is gay-server.wasm's exports.
 */
export function pluginImports(own) {
  const instances = new Map();
  let next = 0;
  let error = '';
  /** `f()`, or `failed` when it throws. */
  const guard = (failed, f) => {
    try {
      return f();
    } catch (e) {
      error = String(e?.message ?? e);
      return failed;
    }
  };
  /** `bytes` in a buffer of gay-server.wasm's: ptr << 32 | len. */
  const give = (bytes) => {
    const ptr = own().gs_alloc(bytes.length);
    new Uint8Array(own().memory.buffer, ptr, bytes.length).set(bytes);
    return (BigInt(ptr) << 32n) | BigInt(bytes.length);
  };
  return {
    gs_plugin_new: (plugin) => guard(-1, () => {
      const x = new WebAssembly.Instance(plugins[plugin], {}).exports;
      // The build has read the names; a module may set itself up in it.
      x.gay_exports?.();
      instances.set(next, { x, functions: app.plugins[plugin].functions });
      return next++;
    }),
    gs_plugin_call: (instance, index, slots) => guard(1, () => {
      const { x, functions } = instances.get(instance);
      const f = functions[index];
      const view = new DataView(own().memory.buffer, slots, 8 * Math.max(1, f.in.length));
      const r = x[f.name](...f.in.map((t, i) => (t === 'i64' ? view.getBigInt64(8 * i, true) : view.getFloat64(8 * i, true))));
      if (f.out === 'i64') view.setBigInt64(0, r, true);
      else view.setFloat64(0, r, true);
      return 0;
    }),
    gs_plugin_data: (instance, index, ptr, len) => {
      const answer = guard(null, () => {
        const { x } = instances.get(instance);
        const at = x.gay_alloc(len) >>> 0;
        if (at + len > x.memory.buffer.byteLength) throw new Error("gay_alloc gave memory it doesn't have");
        new Uint8Array(x.memory.buffer, at, len).set(new Uint8Array(own().memory.buffer, ptr, len));
        const packed = BigInt.asUintN(64, x.gay_call(index, at, len));
        const [from, size] = [Number(packed >> 32n), Number(packed & 0xffffffffn)];
        if (from + size > x.memory.buffer.byteLength) throw new Error("gave back bytes that aren't an answer");
        return new Uint8Array(x.memory.buffer, from, size);
      });
      return answer ? give(answer) : -1n;
    },
    gs_plugin_error: () => give(enc.encode(error)),
    gs_plugin_drop: (instance) => {
      instances.delete(instance);
    },
  };
}

/** A plugin-file job (workers/wasm file_job): a function of the plugin's,
 * called in an instance of its own with files from R2, each read straight
 * into the module's memory. Bytes it gives go to R2 from there; the answers
 * are the ones of crates/gay-server/src/plugin_file.rs. */
export async function pluginFile(j, env) {
  const r2 = env.BLOBS;
  if (!r2) return failed('no files: bind an R2 bucket as BLOBS in wrangler.toml');
  const { call } = app.plugins[j.plugin].functions[j.function];
  if (call === undefined) return j['numbers-only'];
  const files = [];
  /** `answer`, with the files not read let go. */
  const refuse = async (answer) => {
    await Promise.all(files.map((o) => o.body.cancel()));
    return answer;
  };
  for (const key of j.from) {
    const o = await r2.get(key);
    if (!o) return refuse(missing(key));
    files.push(o);
  }
  if (files.reduce((n, o) => n + o.size, 0) > j.max) return refuse(j['too-big']);
  const wrong = (e) => failed(`plugin ${j.name}: ${e?.message ?? e}`);
  let x;
  let at;
  const args = fromBase64(j.args);
  // A list of j.count (tag 7), each file as bytes (tag 9, its length, them), then args.
  const len = 5 + files.reduce((n, o) => n + 5 + o.size, 0) + args.length;
  try {
    x = new WebAssembly.Instance(plugins[j.plugin], {}).exports;
    x.gay_exports();
    at = x.gay_alloc(len) >>> 0;
    if (at + len > x.memory.buffer.byteLength) throw new Error("gay_alloc gave memory it doesn't have");
  } catch (e) {
    return refuse(wrong(e));
  }
  const memory = new Uint8Array(x.memory.buffer, at, len);
  const view = new DataView(x.memory.buffer, at, len);
  let end = 0;
  const head = (tag, n) => {
    view.setUint8(end, tag);
    view.setUint32(end + 1, n, true);
    end += 5;
  };
  head(7, j.count);
  while (files.length) {
    const o = files[0];
    head(9, o.size);
    files.shift();
    for await (const part of o.body) {
      memory.set(part, end);
      end += part.length;
    }
  }
  memory.set(args, end);
  let answer;
  try {
    const packed = BigInt.asUintN(64, x.gay_call(call, at, len));
    const [from, size] = [Number(packed >> 32n), Number(packed & 0xffffffffn)];
    if (from + size > x.memory.buffer.byteLength) throw new Error("gave back bytes that aren't an answer");
    answer = new Uint8Array(x.memory.buffer, from, size);
    // 1, then text (tag 5): what the function says went wrong.
    if (answer[0] === 1 && answer[1] === 5) throw new Error(dec.decode(answer.subarray(6)));
  } catch (e) {
    return wrong(e);
  }
  if (answer[0] !== 0 || answer[1] !== 9) return { answer: base64(answer) };
  const size = answer.length < 6 ? -1 : new DataView(answer.buffer, answer.byteOffset + 2).getUint32(0, true);
  if (size !== answer.length - 6) return wrong("gave back bytes that aren't an answer");
  if (j.to === null) return wrong('gave a file, and plugin-file has no key to keep it under');
  if (size > j.max) return wrong(`gave a file of more than ${j.max >> 20} MB`);
  const bytes = answer.subarray(6);
  const sha256 = toHex(await crypto.subtle.digest('SHA-256', bytes));
  await r2.put(j.to, bytes, { httpMetadata: { contentType: j.type }, customMetadata: { sha256 }, sha256 });
  return { ok: true, key: j.to, size, sha256 };
}
