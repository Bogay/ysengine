// node web/fuzz.test.mjs: random `fs` and `http` effects through the
// browser's own code (web/fs.js MemoryFolder, web/http.js Http), with the
// engine's wasm module deciding as on the page. The Rust checks have their
// own fuzz targets (fuzz/fuzz_targets/fs.rs, http.rs); this covers the
// JavaScript around them: that it never throws, answers every request with
// a well-formed answer, keeps folder paths clean, and only ever fetches the
// hosts config() allows, with no cookies and no redirects.
//
//   node web/fuzz.test.mjs                       # 3000 rounds, seed 1
//   FUZZ_ROUNDS=50000 FUZZ_SEED=7 node web/fuzz.test.mjs
//
// A failure prints its seed and round, and the round's input. Skipped when
// web/engine/pkg is not built (scripts/build-web.sh).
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
const { MemoryFolder } = await import('./fs.js');
const { Http } = await import('./http.js');
const { loadEngine } = await import('./wasm.js');
const m = await loadEngine();

const ROUNDS = Number(process.env.FUZZ_ROUNDS ?? 3000);
const SEED = Number(process.env.FUZZ_SEED ?? 1);

// mulberry32: small, seedable, good enough to pick inputs.
let state = SEED >>> 0;
const rand = () => {
  state = (state + 0x6d2b79f5) >>> 0;
  let t = state;
  t = Math.imul(t ^ (t >>> 15), t | 1);
  t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
  return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
};
const int = (n) => Math.floor(rand() * n);
const pick = (xs) => xs[int(xs.length)];
const chance = (p) => rand() < p;

const ODD = ['', '.', '..', '/', '\\', '\0', ' ', '~', ':', '//', 'user://', 'engine://', 'pack://', '%2e%2e',
  'é', '中', '\u{1F600}', '\u202e', '\ufeff', '\n', 'CON', 'a'.repeat(300)];
const NAMES = ['a', 'b', 'scenes', 'x.yaml', 'd.json', 'n.txt', 'img.png', 'levels', 'main.ys'];
const word = () => (chance(0.7) ? pick(NAMES) : pick(ODD));
const path = () => {
  // Mostly paths a game would use, so requests get past the checks.
  if (chance(0.6)) return (chance(0.3) ? 'user://' : '') + Array.from({ length: 1 + int(3) }, () => pick(NAMES)).join('/');
  if (chance(0.05)) return pick([null, 3, true, [], {}, ['a']]);
  const pre = chance(0.3) ? pick(['user://', 'engine://', 'pack://x/', '/', './', '../', 'C:\\']) : '';
  return pre + Array.from({ length: 1 + int(4) }, word).join(pick(['/', '/', '/', '\\', '//']));
};
const value = (depth = 0) => {
  switch (depth > 2 ? int(5) : int(7)) {
    case 0: return null;
    case 1: return chance(0.5);
    case 2: return pick([0, -1, 1.5, 1e308, -0, 2 ** 53 + 1, NaN]);
    case 3: return pick(['', 'x', 'id: x\n', '!ys-0\n', '{"a":1}', '\u0000', '中文']);
    case 4: return word();
    case 5: return Array.from({ length: int(4) }, () => value(depth + 1));
    default: return Object.fromEntries(Array.from({ length: int(4) }, () => [word(), value(depth + 1)]));
  }
};

const FS_OPS = ['list', 'read', 'write', 'write', 'write', 'rename', 'copy', 'delete', 'mkdir', 'list', 'read', 'read', 'watch', 'save-as', 'offer', 'open-file', 'engine', 'code', 'pkg', 'frobnicate'];
const fsEffect = () => {
  if (chance(0.03)) return value();
  const e = { fs: chance(0.97) ? pick(FS_OPS) : value(), id: chance(0.9) ? pick(['a', 'b', 'c', 1, 2]) : value() };
  if (chance(0.95)) e.path = path();
  // A write with text is the common case.
  if (e.fs === 'write' && chance(0.6)) e.text = pick(['hi', 'id: x\n', '{}']);
  if (chance(0.4)) e.to = path();
  if (chance(0.3)) e.as = pick(['text', 'yaml', 'json', 'image', 'bytes', 'toml', 3]);
  const body = int(6);
  // No lone surrogates: effects come from the engine as JSON a Rust string
  // made, which can't hold one (serde_json refuses them).
  if (body === 0) e.text = chance(0.9) ? pick(['', 'hi', 'id: x\n', '\u0000\u00ff']) : value();
  if (body === 1) e.yaml = value();
  if (body === 2) e.json = value();
  if (chance(0.1)) e.header = chance(0.7) ? 'made by fuzz\n\nline' : value();
  if (chance(0.1)) e.ordered = value();
  if (chance(0.05)) e[word()] = value();
  return e;
};

// Every key a MemoryFolder holds is a clean relative path.
const cleanKey = (k) => typeof k === 'string' && k.split('/').every((s) => s !== '' && s !== '.' && s !== '..')
  && !k.includes('\\') && !k.includes('://') && !k.includes('\0');
const fsAnswerOk = (a) => a && typeof a === 'object' && !Array.isArray(a) && (a.error === undefined || typeof a.error === 'string');

let failed = 0;
const stats = { fsOk: 0, fsError: 0, fetched: 0, answers: 0 };
const fail = (round, what, detail) => {
  failed++;
  console.log(`FAIL seed ${SEED} round ${round}: ${what}\n  ${detail}`);
};

async function fsRound(round) {
  const game = new MemoryFolder({ 'main.ys': '!ys-0\n', 'scenes/x.yaml': 'id: x\n', 'd.json': '{"a":1}' });
  game.user = new MemoryFolder({ 'levels/a.json': '{"n":1}' });
  for (let batch = 0; batch < 3; batch++) {
    const reqs = Array.from({ length: 1 + int(6) }, fsEffect);
    let out;
    try {
      out = await game.answer(reqs);
    } catch (err) {
      fail(round, 'fs answer threw', `${err?.stack ?? err}\n  input ${JSON.stringify(reqs)}`);
      return;
    }
    if (!out || typeof out !== 'object') fail(round, 'fs answer is not an object', JSON.stringify(reqs));
    for (const [id, a] of Object.entries(out ?? {})) {
      if (a?.error === undefined) stats.fsOk++; else stats.fsError++;
      if (!fsAnswerOk(a)) fail(round, `fs answer ${id} is malformed`, `${JSON.stringify(a)}\n  input ${JSON.stringify(reqs)}`);
    }
    for (const f of [game, game.user]) {
      for (const k of [...f.files.keys(), ...f.dirs]) {
        if (!cleanKey(k)) fail(round, `folder holds an unclean path ${JSON.stringify(k)}`, JSON.stringify(reqs));
      }
    }
  }
}

const HOSTS = ['h.dev', 'api.h.dev:8443', 'http://local.test'];
const url = () => {
  if (chance(0.5)) return pick(['https://h.dev/', 'https://api.h.dev:8443/v1', 'http://local.test/x']) + pick(['', 'a?b=1', 'top']);
  if (chance(0.1)) return value();
  const scheme = pick(['https://', 'https://', 'http://', 'ftp://', 'javascript:', '//', '', 'HTTPS://']);
  const host = pick(['h.dev', 'h.dev', 'api.h.dev:8443', 'local.test', 'x.dev', 'h.dev.evil', 'evil@h.dev', 'h.dev@evil',
    'H.DEV', '127.0.0.1', '[::1]', 'h.dev:99999', 'h.dev\\@evil', 'xn--h-dev', '']);
  return scheme + host + pick(['', '/', '/a?b=1#c', '/%00', '/../x', '/' + 'a'.repeat(3000)]);
};
const httpEffect = () => {
  const e = { http: pick(['get', 'post', 'GET', 'POST', 'put', 'delete', '', 3]), id: pick(['a', 'b', 'c', 1, null, {}]), url: url() };
  if (chance(0.3)) e.body = value();
  if (chance(0.3)) e.timeout = pick([0, 0.01, 0.05, -1, 'x', 1e9, NaN]);
  if (chance(0.4)) {
    e.headers = chance(0.85)
      ? Object.fromEntries(Array.from({ length: 1 + int(3) }, () => [
        pick(['X-A', 'Authorization', 'Cookie', 'Host', 'x\ny', '', 'Content-Type', 'X-Key']),
        chance(0.3) ? { secret: pick(['api', 'gone', 'a b', '', 3]) } : chance(0.8) ? pick(['1', 'Bearer x', 'a\r\nb', '']) : value(),
      ]))
      : value();
  }
  if (chance(0.05)) e[word()] = value();
  return e;
};

// A fake fetch that answers at random, and records what it was asked.
const fakeFetch = (asked) => async (u, init) => {
  asked.push({ u, init });
  await new Promise((r) => setTimeout(r, int(3)));
  switch (int(6)) {
    case 0: throw new TypeError('Failed to fetch');
    case 1:
      // Hang until the request's timeout aborts it, or give up after a while.
      return new Promise((_, reject) => {
        const t = setTimeout(() => reject(new TypeError('network gone')), 20);
        init.signal?.addEventListener('abort', () => { clearTimeout(t); reject(new DOMException('aborted', 'AbortError')); });
      });
    default: {
      const text = pick(['', '{}', '[1,2]', '{"rank":3}', 'not json', '\u0000', '{"a":', 'x'.repeat(int(5000)), JSON.stringify(value())]);
      const headers = new Map(chance(0.2) ? [['content-length', String(pick([0, -1, 1e12, 'x']))]] : []);
      return { status: pick([0, 200, 201, 204, 301, 404, 500, 599]), headers, text: async () => text };
    }
  }
};

const HTTP_TIMEOUT_MS = 30_000;
async function httpRound(round) {
  const asked = [];
  const h = new Http(fakeFetch(asked), async () => m);
  const secrets = () => {
    switch (int(3)) {
      case 0: return { api: 'SECRET-api', 'a b': 'SECRET-ab' };
      case 1: throw new Error('locked');
      default: return Promise.resolve({});
    }
  };
  const config = chance(0.9) ? HOSTS : value();
  const effects = Array.from({ length: 1 + int(5) }, httpEffect);
  const logs = [];
  let timer;
  try {
    await Promise.race([
      Promise.all(effects.map((e) => h.request(e, config, (l) => logs.push(l), secrets))),
      new Promise((_, reject) => { timer = setTimeout(() => reject(new Error('requests did not settle')), HTTP_TIMEOUT_MS); }),
    ]);
  } catch (err) {
    fail(round, 'http request threw', `${err?.stack ?? err}\n  input ${JSON.stringify(effects)}`);
    return;
  } finally {
    clearTimeout(timer);
  }
  if (h.out !== 0) fail(round, `${h.out} requests still counted out`, JSON.stringify(effects));
  const input = {};
  h.answer(input);
  stats.fetched += asked.length;
  for (const [id, a] of Object.entries(input.http ?? {})) {
    stats.answers++;
    if (!a || typeof a.ok !== 'boolean' || typeof a.status !== 'number' || (!a.ok && a.error !== undefined && typeof a.error !== 'string')) {
      fail(round, `http answer ${id} is malformed`, `${JSON.stringify(a)}\n  input ${JSON.stringify(effects)}`);
    }
  }
  if (h.waiting()) fail(round, 'answers still waiting after answer()', JSON.stringify(effects));
  // config `http` is a list of hosts, or one host as a string.
  const allowed = Array.isArray(config) ? config : typeof config === 'string' ? [config] : [];
  for (const { u, init } of asked) {
    let host;
    try {
      const p = new URL(u);
      host = p.host;
      if (p.username || p.password) fail(round, `fetched a URL with credentials ${u}`, JSON.stringify(effects));
      if (!['http:', 'https:'].includes(p.protocol)) fail(round, `fetched a ${p.protocol} URL`, u);
    } catch {
      fail(round, `fetched something that is not a URL: ${JSON.stringify(u)}`, JSON.stringify(effects));
      continue;
    }
    const ok = allowed.some((a) => typeof a === 'string' && (a.trim().replace(/^https?:\/\//, '').replace(/\/$/, '').toLowerCase() === host));
    if (!ok) fail(round, `fetched ${u}, whose host ${host} config() doesn't list`, `config ${JSON.stringify(config)}\n  input ${JSON.stringify(effects)}`);
    if (init.credentials !== 'omit' || init.redirect !== 'error') fail(round, 'fetch allowed cookies or redirects', JSON.stringify(init));
    if (!['GET', 'POST', 'PUT'].includes(init.method)) fail(round, `fetch method ${init.method}`, JSON.stringify(effects));
    for (const [k, v] of Object.entries(init.headers ?? {})) {
      if (/[\r\n]/.test(k) || /[\r\n]/.test(String(v))) fail(round, `a header with a line break: ${JSON.stringify([k, v])}`, JSON.stringify(effects));
    }
  }
}

const started = Date.now();
for (let round = 0; round < ROUNDS && failed < 20; round++) {
  await fsRound(round);
  await httpRound(round);
}
console.log(`${failed ? 'FAILED' : 'ok'}: ${ROUNDS} rounds of fs and http effects, seed ${SEED}, ${((Date.now() - started) / 1000).toFixed(1)} s (fs: ${stats.fsOk} done, ${stats.fsError} refused; http: ${stats.fetched} fetched, ${stats.answers} answered)`);
process.exit(failed ? 1 : 0);
