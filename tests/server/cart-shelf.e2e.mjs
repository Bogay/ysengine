// node tests/server/cart-shelf.e2e.mjs: the cart-shelf app (the shelf
// package) on gay-server and on wrangler dev: accounts, uploading
// cartridges and game packages, the public and private shelves in
// gay-shelf/1 (docs/shelf-format.md), files, deleting, and what a shelf
// refuses (no token, not a .gay, an asset pack without cart.yaml, a
// category that isn't one, someone else's private shelf or cartridge).
// GAY_SERVER names the binary (target/release/gay-server by default),
// WRANGLER the wrangler to run (or on PATH); without wrangler only
// gay-server runs. cargo xtask check runs it.
import { spawn, execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { createServer } from 'node:net';
import { createHash } from 'node:crypto';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { skip } from '../../web/test-skip.mjs';

const here = fileURLToPath(new URL('.', import.meta.url));
const root = join(here, '../..');
const appDir = join(root, 'examples/server/cart-shelf');
const gayServer = resolve(process.env.GAY_SERVER || join(root, 'target/release/gay-server'));
if (!existsSync(gayServer)) {
  skip('server-binary', `no ${gayServer} (cargo build --release -p gay-server)`);
  process.exit(0);
}
const NOTE = readFileSync(join(appDir, 'test/note.gay'));
const PLAIN = readFileSync(join(appDir, 'test/plain.gay'));
// A signed game package (gay bundle --out hop.gay --sign), example.org/hop 1.0.0.
const HOP = readFileSync(join(appDir, 'test/hop.gay'));
const HOP_HASH = 'sha256-grJf30YL55YEP5n38Eh1EzCHhOq9cOskAQ5s6oQ9bfk=';
// note.gay's files hash (what gay pkg show prints, and http "as" "pack" pins).
const NOTE_HASH = 'sha256-wVzy7Q3VNJ53MlgAqzPs86DX+ryzOGltnDqMq6JN1kE=';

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

/** One request: {status, body (JSON or null), bytes, headers}. */
async function call(base, method, path, { token, json, bytes, headers } = {}) {
  const h = { ...(headers || {}) };
  if (token) h.authorization = `Bearer ${token}`;
  let body;
  if (json !== undefined) { h['content-type'] = 'application/json'; body = JSON.stringify(json); }
  if (bytes !== undefined) { h['content-type'] = 'application/octet-stream'; body = bytes; }
  const res = await fetch(base + path, { method, headers: h, body });
  const raw = Buffer.from(await res.arrayBuffer());
  let parsed = null;
  try { parsed = JSON.parse(raw.toString('utf8')); } catch { /* not JSON */ }
  return { status: res.status, body: parsed, bytes: raw, headers: res.headers };
}

const sha = (b) => createHash('sha256').update(b).digest('hex');

async function checks(base, where) {
  console.log(`## ${where}`);
  const ann = (await call(base, 'POST', '/api/accounts', { json: { name: 'ann', password: 'correct horse' } })).body.token;
  const bo = (await call(base, 'POST', '/api/accounts', { json: { name: 'bo', password: 'correct horse' } })).body.token;
  check('two accounts', [typeof ann, typeof bo], ['string', 'string']);

  check('an upload takes a token', (await call(base, 'POST', '/api/carts', { bytes: NOTE })).status, 401);
  const notGay = await call(base, 'POST', '/api/carts', { token: ann, bytes: Buffer.from('hello') });
  check('a file that is not a .gay', [notGay.status, /not a \.gay/.test(notGay.body.error)], [400, true]);
  const plain = await call(base, 'POST', '/api/carts', { token: ann, bytes: PLAIN });
  check('an asset pack without cart.yaml', [plain.status, /no cart\.yaml/.test(plain.body.error)], [400, true]);
  check('a shelf that is no code', (await call(base, 'POST', '/api/carts?shelf=mine', { token: ann, bytes: NOTE })).status, 400);

  const up = await call(base, 'POST', '/api/carts', { token: ann, bytes: NOTE });
  check('a cartridge on the public shelf', [up.status, up.body.name, up.body.title, up.body.hash, up.body.code], [201, 'note', 'A note for Ann', NOTE_HASH, null]);
  check('its url', up.body.url, `/carts/${up.body.id}.gay`);
  const shelf = await call(base, 'GET', '/shelf.json');
  check('a gay-shelf/1 shelf', [shelf.body.format, shelf.body.title, /^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$/.test(shelf.body.updated)], ['gay-shelf/1', 'Shelf', true]);
  const e = shelf.body.games[0];
  check('the shelf lists it', [shelf.body.games.length, e.kind, e.name, e.title, e.author, e.hash, e.url, e.id, e.updated, e.size],
    [1, 'assets', 'note', 'A note for Ann', 'Bo', NOTE_HASH, `carts/${up.body.id}.gay`, undefined, shelf.body.updated, NOTE.length]);

  check('a category that is not one', (await call(base, 'POST', '/api/carts?category=toy', { token: ann, bytes: HOP })).status, 400);
  const game = await call(base, 'POST', '/api/carts?category=tool&author=Ann', { token: ann, bytes: HOP });
  check('a game package on the shelf', [game.status, game.body.kind, game.body.name, game.body.title, game.body.hash], [201, 'game', 'hop', 'Hop', HOP_HASH]);
  const g0 = (await call(base, 'GET', '/shelf.json')).body.games[0];
  const g = Object.fromEntries(Object.entries(g0).sort(([a], [b]) => (a < b ? -1 : 1)));
  check('listed newest first, with what a launcher shows', g,
    { about: 'A square that hops when you press space.', author: 'Ann', category: 'tool', engine: '0.4', hash: HOP_HASH, id: 'example.org/hop',
      kind: 'game', name: 'hop', requires: [], signer: 'did:web:example.org', size: HOP.length, title: 'Hop', updated: g.updated,
      url: `carts/${game.body.id}.gay`, version: '1.0.0' });
  check('its file', sha((await call(base, 'GET', `/carts/${game.body.id}.gay`)).bytes), sha(HOP));
  // A release statement (docs/release-statements.md): the shelf passes it on; the engine checks the signature.
  const said = (seq, id = 'example.org/hop', did = 'did:web:example.org') => ({ format: 'gay-release/1',
    statement: JSON.stringify({ id, did, seq, expires: seq + 100, releases: [{ version: '1.0.0', hash: HOP_HASH }] }), key: `${did}#gay-1`, sig: 'c2ln' });
  check('a statement takes a token', (await call(base, 'PUT', '/api/releases', { json: said(100) })).status, 401);
  check('a statement that is not one', (await call(base, 'PUT', '/api/releases', { token: ann, json: { format: 'x' } })).status, 400);
  check('a statement of a game not on the shelf', (await call(base, 'PUT', '/api/releases', { token: ann, json: said(100, 'example.org/other') })).status, 404);
  check('a statement of someone else\'s game', (await call(base, 'PUT', '/api/releases', { token: bo, json: said(100) })).status, 404);
  check('a statement by another signer', (await call(base, 'PUT', '/api/releases', { token: ann, json: said(100, 'example.org/hop', 'did:web:example.com') })).status, 400);
  const put = await call(base, 'PUT', '/api/releases', { token: ann, json: said(100) });
  const at = `/carts/${game.body.id}.release.json`;
  check('a statement kept', [put.status, put.body.seq, put.body.url], [200, 100, at]);
  check('a statement that is not JSON', (await call(base, 'PUT', '/api/releases', { token: ann, json: { ...said(100), statement: '{' } })).status, 400);
  check('an older one is refused', (await call(base, 'PUT', '/api/releases', { token: ann, json: said(99) })).status, 409);
  check('a newer one replaces it', (await call(base, 'PUT', '/api/releases', { token: ann, json: said(101) })).status, 200);
  const rel = await call(base, 'GET', at);
  check('passed on as signed', [rel.status, rel.body.statement, rel.body.sig], [200, said(101).statement, 'c2ln']);
  check('the shelf entry names it', (await call(base, 'GET', '/shelf.json')).body.games[0].release, at.slice(1));
  check('no statement of a cartridge', (await call(base, 'GET', `/carts/${up.body.id}.release.json`)).status, 404);
  // Someone else uploads the same package to a private shelf, with a made-up statement: the owner's stays.
  const copy = (await call(base, 'POST', '/api/carts?shelf=new', { token: bo, bytes: HOP })).body;
  const made = await call(base, 'PUT', '/api/releases', { token: bo, json: said(9e9) });
  check('another account\'s statement is its own', [made.status, made.body.url], [200, `/s/${copy.code}/carts/${copy.id}.release.json`]);
  check('found with the code', (await call(base, 'GET', made.body.url)).body.statement, said(9e9).statement);
  check('and not without', (await call(base, 'GET', `/carts/${copy.id}.release.json`)).status, 404);
  check('the first one stays', (await call(base, 'GET', at)).body.statement, said(101).statement);
  check('and can still be replaced', (await call(base, 'PUT', '/api/releases', { token: ann, json: said(102) })).status, 200);
  check('the copy removed', (await call(base, 'DELETE', `/api/carts/${copy.id}`, { token: bo })).status, 204);
  check('removed again', (await call(base, 'DELETE', `/api/carts/${game.body.id}`, { token: ann })).status, 204);
  check('the shelf is open to games elsewhere', shelf.headers.get('access-control-allow-origin'), '*');
  const file = await call(base, 'GET', `/carts/${up.body.id}.gay`);
  check('the file is the upload', [file.status, sha(file.bytes)], [200, sha(NOTE)]);
  check('kept for good', file.headers.get('cache-control'), 'public, max-age=31536000, immutable');

  const priv = await call(base, 'POST', '/api/carts?shelf=new', { token: ann, bytes: NOTE });
  const code = priv.body.code;
  check('a new private shelf', [priv.status, /^[0-9a-f]{16}$/.test(code), priv.body.url], [201, true, `/s/${code}/carts/${priv.body.id}.gay`]);
  const more = await call(base, 'POST', `/api/carts?shelf=${code}`, { token: ann, bytes: NOTE });
  check('another cartridge on it', [more.status, more.body.code], [201, code]);
  check('someone else can not add to it', (await call(base, 'POST', `/api/carts?shelf=${code}`, { token: bo, bytes: NOTE })).status, 404);
  const ps = await call(base, 'GET', `/s/${code}/shelf.json`);
  check('the private shelf lists its two, newest first', ps.body.games.map((c) => c.url), [`carts/${more.body.id}.gay`, `carts/${priv.body.id}.gay`]);
  check('the public shelf does not', (await call(base, 'GET', '/shelf.json')).body.games.map((c) => c.url), [`carts/${up.body.id}.gay`]);
  check('a private file is under its code', sha((await call(base, 'GET', `/s/${code}/carts/${priv.body.id}.gay`)).bytes), sha(NOTE));
  check('not on the public shelf', (await call(base, 'GET', `/carts/${priv.body.id}.gay`)).status, 404);
  check('nor under another code', (await call(base, 'GET', `/s/0123456789abcdef/carts/${priv.body.id}.gay`)).status, 404);

  const mine = await call(base, 'GET', '/api/carts', { token: ann });
  check('your uploads, with codes', mine.body.games.map((c) => [c.n, c.code]), [[more.body.id, code], [priv.body.id, code], [up.body.id, null]]);
  check('none of bo', (await call(base, 'GET', '/api/carts', { token: bo })).body.games, []);

  check('bo can not delete ann\'s', (await call(base, 'DELETE', `/api/carts/${up.body.id}`, { token: bo })).status, 404);
  check('ann deletes one', (await call(base, 'DELETE', `/api/carts/${priv.body.id}`, { token: ann })).status, 204);
  check('the same bytes still download for the others', sha((await call(base, 'GET', `/s/${code}/carts/${more.body.id}.gay`)).bytes), sha(NOTE));
  await call(base, 'DELETE', `/api/carts/${more.body.id}`, { token: ann });
  check('an emptied private shelf is gone', (await call(base, 'GET', `/s/${code}/shelf.json`)).body.games, []);
  check('and can not be added to', (await call(base, 'POST', `/api/carts?shelf=${code}`, { token: ann, bytes: NOTE })).status, 404);
  await call(base, 'DELETE', `/api/carts/${up.body.id}`, { token: ann });
  check('the shelf is empty', (await call(base, 'GET', '/shelf.json')).body.games, []);
  check('and its file gone', (await call(base, 'GET', `/carts/${up.body.id}.gay`)).status, 404);
}

const state = mkdtempSync(join(tmpdir(), 'cart-shelf-e2e-'));
try {
  const port = await freePort();
  const base = `http://127.0.0.1:${port}`;
  const stop = await start('gay-server', gayServer, ['run', appDir, '--port', String(port), '--db', join(state, 'shelf.sqlite'), '--quiet'], { base });
  try {
    await checks(base, 'gay-server');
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
