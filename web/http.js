// `http` effects in the browser (src/http.rs is the desktop's): GET and POST
// with JSON to the hosts a game's config() lists, through fetch. An input
// after the response came back answers each request in input.http, keyed by
// its id. The checks and the answers match the desktop's; the browser adds
// CORS: the server must allow the page's origin (and answer the preflight a
// JSON POST or a custom header brings).

export const MAX_IN_FLIGHT = 8;
export const MAX_RESPONSE = 1 << 20;
export const MAX_REQUEST = 64 << 10;
export const DEFAULT_TIMEOUT = 10;
export const MAX_TIMEOUT = 60;

const SET_BY_ENGINE = new Set(['host', 'content-length', 'content-type', 'cookie', 'connection', 'transfer-encoding']);
const TOKEN = /^[A-Za-z0-9!#$%&'*+\-.^_`|~]+$/;
const DEFAULT_PORT = { 'http:': 80, 'https:': 443 };

export const isHttpEffect = (e) => typeof e?.http === 'string';

/** The id a request is answered under (src/http.rs request_id). */
export function requestId(e) {
  if (e.id == null) return 'http';
  return typeof e.id === 'string' ? e.id : JSON.stringify(e.id);
}

/** The answer for a request that never got a response. */
export const failed = (msg) => ({ ok: false, status: 0, error: `http: ${msg}` });

/** config `http`: a list of hosts, or one host (src/game.rs http_list). */
export function httpList(v, log = () => {}) {
  if (v == null) return [];
  if (typeof v === 'string') return [v];
  if (!Array.isArray(v)) { log(`config: http wants a list of hosts, not ${JSON.stringify(v)}`); return []; }
  return v.filter((h) => {
    const ok = typeof h === 'string' && h.trim() !== '' && !h.includes('/');
    if (!ok) log(`config: http wants host names like "api.example.com" or "localhost:8787", not ${JSON.stringify(h)}`);
    return ok;
  }).map((h) => h.trim());
}

function splitPort(entry) {
  if (entry.startsWith('[')) {
    const end = entry.indexOf(']');
    if (end < 0) return [entry, null];
    const tail = entry.slice(end + 1);
    const port = tail.startsWith(':') ? Number(tail.slice(1)) : null;
    return [entry.slice(1, end), Number.isInteger(port) ? port : null];
  }
  const i = entry.lastIndexOf(':');
  if (i < 0 || entry.slice(0, i).includes(':')) return [entry, null];
  const port = Number(entry.slice(i + 1));
  return Number.isInteger(port) && entry.slice(i + 1) !== '' ? [entry.slice(0, i), port] : [entry, null];
}

/** Does the allow-list let url (a URL) through? `host`, `host:port`, `*.domain`. */
export function hostAllowed(allow, url) {
  const host = url.hostname.replace(/^\[|\]$/g, '').toLowerCase();
  const port = url.port ? Number(url.port) : DEFAULT_PORT[url.protocol];
  return allow.some((raw) => {
    const [name, want] = splitPort(raw.trim().toLowerCase());
    const portOk = want == null || want === port;
    const nameOk = name.startsWith('*.')
      ? name.length > 2 && host.length > name.length - 1 && host.endsWith(name.slice(1))
      : name.replace(/^\[|\]$/g, '') === host;
    return portOk && nameOk;
  });
}

/** Check an http effect: {request} to send, or {answer} it gets at once. */
export function checkRequest(e, allow) {
  const id = requestId(e);
  const method = String(e.http).toLowerCase();
  if (method !== 'get' && method !== 'post') return { answer: failed(`unknown method ${JSON.stringify(method)} (use get or post)`) };
  const post = method === 'post';
  if (typeof e.url !== 'string') return { answer: failed('a request needs a "url"') };
  let url;
  try { url = new URL(e.url); } catch (err) { return { answer: failed(`bad url ${JSON.stringify(e.url)}: ${err.message ?? err}`) }; }
  if (url.protocol !== 'http:' && url.protocol !== 'https:') return { answer: failed(`only http and https urls: ${JSON.stringify(e.url)}`) };
  if (url.username || url.password) return { answer: failed('no user or password in the url (use a header)') };
  if (!allow.length) return { answer: failed('requests are off: list the hosts the game may use in config(), http: ["api.example.com"]') };
  if (!hostAllowed(allow, url)) return { answer: failed(`${url.host} is not in config() http`) };
  let body;
  if (!post && e.body != null) return { answer: failed('a get has no body (use post)') };
  if (post) {
    body = JSON.stringify(e.body ?? null);
    if (new TextEncoder().encode(body).length > MAX_REQUEST) {
      return { answer: failed(`the body is ${new TextEncoder().encode(body).length >> 10} KB, more than ${MAX_REQUEST >> 10} KB`) };
    }
  }
  const headers = {};
  if (e.headers != null) {
    if (typeof e.headers !== 'object' || Array.isArray(e.headers)) return { answer: failed('headers wants a map of strings') };
    for (const [k, v] of Object.entries(e.headers)) {
      if (typeof v !== 'string') return { answer: failed(`header ${JSON.stringify(k)} wants a string`) };
      if (!TOKEN.test(k) || /[\r\n]/.test(v)) return { answer: failed(`bad header ${JSON.stringify(k)}`) };
      if (SET_BY_ENGINE.has(k.toLowerCase())) return { answer: failed(`the engine sets header ${JSON.stringify(k)} itself`) };
      headers[k] = v;
    }
  }
  let timeout = DEFAULT_TIMEOUT;
  if (e.timeout != null) {
    if (typeof e.timeout !== 'number' || !(e.timeout > 0 && e.timeout <= MAX_TIMEOUT)) {
      return { answer: failed(`timeout wants seconds, more than 0 and at most ${MAX_TIMEOUT}`) };
    }
    timeout = e.timeout;
  }
  return { request: { id, post, url: url.href, body, headers, timeout } };
}

/** The answer for a response (src/http.rs answer). */
export function answerOf(status, text) {
  const a = { ok: status >= 200 && status < 300, status };
  try {
    a.body = JSON.parse(text);
  } catch {
    a.body = null;
    a.text = text;
  }
  return a;
}

/** Send one request with fetch: its answer. */
export async function send(r, fetchFn = globalThis.fetch) {
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), r.timeout * 1000);
  try {
    const headers = { accept: 'application/json', ...r.headers };
    if (r.post) headers['content-type'] = 'application/json';
    // No cookies, and no redirects: a request never leaves the allowed hosts.
    const resp = await fetchFn(r.url, {
      method: r.post ? 'POST' : 'GET', headers, body: r.post ? r.body : undefined,
      credentials: 'omit', redirect: 'error', signal: ctl.signal, cache: 'no-store',
    });
    const len = Number(resp.headers?.get?.('content-length'));
    if (len > MAX_RESPONSE) return failed(`reading the response: more than ${MAX_RESPONSE} bytes`);
    const text = await resp.text();
    if (text.length > MAX_RESPONSE) return failed(`reading the response: more than ${MAX_RESPONSE} bytes`);
    return answerOf(resp.status, text);
  } catch (err) {
    if (ctl.signal.aborted) return failed(`timed out after ${r.timeout} s`);
    // fetch says little on purpose (CORS, refused, offline all look alike).
    return failed(`${err.message ?? err} (is the server up, and does it allow this page's origin with CORS?)`);
  } finally {
    clearTimeout(timer);
  }
}

/** One game's requests: checked, out, and answered (src/http.rs Http). */
export class Http {
  constructor(fetchFn) {
    this.fetchFn = fetchFn;
    this.now = {};    // answers that needed no network, for the next input
    this.ready = {};  // answers that came back, for the next input
    this.out = 0;
    this.generation = 0;
  }

  /** A restart: forget every request. */
  reset() {
    this.generation++;
    this.now = {};
    this.ready = {};
  }

  /** Check an http effect and send it (or note its answer). */
  request(e, allow, log = () => {}) {
    const { request, answer } = checkRequest(e, allow);
    if (answer) {
      log(`[http] ${requestId(e)}: ${answer.error}`);
      this.now[requestId(e)] = answer;
      return;
    }
    if (this.out >= MAX_IN_FLIGHT) {
      this.now[request.id] = failed(`more than ${MAX_IN_FLIGHT} requests out at once`);
      return;
    }
    this.out++;
    const gen = this.generation;
    return send(request, this.fetchFn ?? globalThis.fetch.bind(globalThis)).then((a) => {
      this.out--;
      if (gen === this.generation) this.ready[request.id] = a;
    });
  }

  /** Is an answer waiting for the next input? */
  waiting() {
    return Object.keys(this.now).length > 0 || Object.keys(this.ready).length > 0;
  }

  /** Put the answers into input.http. */
  answer(input) {
    if (!this.waiting()) return;
    input.http = { ...this.now, ...this.ready };
    this.now = {};
    this.ready = {};
  }
}
