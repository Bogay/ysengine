// node crates/gay-server/workers/e2e.mjs: e2e-app/ on gay-server and as a
// Cloudflare Worker under `wrangler dev`, with the same checks on each:
// every kind of ask (kv, sql, crypto, jwt, sleep, a refused fetch, channels), secrets, errors,
// 404/405, HEAD, the body limit, a streamed reply, a scheduled run, content: and static: files,
// req.cookies, a header sent twice, `later` work, a form POST to a local echo server
// that --fetch-also (GAY_FETCH_ALSO on the Worker) lets the app reach, and uploads
// (a binary body, an `upload: true` route, multipart files, limits.upload-mb),
// the app's own WebAssembly plugins (what a module does right and wrong),
// background jobs (D1 and a queue on the Worker),
// and blobs (every blob ask, blob-reply with ETag, Range and 304; R2 on the Worker).
//
// GAY_SERVER (default target/release/gay-server) runs the native one; the
// Worker needs wrangler (WRANGLER=path, or on PATH) and is skipped without
// it. `gay-server build --target workers` builds the Worker into a temp folder
// (and the wasm module, which needs the wasm32-unknown-unknown target).
import { execFileSync } from 'node:child_process';
import { createHash, createVerify, generateKeyPairSync } from 'node:crypto';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer as httpServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { check, findGayServer, findWrangler, finish, freePort, serve, wranglerDev, wranglerEnv } from '../../../tests/server/harness.mjs';

const here = fileURLToPath(new URL('.', import.meta.url));
const appDir = join(here, 'e2e-app');
const gayServer = findGayServer();

const getJson = async (base, path, init) => {
  const r = await fetch(base + path, init);
  return [r.status, await r.json()];
};

async function checks(base, where) {
  // Read while the other checks send requests, which clear out what a gone client left.
  const long = fetch(base + '/long-stream').then((r) => r.text()).catch((e) => String(e));
  check(`${where}: kv`, await getJson(base, '/kv'), [200, {
    put: { ok: true }, got: { ok: true, value: { n: 1 } }, keys: { ok: true, keys: ['a', 'b'] },
    deleted: { ok: true, deleted: true }, gone: { ok: true, value: null },
  }]);
  // Compiled (nums), and on the interpreter games have (nums-game): one module, the same answers.
  for (const name of ['nums', 'nums-game']) {
    const [status, r] = await getJson(base, `/${name}`);
    const failed = (s, what = '') => typeof s === 'string' && s.startsWith(`error, plugin ${name}: ${what}`);
    check(`${where}: plugin ${name}: numbers and data`, [status, r.numbers, r.data],
      [200, [-3, 9007199254740994, 1 / 3, Math.fround(1 / 3)], ['é', { a: [1, 2.5, null, true] }, []]]);
    check(`${where}: plugin ${name}: what goes wrong is the app's to catch`, [
      failed(r.args, 'wants 2 arguments, got 1'), failed(r.type, 'wants an int, got a '), failed(r.div), failed(r.deep),
      failed(r.fail, 'no such thing'), failed(r.lost, "gave back bytes that aren't an answer"),
    ], [true, true, true, true, true, true]);
    check(`${where}: plugin ${name}: 64 MB at most`, r.grow, [1, -1]);
    check(`${where}: plugin ${name}: a fresh module after a trap`, [failed(r.fresh[0]), failed(r.fresh[1]), r.fresh[2]], [true, true, 1]);
  }
  const { answers, kept } = (await getJson(base, '/plugin-file'))[1];
  const hello = { size: 6, sha256: createHash('sha256').update('héllo').digest('hex') };
  check(`${where}: plugin-file: a file kept, and other answers`, answers.slice(0, 3),
    [{ ok: true, key: 'plug/b.bin', ...hello }, { ok: true, value: 6 }, { ok: true, value: 6 }]);
  check(`${where}: plugin-file: only the good call kept one`, [{ ...kept[0], updated: 0 }, kept[1].missing], [{ ok: true, size: hello.size, type: 'image/png', sha256: hello.sha256, updated: 0 }, true]);
  check(`${where}: plugin-file: what goes wrong`, answers.slice(3).map((a) => [a.ok, a.error]), [
    'plugin nums: gave a file, and plugin-file has no key to keep it under', 'no blob "plug/none"', 'plugin nums: no such thing',
    "plugin nums: gave back bytes that aren't an answer", "plugin nums: a plugin function gave a file's bytes: gay-server's plugin-file keeps those",
    'plugin-file: nums/add takes only numbers, not a file', "plugin-file: nums-game/size is a same-as-game plugin's, and those take no files",
    'plugin-file: no WebAssembly plugin of this app has a function nums/nope',
  ].map((e) => [false, e]));
  check(`${where}: sql batches, one rolled back`, await getJson(base, '/sql'), [200, { added: [1, 1], bad: false, bodies: ['one', 'two'] }]);
  check(`${where}: changes and last-id; one statement per sql`, await getJson(base, '/sql-meta'), [200, {
    insert: [1, true], read: [0, null], update: [1, null], two: false,
  }]);
  check(`${where}: crypto`, await getJson(base, '/crypto'), [200, [
    'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad',
    await hmacHex('key', 'text'),
    true, false, 16,
  ]]);
  check(`${where}: sign and verify a token`, await getJson(base, '/jwt'), [200, { ok: true, account: { id: 'u1', name: 'ann' } }]);
  const slept = await fetch(base + '/sleep');
  check(`${where}: sleep`, [slept.status, await slept.text()], [200, 'slept']);
  // Only a Worker has the binding, which takes app.yaml's one address (wrangler dev sends nothing).
  const mailed = [(await getJson(base, '/mail/ann@example.com'))[1], (await getJson(base, '/mail/bo@example.com'))[1]];
  const worker = where !== 'gay-server';
  check(`${where}: mail`, [mailed[0].ok, mailed[1].ok, worker || mailed[0].error.includes('only a Cloudflare Worker')], [worker, false, true]);
  check(`${where}: a fetch app.yaml doesn't allow`, await getJson(base, '/fetch'), [200, { ok: false, error: 'fetch: evil.example is not in app.yaml fetch' }]);
  const [bs, boom] = await getJson(base, '/boom');
  check(`${where}: an error is a 500 with an id`, [bs, boom.error, typeof boom.id], [500, 'internal error', 'string']);
  check(`${where}: echo`, await getJson(base, '/echo', { method: 'POST', body: '{"a": [1, 2]}', headers: { 'content-type': 'application/json' } }),
    [200, { body: { a: [1, 2] }, ip: true }]);
  check(`${where}: too big a body`, (await getJson(base, '/echo', { method: 'POST', body: 'x'.repeat(2000) }))[0], 413);
  // error-headers: on the server's own errors, not on the app's replies.
  const csp = async (path, init) => { const r = await fetch(base + path, init); await r.arrayBuffer(); return [r.status, r.headers.get('content-security-policy')]; };
  const none = "default-src 'none'";
  check(`${where}: error-headers`, [
    await csp('/boom'), await csp('/boom', { method: 'HEAD' }), await csp('/echo', { method: 'POST', body: 'x'.repeat(2000) }),
    await csp('/files/no/such/file'), await csp('/nope'), await csp('/kv', { method: 'POST' }),
  ], [[500, none], [500, none], [413, none], [404, none], [404, none], [405, none]]);
  // Past every limit, worker.js refuses it itself (gay-server hangs up on the rest of the body).
  if (where === 'Worker') check(`${where}: error-headers on worker.js's own 413`, await csp('/echo', { method: 'POST', body: 'x'.repeat(3 << 20) }), [413, none]);
  check(`${where}: no error-headers on the app's replies`, await csp('/kv'), [200, null]);
  check(`${where}: not found`, await getJson(base, '/nope'), [404, { error: 'no route for GET /nope' }]);
  const wrong = await fetch(base + '/kv', { method: 'POST' });
  check(`${where}: wrong method`, [wrong.status, wrong.headers.get('allow')], [405, 'GET, HEAD']);
  const streamed = await fetch(base + '/stream');
  check(`${where}: a streamed reply`, [streamed.status, streamed.headers.get('content-type'), await streamed.text()], [200, 'text/plain', 'part 1\npart 2\nlast']);
  const ran = await fetch(base + '/__scheduled?cron=*/10+*+*+*+*');
  check(`${where}: a scheduled run`, ran.status, 200);
  // wrangler may answer before waitUntil's work is done.
  let last;
  for (let i = 0; i < 50; i++) {
    last = await getJson(base, '/last-cron');
    if (last[1]) break;
    await new Promise((ok) => setTimeout(ok, 100));
  }
  check(`${where}: scheduled(event) saw its event`, last, [200, { cron: '*/10 * * * *', time: true, id: true }]);
  check(`${where}: channels`, await getJson(base, '/channel'), [200, {
    members: { e2e: [] }, sent: 1, got: [{ channel: 'e2e', data: 'hi' }], who: { ok: true, count: 1, members: [{ n: 1 }] },
  }]);
  check(`${where}: a channel named twice, then a new member`, await getJson(base, '/channel-again'), [200, { ok: true, count: 1, members: [{ n: 2 }] }]);
  // The reply ended the request, which left the channel.
  let chans;
  for (let i = 0; i < 50; i++) {
    chans = await getJson(base, '/channels');
    if (chans[1] && !chans[1].length) break;
    await new Promise((ok) => setTimeout(ok, 100));
  }
  check(`${where}: a channel is gone once its last subscriber's request ends`, chans, [200, []]);
  const head = await fetch(base + '/crypto', { method: 'HEAD' });
  check(`${where}: HEAD`, [head.status, (await head.arrayBuffer()).byteLength], [200, 0]);
  check(`${where}: content files and md/page`, await getJson(base, '/content'), [200, {
    paths: ['content/notes/tea.md', 'content/notes/two.yaml'], meta: { title: 'Tea' }, html: '<h1 id="tea">Tea</h1>\n<p>Green <strong>tea</strong>.</p>\n', none: null,
  }]);
  const css = await fetch(base + '/site.css');
  const etag = css.headers.get('etag');
  check(`${where}: a static file`, [css.status, css.headers.get('content-type')?.split(';')[0], await css.text(), typeof etag], [200, 'text/css', 'body{}\n', 'string']);
  const again = await fetch(base + '/site.css', { headers: { 'if-none-match': etag } });
  check(`${where}: a static file not modified`, again.status, 304);
  const docs = await fetch(base + '/docs/');
  check(`${where}: a folder's index.html`, [docs.status, await docs.text()], [200, '<h1>docs</h1>\n']);
  const bare = await fetch(base + '/docs', { redirect: 'manual' });
  check(`${where}: a folder without its slash`, // gay-server sends a 301, Cloudflare a 307.
    [[301, 307, 308].includes(bare.status), new URL(bare.headers.get('location'), base).pathname], [true, '/docs/']);
  const keepAsking = setInterval(() => fetch(base + '/kv').then((r) => r.text()).catch(() => {}), 1000);
  check(`${where}: a streamed reply longer than two deadlines`, await long, '1 2 3 4 5 6 7 8 9 10 11 end');
  clearInterval(keepAsking);
}

async function seams(base, where, echo) {
  check(`${where}: req.cookies`, await getJson(base, '/cookies', { headers: { cookie: 'sid=abc; theme="dark"; bad name=1' } }), [200, { sid: 'abc', theme: 'dark' }]);
  const two = await fetch(base + '/set-cookies');
  check(`${where}: a header given a list goes out once per item`, [two.status, two.headers.getSetCookie()], [204, ['a=1; Path=/', 'b=2; Path=/; HttpOnly', 'c=3']]);
  const sent = await fetch(base + '/later');
  check(`${where}: a reply with later work`, [sent.status, await sent.text()], [200, 'sent']);
  let seen;
  for (let i = 0; i < 20; i++) {
    seen = await getJson(base, '/later-seen');
    if (seen[1]) break;
    await new Promise((ok) => setTimeout(ok, 100));
  }
  check(`${where}: the later work ran`, seen, [200, { at: true }]);
  check(`${where}: a form POST to a --fetch-also host`, await getJson(base, `/form?to=${encodeURIComponent(echo + '/token')}`), [200, {
    ok: true, body: { method: 'POST', type: 'application/x-www-form-urlencoded', body: 'a=1+2&b=x%26y&n=3' }, error: null,
  }]);
  // `/size/N` answers N bytes: 1 MB at most is read.
  const sized = async (n) => (await getJson(base, `/send?method=put&to=${encodeURIComponent(`${echo}/size/${n}`)}`))[1];
  check(`${where}: a response of 1 MB, and one byte more`, [(await sized(1 << 20)).status, (await sized((1 << 20) + 1)).status], [200, 0]);
  for (const method of ['put', 'patch', 'delete']) {
    const sent = method === 'delete' ? { body: '' } : { type: 'application/json', body: '{"n":1}' };
    check(`${where}: a ${method} by fetch`, await getJson(base, `/send?method=${method}&to=${encodeURIComponent(echo + '/x')}`), [200, {
      status: 200, body: { method: method.toUpperCase(), ...sent }, error: null,
    }]);
  }
  const raw = '{ "b": 1.50,  "a": "caf\u00e9 \\u00e9" }';
  const sign = `sha256=${await hmacHex('hook-secret', raw)}`;
  const signed = (body) => getJson(base, '/signed', { method: 'POST', body, headers: { 'content-type': 'application/json', 'x-signature': sign } });
  check(`${where}: a webhook's signature`, await signed(raw), [200, { good: true, body: { b: 1.5, a: 'caf\u00e9 \u00e9' } }]);
  check(`${where}: another body with that signature`, (await signed('{"b":1.5}'))[1].good, false);
  const { publicKey, privateKey } = generateKeyPairSync('rsa', { modulusLength: 2048 });
  const pem = privateKey.export({ type: 'pkcs1', format: 'pem' }).replaceAll('\n', '\\n');
  const [, jwt] = await getJson(base, '/rs256', { headers: { 'x-key': pem } });
  const [head, claims, sig] = (jwt.token || '..').split('.');
  check(`${where}: sign-jwt with a PEM key`, {
    head: Buffer.from(head, 'base64url').toString(), claims: Buffer.from(claims, 'base64url').toString(),
    good: createVerify('RSA-SHA256').update(`${head}.${claims}`).verify(publicKey, sig, 'base64url'),
  }, { head: '{"alg":"RS256","typ":"JWT"}', claims: '{"iss":"12345","exp":1600}', good: true });
  check(`${where}: a 204 has no body`, await getJson(base, `/send?method=delete&to=${encodeURIComponent(echo + '/gone')}`), [200, { status: 204, body: null, error: null }]);
}

// app.yaml secrets: the values e2e.mjs gives each target.
const secretValues = { E2E_KEY: 'e2e-key-value-1', E2E_TOKEN: 'e2e-token-value-1' };

async function secrets(base, where, echo, output) {
  const [status, got] = await getJson(base, `/secret?k=${secretValues.E2E_KEY}`);
  check(`${where}: a secret signs and compares, and the app holds a handle`, [status, /^gaysecret_E2E_KEY_[0-9a-f]{32}_$/.test(got.handle), got.mac, got.same],
    [200, true, await hmacHex(secretValues.E2E_KEY, 'text'), true]);
  check(`${where}: a handle sent back is no secret`, (await getJson(base, `/secret?k=${got.handle}`))[1].same, false);
  check(`${where}: a fetch sends a secret, and its answer comes back without it`, await getJson(base, `/secret-send?to=${encodeURIComponent(echo)}`), [200, {
    body: { auth: 'Bearer [secret E2E_TOKEN]', url: '/secret/[secret E2E_TOKEN]' }, error: null,
  }]);
  check(`${where}: the echo got the value`, sentSecrets.splice(0), [{ auth: `Bearer ${secretValues.E2E_TOKEN}`, url: `/secret/${secretValues.E2E_TOKEN}` }]);
  await (await fetch(base + '/secret-later')).text();
  let log = '';
  for (let i = 0; i < 50 && !/later fetch/.test(log); i++) {
    await new Promise((ok) => setTimeout(ok, 100));
    log = output();
  }
  check(`${where}: failed later work is logged, with no secret's value`, [/later fetch/.test(log), Object.values(secretValues).some((v) => log.includes(v))], [true, false]);
}

// A hash made on the other target, to check on this one (each checks both formats).
const otherHash = {};

async function pr2(base, where) {
  check(`${where}: kv-add counts in one step`, await getJson(base, '/kv-add'), [200, [1, 3, 2]]);
  const verifier = 'dBjftJeZ4CVP-mJ0EHftaYhDr0JxXvmcExs0GqAlKJGg';
  const { createHash, pbkdf2Sync, randomBytes } = await import('node:crypto');
  check(`${where}: sha256 as base64url (PKCE)`, await getJson(base, `/sha-b64?v=${verifier}`), [200, createHash('sha256').update(verifier).digest('base64url')]);
  const own = where === 'Worker' ? 'pbkdf2-sha256' : 'argon2id';
  check(`${where}: password-hash then check right, wrong, and with no hash`, await getJson(base, '/password'), [200, {
    prefix: own,
    checks: [{ ok: true, match: true, rehash: false }, { ok: true, match: false, rehash: false }, { ok: true, match: false, rehash: false }],
  }]);
  const post = (body) => getJson(base, '/password-check', { method: 'POST', body: JSON.stringify(body), headers: { 'content-type': 'application/json' } });
  check(`${where}: a hash that isn't one`, (await post({ password: 'x', hash: '$md5$abc' }))[1].ok, false);
  // A PBKDF2 hash as the Worker makes them, made here; the argon2id one is gay-server's.
  const salt = randomBytes(16);
  const b64 = (b) => b.toString('base64').replace(/=+$/, '');
  otherHash['pbkdf2-sha256'] ??= ['', 'pbkdf2-sha256', 'i=1000', b64(salt), b64(pbkdf2Sync('correct horse', salt, 1000, 32, 'sha256'))].join('$');
  const [, made] = await getJson(base, '/password-hash');
  if (own === 'argon2id') otherHash.argon2id = made.hash;
  for (const [fmt, hash] of Object.entries(otherHash)) {
    if (fmt === own) continue;
    check(`${where}: checks a ${fmt} hash, and asks to rehash it`, await post({ password: 'correct horse', hash }), [200, { ok: true, match: true, rehash: true }]);
  }
}

async function uploads(base, where) {
  const sha = (b) => createHash('sha256').update(b).digest('hex');
  const png = new Uint8Array(3000).map((_, i) => (i * 7) & 255);
  check(`${where}: a binary body past body-kb is an upload`, await getJson(base, '/upload', { method: 'POST', body: png, headers: { 'content-type': 'image/png' } }), [200, {
    body: null, upload: { size: 3000, type: 'image/png', sha256: sha(png), handle: 'upload-0' }, files: null,
  }]);
  const json = '{"a": 1}';
  check(`${where}: JSON on an upload: true route is an upload`, (await getJson(base, '/upload-any', { method: 'PUT', body: json, headers: { 'content-type': 'application/json' } }))[1].upload,
    { size: json.length, type: 'application/json', sha256: sha(json), handle: 'upload-0' });
  const form = new FormData();
  form.append('title', 'a cat');
  form.append('pic', new Blob([png], { type: 'image/png' }), 'cat.png');
  check(`${where}: a form's fields and files`, await getJson(base, '/upload', { method: 'POST', body: form }), [200, {
    body: { title: 'a cat' }, upload: null,
    files: [{ size: 3000, type: 'image/png', sha256: sha(png), handle: 'upload-0', name: 'pic', filename: 'cat.png' }],
  }]);
  const big = new Uint8Array((1 << 20) + 10);
  check(`${where}: an upload past upload-mb`, (await getJson(base, '/upload', { method: 'POST', body: big, headers: { 'content-type': 'application/octet-stream' } }))[0], 413);
  check(`${where}: text past body-kb on an upload: true route is fine`, (await getJson(base, '/upload-any', { method: 'PUT', body: 'x'.repeat(2000), headers: { 'content-type': 'text/plain' } }))[1].upload.size, 2000);
  check(`${where}: a broken form`, (await getJson(base, '/upload', { method: 'POST', body: '--zz\r\nnope', headers: { 'content-type': 'multipart/form-data; boundary=zz' } }))[0], 400);
}

async function blobs(base, where) {
  const sha = (b) => createHash('sha256').update(b).digest('hex');
  const b64 = (b) => Buffer.from(b).toString('base64');
  const png = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 13, 10, 26, 10, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52]);
  const send = async (method, path, body, type) => (await getJson(base, path, { method, body, headers: type ? { 'content-type': type } : {} }))[1];
  check(`${where}: blob put`, await send('PUT', '/files/pics/cat.png', png, 'image/png'), { ok: true, key: 'pics/cat.png', size: 16, sha256: sha(png) });
  let r = await fetch(base + '/files/pics/cat.png');
  const etag = `"${sha(png)}"`;
  check(`${where}: blob-reply`, [r.status, r.headers.get('etag'), r.headers.get('content-type'), r.headers.get('cache-control'), [...new Uint8Array(await r.arrayBuffer())]],
    [200, etag, 'image/png', 'max-age=60', [...png]]);
  r = await fetch(base + '/files/pics/cat.png', { headers: { 'if-none-match': etag } });
  check(`${where}: blob-reply 304`, r.status, 304);
  r = await fetch(base + '/files/pics/cat.png', { headers: { range: 'bytes=2-5' } });
  check(`${where}: blob-reply range`, [r.status, r.headers.get('content-range'), [...new Uint8Array(await r.arrayBuffer())]], [206, 'bytes 2-5/16', [...png.subarray(2, 6)]]);
  r = await fetch(base + '/files/pics/cat.png', { headers: { range: 'bytes=99-' } });
  check(`${where}: blob-reply 416`, [r.status, r.headers.get('content-range')], [416, 'bytes */16']);
  // The app's own tag and type, and a file stored compressed: sent once, not compressed again.
  const zlib = await import('node:zlib');
  const js = Buffer.from('console.log(1);'.repeat(200));
  for (const [enc, packed] of [['br', zlib.brotliCompressSync(js)], ['gzip', zlib.gzipSync(js)]]) {
    await send('PUT', `/files/app.js.${enc}`, packed, 'application/octet-stream');
    r = await fetch(`${base}/blob-own/app.js.${enc}?enc=${enc}`, { headers: { 'accept-encoding': enc } });
    check(`${where}: a ${enc} file`, [r.status, r.headers.get('etag'), r.headers.get('content-type'), r.headers.get('content-encoding'), r.headers.get('x-br'), await r.text()],
      [200, '"v1"', 'text/javascript', enc, String(enc === 'br'), js.toString()]);
  }
  r = await fetch(`${base}/blob-own/app.js.br`, { headers: { 'if-none-match': '"v1"' } });
  check(`${where}: a 304 by the app's own tag`, r.status, 304);
  check(`${where}: blob-reply missing`, (await fetch(base + '/files/none')).status, 404);
  check(`${where}: blob head`, (await getJson(base, '/blob-head/pics/cat.png'))[1], { ok: true, size: 16, type: 'image/png', sha256: sha(png) });
  check(`${where}: blob hash`, (await getJson(base, '/blob-hash/pics/cat.png'))[1], { ok: true, sha256: sha(png), size: 16 });
  check(`${where}: blob hash missing`, (await getJson(base, '/blob-hash/none'))[1].missing, true);
  const up = (await getJson(base, '/upload-url'))[1];
  check(`${where}: upload-url`, [up.ok, up.headers, /^https:\/\/s3\.example\.com\/b\/a\/b\.bin\?X-Amz-Algorithm=.*&X-Amz-Signature=[0-9a-f]{64}$/.test(up.url)],
    [true, { 'content-type': 'application/octet-stream', 'if-none-match': '*' }, true]);
  check(`${where}: blob head missing`, (await getJson(base, '/blob-head/none'))[1].missing, true);
  check(`${where}: blob read`, (await getJson(base, '/blob-read/pics/cat.png'))[1], { ok: true, bytes: b64(png.subarray(2, 6)), start: 2, end: 6, size: 16 });
  for (const k of ['list/c', 'list/a', 'list/b']) await send('PUT', `/files/${k}`, k, 'application/octet-stream');
  check(`${where}: blob list`, (await getJson(base, '/blob-list?prefix=list/'))[1], { ok: true, keys: ['list/a', 'list/b'], next: 'list/b' });
  check(`${where}: blob list after`, (await getJson(base, '/blob-list?prefix=list/&after=list/b'))[1], { ok: true, keys: ['list/c'], next: null });
  const raw = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0, 0xff]);
  await send('POST', '/blob-bytes', JSON.stringify({ b64: raw.toString('base64') }), 'application/json');
  check(`${where}: bytes from base64`, (await getJson(base, '/blob-hash/pics/b64.png'))[1], { ok: true, sha256: createHash('sha256').update(raw).digest('hex'), size: raw.length });
  await send('DELETE', '/files/pics/b64.png');
  await send('POST', '/blob-note', 'héllo', 'text/plain');
  check(`${where}: blob text`, (await getJson(base, '/blob-text/notes/a.md'))[1], { ok: true, text: 'héllo' });
  check(`${where}: blob text of a picture`, /not UTF-8/.test((await getJson(base, '/blob-text/pics/cat.png'))[1].error), true);
  check(`${where}: upload read`, await send('POST', '/blob-peek', png, 'application/octet-stream'), { ok: true, bytes: b64(png.subarray(0, 4)), start: 0, end: 4, size: 16 });
  check(`${where}: blob delete`, [await send('DELETE', '/files/pics/cat.png'), await send('DELETE', '/files/pics/cat.png')], [{ ok: true, deleted: true }, { ok: true, deleted: false }]);
  check(`${where}: gone`, (await fetch(base + '/files/pics/cat.png')).status, 404);
}

/** The JSON log (gay-server run --log json, GAY_LOG = "json"): a request's
 * one line with its log and asks. wrangler dev prints the logged object as
 * Node does, so both are compared without quotes and spaces. */
async function logs(base, where, output) {
  await fetch(base + '/logged?who=ann');
  await fetch(base + '/boom');
  const flat = () => output().replace(/[\s"']/g, '');
  const line = /time:\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z,id:[^,]+,method:GET,path:\/logged,status:200,ms:[\d.]+,asks:1,bytes:6,log:\[helloann\]/;
  const boom = /path:\/boom,status:500,ms:[\d.]+,asks:0,bytes:\d+,log:\[error:[^\]]*boom/;
  for (let i = 0; i < 20 && !(line.test(flat()) && boom.test(flat())); i++) await new Promise((ok) => setTimeout(ok, 100));
  check(`${where}: JSON log line`, line.test(flat()), true);
  check(`${where}: JSON log line of an error`, boom.test(flat()), true);
}

/** Background jobs. `tick()` does what happens on its own after a while. */
async function jobs(base, where, tick) {
  const add = async (path) => (await getJson(base, `/job-add/${path}`))[1];
  /** The job once its state is `state`, or as it is after a minute. wrangler dev
   * hands out one message at a time, so a job waits for a cancelled one before it
   * to stop, which takes up to 20 s (worker.js BEAT_MS). */
  const until = async (id, state) => {
    let j;
    for (const t0 = Date.now(); Date.now() - t0 < 60_000;) {
      [, j] = await getJson(base, `/job/${id}`);
      if (j.state === state) break;
      await new Promise((ok) => setTimeout(ok, 100));
    }
    return j;
  };
  const seen = async (n) => {
    let l;
    for (let i = 0; i < 200; i++) {
      [, l] = await getJson(base, '/seen');
      if (l.length >= n) break;
      await new Promise((ok) => setTimeout(ok, 100));
    }
    return l;
  };
  const a = await add('work/hi');
  check(`${where}: a job is added`, [a.ok, a.new, a.id?.length], [true, true, 32]);
  const w = await until(a.id, 'done');
  check(`${where}: a job runs, and its done: function gets the result`, [w.state, w.result], ['done', ['hi', 1, 'running', 0.5, 'half', 'ok']]);
  check(`${where}: its statements and the job it adds go in with its end`, await seen(2), ['hi', 'after hi']);
  const f = await until((await add('flaky/x')).id, 'done');
  check(`${where}: a job that fails is tried again`, [f.state, f.result, f.tries], ['done', 2, 1]);
  const b = await until((await add('bad/x')).id, 'failed');
  check(`${where}: a statement that fails is a failed try`, [b.state, /no such table: nope/.test(b.error)], ['failed', true]);
  const o = await until((await add('owes/x')).id, 'failed');
  // (The D1 under wrangler dev says no more than "internal error" of this.)
  check(`${where}: a transaction that fails at its end is a failed try`, [o.state, o.error.startsWith("job-done's statements: ")], ['failed', true]);
  check(`${where}: jobs in a sql-batch`, (await getJson(base, '/job-batch'))[1], [true, true, false]);
  check(`${where}: and nothing of a batch that failed`, await seen(4), ['hi', 'after hi', 'batch', 'after batch']);
  // (Its own message never came, so only cancelling can start its done: function.)
  await getJson(base, '/job-left/off/waiting/none');
  await getJson(base, '/job-cancel/off');
  check(`${where}: a cancelled job's done: function starts at once`, (await until('off', 'cancelled')).state, 'cancelled');
  const one = await add('slow/x?key=k');
  const two = await add('slow/x?key=k');
  check(`${where}: one job for a key`, [one.new, two.new, two.id === one.id], [true, false, true]);
  await until(one.id, 'running');
  check(`${where}: a running job called off`, (await getJson(base, `/job-cancel/${one.id}`))[1], { ok: true, cancelled: true });
  check(`${where}: is cancelled`, [(await until(one.id, 'cancelled')).state, (await getJson(base, `/job-cancel/${one.id}`))[1].cancelled], ['cancelled', false]);
  check(`${where}: no such job`, (await getJson(base, '/job/nope'))[1].missing, true);
  // What something that went away leaves: a job nobody was told of, and one it was running.
  await getJson(base, '/job-left/quiet/waiting/none');
  await tick();
  check(`${where}: a job nobody was told of runs`, (await until('quiet', 'done')).result, 2);
  await getJson(base, '/job-left/gone/running/1');
  await tick();
  const g = await until('gone', 'done');
  check(`${where}: a run that went away is a failed try`, [g.state, g.result, g.tries], ['done', 2, 1]);
}

async function hmacHex(key, text) {
  const { createHmac } = await import('node:crypto');
  return createHmac('sha256', key).update(text).digest('hex');
}

const state = mkdtempSync(join(tmpdir(), 'gay-server-e2e-'));
// What a form POST sent, answered as JSON (an OAuth token endpoint's place).
const sentSecrets = [];
const echoServer = httpServer((req, res) => {
  let body = '';
  req.on('data', (d) => { body += d; });
  req.on('end', () => {
    if (req.url.startsWith('/size/')) return res.end(JSON.stringify('x'.repeat(Number(req.url.slice(6)) - 2)));
    if (req.url === '/gone') return res.writeHead(204).end();
    res.setHeader('content-type', 'application/json');
    if (req.url.startsWith('/secret/')) sentSecrets.push({ auth: req.headers.authorization, url: req.url });
    if (req.url.startsWith('/secret/')) return res.end(JSON.stringify({ auth: req.headers.authorization, url: req.url }));
    res.end(JSON.stringify({ method: req.method, type: req.headers['content-type'], body }));
  });
});
await new Promise((ok) => echoServer.listen(0, '127.0.0.1', ok));
const echoHost = `127.0.0.1:${echoServer.address().port}`;
const echo = `http://${echoHost}`;
try {
  const port = await freePort();
  await serve('gay-server', gayServer, ['run', appDir, '--port', String(port), '--db', join(state, 'e2e.sqlite'), '--test-scheduled', '--log', 'json', '--fetch-also', echoHost],
    { base: `http://127.0.0.1:${port}`, env: { ...process.env, ...secretValues } }, async (b, output) => {
      await checks(b, 'gay-server');
      await jobs(b, 'gay-server', () => {});
      await seams(b, 'gay-server', echo);
      await pr2(b, 'gay-server');
      await uploads(b, 'gay-server');
      await blobs(b, 'gay-server');
      await secrets(b, 'gay-server', echo, output);
      await logs(b, 'gay-server', output);
    });

  const wrangler = findWrangler();
  if (wrangler) {
    const dist = join(state, 'dist');
    execFileSync(gayServer, ['build', appDir, '--target', 'workers', '--out', dist], { stdio: 'inherit' });
    const quiet = wranglerEnv();
    // Files put in the bucket by something else, as with an upload-url: R2
    // keeps no sha256 for them. Larger than one read, and empty.
    const direct = { 'direct.bin': Buffer.alloc(3 << 20, 'gay'), 'empty.bin': Buffer.alloc(0) };
    const bucket = /bucket_name = "([^"]+)"/.exec(readFileSync(join(dist, 'wrangler.toml'), 'utf8'))[1];
    for (const [name, bytes] of Object.entries(direct)) {
      writeFileSync(join(state, name), bytes);
      execFileSync(wrangler, ['r2', 'object', 'put', `${bucket}/${name}`, '--file', join(state, name), '--local', '--persist-to', join(state, 'wrangler')], { cwd: dist, env: quiet, stdio: 'ignore' });
    }
    // wrangler dev's secrets, as `wrangler secret put` sets a deployed Worker's.
    writeFileSync(join(dist, '.dev.vars'), Object.entries(secretValues).map(([k, v]) => `${k}="${v}"\n`).join(''));
    const wport = await freePort();
    const args = wranglerDev(wport, join(state, 'wrangler'), '--test-scheduled',
      '--var', `GAY_FETCH_ALSO:${echoHost}`, '--var', 'GAY_LOG:json');
    await serve('Worker (wrangler dev)', wrangler, args,
      { cwd: dist, base: `http://127.0.0.1:${wport}`, env: quiet },
      async (b, output) => {
        await checks(b, 'Worker');
        await jobs(b, 'Worker', () => fetch(`${b}/__scheduled?cron=*+*+*+*+*`));
        await seams(b, 'Worker', echo);
        await pr2(b, 'Worker');
        await uploads(b, 'Worker');
        await blobs(b, 'Worker');
        await secrets(b, 'Worker', echo, output);
        for (const [name, bytes] of Object.entries(direct)) {
          check(`Worker: blob hash of ${name}, put in the bucket directly`, (await getJson(b, `/blob-hash/${name}`))[1], { ok: true, sha256: createHash('sha256').update(bytes).digest('hex'), size: bytes.length });
        }
        await logs(b, 'Worker', output);
      });
  }
} finally {
  echoServer.close();
  rmSync(state, { recursive: true, force: true });
}
finish();
