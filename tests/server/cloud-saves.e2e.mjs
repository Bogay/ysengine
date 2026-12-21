// node tests/server/cloud-saves.e2e.mjs: the cloud-saves app on gay-server,
// driven over HTTP as the cloud-save package's requests would: accounts,
// tokens, link codes, versions and conflicts, limits, sign-out and delete.
// GAY_SERVER names the binary (target/release/gay-server by default); without
// it the test says so and passes. cargo xtask check runs it.
import { spawn } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { skip } from '../../web/test-skip.mjs';

const here = fileURLToPath(new URL('.', import.meta.url));
const root = join(here, '../..');
const appDir = join(root, 'examples/server/cloud-saves');
const bin = resolve(process.env.GAY_SERVER || join(root, 'target/release/gay-server'));
if (!existsSync(bin)) {
  skip('server-binary', `no ${bin} (cargo build --release -p gay-server)`);
  process.exit(0);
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

/** Run the app with these environment variables, call body(base), stop it. */
async function withServer(env, body) {
  const port = await freePort();
  const dir = mkdtempSync(join(tmpdir(), 'gay-cloud-saves-'));
  const child = spawn(bin, ['run', appDir, '--port', String(port), '--db', join(dir, 'db.sqlite')], {
    env: { ...process.env, ...env },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  let log = '';
  child.stdout.on('data', (d) => { log += d; });
  child.stderr.on('data', (d) => { log += d; });
  const base = `http://127.0.0.1:${port}`;
  try {
    for (let i = 0; ; i++) {
      try {
        await fetch(base + '/');
        break;
      } catch (e) {
        if (i > 100) throw new Error(`the server didn't start:\n${log}`);
        await new Promise((r) => setTimeout(r, 100));
      }
    }
    await body(base);
  } finally {
    child.kill('SIGTERM');
    await new Promise((r) => child.on('exit', r));
    rmSync(dir, { recursive: true, force: true });
  }
}

/** One request: {status, body, headers}. */
async function call(base, method, path, { token, body, headers } = {}) {
  const h = { ...(headers || {}) };
  if (token) h.authorization = `Bearer ${token}`;
  if (body !== undefined) h['content-type'] = 'application/json';
  const res = await fetch(base + path, { method, headers: h, body: body === undefined ? undefined : JSON.stringify(body) });
  const text = await res.text();
  let json = null;
  try { json = JSON.parse(text); } catch { /* not JSON */ }
  return { status: res.status, body: json, headers: res.headers };
}

await withServer({ PER_MINUTE: '4', SLOTS: '3', SLOT_KB: '1' }, async (base) => {
  const a = await call(base, 'POST', '/accounts', { body: {} });
  check('a new account', a.status, 201);
  check('its token', /^cs_[0-9a-f]{48}$/.test(a.body.token), true);
  const t = a.body.token;
  check('who', (await call(base, 'GET', '/account', { token: t })).body, { account: a.body.account });
  check('no token is a 401', (await call(base, 'GET', '/games/g/saves')).status, 401);
  check('a 401 still has CORS', (await call(base, 'GET', '/account')).headers.get('access-control-allow-origin'), '*');
  check('a wrong token is a 401', (await call(base, 'GET', '/account', { token: 'cs_nope' })).status, 401);

  check('no saves yet', (await call(base, 'GET', '/games/g/saves', { token: t })).body, {});
  const v1 = await call(base, 'POST', '/games/g/saves/main', { token: t, body: { data: { level: 1 }, base: 0 } });
  check('a new slot is version 1', [v1.status, v1.body.version], [200, 1]);
  const again = await call(base, 'POST', '/games/g/saves/main', { token: t, body: { data: { level: 9 }, base: 0 } });
  check('base 0 on a slot that exists is a 409 with the slot', [again.status, again.body.version, again.body.data], [409, 1, { level: 1 }]);
  const v2 = await call(base, 'POST', '/games/g/saves/main', { token: t, body: { data: { level: 2 }, base: 1 } });
  check('the right base writes version 2', [v2.status, v2.body.version], [200, 2]);
  const stale = await call(base, 'POST', '/games/g/saves/main', { token: t, body: { data: { level: 3 }, base: 1 } });
  check('a stale base is a 409', [stale.status, stale.body.version, stale.body.data], [409, 2, { level: 2 }]);
  const lww = await call(base, 'POST', '/games/g/saves/main', { token: t, body: { data: { level: 4 } } });
  check('no base: last write wins', [lww.status, lww.body.version], [200, 3]);
  check('one slot', (await call(base, 'GET', '/games/g/saves/main', { token: t })).body.data, { level: 4 });
  check('a missing slot is a 404', (await call(base, 'GET', '/games/g/saves/other', { token: t })).status, 404);
  check('the list has versions only', Object.keys((await call(base, 'GET', '/games/g/saves', { token: t })).body.main).sort(), ['at', 'version']);
  check('?slot= adds the data', (await call(base, 'GET', '/games/g/saves?slot=main', { token: t })).body.main.data, { level: 4 });

  const del = await call(base, 'POST', '/games/g/saves/main', { token: t, body: { data: null, base: 3 } });
  check('null deletes, as a new version', [del.status, del.body.version], [200, 4]);
  check('a deleted slot lists with null data', (await call(base, 'GET', '/games/g/saves?slot=main', { token: t })).body, { main: { version: 4, at: del.body.at, data: null } });

  check('a slot name with a dot is a 404', (await call(base, 'POST', '/games/g/saves/a.b', { token: t, body: { data: 1 } })).status, 404);
  check('no data is a 400', (await call(base, 'POST', '/games/g/saves/x', { token: t, body: { base: 0 } })).status, 400);
  check('a bad base is a 400', (await call(base, 'POST', '/games/g/saves/x', { token: t, body: { data: 1, base: -1 } })).status, 400);
  check('over SLOT_KB is a 413', (await call(base, 'POST', '/games/g/saves/x', { token: t, body: { data: 'x'.repeat(1100) } })).status, 413);
  await call(base, 'POST', '/games/g/saves/s2', { token: t, body: { data: 2 } });
  await call(base, 'POST', '/games/other/saves/s3', { token: t, body: { data: 3 } });
  check('SLOTS counts every game of the account', (await call(base, 'POST', '/games/g/saves/s4', { token: t, body: { data: 4 } })).status, 507);
  check('a slot that exists still writes', (await call(base, 'POST', '/games/g/saves/s2', { token: t, body: { data: 5 } })).status, 200);
  check('games are apart', Object.keys((await call(base, 'GET', '/games/other/saves', { token: t })).body), ['s3']);

  // A second device: a code from the first, typed any way.
  const c = await call(base, 'POST', '/account/link-code', { token: t });
  check('a link code', [c.status, /^[0-9A-F]{5}-[0-9A-F]{5}$/.test(c.body.code)], [201, true]);
  const typed = c.body.code.toLowerCase().replace('-', ' ');
  const b = await call(base, 'POST', '/accounts', { body: { code: typed } });
  check('the code signs the second device in', [b.status, b.body.account], [201, a.body.account]);
  check('with a token of its own', b.body.token !== t, true);
  check('which sees the same saves', (await call(base, 'GET', '/games/g/saves/s2', { token: b.body.token })).body.data, 5);
  check('a code works once', (await call(base, 'POST', '/accounts', { body: { code: typed } })).status, 404);
  check('a code that is not text is a 400', (await call(base, 'POST', '/accounts', { body: { code: 7 } })).status, 400);

  check('the 4th try this minute', (await call(base, 'POST', '/accounts', { body: {} })).status, 201);
  check('PER_MINUTE: the 5th is a 429', (await call(base, 'POST', '/accounts', { body: {} })).status, 429);

  // Sign-out forgets only that token; delete forgets the account.
  check('sign out', (await call(base, 'POST', '/account/sign-out', { token: b.body.token })).body, { 'signed-out': true });
  check('the signed-out token is a 401', (await call(base, 'GET', '/account', { token: b.body.token })).status, 401);
  check('the other still works', (await call(base, 'GET', '/account', { token: t })).status, 200);
  check('delete the account', (await call(base, 'POST', '/account/delete', { token: t })).body, { deleted: 3 });
  check('its token is gone', (await call(base, 'GET', '/account', { token: t })).status, 401);
});

await withServer({ SIGNUP_KEY: 'open-sesame', ALLOW_ORIGIN: 'https://game.example' }, async (base) => {
  check('SIGNUP_KEY: no key is a 401', (await call(base, 'POST', '/accounts', { body: {} })).status, 401);
  check('a wrong key is a 401', (await call(base, 'POST', '/accounts', { body: {}, token: 'nope' })).status, 401);
  const a = await call(base, 'POST', '/accounts', { body: {}, token: 'open-sesame' });
  check('the key makes an account', a.status, 201);
  check('ALLOW_ORIGIN', a.headers.get('access-control-allow-origin'), 'https://game.example');
  const pre = await call(base, 'OPTIONS', '/games/g/saves/main', { headers: { origin: 'https://game.example', 'access-control-request-method': 'POST' } });
  check('a preflight', [pre.status, pre.headers.get('access-control-allow-headers')], [204, 'content-type, authorization']);
  const c = await call(base, 'POST', '/account/link-code', { token: a.body.token });
  check('a code needs no key', (await call(base, 'POST', '/accounts', { body: { code: c.body.code } })).status, 201);
});

console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
