// A packed view (the format is in src/packed.rs) back into the JS values its
// JSON would parse to: for Canvas 2D, picks on Canvas 2D, viewports and
// hosted games. The wgpu renderer reads the bytes itself (renderPacked).

const dec = new TextDecoder();

/** The draw commands of a packed view, as a list (as engine.js keeps a view). */
export function unpackView(bytes) {
  if (!bytes || !bytes.length) return [];
  const dv = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let at = 0;
  const str = () => {
    const n = dv.getUint32(at, true);
    const s = dec.decode(bytes.subarray(at + 4, at + 4 + n));
    at += 4 + n;
    return s;
  };
  const value = () => {
    const tag = bytes[at++];
    switch (tag) {
      case 1: return false;
      case 2: return true;
      case 3: { const v = Number(dv.getBigInt64(at, true)); at += 8; return v; }
      case 4: { const v = dv.getFloat64(at, true); at += 8; return v; }
      case 5: return str();
      case 6: {
        const n = dv.getUint32(at, true);
        at += 8;
        const a = new Array(n);
        for (let i = 0; i < n; i++) a[i] = value();
        return a;
      }
      case 7: {
        const n = dv.getUint32(at, true);
        at += 8;
        const o = {};
        for (let i = 0; i < n; i++) { const k = str(); o[k] = value(); }
        return o;
      }
      default: return null;
    }
  };
  const v = value();
  return Array.isArray(v) ? v : v == null ? [] : [v];
}
