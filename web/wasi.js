// A minimal WASI Preview 1 host for running the YAMLScript `ys.wasm` CLI in a
// Web Worker. Only what `ys` needs is implemented: args, clocks, random,
// stdout/stderr and a *blocking* stdin. There is no filesystem.
//
// readStdin(max) must return a Uint8Array with at least one byte, blocking
// until input arrives (the worker blocks on a SharedArrayBuffer for that),
// or an empty array for end of input.

const OK = 0, EBADF = 8, EINVAL = 28, ENOENT = 44, ENOSYS = 52, ESPIPE = 70;

export class WasiExit extends Error {
  constructor(code) { super(`exit ${code}`); this.code = code; }
}

export function makeWasi({ args = [], env = {}, readStdin, write }) {
  let memory = null;
  const enc = new TextEncoder();
  const view = () => new DataView(memory.buffer);
  const bytes = () => new Uint8Array(memory.buffer);
  const argv = args.map((a) => enc.encode(a + '\0'));
  const envv = Object.entries(env).map(([k, v]) => enc.encode(`${k}=${v}\0`));
  let pending = new Uint8Array(0);
  const sleeper = new Int32Array(new SharedArrayBuffer(4));

  const strings = (list) => ({
    sizes(countPtr, sizePtr) {
      const v = view();
      v.setUint32(countPtr, list.length, true);
      v.setUint32(sizePtr, list.reduce((n, a) => n + a.length, 0), true);
      return OK;
    },
    get(ptrsPtr, bufPtr) {
      const v = view(), b = bytes();
      for (const a of list) {
        v.setUint32(ptrsPtr, bufPtr, true);
        b.set(a, bufPtr);
        ptrsPtr += 4;
        bufPtr += a.length;
      }
      return OK;
    },
  });
  const A = strings(argv), E = strings(envv);

  const iovs = (ptr, len) => {
    const v = view(), out = [];
    for (let i = 0; i < len; i++) {
      out.push([v.getUint32(ptr + i * 8, true), v.getUint32(ptr + i * 8 + 4, true)]);
    }
    return out;
  };

  const fillStdin = () => {
    if (pending.length === 0) pending = readStdin(1 << 20);
  };

  const imports = {
    args_sizes_get: A.sizes, args_get: A.get,
    environ_sizes_get: E.sizes, environ_get: E.get,
    clock_time_get(id, _precision, outPtr) {
      const ns = id === 0
        ? BigInt(Date.now()) * 1000000n
        : BigInt(Math.round((performance.timeOrigin + performance.now()) * 1e6));
      view().setBigUint64(outPtr, ns, true);
      return OK;
    },
    random_get(ptr, len) {
      const b = bytes();
      for (let i = 0; i < len; i += 65536) {
        const chunk = new Uint8Array(Math.min(65536, len - i));
        crypto.getRandomValues(chunk);
        b.set(chunk, ptr + i);
      }
      return OK;
    },
    fd_write(fd, iovPtr, iovLen, nPtr) {
      if (fd !== 1 && fd !== 2) return EBADF;
      let n = 0;
      for (const [p, l] of iovs(iovPtr, iovLen)) {
        write(fd, bytes().slice(p, p + l));
        n += l;
      }
      view().setUint32(nPtr, n, true);
      return OK;
    },
    fd_read(fd, iovPtr, iovLen, nPtr) {
      if (fd !== 0) return EBADF;
      fillStdin();
      let n = 0;
      for (const [p, l] of iovs(iovPtr, iovLen)) {
        if (pending.length === 0) break;
        const k = Math.min(l, pending.length);
        bytes().set(pending.subarray(0, k), p);
        pending = pending.subarray(k);
        n += k;
      }
      view().setUint32(nPtr, n, true);
      return OK;
    },
    fd_fdstat_get(fd, ptr) {
      if (fd > 2) return EBADF;
      const v = view();
      for (let i = 0; i < 24; i++) v.setUint8(ptr + i, 0);
      v.setUint8(ptr, 2); // character device
      v.setBigUint64(ptr + 8, 0xffffffffn, true);
      return OK;
    },
    fd_filestat_get(fd, ptr) {
      if (fd > 2) return EBADF;
      const v = view();
      for (let i = 0; i < 64; i++) v.setUint8(ptr + i, 0);
      v.setUint8(ptr + 16, 2);
      return OK;
    },
    fd_fdstat_set_flags: () => OK,
    fd_close: () => OK,
    fd_sync: () => OK,
    fd_prestat_get: () => EBADF,
    fd_prestat_dir_name: () => EBADF,
    fd_seek: () => ESPIPE,
    fd_pread: () => ESPIPE,
    fd_pwrite: () => ESPIPE,
    fd_readdir: () => EBADF,
    fd_filestat_set_size: () => EINVAL,
    path_open: () => ENOENT,
    path_filestat_get: () => ENOENT,
    path_filestat_set_times: () => ENOENT,
    path_readlink: () => ENOENT,
    path_create_directory: () => ENOSYS,
    path_remove_directory: () => ENOSYS,
    path_rename: () => ENOSYS,
    path_unlink_file: () => ENOSYS,
    sock_accept: () => ENOSYS,
    sock_shutdown: () => ENOSYS,
    sched_yield: () => OK,
    proc_exit(code) { throw new WasiExit(code); },
    poll_oneoff(inPtr, outPtr, nsubs, nPtr) {
      const v = view();
      let sleepNs = null, events = [];
      for (let i = 0; i < nsubs; i++) {
        const s = inPtr + i * 48;
        const tag = v.getUint8(s + 8);
        if (tag === 0) {
          let t = v.getBigUint64(s + 24, true);
          if (v.getUint16(s + 40, true) & 1) { // absolute time
            const now = BigInt(Math.round((performance.timeOrigin + performance.now()) * 1e6));
            t = t > now ? t - now : 0n;
          }
          if (sleepNs === null || t < sleepNs) sleepNs = t;
          events.push([v.getBigUint64(s, true), 0, 0]);
        } else {
          const fd = v.getUint32(s + 16, true);
          if (tag === 1 && fd === 0) fillStdin();
          events.push([v.getBigUint64(s, true), tag, tag === 1 ? pending.length : 65536]);
        }
      }
      const fdEvents = events.filter((e) => e[1] !== 0);
      if (fdEvents.length) events = fdEvents;
      else if (sleepNs !== null && sleepNs > 0n) Atomics.wait(sleeper, 0, 0, Number(sleepNs) / 1e6);
      events.forEach(([ud, type, nbytes], i) => {
        const e = outPtr + i * 32;
        for (let j = 0; j < 32; j++) v.setUint8(e + j, 0);
        v.setBigUint64(e, ud, true);
        v.setUint8(e + 10, type);
        v.setBigUint64(e + 16, BigInt(nbytes), true);
      });
      v.setUint32(nPtr, events.length, true);
      return OK;
    },
  };

  return {
    imports: { wasi_snapshot_preview1: imports },
    start(instance) {
      memory = instance.exports.memory;
      try {
        instance.exports._start();
        return 0;
      } catch (e) {
        if (e instanceof WasiExit) return e.code;
        throw e;
      }
    },
  };
}
