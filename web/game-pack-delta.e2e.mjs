// node web/game-pack-delta.e2e.mjs: a game package updated in a real browser
// by fetching only the files that changed (http "as" "pack" "game" true
// "from" <kept hash>; web/game-packs.js GamePacks.delta). Needs web/engine/pkg
// (scripts/build-web.sh engine) and Playwright with Chromium (run with
// NODE_PATH=$(npm root -g)). It starts web/serve.py on a free port for the
// page; the packages and the signer's DID document are answered by Playwright
// (context.route), on another origin than the page, so CORS is real: 206 with
// Content-Range for a Range request, as the shelf answers. It checks that:
//   - v1, loaded whole, is kept in the page's storage (OPFS);
//   - after a reload (v1 only in OPFS), v2 asked for "from" v1 comes by Range
//     requests, fewer bytes than the package, verified, and the mounted
//     pack://farm/ files are v2's;
//   - where the server ignores Range (answers 200), v3 "from" v2 falls back to
//     the whole download and still comes, verified, with v3's files;
//   - a server on another origin whose preflight allows only Range (no
//     If-Range) still gets the update by ranges (the page sends If-Range only
//     to its own origin), and one on the page's origin is sent If-Range.
// The preflight of the first cases allows exactly what gay-server's `cors`
// allows (crates/gay-server-core/src/prelude.ys CORS-HEADERS).
import { spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { noise, text, didDoc, build } from './test-gay.mjs';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = fileURLToPath(new URL('..', import.meta.url));

const freePort = () => new Promise((ok) => {
  const s = createServer().listen(0, '127.0.0.1', () => {
    const { port } = s.address();
    s.close(() => ok(port));
  });
});

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

// Three versions of a signed game: v2 changes one picture and the script, v3 another picture.
const files1 = new Map([
  ['main.ys', text('!ys-0\ndefn config(): {}\n')],
  ['assets/a.png', noise(1, 200_000)],
  ['assets/b.png', noise(2, 200_000)],
  ['assets/c.png', noise(3, 200_000)],
]);
const files2 = new Map([...files1, ['assets/b.png', noise(22, 200_000)], ['main.ys', text('!ys-0\n# two\ndefn config(): {}\n')]]);
const files3 = new Map([...files2, ['assets/c.png', noise(33, 200_000)]]);
const [v1, v2, v3] = await Promise.all([build(files1), build(files2), build(files3)]);
const files4 = new Map([...files3, ['assets/a.png', noise(44, 200_000)]]);
const files5 = new Map([...files4, ['assets/b.png', noise(55, 200_000)]]);
const [v4, v5] = await Promise.all([build(files4), build(files5)]);
const pkgs = { '/v1.gay': v1, '/v2.gay': v2, '/v3.gay': v3, '/v4.gay': v4, '/v5.gay': v5 };
// What the preflight allows: gay-server's cors, or only Range (a static host).
const SERVER_ALLOWS = 'content-type, authorization, range, if-range';
let allows = SERVER_ALLOWS;

const port = await freePort();
const server = spawn('python3', ['web/serve.py', String(port)], { cwd: root, stdio: 'ignore' });
const base = `http://localhost:${port}/web/`;

// What the package server saw, and whether it answers Range.
const seen = { ranged: 0, whole: 0, bytes: 0, ifRange: 0 };
let ranges = true;
const CORS = {
  'access-control-allow-origin': '*',
  'access-control-expose-headers': 'content-range, content-length, accept-ranges, etag',
};
async function packages(route) {
  const req = route.request();
  if (req.method() === 'OPTIONS') {
    return route.fulfill({ status: 204, headers: { ...CORS, 'access-control-allow-methods': 'GET', 'access-control-allow-headers': allows } });
  }
  const p = pkgs[new URL(req.url()).pathname];
  if (!p) return route.fulfill({ status: 404, headers: CORS, body: 'no such file' });
  const body = Buffer.from(p.bytes);
  const etag = `"${p.hash.slice(7, 19)}"`;
  const range = req.headers().range;
  if (req.headers()['if-range']) seen.ifRange++;
  if (!ranges || !range) {
    seen.whole++;
    seen.bytes += body.length;
    return route.fulfill({ status: 200, headers: { ...CORS, etag, 'content-type': 'application/zip' }, body });
  }
  const [a, b] = range.slice('bytes='.length).split('-');
  const start = a === '' ? Math.max(0, body.length - Number(b)) : Number(a);
  const end = a === '' ? body.length : Math.min(body.length, Number(b) + 1);
  seen.ranged++;
  seen.bytes += end - start;
  return route.fulfill({
    status: 206,
    headers: { ...CORS, etag, 'accept-ranges': 'bytes', 'content-range': `bytes ${start}-${end - 1}/${body.length}`, 'content-type': 'application/zip' },
    body: body.subarray(start, end),
  });
}

const browser = await chromium.launch();
try {
  for (let i = 0; i < 100; i++) { try { if ((await fetch(base)).ok) break; } catch {} await new Promise((r) => setTimeout(r, 100)); }
  // One context: the pages share the origin's storage, as visits do.
  const ctx = await browser.newContext();
  await ctx.route('https://games.example.org/**', packages);
  // The same packages on the page's own origin (no preflight there).
  await ctx.route(`${base}pkgs/**`, (route) => {
    const u = new URL(route.request().url());
    return packages({ request: () => ({ method: () => route.request().method(), url: () => `https://games.example.org${u.pathname.slice(u.pathname.lastIndexOf('/'))}`, headers: () => route.request().headers() }), fulfill: (o) => route.fulfill(o) });
  });
  await ctx.route('https://example.org/.well-known/did.json', (r) => r.fulfill({ status: 200, headers: CORS, contentType: 'application/json', body: JSON.stringify(didDoc('example.org')) }));
  const logs = [];
  const visit = async () => {
    const page = await ctx.newPage();
    page.on('console', (m) => logs.push(m.text()));
    await page.goto(`${base}play.html#pong`);
    await page.waitForFunction(() => window.game?.hasState, null, { timeout: 120000 });
    return page;
  };
  // A request as a game's effect asks for it; its answer as the next input would have it.
  const ask = (page, effect) => page.evaluate(async (e) => {
    const g = window.game;
    await g.http.request(e, ['games.example.org', location.host], (t) => console.log(t));
    const a = g.http.ready[e.id] ?? g.http.now[e.id];
    await g.keptGames.idle();
    return a;
  }, effect);
  const effect = (id, v, from) => ({ http: 'get', id, url: `https://games.example.org/${v}.gay`, as: 'pack', name: 'farm', game: true, hash: pkgs[`/${v}.gay`].hash, ...(from ? { from } : {}) });
  /** The first bytes and the size of a mounted pack://farm/ file. */
  const mounted = (page, file) => page.evaluate(async (f) => {
    const url = window.game.runtimePacks.get('farm')?.urls.get(f);
    if (!url) return null;
    const b = new Uint8Array(await (await fetch(url)).arrayBuffer());
    return { size: b.length, head: [...b.subarray(0, 16)] };
  }, file);
  const want = (files, f) => ({ size: files.get(`assets/${f}`).length, head: [...files.get(`assets/${f}`).subarray(0, 16)] });

  // v1, whole, kept in OPFS.
  let page = await visit();
  const a1 = await ask(page, effect('v1', 'v1'));
  check('v1: loaded whole', [a1?.ok, a1?.delta, a1?.hash, a1?.signature?.verified], [true, false, v1.hash, true]);
  await page.close();

  // A later visit: v1 only in OPFS; v2 from it, by ranges.
  page = await visit();
  check('v1 is not in memory after a reload', await page.evaluate((h) => window.game.keptGames.has(h), v1.hash), false);
  Object.assign(seen, { ranged: 0, whole: 0, bytes: 0 });
  const a2 = await ask(page, effect('v2', 'v2', v1.hash));
  check('v2: by ranges', [a2?.ok, a2?.delta, a2?.hash, seen.whole, seen.ranged > 0], [true, true, v2.hash, 0, true]);
  check('v2: fewer bytes than the package', [a2?.fetched < v2.bytes.length, seen.bytes === a2?.fetched, a2?.size], [true, true, v2.bytes.length]);
  check('v2: verified, by the old copy\'s signer', [a2?.signature?.verified, a2?.signature?.did], [true, 'did:web:example.org']);
  check('v2: the changed picture is v2\'s', await mounted(page, 'b.png'), want(files2, 'b.png'));
  check('v2: the reused picture is there', await mounted(page, 'a.png'), want(files2, 'a.png'));

  // A server that ignores Range: v3 from v2 comes whole, and still comes.
  ranges = false;
  Object.assign(seen, { ranged: 0, whole: 0, bytes: 0 });
  const a3 = await ask(page, effect('v3', 'v3', v2.hash));
  check('v3: the whole download', [a3?.ok, a3?.delta, a3?.hash, a3?.fetched, seen.whole >= 1], [true, false, v3.hash, v3.bytes.length, true]);
  check('v3: verified', a3?.signature?.verified, true);
  check('v3: its files are mounted', await mounted(page, 'c.png'), want(files3, 'c.png'));
  check('the fallback says why', logs.some((l) => /not updated from .* by ranges/.test(l)), true);

  // Another origin whose preflight allows only Range: still by ranges, and no If-Range is sent.
  ranges = true;
  allows = 'range';
  Object.assign(seen, { ranged: 0, whole: 0, bytes: 0, ifRange: 0 });
  const a4 = await ask(page, effect('v4', 'v4', v3.hash));
  check('v4, a preflight with only Range: by ranges', [a4?.ok, a4?.delta, a4?.hash, seen.whole, seen.ifRange], [true, true, v4.hash, 0, 0]);
  check('v4: its files are mounted', await mounted(page, 'a.png'), want(files4, 'a.png'));

  // The page's own origin: If-Range is sent with the first answer's tag.
  allows = SERVER_ALLOWS;
  Object.assign(seen, { ranged: 0, whole: 0, bytes: 0, ifRange: 0 });
  const own = { ...effect('v5', 'v5', v4.hash), url: `${base}pkgs/v5.gay` };
  const a5 = await ask(page, own);
  check('v5, on the page\'s origin: by ranges, with If-Range', [a5?.ok, a5?.delta, a5?.hash, seen.ranged > 1, seen.ifRange === seen.ranged - 1], [true, true, v5.hash, true, true]);
  check('v5: its files are mounted', await mounted(page, 'b.png'), want(files5, 'b.png'));
} finally {
  await browser.close();
  server.kill();
}
if (failed) {
  console.log(`${failed} failed`);
  process.exit(1);
}
console.log('game pack delta e2e passed');
