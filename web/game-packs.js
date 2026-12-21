// Game packages a page downloads (http "as" "pack" "game" true) and keeps:
// in memory while the page is open, and in the page's private storage
// (web/pack-store.js) so they last across visits; memory only where the
// browser has none. The browser's side of
// src/packages/runtime_packs.rs keep_game. The engine's module checks the
// package as the desktop does (crates/gay-core/src/pack_check.rs check_game) and
// gives the verdict on its signature; this file fetches the signer's DID
// document for it. web/host.js opens a kept package as a hosted game
// (host-open-pack).

import { loadEngine } from './wasm.js';
import { pageStore } from './pack-store.js';

/** The most bytes of a DID document read (as src/packages/pkg.rs did_document). */
const MAX_DID = 1 << 20;

/** One kept game package: its files (path -> bytes) and the answer the
 *  download gave. */
export class KeptGame {
  constructor(files, answer) {
    this.files = files;
    this.answer = answer;
    this.made = null;
  }

  /** Its files as a hosted game reads them (web/host.js): `overlay`, the
   *  text files by path (Game.overlay), and `fileUrls`, a blob: URL for
   *  each other file (Game.fileUrls). Made once. */
  served() {
    if (this.made) return this.made;
    const overlay = {};
    const fileUrls = new Map();
    const text = new TextDecoder('utf-8', { fatal: true });
    for (const [path, bytes] of this.files) {
      if (!path.startsWith('assets/')) {
        try {
          overlay[path] = text.decode(bytes);
          continue;
        } catch { /* not text: served as bytes */ }
      }
      fileUrls.set(path, URL.createObjectURL(new Blob([bytes])));
    }
    this.made = { overlay, fileUrls };
    return this.made;
  }

  /** Let its blob: URLs go. */
  drop() {
    for (const u of this.made?.fileUrls.values() ?? []) URL.revokeObjectURL(u);
    this.made = null;
  }
}

/** A game's kept game packages, by hash (one per Game, as each page has
 *  its own runtime packs): the ones this page loaded. What is in the
 *  page's storage (`store`, shared by every Game on the page) is read in
 *  when a request asks for its hash. `store` is a PackStore, null for memory
 *  only; left out, the page's own. */
export class GamePacks extends Map {
  constructor(game, store) {
    super();
    this.game = game;
    this.stored = store !== undefined ? Promise.resolve(store)
      : game?.headless || !globalThis.navigator?.storage?.getDirectory ? Promise.resolve(null) : pageStore();
    // A request pinned to a kept hash is answered at once (web/http.js).
    if (game) game.http.keptGame = (pack) => this.keptAnswer(pack);
  }

  /** Check a game package's response, keep it and serve its assets as
   *  pack://<name>/...: the game's answer as JSON text, `{"ok" true "pack"
   *  name "hash" h "size" n "files" n "game" preview "signature" verdict}`
   *  as on the desktop. */
  async load(status, name, hash, bytes, fetchFn = globalThis.fetch.bind(globalThis)) {
    const g = this.game;
    if (g && !g.runtimePacks.get(name) && status >= 200 && status < 300 && g.assetUrl(`pack://${name}/x`)) {
      return JSON.stringify({ ok: false, status, error: `http: the pack: pack://${name}/ is already one of the game's packages: load the pack by another name` });
    }
    const m = await loadEngine();
    const out = m.httpGamePack(status, name, hash, bytes);
    const answer = JSON.parse(out.answer);
    if (!answer.ok) return out.answer;
    answer.signature = out.signature == null ? { verified: false, why: 'unsigned' } : await verdict(m, out.signature, answer.hash, fetchFn);
    const had = this.get(answer.hash);
    this.set(answer.hash, had ?? new KeptGame(new Map(out.files), answer));
    if (had) had.answer = answer;
    this.mount(name, answer.hash);
    await (await this.stored)?.put(answer.hash, this.get(answer.hash).files, answer);
    return JSON.stringify(answer);
  }

  /** Serve a kept package's assets/ as pack://<name>/... (Game.runtimePacks),
   *  as the desktop mounts it for the game that loaded it. */
  mount(name, hash) {
    const packs = this.game?.runtimePacks;
    const k = this.get(hash);
    if (!packs || !k) return;
    const mine = packs.get(name);
    if (mine?.hash === hash) return;
    if (mine && !mine.game) for (const u of mine.urls.values()) URL.revokeObjectURL(u);
    const urls = new Map();
    for (const [p, u] of k.served().fileUrls) if (p.startsWith('assets/')) urls.set(p.slice('assets/'.length), u);
    packs.set(name, { hash, urls, game: true });
    if (mine) this.game.assetsChanged?.();
  }

  /** The answer for a request pinned to a hash kept here already (as
   *  src/packages/runtime_packs.rs kept_answer): no download, `"kept" true`
   *  and no size. Null when it isn't kept. Not in memory, it is read from
   *  the page's storage, and its files checked against the hash again. */
  async keptAnswer(pack) {
    if (!pack?.hash) return null;
    let k = this.get(pack.hash);
    if (!k) {
      const kept = await (await this.stored)?.get(pack.hash);
      if (!kept) return null;
      k = this.get(pack.hash) ?? new KeptGame(kept.files, kept.answer);
      this.set(pack.hash, k);
    }
    this.mount(pack.name, pack.hash);
    const { size: _, ...a } = k.answer;
    return { ...a, pack: pack.name, kept: true };
  }

  /** `{"pack-forget" hash}`: drop it, and its copy in the page's storage,
   *  unless a hosted game runs from it. */
  async forget(hash) {
    const log = (t) => this.game?.log(t);
    if (typeof hash !== 'string' || !hash.startsWith('sha256-')) {
      log(`pack-forget wants a kept pack's hash (sha256-...), not ${JSON.stringify(hash)}`);
      return;
    }
    if (this.game?.hosts?.runsFrom(hash)) {
      log(`[pack-forget] not done: ${hash} runs a game this one hosts; forget it once it is closed`);
      return;
    }
    const k = this.get(hash);
    if (k) {
      for (const [name, p] of this.game?.runtimePacks ?? []) if (p.hash === hash) this.game.runtimePacks.delete(name);
      k.drop();
      this.delete(hash);
    }
    let stored = false;
    try {
      stored = await (await this.stored)?.remove(hash);
    } catch (e) {
      log(`pack-forget ${hash}: the stored copy: ${e.message ?? e}`);
    }
    if (k || stored) log(`[pack-forget] ${hash}: removed`);
  }
}

/** The verdict on a signature (`.gay/signature.json` text) for files with
 *  `hash`, fetching its signer's DID document. */
async function verdict(m, signature, hash, fetchFn) {
  const where = JSON.parse(m.gameSignatureDid(signature));
  if (where.verdict) return where.verdict;
  let doc = null, why = null;
  try {
    const r = await fetchFn(where.url, { credentials: 'omit', redirect: 'error', cache: 'no-store' });
    const text = await r.text();
    if (r.status !== 200) why = `its DID document (${where.url}): ${r.status}`;
    else if (text.length > MAX_DID) why = `its DID document (${where.url}): more than ${MAX_DID >> 10} KB`;
    else doc = text;
  } catch (e) {
    why = `its DID document (${where.url}): ${e.message ?? e} (does it allow this page's origin with CORS?)`;
  }
  return JSON.parse(m.gameSignatureVerdict(signature, hash, doc, why));
}
