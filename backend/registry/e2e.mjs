// node backend/registry/e2e.mjs: the registry app on gay-server and on
// wrangler dev, driven by gay-engine pkg (publish, search, add reg:, update)
// and by fetch (what pkg doesn't send: other accounts, yanks, owners, a
// wrong name or version, a file that isn't a package).
// GAY_SERVER and GAY_ENGINE name the binaries (target/release/... by
// default), WRANGLER the wrangler to run; without them the test says so and
// passes. scripts/check.sh runs it.
import { spawn, execFileSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = fileURLToPath(new URL('.', import.meta.url));
const root = join(here, '../..');
const gayServer = resolve(process.env.GAY_SERVER || join(root, 'target/release/gay-server'));
const gayEngine = resolve(process.env.GAY_ENGINE || join(root, 'target/release/gay-engine'));
for (const bin of [gayServer, gayEngine]) {
  if (!existsSync(bin)) {
    console.log(`skip: no ${bin} (cargo build --release)`);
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

// gay-engine pkg ...: [exit code, output].
function pkg(args, env = {}) {
  try {
    const out = execFileSync(gayEngine, ['pkg', ...args], { encoding: 'utf8', env: { ...process.env, RUST_BACKTRACE: '0', ...env }, stdio: ['pipe', 'pipe', 'pipe'] });
    return [0, out];
  } catch (e) {
    return [e.status, `${e.stdout}${e.stderr}`];
  }
}

const state = mkdtempSync(join(tmpdir(), 'registry-e2e-'));

// trail 1.0.0 (test/trail), 1.1.0 and 2.0.0, each a folder pkg publish packs.
function version(v) {
  const dir = join(state, `trail-${v}`);
  rmSync(dir, { recursive: true, force: true });
  cpSync(join(here, 'test/trail'), dir, { recursive: true });
  const yaml = readFileSync(join(dir, 'plugin.yaml'), 'utf8').replace('"1.0.0"', `"${v}"`);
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
  const [s2, again] = await call('POST', '/api/tokens', { body: { name: 'ann', password: 'correct horse' } });
  check(`${where}: another token for the same account`, [s2, again.name], [200, 'ann']);

  // gay-engine pkg publish: packs, sends, and the registry checks it again.
  const reg = ['--registry', base];
  let [code, out] = pkg(['publish', join(here, 'test/trail'), ...reg]);
  check(`${where}: pkg publish wants a token`, [code !== 0, /token/.test(out)], [true, true]);
  [code, out] = pkg(['publish', join(here, 'test/trail'), ...reg], { GAY_REGISTRY_TOKEN: ann.token });
  check(`${where}: pkg publish trail 1.0.0`, [code, out.trim()], [0, `published trail 1.0.0 to ${base}`]);
  [code, out] = pkg(['publish', join(here, 'test/trail'), ...reg], { GAY_REGISTRY_TOKEN: ann.token });
  check(`${where}: a version only once`, [code !== 0, /published already/.test(out)], [true, true]);
  [code, out] = pkg(['publish', version('1.1.0'), ...reg], { GAY_REGISTRY_TOKEN: bob.token });
  check(`${where}: another account can't publish it`, [code !== 0, /belongs to other accounts/.test(out)], [true, true]);
  [code] = pkg(['publish', version('1.1.0'), ...reg], { GAY_REGISTRY_TOKEN: ann.token });
  check(`${where}: pkg publish trail 1.1.0`, code, 0);

  // What pkg wouldn't send.
  const gay = new Uint8Array(readFileSync(join(here, 'test/trail-1.0.0.gay')));
  let [s, a] = await call('PUT', '/packages/Trail', { token: ann.token, body: gay });
  check(`${where}: a package's name is what it calls itself`, [s, a.error], [400, 'the package calls itself trail, not Trail']);
  [s, a] = await call('PUT', '/packages/trail', { token: ann.token, body: gay, headers: { 'x-gay-version': '9.0.0' } });
  check(`${where}: x-gay-version has to match`, [s, a.error], [400, 'the package is version 1.0.0, not 9.0.0']);
  [s, a] = await call('PUT', '/packages/trail', { token: ann.token, body: new TextEncoder().encode('not a zip') });
  check(`${where}: a file that isn't a package`, [s, a.ok], [400, false]);
  [s] = await call('PUT', '/packages/trail', { body: gay });
  check(`${where}: publishing takes a token`, s, 401);

  // Reading: the index, search, files.
  [s, a] = await call('GET', '/index/trail.json');
  check(`${where}: the index`, [s, a.name, a.versions.map((v) => [v.version, v.file, v.yanked, v.engine])],
    [200, 'trail', [['1.0.0', 'files/trail/1.0.0.gay', false, '0.3'], ['1.1.0', 'files/trail/1.1.0.gay', false, '0.3']]]);
  const [sf, file, fh] = await call('GET', '/files/trail/1.0.0.gay');
  check(`${where}: the file, unchanged and cached for good`, [sf, Buffer.from(file).equals(Buffer.from(gay)), fh.get('cache-control')],
    [200, true, 'public, max-age=31536000, immutable']);
  [code, out] = pkg(['search', 'dotted', ...reg]);
  check(`${where}: pkg search`, [code, out.trim().split('\n')[0].split(/\s+/).slice(0, 2)], [0, ['trail', '1.1.0']]);

  // pkg add reg: and update, into a game.
  const game = join(state, `game-${where}`);
  mkdirSync(game, { recursive: true });
  writeFileSync(join(game, 'main.ys'), '!ys-0\ndefn init(): {}\n');
  [code, out] = pkg(['add', game, 'reg:trail@^1', ...reg]);
  check(`${where}: pkg add reg:trail@^1`, [code, out.trim()], [0, `added trail 1.1.0 from ${base}`]);
  check(`${where}: its files`, existsSync(join(game, 'plugins/trail/10-trail.ys')), true);

  // Yanking: the newest version that isn't yanked is picked.
  [s, a] = await call('POST', '/packages/trail/1.1.0/yank', { token: bob.token });
  check(`${where}: only an owner yanks`, s, 404);
  [s, a] = await call('POST', '/packages/trail/1.1.0/yank', { token: ann.token });
  check(`${where}: yank 1.1.0`, [s, a], [200, { ok: true, yanked: true }]);
  const game2 = join(state, `game2-${where}`);
  mkdirSync(game2, { recursive: true });
  writeFileSync(join(game2, 'main.ys'), '!ys-0\ndefn init(): {}\n');
  [code, out] = pkg(['add', game2, 'reg:trail@^1', ...reg]);
  check(`${where}: a yanked version isn't picked`, [code, out.trim()], [0, `added trail 1.0.0 from ${base}`]);
  [s, a] = await call('POST', '/packages/trail/1.1.0/yank', { token: ann.token, body: { yanked: false } });
  check(`${where}: and put back`, a, { ok: true, yanked: false });

  // Owners.
  [s, a] = await call('POST', '/packages/trail/owners', { token: ann.token, body: { name: 'bob' } });
  check(`${where}: an owner adds one`, [s, a], [200, { ok: true }]);
  [s, a] = await call('GET', '/packages/trail/owners');
  check(`${where}: the owners`, a, { owners: ['ann', 'bob'] });
  [code, out] = pkg(['publish', version('2.0.0'), ...reg], { GAY_REGISTRY_TOKEN: bob.token });
  check(`${where}: and they can publish`, [code, out.trim()], [0, `published trail 2.0.0 to ${base}`]);
  [code, out] = pkg(['update', game2, ...reg]);
  check(`${where}: update stays in ^1`, [code, /1\.1\.0/.test(out)], [0, true]);
}

try {
  const port = await freePort();
  const app = `http://127.0.0.1:${port}`;
  const stop = await start('gay-server', gayServer, ['run', here, '--port', String(port), '--db', join(state, 'app.sqlite'), '--quiet'],
    { base: app, env: process.env });
  try {
    await checks(app, 'gay-server');
  } finally {
    await stop();
  }

  const wrangler = findWrangler();
  if (!wrangler) {
    console.log('skip: the Worker (no wrangler: WRANGLER=path, or on PATH)');
  } else {
    const dist = join(state, 'dist');
    execFileSync(gayServer, ['build', here, '--target', 'workers', '--out', dist], { stdio: 'inherit' });
    const wport = await freePort();
    const wapp = `http://127.0.0.1:${wport}`;
    const args = ['dev', '--port', String(wport), '--ip', '127.0.0.1', '--persist-to', join(state, 'wrangler'), '--show-interactive-dev-session=false'];
    const wstop = await start('Worker (wrangler dev)', wrangler, args,
      { cwd: dist, base: wapp, env: { ...process.env, CI: '1', WRANGLER_SEND_METRICS: 'false' } });
    try {
      await checks(wapp, 'Worker');
    } finally {
      await wstop();
    }
  }
} finally {
  rmSync(state, { recursive: true, force: true });
}
console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
