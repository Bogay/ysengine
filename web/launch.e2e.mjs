// node web/launch.e2e.mjs: games in windows in the browser (`launch`: game
// open with "display" "window"; web/windows.js, web/frame.html), as
// crates/gay/tests/window_link.rs checks them on the desktop. Needs
// target/release/gay (it packs the games), web/engine/pkg
// (scripts/build-web.sh engine) and Playwright with Chromium. It starts
// web/serve.py and a server on 8767 holding two packages, writes a hub game
// under examples/games/zzl-hub/ (removed after) and checks that:
//   - a launched package runs in a sandboxed frame without allow-same-origin
//     under a strip that names it and its signer (or "unsigned");
//   - input.games.<id> says "display" "window" and its status;
//   - send reaches it, its to-host messages come back, state answers;
//   - pause, play, the strip's Close button and the close effect work;
//   - what it saves is kept for the next window of the same game, and not
//     for another game, and is still there on another visit (a reload);
//   - the page lists the games that keep something and removes one's
//     storage, and a signed game with another key or an older version
//     doesn't get it;
//   - the same game in a second window answers "already";
//   - open is dropped unless allowed;
//   - messages a broken frame could send (a path out of user://, a bad slot
//     name, a script address, a save too big) change nothing.
import { spawn, execFileSync } from 'node:child_process';
import { readFileSync, mkdtempSync, mkdirSync, writeFileSync, rmSync } from 'node:fs';
import { createServer as httpServer } from 'node:http';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = fileURLToPath(new URL('..', import.meta.url));
const bin = `${root}target/release/gay`;

const freePort = (want = 0) => new Promise((ok) => {
  const s = createServer().once('error', () => ok(null)).listen(want, '127.0.0.1', () => {
    const { port } = s.address();
    s.close(() => ok(port));
  });
});
if (!(await freePort(8767))) {
  console.log('port 8767 is taken: stop what runs there first');
  process.exit(1);
}

// Both games do what they are told: every {"fx" [...]} message becomes
// those effects. Their state has the saves they started with.
const told = 'defn told(msgs): reduce(fn([a m] into(a get(m "fx" []))) vector() msgs)\n';
const tmp = mkdtempSync(`${tmpdir()}/launch-e2e-`);
const KEY = Buffer.alloc(32, 7).toString('base64url');
const game = (name, config) => {
  mkdirSync(`${tmp}/${name}`, { recursive: true });
  writeFileSync(`${tmp}/${name}/main.ys`, `!ys-0\n\ndefn config()::\n${config}  width: 160\n  height: 90\n  tick-rate: 60\n\n` +
    `defn init(env)::\n  saves:: get(env "saves")\n  n: 0\n\n${told}\ndefn update(s in):\n  apply fx: assoc(s "n" (s.n + 1)) told(from-host(in))\n\n` +
    'defn view(s)::\n- rect:: vector(0 0 40 40)\n  color: \'#7cc4ff\'\n');
};
game('world', '  title: Packed world\n');
game('sworld', '  title: Signed world\n  package:\n    id: example.org/sworld\n    version: 1.0.0\n');
const env = { ...process.env, GAY_SIGNING_KEY: KEY };
execFileSync(bin, ['bundle', `${tmp}/world`, '--out', `${tmp}/world.gay`], { env, stdio: 'ignore' });
execFileSync(bin, ['bundle', `${tmp}/sworld`, '--out', `${tmp}/sworld.gay`, '--sign'], { env, stdio: 'ignore' });
const DID = execFileSync(bin, ['pkg', 'key', 'show', 'example.org'], { env }).toString();
const packs = { '/world.gay': readFileSync(`${tmp}/world.gay`), '/sworld.gay': readFileSync(`${tmp}/sworld.gay`) };
const served = httpServer((req, res) => {
  res.setHeader('access-control-allow-origin', '*');
  const body = packs[req.url];
  res.statusCode = body ? 200 : 404;
  res.end(body ?? 'no such file');
}).listen(8767, '127.0.0.1');

const hub = `${root}examples/games/zzl-hub`;
mkdirSync(hub, { recursive: true });
writeFileSync(`${hub}/main.ys`, `!ys-0

defn config()::
  title: Launch hub
  width: 320
  height: 180
  tick-rate: 60
  http:
    hosts:
    - localhost:8767

defn fetch(name):
  hash-map("http" "get" "id" name "url" str("http://localhost:8767/" name ".gay") "as" "pack" "name" name "game" true)

defn init(env):
  fx:
    hash-map("answers" hash-map() "games" hash-map() "got" [] "states" hash-map())
    fetch("world")
    fetch("sworld")

${told}
defn heard(s in id):
  a =: get(get(in "http" hash-map()) id)
  =>: if(a assoc-in(s ["answers" id] a) s)

defn seen(s g id):
  st =: get(get(g id hash-map()) "state")
  =>: if(st assoc-in(s ["states" id] st) s)

defn update(s in):
  g =: get(in "games" hash-map())
  s1 =: reduce(fn([s id] heard(s in id)) s ["world" "sworld"])
  s2 =: assoc(s1 "games" g "got" vec(concat(get(s1 "got") host-messages-of(in "w"))))
  s3 =: reduce(fn([s id] seen(s g id)) s2 ["w" "w2" "sw"])
  apply fx: s3 told(from-host(in))

defn view(s)::
- rect:: vector(0 0 10 10)
  color: '#fff'
`);

const port = await freePort();
const server = spawn('python3', ['web/serve.py', String(port)], { cwd: root, stdio: 'ignore' });
const base = `http://localhost:${port}/web/`;
let failed = 0;
const check = (what, got, want = true) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const browser = await chromium.launch({ args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--ignore-gpu-blocklist'] });
const logs = [];
try {
  for (let i = 0; i < 100; i++) { try { if ((await fetch(base)).ok) break; } catch {} await sleep(100); }
  const ctx = await browser.newContext();
  await ctx.route('https://example.com/**', (r) => r.fulfill({ body: 'ok', contentType: 'text/plain' }));
  const p = await ctx.newPage();
  p.on('console', (m) => logs.push(m.text()));
  await p.route('https://example.org/.well-known/did.json', (r) => r.fulfill({ body: DID, contentType: 'application/json', headers: { 'access-control-allow-origin': '*' } }));
  await p.goto(`${base}play.html#zzl-hub`);
  await p.waitForFunction(() => window.game?.hasState, null, { timeout: 120000 });
  const state = () => p.evaluate(async () => window.game.getState());
  const until = async (what, f, secs = 60) => {
    let s;
    for (let t = Date.now(); Date.now() - t < secs * 1000; await sleep(150)) {
      s = await state();
      if (f(s)) return s;
    }
    check(what, s, 'something else');
    return s;
  };
  const tell = (...fx) => p.evaluate((fx) => window.game.toPage({ fx }), fx);
  const open = (id, pack, allow = null) => tell({ game: 'open', id, pack, allow, display: 'window' });
  const send = (id, ...fx) => tell({ game: 'send', id, message: { fx } });
  const shell = (id) => p.locator(`.gay-window[data-id="${id}"]`);
  const win = (id, f, arg) => p.evaluate(([id, f, arg]) => new Function('w', 'arg', `return (${f})(w, arg)`)(window.game.hosts.windows.windows.get(id), arg), [id, f.toString(), arg]);

  let s = await until('both packages come', (s) => s?.answers?.world?.ok && s?.answers?.sworld?.ok);
  const world = s.answers.world.hash, sworld = s.answers.sworld.hash;

  // ---- an unsigned game in a window
  await open('w', world);
  s = await until('the window runs', (s) => s?.games?.w?.status === 'running');
  check('input.games says it is a window', [s.games.w.display, s.games.w.status], ['window', 'running']);
  await shell('w').locator('iframe').waitFor();
  const sandbox = await shell('w').locator('iframe').getAttribute('sandbox');
  check('its frame is sandboxed, without allow-same-origin', [sandbox.includes('allow-scripts'), sandbox.includes('allow-same-origin')], [true, false]);
  check('the strip names it', await shell('w').locator('.title').textContent(), 'Packed world');
  check('and says it is unsigned', await shell('w').locator('.signer').textContent(), 'unsigned');
  await until('the frame started', async () => (await win('w', (w) => !!w.port)));
  const inside = p.frames().find((f) => f.url().endsWith('/web/frame.html'));
  await inside.waitForFunction(() => globalThis.game?.hasState, null, { timeout: 30000 }).catch(async (e) => { console.log(logs.slice(-15).join('\n'), await inside.evaluate(() => document.getElementById('status').textContent)); throw e; });
  check('its origin is opaque', await inside.evaluate(() => origin), 'null');

  await send('w', { 'to-host': { hello: 'hub' } }, { save: { coins: 7 }, slot: 'main' }, { open: 'https://example.com/' });
  s = await until('its message reaches the hub', (s) => s?.got?.length >= 1);
  check('its to-host message', s.got[0], { hello: 'hub' });
  await until('its save is kept', async () => (await win('w', (w) => w.kept.saves.main?.coins)) === 7);
  check('its save is kept by the page', await win('w', (w) => w.kept.saves.main), { coins: 7 });
  await sleep(300);
  check('open is dropped: not allowed', [ctx.pages().length, logs.some((l) => /not opened: a sandboxed game/.test(l))], [1, true]);

  await tell({ game: 'pause', id: 'w' });
  s = await until('paused', (s) => s?.games?.w?.status === 'paused');
  await sleep(300);
  await tell({ game: 'state', id: 'w' });
  const n1 = (await until('state while paused', (s) => s?.states?.w))?.states?.w?.n;
  await sleep(500);
  await tell({ game: 'state', id: 'w' });
  await sleep(500);
  check('pause stops it', (await state()).states.w.n, n1);
  await tell({ game: 'play', id: 'w' });
  await until('running again', (s) => s?.games?.w?.status === 'running');
  await sleep(500);
  await tell({ game: 'state', id: 'w' });
  s = await until('play runs it again', (s) => s?.states?.w?.n > n1);
  check('play runs it again', s.states.w.n > n1);

  // ---- messages a broken frame could send
  const hostile = await win('w', (w) => {
    const before = JSON.stringify([w.kept.saves, [...w.kept.user.keys()], w.kept.secrets]);
    w.rules = { ...w.rules, open: true, secrets: true };
    w.heard({ op: 'user', do: 'write', path: '../../escape.txt', data: 'x' });
    w.heard({ op: 'user', do: 'write', path: '/abs.txt', data: 'x' });
    w.heard({ op: 'user', do: 'write', path: 'a\\\\b', data: 'x' });
    w.heard({ op: 'user', do: 'write', path: 'ok.txt', data: { not: 'text' } });
    w.heard({ op: 'user', do: 'rename', path: 'ok.txt', to: '../up.txt' });
    w.heard({ op: 'save', slot: '../main', data: 1 });
    w.heard({ op: 'save', slot: 'big', data: 'x'.repeat((4 << 20) + 1) });
    w.heard({ op: 'secret', name: { not: 'a name' }, value: 'v' });
    w.heard({ op: 'open', url: 'javascript:alert(1)' });
    w.heard({ op: 'open', url: 'file:///etc/passwd' });
    w.heard({ op: 'notify', effect: { notify: 'show', id: 'n', title: 'T' } });
    w.heard({ op: 'nonsense' });
    w.heard('text');
    w.heard(null);
    w.rules = { ...w.rules, open: false, secrets: false };
    return before === JSON.stringify([w.kept.saves, [...w.kept.user.keys()], w.kept.secrets]);
  });
  await sleep(300);
  check('they change nothing and open nothing', [hostile, ctx.pages().length], [true, 1]);
  check('a good user:// write is kept', await win('w', (w) => { w.heard({ op: 'user', do: 'write', path: 'notes/a.txt', data: 'hi' }); return w.kept.user.get('notes/a.txt'); }), 'hi');

  // ---- the same game twice, and its saves in the next window
  await open('w2', world);
  s = await until('the second window is refused', (s) => s?.games?.w2?.status === 'failed');
  check('the same game in a second window answers already', s.games.w2.already, 'w');
  await tell({ game: 'close', id: 'w2' });
  await shell('w').getByRole('button', { name: 'Close' }).click();
  s = await until('the Close button ends it', (s) => s?.games?.w?.status === 'exited');
  check('the Close button ends it', [s.games.w.code, await shell('w').count()], [0, 0]);
  await tell({ game: 'close', id: 'w' });
  s = await until('the close effect drops its entry', (s) => !s?.games?.w && !s?.games?.w2);
  await p.evaluate(() => { window.game.toPage({ fx: [] }); });
  await open('w', world);
  await until('it runs again', (s) => s?.games?.w?.status === 'running');
  await until('the frame started again', async () => (await win('w', (w) => !!w.port)));
  await sleep(1500);
  await p.evaluate(() => window.game.getState().then((s) => window.game.toPage({ fx: [{ game: 'state', id: 'w' }] })));
  s = await until('the next window gets its saves', (s) => s?.states?.w?.saves?.main);
  check('the next window of the game starts with its saves', s.states.w.saves?.main, { coins: 7 });

  // ---- a signed game beside it
  await open('sw', sworld, ['open']);
  await until('the signed game runs', (s) => s?.games?.sw?.status === 'running');
  check('the strip names its signer', await shell('sw').locator('.signer').textContent(), 'signed by did:web:example.org');
  await until('its frame started', async () => (await win('sw', (w) => !!w.port)));
  await sleep(1500);
  await tell({ game: 'state', id: 'sw' });
  s = await until('the signed game answers state', (s) => s?.states?.sw);
  check("another game doesn't get those saves", Object.keys(s.states.sw.saves ?? {}), []);
  const popup = ctx.waitForEvent('page', { timeout: 10000 }).catch(() => null);
  await send('sw', { open: 'https://example.com/' });
  await sleep(500);
  // A browser may hold the tab until the next press on the page.
  if (ctx.pages().length === 1) await shell('sw').locator('.title').click();
  const tab = await popup;
  await tab?.waitForURL('https://example.com/**').catch(() => {});
  check('with "open" allowed, the launcher opens the address', tab?.url() ?? null, 'https://example.com/');

  // ---- another visit: what the games kept is still there
  await p.evaluate(async () => { for (const w of window.game.hosts.windows.windows.values()) await w.kept.settled(); });
  await p.reload();
  await p.waitForFunction(() => window.game?.hasState, null, { timeout: 120000 });
  await until('both packages come again', (s) => s?.answers?.world?.ok && s?.answers?.sworld?.ok);
  await open('w', world);
  await until('it runs after a reload', (s) => s?.games?.w?.status === 'running');
  await until('its frame started after a reload', async () => (await win('w', (w) => !!w.port)));
  check('its user:// file is still kept', await win('w', (w) => w.kept.user.get('notes/a.txt')), 'hi');
  await sleep(1500);
  await tell({ game: 'state', id: 'w' });
  s = await until('its saves after a reload', (s) => s?.states?.w?.saves?.main);
  check('on another visit the game starts with its saves', s.states.w.saves?.main, { coins: 7 });
  const kept = await p.evaluate(() => window.game.hosts.windows.keptGames());
  check('the page lists the games that keep something', kept.map((k) => [k.title, k.signer, k.saves]).sort(), [['Packed world', null, 1], ['Signed world', 'did:web:example.org', 0]]);
  const mine = kept.find((k) => k.title === 'Packed world').folder;
  check("a running game's storage is not removed", await p.evaluate((f) => window.game.hosts.windows.forget(f), mine), false);
  await tell({ game: 'close', id: 'w' });
  await until('closed', (s) => !s?.games?.w);
  check('a closed one is', await p.evaluate((f) => window.game.hosts.windows.forget(f), mine), true);
  check('and is gone from the list', (await p.evaluate(() => window.game.hosts.windows.keptGames())).map((k) => k.title), ['Signed world']);
  // A signed game whose key changed, or an older version, doesn't get the storage.
  const pinned = await p.evaluate(async (hash) => {
    const ws = window.game.hosts.windows;
    const sig = window.game.keptGames.get(hash).answer.signature;
    const who = `signer ${sig.did} id ${sig.id}`;
    const why = async (s) => { try { await ws.store.open(who, s); return null; } catch (e) { return e.message; } };
    return [await why({ ...sig, key: 'another-key' }), await why({ ...sig, version: '0.9.0' }), await why({ ...sig, version: '1.1.0' })];
  }, sworld);
  check('another key gets no saves', /signed with another key now/.test(pinned[0] ?? ''));
  check('an older version gets none', /older than 1\.0\.0/.test(pinned[1] ?? ''));
  check('a newer version does', pinned[2], null);
  if (failed) console.log(logs.slice(-25).join('\n'));
} finally {
  await browser.close();
  server.kill();
  served.close();
  rmSync(hub, { recursive: true, force: true });
  rmSync(tmp, { recursive: true, force: true });
}
console.log(failed ? `${failed} check(s) failed` : 'all checks passed');
process.exit(failed ? 1 : 0);
