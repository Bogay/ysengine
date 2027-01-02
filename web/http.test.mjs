// node web/http.test.mjs: what web/http.js still does itself, sending
// requests with fetch and keeping their answers for the next input. The
// checks and answers are crates/gay-http/src/lib.rs's (tested there, and by the sandbox
// property tests); here they come from the engine's module, so this is
// skipped when web/engine/pkg is not built (scripts/build-web.sh).
import { isDeepStrictEqual } from 'node:util';
import { readFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { pageFolder, send, Http, uploadBody } from './http.js';
import { skip } from './test-skip.mjs';

let failed = 0;
// As JSON, in any key order.
const plain = (v) => JSON.parse(JSON.stringify(v) ?? 'null');
const check = (what, got, want) => {
  if (isDeepStrictEqual(plain(got), plain(want))) return;
  failed++;
  console.log(`FAIL ${what}\n  got  ${JSON.stringify(got)}\n  want ${JSON.stringify(want)}`);
};
const has = (what, got, part) => {
  if (typeof got === 'string' && got.includes(part)) return;
  failed++;
  console.log(`FAIL ${what}\n  got  ${JSON.stringify(got)}\n  want something with ${JSON.stringify(part)}`);
};

// Uploads (crates/gay-http/src/lib.rs upload_json): the picked File as the body, or FormData.
{
  const files = { 'file-1-a': new File([new Uint8Array([7, 8])], 'cat.png', { type: 'image/png' }), 'file-2-b': new File(['hi'], 'notes') };
  const find = (h) => files[h];
  const raw = uploadBody({ file: 'file-1-a', type: null }, 1 << 20, find);
  check('raw upload', [raw.body === files['file-1-a'], raw.type], [true, 'image/png']);
  check('raw upload, its type', uploadBody({ file: 'file-2-b', type: 'text/plain' }, 1 << 20, find).type, 'text/plain');
  check('raw upload, no type', uploadBody({ file: 'file-2-b', type: null }, 1 << 20, find).type, 'application/octet-stream');
  has('unknown handle', uploadBody({ file: 'file-9-z' }, 1 << 20, find).error, 'no picked file "file-9-z"');
  has('too large', uploadBody({ file: 'file-1-a' }, 1, find).error, 'more than');
  const multi = uploadBody({ multipart: [['title', { text: 'a cat' }], ['photo', { file: 'file-1-a', name: null, type: null }], ['doc', { file: 'file-2-b', name: 'n.md', type: 'text/markdown' }]] }, 1 << 20, find);
  check('multipart has no type of its own', multi.type, undefined);
  const parts = [...multi.body.entries()].map(([k, v]) => [k, typeof v === 'string' ? v : [v.name, v.type, v.size]]);
  check('multipart fields', parts, [['title', 'a cat'], ['photo', ['cat.png', 'image/png', 2]], ['doc', ['n.md', 'text/markdown', 2]]]);
  has('multipart, unknown handle', uploadBody({ multipart: [['x', { file: 'nope' }]] }, 1 << 20, find).error, 'no picked file');
}

const pkg = new URL('engine/pkg/', import.meta.url);
if (!existsSync(new URL('gay_engine_web_bg.wasm', pkg))) {
  skip('web-pkg', 'web/engine/pkg is not built (scripts/build-web.sh)');
  process.exit(0);
}
const m = await import(new URL('gay_engine_web.js', pkg).href);
await m.default({ module_or_path: await readFile(new URL('gay_engine_web_bg.wasm', pkg)) });

// The module's side, as the page sees it.
const checked = (e, hosts) => JSON.parse(m.httpCheck(JSON.stringify(e), JSON.stringify(hosts)));
// Where a path as the url reads its file: the document's base; one without an http address has no such folder.
const folderAt = (baseURI) => {
  globalThis.document = { baseURI };
  try { return pageFolder() ?? null; } finally { delete globalThis.document; }
};
check('the page\'s folder', [pageFolder() ?? null, ...['https://h.dev/fair/play.html?server.x=/a/b#pong', 'about:srcdoc', 'blob:https://h.dev/1-2', 'file:///home/a/play.html'].map(folderAt)],
  [null, 'https://h.dev/fair/', null, null, null]);
check('post request', checked({ http: 'POST', id: 'send', url: 'https://h.dev/s', body: { score: 3, name: 'ann' }, headers: { Authorization: 'Bearer x' }, timeout: 2 }, ['h.dev']),
  { request: { beside: false, body: '{"score":3,"name":"ann"}', form: false, headers: [['Authorization', 'Bearer x']], id: 'send', image: null, method: 'POST', pack: null, secrets: [], timeout: 2, upload: null, url: 'https://h.dev/s' } });
// A "form" post (#682): urlencoded fields, sent with that content type.
const form = checked({ http: 'post', id: 'f', url: 'https://h.dev/t', form: { code: 'a b&c', n: 2 } }, ['h.dev']).request;
check('form request', [form.form, form.body], [true, 'code=a+b%26c&n=2']);
check('refused', checked({ http: 'get', id: 7, url: 'https://x.dev/' }, ['h.dev']),
  { answer: { error: 'http: x.dev is not in config() http: hosts', ok: false, status: 0 }, id: '7' });
check('config hosts', JSON.parse(m.httpHosts(JSON.stringify(['a.dev', ' b.dev:80 ', 3]))).hosts, ['a.dev', 'b.dev:80']);

// The download machine (crates/gay-http/src/download.rs), the rows of its
// case table there, through the module: what the page gets is the desktop's.
{
  const SMALL = JSON.stringify({ response: 8, image: 16, pack: 32, game_pack: 64 });
  const run = (req, status, length, body) => {
    const d = new m.HttpDownload(JSON.stringify({ timeout: 10, image: null, pack: null, ...req }), SMALL);
    if (d.head(status, length)) d.chunk(new TextEncoder().encode(body));
    const done = d.finish();
    d.free();
    return done.answer !== undefined ? JSON.parse(done.answer) : { status: done.status, image: done.image, pack: done.pack, bytes: [...done.bytes] };
  };
  const more = 'http: reading the response: more than';
  check('download text', run({}, 200, undefined, '{"a":1}'), { body: { a: 1 }, ok: true, status: 200 });
  check('download error status', run({}, 404, undefined, 'gone'), { body: null, ok: false, status: 404, text: 'gone' });
  has('download text limit', run({}, 200, undefined, '123456789').error, `${more} 8 bytes`);
  has('download length header', run({}, 200, 9, '').error, `${more} 8 bytes`);
  check('download image', run({ image: 'tile' }, 200, undefined, 'abc'), { status: 200, image: 'tile', bytes: [97, 98, 99] });
  has('download image error body', run({ image: 'tile' }, 500, undefined, '0123456789').error, `${more} 8 bytes`);
  check('download pack', run({ pack: { name: 'farm', hash: 'h', game: false } }, 200, 3, 'abc'), { status: 200, pack: { name: 'farm', hash: 'h' }, bytes: [97, 98, 99] });
  has('download game pack limit', run({ pack: { name: 'farm', hash: null, game: true } }, 200, 65, '').error, `${more} 64 bytes`);
  const d = new m.HttpDownload(JSON.stringify({ timeout: 2.5, image: null, pack: null }));
  d.head(200, undefined);
  d.fail(true, '');
  check('download timeout', JSON.parse(d.finish().answer).error, 'http: timed out after 2.5 s');
  const g = new m.HttpDownload(JSON.stringify({ timeout: 1, image: null, pack: { name: 'g', hash: null, game: true } }));
  g.head(200, (64 << 20) + 1);
  has('the browser keeps game packages to 64 MiB', JSON.parse(g.finish().answer).error, `${more} ${64 << 20} bytes`);
}

// A fake fetch: what was asked, and a canned response.
const asked = [];
const fakeFetch = (reply) => async (url, init) => {
  asked.push({ url, ...init, signal: undefined });
  if (reply instanceof Error) throw reply;
  return { status: reply.status, headers: new Map(), text: async () => reply.text };
};
const put = checked({ http: 'put', id: 'p', url: 'https://h.dev/a', body: { a: 1 } }, ['h.dev']).request;
await send(m, put, fakeFetch({ status: 200, text: '' }));
const { method, body } = asked.pop();
check('put request', [method, body], ['PUT', '{"a":1}']);
const sent = await send(m, { id: 's', method: 'POST', url: 'https://h.dev/s', body: '{"score":7}', headers: [['X-Key', 'k']], timeout: 1 },
  fakeFetch({ status: 201, text: '{"rank":3}' }));
check('send answer', sent, { body: { rank: 3 }, ok: true, status: 201 });
check('send request', asked[0], { url: 'https://h.dev/s', method: 'POST',
  headers: { accept: 'application/json', 'X-Key': 'k', 'content-type': 'application/json' }, body: '{"score":7}',
  credentials: 'omit', redirect: 'error', cache: 'no-store' });
// The page's own cookies go only with a file beside it.
await send(m, { id: 'b', method: 'GET', url: 'https://h.dev/fair/a.json', beside: true, headers: [], timeout: 1 }, fakeFetch({ status: 200, text: '1' }));
check('a file beside the page', [asked.at(-1).credentials, asked.at(-1).redirect], ['same-origin', 'error']);
await send(m, { ...form, timeout: 1 }, fakeFetch({ status: 200, text: '1' }));
check('form content type', [asked.at(-1).headers['content-type'], asked.at(-1).body], ['application/x-www-form-urlencoded', 'code=a+b%26c&n=2']);
has('send refused', (await send(m, { id: 'x', method: 'GET', url: 'https://h.dev/', headers: [], timeout: 1 }, fakeFetch(new TypeError('Failed to fetch')))).error, 'CORS');

// "as" "image": the bytes go to the renderer's addImage, which answers.
check('image request', checked({ http: 'get', id: 't', url: 'https://h.dev/t.png', as: 'image', name: 'tile' }, ['h.dev']).request.image, 'tile');
has('image needs a name', checked({ http: 'get', id: 't', url: 'https://h.dev/t.png', as: 'image' }, ['h.dev']).answer.error, 'name');
const png = new Uint8Array([137, 80, 78, 71]);
const pics = [];
const imageFetch = async (url, init) => {
  asked.push({ url, ...init, signal: undefined });
  return { status: 200, headers: new Map(), arrayBuffer: async () => png.buffer };
};
const pic = await send(m, { id: 't', method: 'GET', url: 'https://h.dev/t.png', headers: [], timeout: 1, image: 'tile' }, imageFetch,
  (status, name, bytes) => { pics.push([status, name, Array.from(bytes)]); return JSON.stringify({ ok: true, status, image: name, size: [1, 1] }); });
check('image answer', pic, { ok: true, status: 200, image: 'tile', size: [1, 1] });
check('image bytes to the renderer', pics, [[200, 'tile', [137, 80, 78, 71]]]);
check('image accept header', asked.at(-1).headers.accept, 'image/png,image/jpeg');
has('no renderer, no image', (await send(m, { id: 't', method: 'GET', url: 'https://h.dev/t.png', headers: [], timeout: 1, image: 'tile' }, imageFetch)).error, 'no renderer');

// "as" "pack": the bytes go to the page's pack handler; the engine checks
// them (httpPack, crates/gay-core/src/pack_check.rs) and hands back the files to serve.
check('pack request', checked({ http: 'get', id: 'c', url: 'https://h.dev/c.gay', as: 'pack', name: 'note' }, ['h.dev']).request.pack, { from: null, game: false, hash: null, name: 'note' });
check('game pack request', checked({ http: 'get', id: 'g', url: 'https://h.dev/g.gay', as: 'pack', name: 'farm', game: true }, ['h.dev']).request.pack, { from: null, game: true, hash: null, name: 'farm' });
check('game pack request, from a kept copy', checked({ http: 'get', id: 'g', url: 'https://h.dev/g.gay', as: 'pack', name: 'farm', game: true, hash: 'sha256-b', from: 'sha256-a' }, ['h.dev']).request.pack, { from: 'sha256-a', game: true, hash: 'sha256-b', name: 'farm' });
has('from without game', checked({ http: 'get', id: 'g', url: 'https://h.dev/g.gay', as: 'pack', name: 'farm', from: 'sha256-a' }, ['h.dev']).answer.error, '"from" is for "game" true');
has('from without hash', checked({ http: 'get', id: 'g', url: 'https://h.dev/g.gay', as: 'pack', name: 'farm', game: true, from: 'sha256-a' }, ['h.dev']).answer.error, '"from" needs the new package\'s "hash"');
const gay = new Uint8Array(await readFile(new URL('../examples/server/cart-shelf/test/note.gay', import.meta.url)));
const packs = [];
const packFetch = async (url, init) => {
  asked.push({ url, ...init, signal: undefined });
  return { status: 200, headers: new Map(), arrayBuffer: async () => gay.buffer.slice(gay.byteOffset, gay.byteOffset + gay.length) };
};
const cart = await send(m, { id: 'c', method: 'GET', url: 'https://h.dev/c.gay', headers: [], timeout: 1, pack: { name: 'note', hash: null } }, packFetch, null,
  async (status, name, hash, bytes) => {
    const out = m.httpPack(status, name, hash, bytes);
    packs.push(out.files.map(([p]) => p));
    return out.answer;
  });
check('pack answer', [cart.ok, cart.pack, typeof cart.hash], [true, 'note', 'string']);
check('pack files', packs[0].some((p) => p.startsWith('assets/')), true);
check('pack accept header', asked.at(-1).headers.accept, 'application/zip,application/octet-stream');
const pinned = JSON.parse(m.httpPack(200, 'note', 'sha256-nope', gay).answer);
has('pinned hash', pinned.error, 'its hash is');
const junk = m.httpPack(200, 'note', undefined, new Uint8Array([1, 2, 3]));
has('not a .gay', JSON.parse(junk.answer).error, 'not a .gay');
check('no files when it fails', junk.files.length, 0);
check('an error status', JSON.parse(m.httpPack(404, 'note', undefined, new TextEncoder().encode('gone')).answer).ok, false);
has('no pack handler', (await send(m, { id: 'c', method: 'GET', url: 'https://h.dev/c.gay', headers: [], timeout: 1, pack: { name: 'note', hash: null } }, packFetch)).error, 'no packs');

// The game's requests: a refused one answers in the next input, a sent one
// in the first input after its response, and a restart forgets them.
const logged = [];
const h = new Http(fakeFetch({ status: 200, text: '[1,2]' }), async () => m);
const p = h.request({ http: 'get', id: 'top', url: 'https://h.dev/top' }, ['h.dev', 'https://bad/'], (l) => logged.push(l));
await h.request({ http: 'get', id: 'bad', url: 'https://x.dev/' }, ['h.dev', 'https://bad/'], (l) => logged.push(l));
const first = {};
h.answer(first);
check('refused at once', Object.keys(first.http), ['bad']);
check('logged: the config once, the refusal', logged.length, 2);
await p;
check('answer waits', h.waiting(), true);
const later = {};
h.answer(later);
check('answered later', later.http, { top: { body: [1, 2], ok: true, status: 200 } });
check('answered once', h.waiting(), false);
const p2 = h.request({ http: 'get', id: 'old', url: 'https://h.dev/' }, ['h.dev']);
h.reset();
await p2;
check('a restart forgets', h.waiting(), false);
const off = new Http(fakeFetch({ status: 200, text: '1' }), async () => m);
await off.request({ http: 'get', id: 'x', url: 'https://h.dev/' }, undefined);
const none = {};
off.answer(none);
has('off without config http', none.http.x.error, 'requests are off');

// Secrets (#493): a header naming one gets the stored value only as the
// request goes out; a missing one answers at once.
const keyHeaders = [];
const keyed = new Http(async (url, init) => { keyHeaders.push(init.headers); return { status: 200, headers: new Map(), text: async () => '{}' }; }, async () => m);
const stored = { api: 'k1' };
await keyed.request({ http: 'get', id: 'k', url: 'https://h.dev/', headers: { 'X-Key': { secret: 'api' } } }, ['h.dev'], () => {}, () => stored);
await keyed.request({ http: 'get', id: 'gone', url: 'https://h.dev/', headers: { 'X-Key': { secret: 'nope' } } }, ['h.dev'], () => {}, () => stored);
check('the secret went in the header', keyHeaders.map((h) => h['X-Key']), ['k1']);
const keyedIn = {};
keyed.answer(keyedIn);
check('sent with a secret', keyedIn.http.k.ok, true);
has('no such secret', keyedIn.http.gone.error, 'no secret named "nope"');
check('secret set', JSON.parse(m.secretSet('{"secret":"set","name":"api","value":"k2"}')), { most: 64, name: 'api', value: 'k2' });
check('secret make', JSON.parse(m.secretSet('{"secret":"make","name":"api"}')), { hosts: [], make: true, most: 64, name: 'api' });
check('secret for hosts', JSON.parse(m.secretSet('{"secret":"set","name":"api","value":"k","hosts":["a.dev"]}')), { most: 64, name: 'api', value: { hosts: ['a.dev'], value: 'k' } });
has('secret set checks', JSON.parse(m.secretSet('{"secret":"set","name":"a b","value":"x"}')).error, 'name');

// The store opens asynchronously (web/secrets.js), and may be locked.
await keyed.request({ http: 'get', id: 'later', url: 'https://h.dev/', headers: { 'X-Key': { secret: 'api' } } }, ['h.dev'], () => {}, async () => stored);
await keyed.request({ http: 'get', id: 'shut', url: 'https://h.dev/', headers: { 'X-Key': { secret: 'api' } } }, ['h.dev'], () => {}, async () => { throw new Error("their key can't be read"); });
check('an async store fills the header', keyHeaders.map((h) => h['X-Key']), ['k1', 'k1']);
const lockedIn = {};
keyed.answer(lockedIn);
check('sent once the store opened', lockedIn.http.later.ok, true);
has('a locked store answers', lockedIn.http.shut.error, "http: secrets are locked: their key can't be read");

if (failed) {
  console.log(`${failed} failed`);
  process.exit(1);
}
console.log('http tests passed');
