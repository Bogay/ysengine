// node tests/server/registry.e2e.mjs: the registry app on gay-server and on
// wrangler dev, driven by gay pkg (publish, search, add reg:, update)
// and by fetch (what pkg doesn't send: other accounts, yanks, owners, a
// wrong name or version, a file that isn't a package, a bad signature).
// A DID server here gives example.org's DID document (the test key, a seed
// of 32 sevens) to the registry and to pkg.
// GAY_SERVER and GAY_ENGINE name the binaries (target/release/... by
// default), WRANGLER the wrangler to run; without them the test says so and
// passes. cargo xtask check runs it.
import { spawn, execFileSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:net';
import { createPrivateKey, sign } from 'node:crypto';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { skip } from '../../web/test-skip.mjs';

const here = fileURLToPath(new URL('.', import.meta.url));
const root = join(here, '../..');
const appDir = join(root, 'examples/server/registry');
const gayServer = resolve(process.env.GAY_SERVER || join(root, 'target/release/gay-server'));
const gayEngine = resolve(process.env.GAY_ENGINE || join(root, 'target/release/gay'));
for (const bin of [gayServer, gayEngine]) {
  if (!existsSync(bin)) {
    skip('server-binary', `no ${bin} (cargo build --release)`);
    process.exit(0);
  }
}

function findWrangler() {
  if (process.env.WRANGLER) return process.env.WRANGLER;
  try {
    return execFileSync('sh', ['-c', 'command -v wrangler'], { encoding: 'utf8' }).trim() || null;
  } catch {
    return null;
  }
}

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

async function start(name, cmd, args, opts) {
  const child = spawn(cmd, args, { stdio: ['ignore', 'pipe', 'pipe'], ...opts });
  let log = '';
  child.stdout.on('data', (d) => { log += d; });
  child.stderr.on('data', (d) => { log += d; });
  const until = Date.now() + 90_000;
  for (;;) {
    try {
      await fetch(opts.base);
      break;
    } catch {
      if (Date.now() > until || child.exitCode !== null) throw new Error(`${name} didn't start:\n${log}`);
      await new Promise((ok) => setTimeout(ok, 300));
    }
  }
  console.log(`# ${name}`);
  return async () => {
    child.kill('SIGINT');
    await new Promise((ok) => { child.once('exit', ok); setTimeout(ok, 5000); });
    if (failed) console.log(log);
  };
}

// gay pkg ...: [exit code, output].
function pkg(args, env = {}) {
  try {
    const out = execFileSync(gayEngine, ['pkg', ...args], { encoding: 'utf8', env: { ...process.env, RUST_BACKTRACE: '0', ...env }, stdio: ['pipe', 'pipe', 'pipe'] });
    return [0, out];
  } catch (e) {
    return [e.status, `${e.stdout}${e.stderr}`];
  }
}

const state = mkdtempSync(join(tmpdir(), 'registry-e2e-'));

// The test signing key (base64url of 32 sevens) and its public half.
const SIGNING_KEY = 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc';
const TEST_KEY = 'z6MkvDqGT54cXesYGvABpF1UapVNwjCqRcafi4Px6Thv5T3Z';
const OTHER_KEY = 'z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK';

// A yank signed with the test key, as gay pkg yank sends it
// (crates/gay-formats/src/package.rs yank_message).
function signedYank(id, version, yanked) {
  const der = Buffer.concat([Buffer.from('302e020100300506032b657004220420', 'hex'), Buffer.from(SIGNING_KEY, 'base64url')]);
  const key = createPrivateKey({ key: der, format: 'der', type: 'pkcs8' });
  const time = Date.now();
  const sig = sign(null, Buffer.from(`gay-package-yank 1\n${id}\n${version}\n${yanked}\n${time}\n`), key).toString('base64url');
  return { yanked, time, did: 'did:web:example.org', key: 'did:web:example.org#gay-1', sig };
}

// <domain>/did.json: the test key, except wrongkey.example's. Its own
// process: pkg runs synchronously here, while the registry asks it.
async function didServer(port) {
  const code = `
    const did = (d, key) => ({ id: 'did:web:' + d, verificationMethod: [{ id: 'did:web:' + d + '#gay-1', type: 'Multikey',
      controller: 'did:web:' + d, publicKeyMultibase: key }], assertionMethod: ['did:web:' + d + '#gay-1'] });
    require('node:http').createServer((req, res) => {
      const m = req.url.match(/^\\/([a-z0-9.-]+)\\/did\\.json$/);
      if (!m) { res.writeHead(404); res.end(); return; }
      res.writeHead(200, { 'content-type': 'application/json' });
      res.end(JSON.stringify(did(m[1], m[1] === 'wrongkey.example' ? '${OTHER_KEY}' : '${TEST_KEY}')));
    }).listen(${port}, '127.0.0.1');`;
  const child = spawn(process.execPath, ['-e', code], { stdio: 'inherit' });
  const until = Date.now() + 10_000;
  for (;;) {
    try {
      await fetch(`http://127.0.0.1:${port}/x`);
      return child;
    } catch {
      if (Date.now() > until) throw new Error('the DID server did not start');
      await new Promise((ok) => setTimeout(ok, 100));
    }
  }
}

// trail 1.0.0 (test/trail), 1.1.0 and 2.0.0, each a folder pkg publish packs;
// `id` gives it another plugin.yaml id:.
function version(v, id) {
  const dir = join(state, `trail-${v}${id ? `-${id.replace(/\W/g, '')}` : ''}`);
  rmSync(dir, { recursive: true, force: true });
  cpSync(join(appDir, 'test/trail'), dir, { recursive: true });
  let yaml = readFileSync(join(dir, 'plugin.yaml'), 'utf8').replace('"1.0.0"', `"${v}"`);
  if (id) yaml = yaml.replace('id: example.org/trail', `id: ${id}\nprefix: trail`).replace('name: trail', `name: ${id.split('/')[1]}`);
  writeFileSync(join(dir, 'plugin.yaml'), yaml);
  return dir;
}

async function checks(base, where) {
  const call = async (method, path, { token, body, headers = {} } = {}) => {
    const h = { ...headers };
    if (token) h.authorization = `Bearer ${token}`;
    if (body !== undefined && !(body instanceof Uint8Array)) {
      h['content-type'] = 'application/json';
      body = JSON.stringify(body);
    }
    const r = await fetch(base + path, { method, headers: h, body });
    const type = r.headers.get('content-type') || '';
    const data = type.includes('json') ? await r.json() : new Uint8Array(await r.arrayBuffer());
    return [r.status, data, r.headers];
  };

  const [s1, ann] = await call('POST', '/api/accounts', { body: { name: 'ann', password: 'correct horse' } });
  check(`${where}: an account and its token`, [s1, ann.ok], [201, true]);
  const [, bob] = await call('POST', '/api/accounts', { body: { name: 'bob', password: 'correct horse' } });
  const [, carol] = await call('POST', '/api/accounts', { body: { name: 'carol', password: 'correct horse' } });
  const [s2, again] = await call('POST', '/api/tokens', { body: { name: 'ann', password: 'correct horse' } });
  check(`${where}: another token for the same account`, [s2, again.name], [200, 'ann']);

  // gay pkg publish: signs, packs, sends, and the registry checks
  // the signature against example.org's DID document.
  const reg = ['--registry', base];
  const ID = 'example.org/trail';
  let [code, out] = pkg(['publish', join(appDir, 'test/trail'), ...reg]);
  check(`${where}: pkg publish wants a token`, [code !== 0, /token/.test(out)], [true, true]);
  [code, out] = pkg(['publish', join(appDir, 'test/trail'), ...reg], { GAY_REGISTRY_TOKEN: ann.token });
  check(`${where}: pkg publish ${ID} 1.0.0`, [code, out.trim()], [0, `published ${ID} 1.0.0 to ${base}`]);
  [code, out] = pkg(['publish', join(appDir, 'test/trail'), ...reg], { GAY_REGISTRY_TOKEN: ann.token });
  check(`${where}: a version only once`, [code !== 0, /published already/.test(out)], [true, true]);
  [code, out] = pkg(['publish', version('1.1.0'), ...reg], { GAY_REGISTRY_TOKEN: bob.token });
  check(`${where}: the owner's signature is what counts, not the account`, [code, out.trim()], [0, `published ${ID} 1.1.0 to ${base}`]);
  [code, out] = pkg(['publish', version('1.0.0', 'wrongkey.example/trail'), ...reg], { GAY_REGISTRY_TOKEN: ann.token });
  check(`${where}: a signature the owner's DID document doesn't back`, [code !== 0, /signature does not check out/.test(out)], [true, true]);
  [code, out] = pkg(['publish', version('1.0.0', 'example.org/tra-il'), ...reg], { GAY_REGISTRY_TOKEN: ann.token });
  check(`${where}: a look-alike name`, [code !== 0, /looks too much like example.org\/trail/.test(out)], [true, true]);

  // What pkg wouldn't send.
  const gay = new Uint8Array(readFileSync(join(appDir, 'test/trail-1.0.0.gay')));
  let [s, a] = await call('PUT', '/packages/example.org/Trail', { token: ann.token, body: gay });
  check(`${where}: a package's id is what it calls itself`, [s, a.error], [400, 'the package is example.org/trail, not example.org/Trail (plugin.yaml id:)']);
  [s, a] = await call('PUT', `/packages/${ID}`, { token: ann.token, body: gay, headers: { 'x-gay-version': '9.0.0' } });
  check(`${where}: x-gay-version has to match`, [s, a.error], [400, 'the package is version 1.0.0, not 9.0.0']);
  [s, a] = await call('PUT', `/packages/${ID}`, { token: ann.token, body: new TextEncoder().encode('not a zip') });
  check(`${where}: a file that isn't a package`, [s, a.ok], [400, false]);
  const unsigned = join(state, 'unsigned.gay');
  pkg(['pack', version('3.0.0'), '--out', unsigned]);
  [s, a] = await call('PUT', `/packages/${ID}`, { token: ann.token, body: new Uint8Array(readFileSync(unsigned)) });
  check(`${where}: an unsigned package`, [s, /is not signed/.test(a.error)], [400, true]);
  [s] = await call('PUT', `/packages/${ID}`, { body: gay });
  check(`${where}: publishing takes a token`, s, 401);

  // Reading: the index, search, files.
  [s, a] = await call('GET', `/index/${ID}.json`);
  check(`${where}: the index`, [s, a.name, a.versions.map((v) => [v.version, v.file, v.yanked, v.engine])],
    [200, ID, [['1.0.0', `files/${ID}/1.0.0.gay`, false, '0.3'], ['1.1.0', `files/${ID}/1.1.0.gay`, false, '0.3']]]);
  // What pkg publish sent: test/trail packed and signed by this gay-engine
  // (test/trail-1.0.0.gay is the same unless the .gay format moved on).
  const sent = join(state, 'sent.gay');
  pkg(['pack', join(appDir, 'test/trail'), '--sign', '--out', sent]);
  const [sf, file, fh] = await call('GET', `/files/${ID}/1.0.0.gay`);
  check(`${where}: the file, unchanged and cached for good`, [sf, Buffer.from(file).equals(readFileSync(sent)), fh.get('cache-control')],
    [200, true, 'public, max-age=31536000, immutable']);
  [code, out] = pkg(['search', 'dotted', ...reg]);
  check(`${where}: pkg search`, [code, out.trim().split('\n')[0].split(/\s+/).slice(0, 2)], [0, [ID, '1.1.0']]);

  // pkg add reg: and update, into a game; the lock names the owner.
  const game = join(state, `game-${where}`);
  mkdirSync(game, { recursive: true });
  writeFileSync(join(game, 'main.ys'), '!ys-0\ndefn init(): {}\n');
  [code, out] = pkg(['add', game, `reg:${ID}@^1`, ...reg]);
  check(`${where}: pkg add reg:${ID}@^1`, [code, out.includes(`added trail 1.1.0 from ${base}`)], [0, true]);
  check(`${where}: its files`, existsSync(join(game, 'plugins/trail/10-trail.ys')), true);
  check(`${where}: its owner in the lock`, /"owner": "did:web:example.org"/.test(readFileSync(join(game, 'plugins.lock'), 'utf8')), true);

  // Yanking: the owner signs it (pkg yank), whichever account sends it;
  // the newest version that isn't yanked is picked.
  [s, a] = await call('POST', `/packages/${ID}/1.1.0/yank`, { token: ann.token });
  check(`${where}: an unsigned yank, even from a publisher`, [s, /is signed by did:web:example.org/.test(a.error)], [400, true]);
  [s, a] = await call('POST', `/packages/${ID}/1.1.0/yank`, { token: ann.token,
    body: { yanked: true, time: Date.now() - 3_600_000, did: 'did:web:example.org', key: 'did:web:example.org#gay-1', sig: 'AAAA' } });
  check(`${where}: a yank signed an hour ago`, [s, /too long ago/.test(a.error)], [400, true]);
  [code, out] = pkg(['yank', 'wrongkey.example/trail@1.1.0', ...reg], { GAY_REGISTRY_TOKEN: carol.token });
  check(`${where}: a yank the owner's DID document doesn't back`, [code !== 0, /signature/.test(out)], [true, true]);
  [code, out] = pkg(['yank', `${ID}@1.1.0`, ...reg], { GAY_REGISTRY_TOKEN: carol.token });
  check(`${where}: pkg yank ${ID}@1.1.0`, [code, out.trim()], [0, `yanked ${ID} 1.1.0 at ${base}`]);
  const game2 = join(state, `game2-${where}`);
  mkdirSync(game2, { recursive: true });
  writeFileSync(join(game2, 'main.ys'), '!ys-0\ndefn init(): {}\n');
  [code, out] = pkg(['add', game2, `reg:${ID}@^1`, ...reg]);
  check(`${where}: a yanked version isn't picked`, [code, out.includes(`added trail 1.0.0 from ${base}`)], [0, true]);
  [code, out] = pkg(['yank', `${ID}@1.1.0`, '--undo', ...reg], { GAY_REGISTRY_TOKEN: carol.token });
  check(`${where}: and put back`, [code, out.trim()], [0, `put back ${ID} 1.1.0 at ${base}`]);
  // A signed yank works once: sent again, it is a replay.
  const body = signedYank(ID, '1.1.0', true);
  [s, a] = await call('POST', `/packages/${ID}/1.1.0/yank`, { token: ann.token, body });
  check(`${where}: a signed yank`, [s, a], [200, { ok: true, yanked: true }]);
  [s, a] = await call('POST', `/packages/${ID}/1.1.0/yank`, { token: ann.token, body });
  check(`${where}: sent again, a replay`, [s, /used already/.test(a.error)], [409, true]);
  [code] = pkg(['yank', `${ID}@1.1.0`, '--undo', ...reg], { GAY_REGISTRY_TOKEN: carol.token });
  check(`${where}: put back again`, code, 0);

  // Owners: the accounts that published what example.org signed.
  [s, a] = await call('GET', '/owners/example.org');
  check(`${where}: the owner's publishers`, a, { owner: 'did:web:example.org', accounts: ['ann', 'bob'] });
  [code, out] = pkg(['publish', version('2.0.0'), ...reg], { GAY_REGISTRY_TOKEN: bob.token });
  check(`${where}: 2.0.0`, [code, out.trim()], [0, `published ${ID} 2.0.0 to ${base}`]);
  [code, out] = pkg(['update', game2, ...reg]);
  check(`${where}: update stays in ^1`, [code, /1\.1\.0/.test(out)], [0, true]);
}

const dport = await freePort();
const dids = await didServer(dport);
const didWeb = `http://127.0.0.1:${dport}`;
// pkg signs with the test key and asks this DID server.
process.env.GAY_SIGNING_KEY = SIGNING_KEY;
process.env.GAY_DID_WEB = didWeb;

try {
  const port = await freePort();
  const app = `http://127.0.0.1:${port}`;
  const stop = await start('gay-server', gayServer, ['run', appDir, '--port', String(port), '--db', join(state, 'app.sqlite'), '--quiet', '--fetch-also', `127.0.0.1:${dport}`],
    { base: app, env: { ...process.env, DID_WEB: didWeb } });
  try {
    await checks(app, 'gay-server');
  } finally {
    await stop();
  }

  const wrangler = findWrangler();
  if (!wrangler) {
    skip('wrangler', 'the Worker: no wrangler (WRANGLER=path, or on PATH)');
  } else {
    const dist = join(state, 'dist');
    execFileSync(gayServer, ['build', appDir, '--target', 'workers', '--out', dist], { stdio: 'inherit' });
    const wport = await freePort();
    const wapp = `http://127.0.0.1:${wport}`;
    const args = ['dev', '--port', String(wport), '--ip', '127.0.0.1', '--persist-to', join(state, 'wrangler'), '--show-interactive-dev-session=false',
      '--var', `DID_WEB:${didWeb}`, '--var', `GAY_FETCH_ALSO:127.0.0.1:${dport}`];
    const wstop = await start('Worker (wrangler dev)', wrangler, args,
      { cwd: dist, base: wapp, env: { ...process.env, CI: '1', WRANGLER_SEND_METRICS: 'false' } });
    try {
      await checks(wapp, 'Worker');
    } finally {
      await wstop();
    }
  }
} finally {
  dids.kill();
  rmSync(state, { recursive: true, force: true });
}
console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
