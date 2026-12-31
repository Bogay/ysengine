// What worker.js and the files beside it share: an ask's answers when it
// can't be done, and bytes as text.

export const failed = (error) => ({ ok: false, error: String(error && error.message ? error.message : error) });
export const missing = (key) => ({ ok: false, missing: true, error: `no blob ${JSON.stringify(key)}` });

export function base64(bytes) {
  let s = '';
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

export function fromBase64(text) {
  return Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
}

export const toHex = (b) => [...new Uint8Array(b)].map((x) => x.toString(16).padStart(2, '0')).join('');

/** A body's bytes, or null when there are more than `max`: then the rest is never read. */
export async function readUpTo(body, max) {
  const parts = [];
  let size = 0;
  if (body) {
    const reader = body.getReader();
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      size += value.length;
      if (size > max) {
        await reader.cancel().catch(() => {});
        return null;
      }
      parts.push(value);
    }
  }
  const all = new Uint8Array(size);
  let at = 0;
  for (const p of parts) {
    all.set(p, at);
    at += p.length;
  }
  return all;
}
