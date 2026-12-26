// node web/secrets.e2e.mjs: the secret effect's store in a real browser
// (web/secrets.js, #535). Needs web/engine/pkg (scripts/build-web.sh engine)
// and Playwright with Chromium (run with NODE_PATH=$(npm root -g)). It starts
// web/serve.py and a small server on 8787 (examples/games/leaderboard lists that host)
// that answers whether the X-Key header matched, never what it was, and checks
// that:
//   - a secret set by the game goes into a request's header as it leaves;
//   - page storage holds only the sealed envelope, IndexedDB the key, and the
//     key can't be exported;
//   - a new page load reads the secrets back with that key;
//   - a secret that isn't kept answers the request at once;
//   - a page whose IndexedDB can't open keeps a sealed entry locked, and
//     overwrites nothing.
//   - with `secrets: passkey` and Chromium's virtual authenticator (PRF on),
//     the secrets move under a passkey, IndexedDB holds only the wrapped key,
//     a new page load unlocks them, and a refused prompt answers locked.
import { spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = fileURLToPath(new URL('..', import.meta.url));

const freePort = (want = 0) => new Promise((ok) => {
  const s = createServer().once('error', () => ok(null)).listen(want, '127.0.0.1', () => {
    const { port } = s.address();
    s.close(() => ok(port));
  });
});
if (!(await freePort(8787))) {
  console.log('port 8787 is taken (a leaderboard already running?): stop it first');
  process.exit(1);
}
const TOKEN = `tok-SEKRIT-${Math.random().toString(36).slice(2)}`;
const echo = `
import http.server, json, sys
class H(http.server.BaseHTTPRequestHandler):
    def cors(self):
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Access-Control-Allow-Headers", "X-Key")
        self.send_header("Cross-Origin-Resource-Policy", "cross-origin")
    def do_OPTIONS(self):
        self.send_response(204); self.cors(); self.end_headers()
    def do_GET(self):
        body = json.dumps({"match": self.headers.get("X-Key") == sys.argv[1], "top": []}).encode()
        self.send_response(200); self.cors(); self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
    def log_message(self, *a): pass
http.server.HTTPServer(("127.0.0.1", 8787), H).serve_forever()
`;
const port = await freePort();
const server = spawn('python3', ['web/serve.py', String(port)], { cwd: root, stdio: 'ignore' });
const api = spawn('python3', ['-c', echo, TOKEN], { cwd: root, stdio: 'ignore' });
const base = `http://localhost:${port}/web/`;

let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};
const up = async (url) => {
  for (let i = 0; i < 100; i++) {
    try { await fetch(url); return; } catch { /* not yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`${url} never came up`);
};

// A game that returns the effects the page sends it (input.from-host) and
// keeps the http answers it gets.
const SENDER = `!ys-0
defn config():
  =>: hash-map("title" "sender" "width" 64 "height" 64 "tick-rate" 60 "http" hash-map("hosts" vector("localhost:8787")))
defn init(env):
  =>: hash-map("got" hash-map())
defn update(state in):
  =>: apply(fx assoc(state "got" merge(state.got get(in "http" hash-map()))) get(in "from-host" vector()))
defn view(state):
  =>: vector()
`;

const browser = await chromium.launch();
try {
  await up(base);
  await up('http://localhost:8787/');
  const ctx = await browser.newContext();
  // Run SENDER from its start: it has read no secret yet.
  const sender = (p) => p.evaluate((text) => window.game.load(text, { keepState: false }), SENDER);
  const open = async () => {
    const p = await ctx.newPage();
    const logs = [];
    p.on('console', (m) => logs.push(m.text()));
    await p.goto(`${base}play.html#leaderboard`);
    await p.waitForFunction(() => window.game?.hasState, null, { timeout: 120000 });
    await sender(p);
    return { p, logs };
  };
  // Send a request naming secret `name` with id `id`, and wait for its answer
  // to reach the game's input.
  const ask = (p, id, name) => p.evaluate(async ([id, name]) => {
    const g = window.game;
    (g.pageInbox ??= []).push({ http: 'get', id, url: 'http://localhost:8787/k', headers: { 'X-Key': { secret: name } } });
    for (let i = 0; i < 200; i++) {
      const a = (await g.getState())?.got?.[id];
      if (a) return a;
      await new Promise((r) => setTimeout(r, 50));
    }
    return null;
  }, [id, name]);

  const { p, logs } = await open();
  const name = await p.evaluate(() => window.game.name);
  await p.evaluate((t) => { (window.game.pageInbox ??= []).push({ secret: 'set', name: 'api', value: t }); }, TOKEN);
  const a = await ask(p, 'k1', 'api');
  check('the header carried the secret', a?.body?.match, true);
  const entry = await p.evaluate((n) => localStorage.getItem(`gay-engine-secrets:${n}`), name);
  check('page storage holds no value', entry?.includes(TOKEN), false);
  check('page storage holds an envelope', entry && Object.keys(JSON.parse(entry)), ['v', 'nonce', 'data']);
  const key = await p.evaluate(async (n) => {
    const db = await new Promise((ok, no) => { const r = indexedDB.open('gay-engine-keys'); r.onsuccess = () => ok(r.result); r.onerror = () => no(r.error); });
    const k = await new Promise((ok) => { const r = db.transaction('keys').objectStore('keys').get(n); r.onsuccess = () => ok(r.result); });
    let exported;
    try { await crypto.subtle.exportKey('raw', k); exported = 'exported'; } catch (e) { exported = e.name; }
    return { type: k?.type, algorithm: k?.algorithm?.name, extractable: k?.extractable, exported };
  }, name);
  check('the key in IndexedDB', key, { type: 'secret', algorithm: 'AES-GCM', extractable: false, exported: 'InvalidAccessError' });
  const missing = await ask(p, 'k2', 'nope');
  check('a missing secret answers at once', /no secret named "nope"/.test(missing?.error ?? ''), true);
  check('nothing about secrets logged', logs.filter((l) => l.includes('[secret]')), []);
  await p.close();

  // A new page reads them back.
  const again = await open();
  const b = await ask(again.p, 'k3', 'api');
  check('a new page reads the secret back', b?.body?.match, true);
  await again.p.close();

  // IndexedDB that can't open: locked, the sealed entry left alone.
  const blocked = await open();
  const locked = await blocked.p.evaluate(async (n) => {
    const { SecretVault } = await import('./secrets.js');
    const broken = { get: async () => { throw new Error('IndexedDB is blocked'); }, put: async () => { throw new Error('IndexedDB is blocked'); } };
    const before = localStorage.getItem(`gay-engine-secrets:${n}`);
    const v = new SecretVault(n, { keys: broken });
    let why = null;
    try { await v.all(); } catch (e) { why = e.message; }
    const refused = await v.set('api', 'other', 64);
    return { why, refused, same: localStorage.getItem(`gay-engine-secrets:${n}`) === before };
  }, name);
  check('blocked IndexedDB: locked', /can't be read/.test(locked.why ?? ''), true);
  check('blocked IndexedDB: set refused', /secrets are locked/.test(locked.refused ?? ''), true);
  check('blocked IndexedDB: entry kept', locked.same, true);

  // Passkeys (`secrets: passkey`): Chromium's virtual authenticator with PRF.
  // The secrets kept above under the IndexedDB key move under a passkey.
  const pk = await open();
  const cdp = await ctx.newCDPSession(pk.p);
  await cdp.send('WebAuthn.enable');
  const { authenticatorId } = await cdp.send('WebAuthn.addVirtualAuthenticator', { options: {
    protocol: 'ctap2', transport: 'internal', hasResidentKey: true, hasUserVerification: true,
    isUserVerified: true, hasPrf: true, automaticPresenceSimulation: true,
  } });
  const caps = await pk.p.evaluate(async () => (await PublicKeyCredential.getClientCapabilities?.())?.['extension:prf'] ?? null);
  check('passkey: the browser lists PRF', caps, true);
  const usePasskey = async () => {
    await pk.p.evaluate(() => { window.game.secretVault = null; });
    await sender(pk.p);
    await pk.p.evaluate(() => { window.game.config.secrets = 'passkey'; });
  };
  await usePasskey();
  const moved = await ask(pk.p, 'p1', 'api');
  check('passkey: the moved secret still fills the header', moved?.body?.match, true);
  check('passkey: said it moved', pk.logs.some((l) => l.includes('moved under a passkey')), true);
  const idb = () => pk.p.evaluate(async (n) => {
    const db = await new Promise((ok, no) => { const r = indexedDB.open('gay-engine-keys'); r.onsuccess = () => ok(r.result); r.onerror = () => no(r.error); });
    const get = (k) => new Promise((ok) => { const r = db.transaction('keys').objectStore('keys').get(k); r.onsuccess = () => ok(r.result); });
    const rec = await get(`passkey:${n}`);
    return { plainKey: !!(await get(n)), record: !!rec, wrapped: rec?.wrapped instanceof ArrayBuffer, cryptoKeys: Object.values(rec ?? {}).some((v) => v instanceof CryptoKey) };
  }, name);
  check('passkey: only a wrapped key in IndexedDB', await idb(), { plainKey: false, record: true, wrapped: true, cryptoKeys: false });
  const { credentials } = await cdp.send('WebAuthn.getCredentials', { authenticatorId });
  check('passkey: one passkey made', credentials.length, 1);
  // A new page load unlocks with the passkey.
  await pk.p.reload();
  await pk.p.waitForFunction(() => window.game?.hasState, null, { timeout: 120000 });
  await usePasskey();
  const back = await ask(pk.p, 'p2', 'api');
  check('passkey: a new page load unlocks it', back?.body?.match, true);
  // The player says no: the request answers locked (asking again is in
  // web/secrets.test.mjs: Chromium's virtual authenticator keeps refusing
  // once user verification was turned off).
  await cdp.send('WebAuthn.setUserVerified', { authenticatorId, isUserVerified: false });
  await usePasskey();
  const no = await ask(pk.p, 'p3', 'api');
  check('passkey: refused, the request answers locked', /secrets are locked: their passkey didn't unlock them/.test(no?.error ?? ''), true);
  check('passkey: the token never in the page log', pk.logs.some((l) => l.includes(TOKEN)), false);
} finally {
  await browser.close();
  server.kill();
  api.kill();
}
if (failed) {
  console.log(`${failed} failed`);
  process.exit(1);
}
console.log('secrets e2e passed');
