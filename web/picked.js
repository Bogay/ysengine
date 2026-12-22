// Files the player picked with fs open-file "as" "file", and the game's own
// that fs handle asked for, by handle
// (crates/gay-desktop/src/file_dialogs.rs `pick` on the desktop). The File stays here; an http
// upload (web/http.js) sends it by the handle the game was given, so its
// bytes never pass through the game.

/** The most picked files kept at once; the oldest is forgotten past it. */
export const MAX_PICKED = 256;

const picked = new Map();
let next = 1;

/** Keep a picked File: its handle, `file-<n>-<random>`. */
export function pick(file) {
  const salt = Array.from(globalThis.crypto.getRandomValues(new Uint8Array(4)), (b) => b.toString(16).padStart(2, '0')).join('');
  const handle = `file-${next++}-${salt}`;
  if (picked.size >= MAX_PICKED) picked.delete(picked.keys().next().value);
  picked.set(handle, file);
  return handle;
}

/** The File a handle names, or undefined. */
export const pickedFile = (handle) => picked.get(handle);
