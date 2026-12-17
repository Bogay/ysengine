// node web/game-pack.e2e.mjs: game packages in the browser (http "as" "pack"
// "game" true) opened as hosted games (host-open-pack), as tests/host.rs and
// src/packages/runtime_packs.rs check them on the desktop. Needs
// target/release/gay (it packs the games with `gay bundle --out FILE.gay`),
// web/engine/pkg (scripts/build-web.sh engine) and Playwright with Chromium
// (run with NODE_PATH=$(npm root -g)). It starts web/serve.py on a free port
// and a server on 8766 (another origin than the page, so CORS is real)
// holding two packages, writes a hub game under examples/games/zzp-hub/ (removed
// after) and checks that:
//   - the package is checked and kept in the page's memory, its answer as the
//     desktop's (an unsigned one says so);
//   - host-open-pack runs it as a hosted game from memory: its code, and its
//     pictures as blob: URLs (pack://world/... for the hub too);
//   - its to-host messages reach the hub;
//   - a signed package is verified against its signer's DID document
//     (https://example.org/.well-known/did.json, answered by Playwright);
//   - asked for again by its hash, it comes from memory with "kept" true;
//   - pack-forget keeps a package a hosted game runs from.
import { spawn, execFileSync } from 'node:child_process';
import { readFileSync, mkdtempSync, mkdirSync, writeFileSync, copyFileSync, rmSync } from 'node:fs';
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
if (!(await freePort(8766))) {
  console.log('port 8766 is taken: stop what runs there first');
  process.exit(1);
}

// The packages: an unsigned world with a picture, and a signed one (the
// test key, as src/packages/pkg.rs tests use).
const tmp = mkdtempSync(`${tmpdir()}/game-pack-e2e-`);
const KEY = Buffer.alloc(32, 7).toString('base64url');
const game = (name, config, update, view) => {
  mkdirSync(`${tmp}/${name}/assets`, { recursive: true });
  writeFileSync(`${tmp}/${name}/main.ys`, `!ys-0\n\ndefn config()::\n${config}  width: 160\n  height: 90\n  tick-rate: 60\n\n` +
    `defn init(env):\n  hash-map("n" 0)\n\ndefn update(s in):\n${update}\n\ndefn view(s):\n  vector:\n    ${view}\n`);
};
game('world', '  title: Packed world\n',
  '  n =: get(s "n") + 1\n  s2 =: assoc(s "n" n)\n  =>: if((n == 10) fx(s2 to-host(hash-map("hello" "from the pack"))) s2)',
  'hash-map("sprite" "dot" "x" 0 "y" 0 "w" 16 "h" 16)');
copyFileSync(`${root}examples/games/delve/assets/tiles.png`, `${tmp}/world/assets/dot.png`);
game('sworld', '  title: Signed world\n  id: example.org/sworld\n  version: 1.0.0\n',
  '  assoc(s "n" (get(s "n") + 1))', 'hash-map("rect" [0 0 4 4] "color" "#fff")');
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
}).listen(8766, '127.0.0.1');

// The hub: downloads both, hosts "world", and at tick 120 asks for it again
// by its hash and tries to forget it while it runs.
const hub = `${root}examples/games/zzp-hub`;
mkdirSync(hub, { recursive: true });
writeFileSync(`${hub}/main.ys`, `!ys-0

defn config()::
  title: Pack hub
  width: 320
  height: 180
  tick-rate: 60
  http:
  - localhost:8766

defn fetch(id name hash):
  hash-map("http" "get" "id" id "url" str("http://localhost:8766/" name ".gay") "as" "pack" "name" name "game" true "hash" hash)

defn init(env):
  fx:
    hash-map("t" 0 "got" [] "answers" hash-map())
    fetch("world" "world" nil)
    fetch("sworld" "sworld" nil)

defn heard(s in id):
  a =: get(get(in "http" hash-map()) id)
  =>: if(a assoc-in(s ["answers" id] a) s)

defn update(s in):
  aw =: get(get(in "http" hash-map()) "world")
  s1 =: assoc(s "t" (get(s "t") + 1) "got" concat(get(s "got") host-messages-of(in "w")))
  s2 =: reduce(fn([s id] heard(s in id)) s1 ["world" "sworld" "again"])
  h =: get-in(s2 ["answers" "world" "hash"])
  cond:
    (aw && get(aw "ok")): fx(s2 host-open-pack("w" get(aw "hash")) host-play("w"))
    ((get(s2 "t") == 120) && h): fx(s2 hash-map("pack-forget" h) fetch("again" "world" h))
    else: s2

defn view(s):
  vector:
    hash-map("rect" [0 0 10 10] "color" "#fff")
`);

const port = await freePort();
const server = spawn('python3', ['web/serve.py', String(port)], { cwd: root, stdio: 'ignore' });
const base = `http://localhost:${port}/web/`;
let failed = 0;
const check = (what, got, want) => {
  const ok = JSON.stringify(got) === JSON.stringify(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

const browser = await chromium.launch();
try {
  for (let i = 0; i < 100; i++) { try { if ((await fetch(base)).ok) break; } catch {} await new Promise((r) => setTimeout(r, 100)); }
  const p = await browser.newPage();
  const logs = [];
  p.on('console', (m) => logs.push(m.text()));
  // The signer's DID document, as its domain would serve it.
  await p.route('https://example.org/.well-known/did.json', (r) => r.fulfill({ body: DID, contentType: 'application/json', headers: { 'access-control-allow-origin': '*' } }));
  await p.goto(`${base}play.html#zzp-hub`);
  await p.waitForFunction(() => window.game?.hasState, null, { timeout: 120000 });
  // getState is async, so poll it from here.
  const until = async (what, f, secs = 60) => {
    let s;
    for (let t = Date.now(); Date.now() - t < secs * 1000; await new Promise((r) => setTimeout(r, 200))) {
      s = await p.evaluate(async () => window.game.getState());
      if (f(s)) return s;
    }
    check(what, s, 'something else');
    return s;
  };
  let s = await until('both answers come', (s) => s?.answers?.world && s?.answers?.sworld);
  const w = s.answers.world;
  check('the world: kept', [w.ok, w.pack, w.files, w.hash?.startsWith('sha256-'), w.signature], [true, 'world', 2, true, { verified: false, why: 'unsigned' }]);
  const sw = s.answers.sworld.signature;
  check('the signed world: verified', [sw?.verified, sw?.did, sw?.id, sw?.version], [true, 'did:web:example.org', 'example.org/sworld', '1.0.0']);
  s = await until('the hosted world talks to the hub', (s) => s?.got?.length >= 1);
  check('its message', s.got[0], { hello: 'from the pack' });
  const urls = await p.evaluate(() => {
    const h = window.game.hosts.games.get('w');
    return { err: h.problem, hosted: h.game.assetUrl('dot.png').protocol, hub: window.game.assetUrl('pack://world/dot.png').protocol };
  });
  check('its picture from memory', urls, { err: null, hosted: 'blob:', hub: 'blob:' });
  s = await until('asked again by its hash', (s) => s?.answers?.again);
  check('kept, no download', [s.answers.again.kept, s.answers.again.hash, 'size' in s.answers.again], [true, w.hash, false]);
  check('pack-forget keeps it while it runs', [logs.some((l) => /pack-forget\] not done/.test(l)), await p.evaluate((h) => window.game.keptGames.has(h), w.hash)], [true, true]);
  check('no draw problems', logs.filter((l) => /draw:|missing/.test(l)), []);
} finally {
  await browser.close();
  served.close();
  server.kill();
  rmSync(hub, { recursive: true, force: true });
  rmSync(tmp, { recursive: true, force: true });
}
if (failed) {
  console.log(`${failed} failed`);
  process.exit(1);
}
console.log('game pack e2e passed');
