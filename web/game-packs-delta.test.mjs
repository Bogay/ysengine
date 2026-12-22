// node web/game-packs-delta.test.mjs: updating a kept game package by
// fetching only the files that changed (web/game-packs.js GamePacks.delta;
// the planning is the engine's module, crates/gay-formats/src/load_archive/delta.rs),
// against a fake server that answers Range requests. Skipped when
// web/engine/pkg is not built (scripts/build-web.sh). What needs a real
// server and browser (CORS, an exposed Content-Range, OPFS) is web/game-pack-delta.e2e.mjs.
import { readFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { skip } from './test-skip.mjs';

const pkg = new URL('engine/pkg/', import.meta.url);
if (!existsSync(new URL('gay_engine_web_bg.wasm', pkg))) {
  skip('web-pkg', 'web/engine/pkg is not built (scripts/build-web.sh)');
  process.exit(0);
}
// web/wasm.js fetches the module; node's fetch doesn't read files.
const netFetch = globalThis.fetch;
globalThis.fetch = async (u, init) => {
  const url = new URL(u);
  if (url.protocol !== 'file:') return netFetch(u, init);
  return new Response(await readFile(url));
};
const { loadEngine } = await import('./wasm.js');
const m = await loadEngine();
if (!m.GameDelta) {
  skip('web-pkg', 'web/engine/pkg is older than this test (scripts/build-web.sh)');
  process.exit(0);
}
const { GamePacks, KeptGame, readAtMost } = await import('./game-packs.js');
const { send, NetClock } = await import('./http.js');

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

const { sha256, text, noise, didDoc, build } = await import('./test-gay.mjs');

/** A server of one package that answers Range, counting what it gives; the
 *  DID documents too. */
function server(bytes, { ranges = true, flip = null, expose = true, etag = null, later = null, changed = 200, didHangs = false } = {}) {
  const log = { asked: [], given: 0, ifRange: [], did: 0 };
  const first = bytes;
  const fetchFn = async (url, init = {}) => {
    if (url.includes('/.well-known/did.json')) {
      log.did++;
      // A DID server that never answers: only the caller's abort ends the wait.
      if (didHangs) return new Promise((_, no) => init.signal?.addEventListener('abort', () => no(new Error('aborted'))));
      const domain = new URL(url).host;
      const body = JSON.stringify(didDoc(domain));
      return { status: 200, text: async () => body };
    }
    const range = init.headers?.range;
    // `later`: the package is replaced on the server after the first request.
    if (later && log.asked.length) bytes = later;
    log.ifRange.push(init.headers?.['if-range'] ?? null);
    const tag = etag && (bytes === first ? etag : `${etag}-new`);
    // If-Range with a tag that no longer matches: the whole (new) file (or a 412).
    if (ranges && range && init.headers?.['if-range'] && init.headers['if-range'] !== tag) {
      return { status: changed, headers: { get: () => null }, arrayBuffer: async () => bytes.slice().buffer };
    }
    if (!ranges || !range) return { status: 200, headers: { get: () => null }, arrayBuffer: async () => bytes.slice().buffer };
    const [a, b] = range.slice('bytes='.length).split('-');
    const start = a === '' ? Math.max(0, bytes.length - Number(b)) : Number(a);
    const end = a === '' ? bytes.length : Math.min(bytes.length, Number(b) + 1);
    log.asked.push([start, end]);
    log.given += end - start;
    const part = bytes.slice(start, end);
    if (flip != null && flip >= start && flip < end) part[flip - start] ^= 0xff;
    const headers = { get: (h) => (expose && h.toLowerCase() === 'content-range' ? `bytes ${start}-${end - 1}/${bytes.length}` : h.toLowerCase() === 'etag' ? tag : null) };
    return { status: 206, headers, arrayBuffer: async () => part.buffer };
  };
  return { fetchFn, log };
}

const request = (hash, from) => ({ url: 'https://games.example.org/carts/x.gay', headers: [], timeout: 30, pack: { name: 'farm', hash, from, game: true } });

const base = () => new Map([
  ['main.ys', text('!ys-0\ndefn config(): {}\n')],
  ['assets/cover.png', noise(1, 150_000)],
  ['assets/level.glb', noise(2, 150_000)],
  ['assets/music.ogg', noise(3, 150_000)],
]);

/** A page's packs with `old` kept (as a download of it would leave it). */
async function kept(old) {
  const packs = new GamePacks(null, null);
  const answer = { ok: true, status: 200, pack: 'farm', hash: old.hash, size: old.bytes.length, files: old.files.size, game: { title: 'Farm' },
    signature: { verified: true, did: 'did:web:example.org', id: 'example.org/farm', version: '1.2.0' }, delta: false, fetched: old.bytes.length };
  packs.set(old.hash, new KeptGame(old.files, answer));
  return packs;
}

const old = await build(base());
const next = base();
next.set('assets/level.glb', noise(22, 150_000));
next.set('main.ys', text('!ys-0\n# two\n'));
const update = await build(next);

// One changed picture and the script: those are fetched, with the ends.
{
  const packs = await kept(old);
  const s = server(update.bytes);
  const progress = [];
  const a = await packs.delta(request(update.hash, old.hash), s.fetchFn, (p) => progress.push(p));
  check('answered', [a?.ok, a?.delta, a?.hash, a?.files, a?.game], [true, true, update.hash, 4, { title: 'Farm' }]);
  check('verified by the same owner', [a?.signature?.verified, a?.signature?.did], [true, 'did:web:example.org']);
  check('fetched what changed', a.fetched < update.bytes.length - 100_000 && a.fetched >= 150_000, true);
  check('fetched is what the server gave', [a.fetched, a.size], [s.log.given, update.bytes.length]);
  check('progress', progress.at(-1), { got: a.fetched, size: update.bytes.length });
  const k = packs.get(update.hash);
  check('kept in memory with its files', [...k.files.keys()].sort(), [...next.keys()].sort());
  check('kept bytes', [...k.files.get('assets/level.glb')].slice(0, 8), [...next.get('assets/level.glb')].slice(0, 8));
  check('the reused file is the old copy\'s', Buffer.from(k.files.get('assets/cover.png')).equals(Buffer.from(old.files.get('assets/cover.png'))), true);
  const again = await packs.keptAnswer({ name: 'farm', hash: update.hash });
  check('answered as kept next time', [again?.kept, again?.delta, again?.fetched], [true, false, 0]);
}

// Falls back (null: the caller downloads the package whole).
{
  const fallback = async (what, s, packs, req = request(update.hash, old.hash)) => {
    const a = await (packs ?? (await kept(old))).delta(req, s.fetchFn, null);
    check(what, a, null);
  };
  await fallback('a server that ignores Range', server(update.bytes, { ranges: false }));
  await fallback('a Content-Range the page cannot read', server(update.bytes, { expose: false }));
  const at = Buffer.from(update.bytes).indexOf(Buffer.from(next.get('assets/level.glb').subarray(0, 16))) + 500;
  await fallback('a fetched file changed on the way', server(update.bytes, { flip: at }));
  await fallback('an old copy that is not kept', server(update.bytes), new GamePacks(null, null));
  await fallback('no old copy named', server(update.bytes), null, request(update.hash, 'sha256-nope'));
  const unknown = await kept(old);
  delete unknown.get(old.hash).answer.signature.did;
  await fallback('an old copy whose signer is unknown', server(update.bytes), unknown);
  const other = await build(next, 'other.example');
  await fallback('another owner', server(other.bytes), null, request(other.hash, old.hash));
  const bad = await build(next);
  await fallback('another hash than the one asked for', server(bad.bytes), null, request('sha256-other', old.hash));
  // Most of it changed: only the ends are fetched, then it is given up.
  const all = new Map([...next].map(([p, b]) => [p, p.startsWith('assets/') ? noise(p.length + 50, b.length) : b]));
  const big = await build(all);
  const s = server(big.bytes);
  await fallback('more than 70% changed', s, null, request(big.hash, old.hash));
  check('and only the ends were asked for', s.log.given < 100_000, true);
  // A failed verdict still names the DID the signature claimed: not a known signer.
  const failedOld = await kept(old);
  failedOld.get(old.hash).answer.signature = { verified: false, why: 'offline', did: 'did:web:example.org', id: 'example.org/farm', version: '1.2.0' };
  await fallback('an old copy whose signature did not verify', server(update.bytes), failedOld);
  // Another version of the package between two requests: another size, or a tag that no longer matches.
  const bigger = await build(new Map([...next, ['extra.ys', text('x: 1\n')]]));
  await fallback('the package changed size between its parts', server(update.bytes, { later: bigger.bytes }));
  // If-Range goes only to the page's own origin.
  globalThis.origin = 'https://games.example.org';
  const tagged = server(update.bytes, { etag: '"v1"', later: bigger.bytes });
  await fallback('a 200 to If-Range: the package changed', tagged);
  check('the later requests sent If-Range', tagged.log.ifRange.slice(0, 2), [null, '"v1"']);
  await fallback('a 412 to If-Range: the package changed', server(update.bytes, { etag: '"v1"', later: bigger.bytes, changed: 412 }));
  delete globalThis.origin;
  // Another origin: no If-Range (its preflight may allow only Range); the size still catches a new package.
  const elsewhere = server(update.bytes, { etag: '"v1"', later: bigger.bytes });
  await fallback('another origin: a changed package is still caught', elsewhere);
  check('and no If-Range was sent there', elsewhere.log.ifRange.every((t) => t === null), true);
}

// On its own origin the first tag is sent on every later request; an unchanged package goes through.
{
  globalThis.origin = 'https://games.example.org';
  const s = server(update.bytes, { etag: '"v2"' });
  const a = await (await kept(old)).delta(request(update.hash, old.hash), s.fetchFn, null);
  check('with an ETag: done by ranges', [a?.delta, s.log.ifRange[0], s.log.ifRange.slice(1).every((t) => t === '"v2"')], [true, null, true]);
  delete globalThis.origin;
  const cross = server(update.bytes, { etag: '"v2"' });
  const b = await (await kept(old)).delta(request(update.hash, old.hash), cross.fetchFn, null);
  check('another origin with an ETag: done by ranges, no If-Range', [b?.delta, cross.log.ifRange.every((t) => t === null)], [true, true]);
}

// The signer's DID document gets the network time left, and its time counts.
{
  const s = server(update.bytes, { didHangs: true });
  const clock = new NetClock(30_000);
  clock.spent = 29_900; // the range requests took most of it
  const t = Date.now();
  const a = await (await kept(old)).delta(request(update.hash, old.hash), s.fetchFn, null, clock);
  check('a DID server that hangs: given up when the time is up', [a, s.log.did, Date.now() - t < 5_000], [null, 1, true]);
  check('and its time is spent', clock.left(), 0);
}

// A request a restart dropped keeps and mounts nothing.
{
  const packs = await kept(old);
  const a = await packs.delta(request(update.hash, old.hash), server(update.bytes).fetchFn, null, undefined, () => false);
  check('dropped by a restart: not kept', [a?.ok, packs.has(update.hash)], [false, false]);
}

// A range body is read a chunk at a time and stops once it is past what was asked for.
{
  let pulled = 0;
  const body = new ReadableStream({ pull(c) { pulled++; c.enqueue(new Uint8Array(1000)); if (pulled > 100) c.close(); } });
  let err = null;
  try {
    await readAtMost({ body }, 2500);
  } catch (e) {
    err = e.message;
  }
  check('past the cap: an error', /more than the 2500 bytes/.test(err ?? ''), true);
  check('and the rest is not read', pulled <= 5, true);
  const ok = new ReadableStream({ start(c) { c.enqueue(Uint8Array.of(1, 2)); c.enqueue(Uint8Array.of(3)); c.close(); } });
  check('within the cap: the bytes', [...await readAtMost({ body: ok }, 3)], [1, 2, 3]);
}

// The request's timeout covers the network time of the update and of the whole download after it.
{
  const r = { id: 'farm', method: 'GET', url: 'https://games.example.org/x.gay', headers: [], timeout: 0.05, image: null, upload: null, pack: { name: 'farm', hash: update.hash, from: old.hash, game: true } };
  let fetched = 0;
  const none = async () => { fetched++; throw new Error('no whole download once the time is up'); };
  const spent = async (_r, _f, _p, clock) => { clock.spent = clock.timeout; return null; };
  const a = await send(m, r, none, null, () => '{}', null, spent);
  check('no network time left after the update: timed out, nothing fetched', [/timed out/.test(a.error ?? ''), fetched], [true, 0]);
  // Work off the network (checking files) takes none of it: the whole download goes out.
  const local = async () => { await new Promise((ok) => setTimeout(ok, 80)); return null; };
  const b = await send(m, r, none, null, () => '{}', null, local);
  check('slow local work: the whole download still goes out', [/timed out/.test(b.error ?? ''), fetched], [false, 1]);
}

// A request dropped (a restart) while its update fails downloads, keeps and mounts nothing.
{
  const r = { id: 'farm', method: 'GET', url: 'https://games.example.org/x.gay', headers: [], timeout: 30, image: null, upload: null, pack: { name: 'farm', hash: update.hash, from: old.hash, game: true } };
  let fetched = 0, packed = 0;
  let live = true;
  const failing = async () => { live = false; return null; };
  const a = await send(m, r, async () => { fetched++; return { status: 200 }; }, null, () => { packed++; return '{}'; }, null, failing, () => live);
  check('dropped while its update failed: no whole download', [a.ok, fetched, packed], [false, 0, 0]);
  // And a whole download that comes back after a restart: not checked, kept or mounted.
  const game = { http: {}, runtimePacks: new Map(), assetUrl: () => null, log: () => {}, assetsChanged: () => {}, headless: true };
  const packs = new GamePacks(game, null);
  const out = JSON.parse(await packs.load(200, 'farm', update.hash, update.bytes, server(update.bytes).fetchFn, () => false));
  check('a dropped whole download: not kept or mounted', [out.ok, packs.has(update.hash), game.runtimePacks.size], [false, false, 0]);
  const live2 = JSON.parse(await packs.load(200, 'farm', update.hash, update.bytes, server(update.bytes).fetchFn, () => true));
  check('a current one is', [live2.ok, packs.has(update.hash), game.runtimePacks.get('farm')?.hash], [true, true, update.hash]);
  // Dropped before its signature is checked: the DID document is not fetched.
  const s = server(update.bytes);
  let calls = 0;
  await (await kept(old)).delta(request(update.hash, old.hash), s.fetchFn, null, undefined, () => calls++ < 0);
  check('a dropped update fetches no DID document', s.log.did, 0);
}

process.exit(failed ? 1 : 0);
