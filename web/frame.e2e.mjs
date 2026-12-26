// node web/frame.e2e.mjs: a game in a launcher's sandboxed frame
// (web/frame.html, web/sandbox.js; docs/frame.md) in a real browser. Needs
// web/engine/pkg (scripts/build-web.sh engine) and Playwright with Chromium.
// It starts web/serve.py and a small API on this machine, plays the launcher
// itself (a page that embeds frame.html in <iframe sandbox="allow-scripts
// allow-pointer-lock"> and talks over the port), and checks that:
//   - the frame's origin is opaque and it has no storage of its own;
//   - the game starts from files sent over the port, with the saves and
//     user:// files the launcher gave;
//   - a save, a user:// write and a message to the host come out on the port;
//   - with nothing allowed: http only answers an error, and open, notify and
//     secret reach nobody;
//   - a host the launcher allowed answers, one only the game's config names
//     doesn't, and this machine is refused without "http-local";
//   - an fs write of the screen, an fs handle and an http put of it work only
//     with "capture";
//   - with them allowed, open, notify and secret come out on the port and
//     this machine answers;
//   - pause, play, state and close work, and a runaway update is stopped.
import { spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = fileURLToPath(new URL('..', import.meta.url));

const freePort = () => new Promise((ok) => {
  const s = createServer().listen(0, '127.0.0.1', () => {
    const { port } = s.address();
    s.close(() => ok(port));
  });
});
const api = `
import http.server, json, sys
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        body = b'{"from": "this machine"}'
        self.send_response(200); self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
    def do_OPTIONS(self):
        self.send_response(204); self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Access-Control-Allow-Methods", "PUT"); self.send_header("Access-Control-Allow-Headers", "content-type, x-sig"); self.end_headers()
    def do_PUT(self):
        data = self.rfile.read(int(self.headers["Content-Length"]))
        body = json.dumps({"got": len(data), "sig": self.headers["X-Sig"], "type": self.headers["Content-Type"]}).encode()
        self.send_response(200); self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
    def log_message(self, *a): pass
http.server.HTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
`;
const port = await freePort();
const apiPort = await freePort();
const LOCAL = `127.0.0.1:${apiPort}`;
const server = spawn('python3', ['web/serve.py', String(port)], { cwd: root, stdio: 'ignore' });
const apiServer = spawn('python3', ['-c', api, String(apiPort)], { cwd: root, stdio: 'ignore' });
const base = `http://localhost:${port}/web/`;

// The game does what it is told: every {"fx" [...]} message from the host
// becomes those effects, and what comes back is kept in the state.
const MAIN = `!ys-0

defn config()::
  title: Boxed
  width: 320
  height: 200
  http: {hosts: ['api.example.com', 'other.example.com', '${LOCAL}']}

defn init(env)::
  saves:: get(env "saves")
  fs:: hash-map()
  http:: hash-map()
  notify:: nil

defn spin(n):
  recur(n + 1)

defn told(msgs): reduce(fn([a m] into(a get(m "fx" []))) vector() msgs)

defn update(s in):
  msgs =: from-host(in)
  n =: if(some(fn([m] get(m "spin")) msgs) spin(0) 0)
  s1 =: assoc(s "fs" merge(s.fs get(in "fs" hash-map())) "http" merge(s.http get(in "http" hash-map())))
  s2 =: if(get(in "notify") assoc(s1 "notify" get(in "notify")) s1)
  apply fx: s2 told(msgs)

defn view(s)::
- rect:: vector(10 10 50 50)
  color: '#7cc4ff'
`;

const LAUNCHER = `<!doctype html><meta charset="utf-8"><title>launcher</title><body><script>
window.frames_ = {};
window.open_ = (id, start) => new Promise((ok) => {
  const f = document.createElement('iframe');
  f.setAttribute('sandbox', 'allow-scripts allow-pointer-lock');
  f.allow = 'fullscreen; gamepad; autoplay';
  f.width = 400; f.height = 300; f.name = id;
  const rec = window.frames_[id] = { frame: f, got: [], port: null, beats: 0 };
  addEventListener('message', function ready(e) {
    if (e.source !== f.contentWindow || e.data?.gay !== 'frame' || e.data.op !== 'ready') return;
    removeEventListener('message', ready);
    const ch = new MessageChannel();
    rec.port = ch.port1;
    ch.port1.onmessage = (m) => {
      if (m.data.op === 'beat') { rec.beats++; rec.beat = m.data; } else rec.got.push(m.data);
      if (m.data.op === 'started' || m.data.op === 'failed') ok(m.data);
    };
    f.contentWindow.postMessage({ gay: 'frame', op: 'port' }, '*', [ch.port2]);
    ch.port1.postMessage({ op: 'start', ...start });
  });
  f.src = 'frame.html';
  document.body.append(f);
});
window.send_ = (id, msg) => window.frames_[id].port.postMessage(msg);
window.got_ = (id, op) => window.frames_[id].got.filter((m) => m.op === op);
</script>`;

let failed = 0;
const check = (what, ok, detail = '') => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `  ${detail}`}`);
  if (!ok) failed++;
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let browser;
try {
  for (let i = 0; i < 100; i++) {
    try { if ((await fetch(`${base}frame.html`)).ok) break; } catch { /* not up yet */ }
    await sleep(100);
  }
  browser = await chromium.launch({ args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--ignore-gpu-blocklist'] });
  const context = await browser.newContext();
  const cors = { 'access-control-allow-origin': '*' };
  await context.route('https://api.example.com/**', (r) => r.fulfill({ json: { from: 'api' }, headers: cors }));
  await context.route('https://other.example.com/**', (r) => r.fulfill({ json: { from: 'other' }, headers: cors }));
  await context.route('**/web/launcher-test.html', (r) => r.fulfill({ contentType: 'text/html', body: LAUNCHER }));
  const page = await context.newPage();
  const logs = [];
  page.on('console', (m) => logs.push(m.text()));
  await page.goto(`${base}launcher-test.html`);

  const open = (id, start) => page.evaluate(([id, start]) => window.open_(id, start), [id, { files: { 'main.ys': MAIN }, ...start }]);
  const send = (id, msg) => page.evaluate(([id, msg]) => window.send_(id, msg), [id, msg]);
  const got = (id, op) => page.evaluate(([id, op]) => window.got_(id, op), [id, op]);
  const fx = (id, ...effects) => send(id, { op: 'send', msg: { fx: effects } });
  const state = async (id) => {
    const n = (await got(id, 'state')).length;
    await send(id, { op: 'state' });
    for (let i = 0; i < 100; i++) {
      const all = await got(id, 'state');
      if (all.length > n) return all.at(-1).state;
      await sleep(50);
    }
    return null;
  };
  const until = async (f, ms = 8000) => {
    for (const t0 = Date.now(); Date.now() - t0 < ms; await sleep(50)) {
      const v = await f();
      if (v) return v;
    }
    return null;
  };
  const get = (id, url) => ({ http: 'get', id, url });

  // ---- nothing allowed
  const a = await open('a', { saves: { main: { coins: 3 } }, user: { 'note.txt': 'hello' } });
  check('the game starts from files sent over the port', a.op === 'started' && a.title === 'Boxed', JSON.stringify(a));
  const inside = page.frames().find((f) => f.name() === 'a');
  const facts = await inside.evaluate(async () => {
    const no = (f) => { try { f(); return false; } catch (e) { return e.name; } };
    let opfs;
    try { await navigator.storage.getDirectory(); opfs = false; } catch (e) { opfs = e.name; }
    return { origin, local: no(() => localStorage), idb: no(() => indexedDB.open('x')), opfs, cookie: no(() => document.cookie) };
  });
  check('its origin is opaque', facts.origin === 'null', JSON.stringify(facts));
  check('it has no localStorage, IndexedDB, OPFS or cookies',
    [facts.local, facts.idb, facts.opfs, facts.cookie].every((n) => n === 'SecurityError'), JSON.stringify(facts));
  let s = await state('a');
  check('init sees the saves the launcher gave', s?.saves?.main?.coins === 3, JSON.stringify(s));

  await fx('a', { save: { coins: 4 }, slot: 'main' }, { fs: 'read', id: 'r', path: 'user://note.txt' },
    { fs: 'write', id: 'w', path: 'user://out/log.txt', text: 'written' }, { 'to-host': { hi: 1 } });
  const save = await until(async () => (await got('a', 'save'))[0]);
  check('a save comes out on the port', save?.slot === 'main' && save.data?.coins === 4, JSON.stringify(save));
  const wrote = await until(async () => (await got('a', 'user')).find((m) => m.do === 'write'));
  check('a user:// write comes out on the port', wrote?.path === 'out/log.txt' && wrote.data === 'written', JSON.stringify(wrote));
  check('a message to the host comes out on the port', (await until(async () => (await got('a', 'to-host'))[0]))?.msg?.hi === 1);
  s = await until(async () => { const v = await state('a'); return v?.fs?.r && v; });
  check('it reads the user:// file the launcher gave', s?.fs?.r?.text === 'hello', JSON.stringify(s?.fs));

  await fx('a', get('api', 'https://api.example.com/top'), get('lo', `http://${LOCAL}/x`),
    { open: 'https://example.com/' }, { notify: 'show', id: 'n', title: 'T', body: 'B' }, { secret: 'set', name: 'k', value: 'v' });
  s = await until(async () => { const v = await state('a'); return v?.http?.api && v.http.lo && v; });
  check('nothing allowed: http answers an error', /requests are off/.test(s?.http?.api?.error ?? '') && !!s?.http?.lo?.error, JSON.stringify(s?.http));
  await sleep(300);
  check('nothing allowed: open, notify and secret reach nobody',
    !(await got('a', 'open')).length && !(await got('a', 'notify')).length && !(await got('a', 'secret')).length);
  const said = (await got('a', 'log')).map((m) => m.text).join('\n');
  check('and the log says why', /\[open\].*not opened: a sandboxed game/.test(said) && /\[notify\].*not shown/.test(said) && /\[secret\] not kept/.test(said), said);

  // ---- pause, play, a runaway update
  const tick = () => page.evaluate(() => window.frames_.a.beat?.tick ?? 0);
  await send('a', { op: 'pause' });
  await sleep(700);
  const t1 = await tick();
  await sleep(700);
  check('pause stops the game', (await tick()) === t1 && (await page.evaluate(() => window.frames_.a.beat.status)) === 'paused');
  await send('a', { op: 'play' });
  check('play runs it again', !!(await until(async () => (await tick()) > t1 + 5)));
  const t0 = Date.now();
  await send('a', { op: 'send', msg: { spin: true } });
  const stopped = await until(() => page.evaluate(() => window.frames_.a.beat.status === 'failed' && window.frames_.a.beat.error), 15000);
  check(`a runaway update is stopped (${Date.now() - t0} ms)`, /stopped after 1 s/.test(stopped || ''), String(stopped));
  await send('a', { op: 'close' });
  check('close ends it', !!(await until(() => page.evaluate(() => window.frames_.a.beat.status === 'exited'))));

  // ---- hosts the launcher allowed, without this machine
  const b = await open('b', { allow: ['http=api.example.com', `http=${LOCAL}`] });
  check('a second game starts beside it', b.op === 'started', JSON.stringify(b));
  const shot = { fs: 'write', id: 'shot', path: 'user://shot.png', screen: true };
  await fx('b', shot, { fs: 'write', id: 'w', path: 'user://a.txt', text: 'a' }, { fs: 'handle', id: 'h', path: 'user://a.txt' });
  s = await until(async () => { const v = await state('b'); return v?.fs?.h && v; });
  check('no picture and no handle without "capture"', /--allow capture/.test(s?.fs?.shot?.error ?? '') && /--allow capture/.test(s?.fs?.h?.error ?? ''), JSON.stringify(s?.fs));
  await fx('b', get('api', 'https://api.example.com/top'), get('other', 'https://other.example.com/x'), get('lo', `http://${LOCAL}/x`));
  s = await until(async () => { const v = await state('b'); return v?.http?.api && v.http.other && v.http.lo && v; });
  check('an allowed host answers', s?.http?.api?.body?.from === 'api', JSON.stringify(s?.http?.api));
  check("a host only the game's config names doesn't", !!s?.http?.other?.error, JSON.stringify(s?.http?.other));
  check('this machine is refused without "http-local"', /this machine or its network/.test(s?.http?.lo?.error ?? ''), JSON.stringify(s?.http?.lo));
  check('its saves are its own (none given)', Object.keys(s?.saves ?? {}).length === 0, JSON.stringify(s?.saves));

  // ---- open, notify, secrets and this machine allowed
  const c = await open('c', { allow: ['capture', 'open', 'notify', 'secrets', 'http-local', `http=${LOCAL}`], secrets: { old: 'x' } });
  check('a third game starts', c.op === 'started', JSON.stringify(c));
  await fx('c', get('lo', `http://${LOCAL}/x`), { open: 'https://example.com/' },
    { notify: 'show', id: 'n', title: 'T', body: 'B' }, { secret: 'set', name: 'k', value: 'v' });
  s = await until(async () => { const v = await state('c'); return v?.http?.lo && v; });
  check('with "http-local", this machine answers', s?.http?.lo?.body?.from === 'this machine', JSON.stringify(s?.http?.lo));
  await fx('c', shot);
  const png = await until(async () => (await page.evaluate(() => window.got_('c', 'user').filter((m) => m.path === 'shot.png').map((m) => [...m.data.slice(0, 24)])))[0]);
  check('with "capture", the picture is a PNG of the game\'s own size',
    png && String.fromCharCode(...png.slice(1, 4)) === 'PNG' && png[18] * 256 + png[19] === 320 && png[23] === 200, JSON.stringify(png));
  await fx('c', { log: 'hello log' });
  await sleep(300);
  await fx('c', { fs: 'read', id: 'sys', path: 'engine://system.yaml', as: 'yaml' }, { fs: 'read', id: 'log', path: 'engine://log.txt', as: 'text' });
  s = await until(async () => { const v = await state('c'); return v?.fs?.log && v; });
  check('and the system and log files', s?.fs?.sys?.data?.os === 'web' && s.fs.sys.data.gpu?.backend === 'Gl' && /^hello log$/m.test(s.fs.log.text ?? ''), JSON.stringify(s?.fs));
  await fx('c', { fs: 'handle', id: 'h', path: 'user://shot.png' });
  s = await until(async () => { const v = await state('c'); return v?.fs?.h && v; });
  check('and a handle to it', s?.fs?.h?.name === 'shot.png' && /^file-/.test(s.fs.h.file ?? '') && s.fs.h.size > 24, JSON.stringify(s?.fs));
  await fx('c', { http: 'put', id: 'put', url: `http://${LOCAL}/up`, file: s?.fs?.h?.file, headers: { 'X-Sig': 'k' } });
  const sentSize = s?.fs?.h?.size;
  s = await until(async () => { const v = await state('c'); return v?.http?.put && v; });
  check('an http put sends that file', JSON.stringify(s?.http?.put?.body) === JSON.stringify({ got: sentSize, sig: 'k', type: 'image/png' }), JSON.stringify(s?.http?.put));
  check('open comes out on the port', (await until(async () => (await got('c', 'open'))[0]))?.url === 'https://example.com/');
  check('notify comes out on the port', (await until(async () => (await got('c', 'notify'))[0]))?.effect?.title === 'T');
  const sec = await until(async () => (await got('c', 'secret'))[0]);
  check('a secret comes out on the port', sec?.name === 'k' && sec.value === 'v', JSON.stringify(sec));
  check('no tab was opened by the frame', context.pages().length === 1);

  // ---- a wrong allow list allows nothing
  const d = await open('d', { allow: ['fly'] });
  await fx('d', { open: 'https://example.com/' });
  await sleep(500);
  check('a list the engine cannot read allows nothing', d.op === 'started' && !(await got('d', 'open')).length);
  if (failed) console.log(logs.slice(-30).join('\n'));
} finally {
  await browser?.close();
  server.kill();
  apiServer.kill();
}
console.log(failed ? `${failed} check(s) failed` : 'all checks passed');
process.exit(failed ? 1 : 0);
