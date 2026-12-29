// How a game's state on the desktop and in the browser differ (web/parity.test.mjs, web/core.e2e.mjs).

/** Where two values differ, as dotted paths (at most `max`). Numbers are equal
 *  when they are the same number: 1 and 1.0 are one value in JSON. */
export function differences(a, b, at = '', out = [], max = 20) {
  if (out.length >= max) return out;
  const kind = (v) => (v === null ? 'null' : Array.isArray(v) ? 'array' : typeof v);
  if (kind(a) !== kind(b)) {
    out.push(`${at || '(state)'}: desktop ${JSON.stringify(a)?.slice(0, 80)}, browser ${JSON.stringify(b)?.slice(0, 80)}`);
  } else if (kind(a) === 'array') {
    if (a.length !== b.length) out.push(`${at || '(state)'}: desktop has ${a.length} items, browser ${b.length}`);
    for (let i = 0; i < Math.min(a.length, b.length); i++) differences(a[i], b[i], `${at}[${i}]`, out, max);
  } else if (kind(a) === 'object') {
    for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) {
      const p = at ? `${at}.${k}` : k;
      if (!(k in a)) out.push(`${p}: only in the browser`);
      else if (!(k in b)) out.push(`${p}: only on the desktop`);
      else differences(a[k], b[k], p, out, max);
      if (out.length >= max) break;
    }
  } else if (a !== b) {
    out.push(`${at || '(state)'}: desktop ${JSON.stringify(a)}, browser ${JSON.stringify(b)}`);
  }
  return out;
}
