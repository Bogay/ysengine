// node web/http.test.mjs: http effects in the browser (web/http.js), the
// same checks and answers as src/http.rs's tests on the desktop.
import { checkRequest, hostAllowed, answerOf, httpList, send, Http, MAX_REQUEST } from './http.js';

let failed = 0;
const check = (what, got, want) => {
  if (JSON.stringify(got) === JSON.stringify(want)) return;
  failed++;
  console.log(`FAIL ${what}\n  got  ${JSON.stringify(got)}\n  want ${JSON.stringify(want)}`);
};
const has = (what, got, part) => {
  if (typeof got === 'string' && got.includes(part)) return;
  failed++;
  console.log(`FAIL ${what}\n  got  ${JSON.stringify(got)}\n  want something with ${JSON.stringify(part)}`);
};

const allowed = (u, list) => hostAllowed(list, new URL(u));
check('host', allowed('https://api.example.com/top', ['api.example.com']), true);
check('host any port, any case', allowed('https://API.Example.com:8443/top', ['api.example.com']), true);
check('host:port', allowed('http://localhost:8787/x', ['localhost:8787']), true);
check('wrong port', allowed('http://localhost:8788/x', ['localhost:8787']), false);
check('wildcard', allowed('https://eu.scores.dev/x', ['*.scores.dev']), true);
check('wildcard not apex', allowed('https://scores.dev/x', ['*.scores.dev']), false);
check('empty wildcard', allowed('https://evil.com./', ['*.']), false);
check('default port', allowed('https://example.com/', ['example.com:443']), true);
check('default port, other scheme', allowed('http://example.com/', ['example.com:443']), false);
check('ipv6', allowed('http://[::1]:9000/', ['[::1]:9000']), true);
check('host in the query', allowed('https://evil.com/?api.example.com', ['api.example.com']), false);
check('suffix', allowed('https://api.example.com.evil.com/', ['api.example.com']), false);

const err = (e, list) => checkRequest(e, list).answer?.error;
const a = ['h.dev'];
check('post request', checkRequest({ http: 'POST', id: 'send', url: 'https://h.dev/s', body: { name: 'ann', score: 3 }, headers: { Authorization: 'Bearer x' }, timeout: 2 }, a),
  { request: { id: 'send', post: true, url: 'https://h.dev/s', body: '{"name":"ann","score":3}', headers: { Authorization: 'Bearer x' }, timeout: 2 } });
check('default id', checkRequest({ http: 'get', url: 'https://h.dev/' }, a).request.id, 'http');
has('off', err({ http: 'get', url: 'https://h.dev/' }, []), 'requests are off');
has('not listed', err({ http: 'get', url: 'http://localhost:8788/x' }, ['localhost:8787']), 'localhost:8788 is not in config() http');
has('method', err({ http: 'put', url: 'https://h.dev/' }, a), 'unknown method');
has('no url', err({ http: 'get' }, a), 'needs a "url"');
has('scheme', err({ http: 'get', url: 'file:///etc/passwd' }, a), 'only http and https');
has('user', err({ http: 'get', url: 'https://u:p@h.dev/' }, a), 'no user');
has('get body', err({ http: 'get', url: 'https://h.dev/', body: 1 }, a), 'has no body');
has('host header', err({ http: 'get', url: 'https://h.dev/', headers: { Host: 'x' } }, a), 'itself');
has('bad header', err({ http: 'get', url: 'https://h.dev/', headers: { 'a b': 'x' } }, a), 'bad header');
has('header newline', err({ http: 'get', url: 'https://h.dev/', headers: { x: 'a\r\nb: c' } }, a), 'bad header');
has('timeout', err({ http: 'get', url: 'https://h.dev/', timeout: 600 }, a), 'timeout');
has('big body', err({ http: 'post', url: 'https://h.dev/', body: 'x'.repeat(MAX_REQUEST) }, a), 'more than 64 KB');

check('json answer', answerOf(200, '{"a":1}'), { ok: true, status: 200, body: { a: 1 } });
check('text answer', answerOf(404, 'nope'), { ok: false, status: 404, body: null, text: 'nope' });
check('config list', httpList(['a.dev', ' b.dev:80 ', 'https://c.dev/', 3]), ['a.dev', 'b.dev:80']);
check('config one', httpList('a.dev'), ['a.dev']);

// A fake fetch: what was asked, and a canned response.
const asked = [];
const fakeFetch = (reply) => async (url, init) => {
  asked.push({ url, ...init, signal: undefined });
  if (reply instanceof Error) throw reply;
  return { status: reply.status, headers: new Map(), text: async () => reply.text };
};
const sent = await send({ id: 's', post: true, url: 'https://h.dev/s', body: '{"score":7}', headers: { 'X-Key': 'k' }, timeout: 1 },
  fakeFetch({ status: 201, text: '{"rank":3}' }));
check('send answer', sent, { ok: true, status: 201, body: { rank: 3 } });
check('send request', asked[0], { url: 'https://h.dev/s', method: 'POST',
  headers: { accept: 'application/json', 'X-Key': 'k', 'content-type': 'application/json' }, body: '{"score":7}',
  credentials: 'omit', redirect: 'error', cache: 'no-store' });
has('send refused', (await send({ id: 'x', post: false, url: 'https://h.dev/', headers: {}, timeout: 1 }, fakeFetch(new TypeError('Failed to fetch')))).error, 'CORS');

// The game's requests: a refused one answers in the next input, a sent one
// in the first input after its response, and a restart forgets them.
const h = new Http(fakeFetch({ status: 200, text: '[1,2]' }));
const p = h.request({ http: 'get', id: 'top', url: 'https://h.dev/top' }, a);
h.request({ http: 'get', id: 'bad', url: 'https://x.dev/' }, a);
const first = {};
h.answer(first);
check('refused at once', Object.keys(first.http), ['bad']);
await p;
check('answer waits', h.waiting(), true);
const later = {};
h.answer(later);
check('answered later', later.http, { top: { ok: true, status: 200, body: [1, 2] } });
check('answered once', h.waiting(), false);
const p2 = h.request({ http: 'get', id: 'old', url: 'https://h.dev/' }, a);
h.reset();
await p2;
check('a restart forgets', h.waiting(), false);

if (failed) {
  console.log(`${failed} failed`);
  process.exit(1);
}
console.log('http tests passed');
