// node plugins/auth/e2e.mjs: the auth package's test-app signing in with
// the fake GitHub (plugins/auth/fake-github), and with the same fake as an
// OpenID Connect provider, over real HTTP with cookies:
// on gay-server, and as a Cloudflare Worker under `wrangler dev`. The fake
// always runs on gay-server; --fetch-also (GAY_FETCH_ALSO on the Worker)
// lets the app reach it.
//
// GAY_SERVER (default target/release/gay-server) runs the native one; the
// Worker needs wrangler (WRANGLER=path, or on PATH) and is skipped without
// it (and builds the wasm module, which needs the wasm32-unknown-unknown target).
import { spawn, execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { skip } from '../../web/test-skip.mjs';

const here = fileURLToPath(new URL('.', import.meta.url));
const root = join(here, '../..');
const appDir = join(here, 'test-app');
const fakeDir = join(here, 'fake-github');
const gayServer = resolve(process.env.GAY_SERVER || join(root, 'target/release/gay-server'));
if (!existsSync(gayServer)) {
  skip('server-binary', `no ${gayServer} (cargo build --release -p gay-server)`);
  process.exit(0);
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
// JSON with map keys sorted (YS maps keep no order).
const canon = (v) => JSON.stringify(v, (_, x) => (x && typeof x === 'object' && !Array.isArray(x) ? Object.fromEntries(Object.entries(x).sort()) : x));
const check = (what, got, want) => {
  const ok = canon(got) === canon(want);
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`}`);
};

// Start a server, wait until it answers, and give back a stop function.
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

// A browser: its cookies, kept per host, sent back to the same host.
class Browser {
  constructor() { this.jar = new Map(); }
  async go(url, init = {}) {
    const u = new URL(url);
    const jar = this.jar.get(u.host) ?? new Map();
    const headers = { ...(init.headers ?? {}) };
    if (jar.size) headers.cookie = [...jar].map(([k, v]) => `${k}=${v}`).join('; ');
    const r = await fetch(u, { ...init, headers, redirect: 'manual' });
    for (const c of r.headers.getSetCookie()) {
      const [pair, ...attrs] = c.split('; ');
      const at = pair.indexOf('=');
      const [k, v] = [pair.slice(0, at), pair.slice(at + 1)];
      if (attrs.includes('Max-Age=0')) jar.delete(k);
      else jar.set(k, v);
    }
    this.jar.set(u.host, jar);
    const text = await r.text();
    let json;
    try { json = JSON.parse(text); } catch { json = undefined; }
    return { status: r.status, location: r.headers.get('location'), cookies: r.headers.getSetCookie(), text, json };
  }
  cookie(host, name) { return this.jar.get(host)?.get(name); }
}

// Sign in (or link) with the fake as `login`: the app's start, the fake's
// page and approve link, and the callback. The callback's answer.
async function github(b, app, login, next = '', provider = 'github') {
  const start = await b.go(`${app}/auth/${provider}${next ? `?next=${encodeURIComponent(next)}` : ''}`);
  if (start.status !== 303) return { start };
  const page = await b.go(start.location);
  const href = page.text.match(new RegExp(`id="as-${login}" href="([^"]+)"`))?.[1];
  const approve = await b.go(new URL(href.replaceAll('&amp;', '&'), start.location).href);
  const callback = await b.go(approve.location);
  return { start, approve, callback };
}

async function post(b, app, path, body, headers = {}) {
  const csrf = (await b.go(`${app}/csrf`)).json;
  return b.go(app + path, {
    method: 'POST',
    headers: { 'content-type': 'application/json', 'x-csrf-token': typeof csrf === 'string' ? csrf : '', ...headers },
    body: JSON.stringify(body ?? {}),
  });
}

async function checks(app, fake, where) {
  const host = new URL(app).host;
  const ann = new Browser();
  const first = await github(ann, app, 'octocat', '/after');
  const loc = new URL(first.start.location);
  check(`${where}: start goes to the provider's authorize page`, [loc.origin + loc.pathname, loc.searchParams.get('client_id'), loc.searchParams.get('code_challenge_method'), loc.searchParams.get('redirect_uri')],
    [`${fake}/login/oauth/authorize`, 'cid', 'S256', `${app}/auth/github/callback`]);
  check(`${where}: with a state cookie`, /^oauth_state=[0-9a-f]{32}; Path=\/; Max-Age=600; HttpOnly; SameSite=Lax$/.test(first.start.cookies[0]), true);
  if (first.callback.status !== 303) console.log(first.callback.text);
  check(`${where}: the callback signs in and goes on to next`, [first.callback.status, first.callback.location, ann.cookie(host, 'sid')?.length, ann.cookie(host, 'oauth_state')], [303, '/after', 64, undefined]);
  check(`${where}: a new account named after the login`, (await ann.go(`${app}/`)).json, { account: { id: 1, name: 'octocat' } });

  // The same code and state again (the cookie is gone; put it back).
  const again = new Browser();
  again.jar.set(host, new Map([['oauth_state', new URL(first.approve.location).searchParams.get('state')]]));
  const replay = await again.go(first.approve.location);
  check(`${where}: a callback works once`, [replay.status, replay.json?.error], [400, 'the sign-in expired; try again']);

  check(`${where}: ways in`, (await ann.go(`${app}/ways`)).json, { ok: true, password: false, identities: [{ provider: 'github', login: 'octocat' }] });
  check(`${where}: the last way in can't be unlinked`, (await post(ann, app, '/unlink/github')).json?.error, 'it is the only way into this account (set a password first)');
  check(`${where}: set a password`, (await post(ann, app, '/password', { password: 'correct horse' })).status, 200);
  check(`${where}: then unlink`, (await post(ann, app, '/unlink/github')).status, 200);
  check(`${where}: ways in after`, (await ann.go(`${app}/ways`)).json, { ok: true, password: true, identities: [] });
  const link = await github(ann, app, 'octocat');
  check(`${where}: signed in, the callback links (and keeps the session)`, [link.callback.status, link.callback.cookies.filter((c) => c.startsWith('sid=')).length], [303, 0]);
  check(`${where}: linked again`, (await ann.go(`${app}/ways`)).json.identities, [{ provider: 'github', login: 'octocat' }]);
  check(`${where}: GitHub signs in to the same account`, (await (async () => {
    const b = new Browser();
    await github(b, app, 'octocat');
    return (await b.go(`${app}/`)).json;
  })()), { account: { id: 1, name: 'octocat' } });

  // A name already taken gets a suffix; a login that isn't a good name, the provider's id.
  const bo = new Browser();
  check(`${where}: sign up mona with a password`, (await post(bo, app, '/sign-up', { name: 'mona', password: 'correct horse' })).json?.account?.name, 'mona');
  const mona = new Browser();
  await github(mona, app, 'mona');
  check(`${where}: GitHub's mona gets mona-<4 hex>`, /^mona-[0-9a-f]{4}$/.test((await mona.go(`${app}/`)).json?.account?.name), true);
  const x = new Browser();
  await github(x, app, 'x');
  check(`${where}: a login too short for a name`, (await x.go(`${app}/`)).json?.account?.name, 'github-3');
  const taken = await github(ann, app, 'mona');
  check(`${where}: a GitHub account linked elsewhere can't be linked here`, [taken.callback.status, taken.callback.json?.error], [400, 'that github account is linked to another account']);

  // API tokens and link codes.
  const made = (await post(ann, app, '/tokens', { label: 'script' })).json;
  check(`${where}: a new API token`, /^gh_[0-9a-f]{48}$/.test(made?.token), true);
  const api = (t) => fetch(`${app}/api/me`, { headers: { authorization: `Bearer ${t}` } }).then(async (r) => [r.status, await r.json()]);
  check(`${where}: the token works`, await api(made.token), [200, { account: { id: 1, name: 'octocat' } }]);
  const list = (await ann.go(`${app}/tokens`)).json;
  check(`${where}: the token is listed`, list.tokens.map((t) => t.label), ['script']);
  check(`${where}: revoke it`, (await post(ann, app, '/tokens/revoke', { id: list.tokens[0].id })).json, { ok: true });
  check(`${where}: a revoked token`, (await api(made.token))[0], 401);
  const code = (await post(ann, app, '/link-code')).json?.code;
  check(`${where}: a link code`, /^[A-HJ-NP-Z2-9]{6}$/.test(code), true);
  const game = (body) => fetch(`${app}/api/link`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) }).then((r) => r.json());
  const claimed = await game({ code: `${code.slice(0, 3)}-${code.slice(3).toLowerCase()}`, label: 'my game' });
  check(`${where}: a game trades the code for a token`, [claimed.ok, claimed.account], [true, { id: 1, name: 'octocat' }]);
  check(`${where}: which works`, (await api(claimed.token))[0], 200);
  check(`${where}: a code works once`, (await game({ code })).ok, false);

  // Passwords and sign-out.
  check(`${where}: sign out`, (await post(ann, app, '/sign-out')).status, 200);
  check(`${where}: signed out`, (await ann.go(`${app}/`)).json, { account: null });
  const back = await post(ann, app, '/sign-in', { name: 'OctoCat', password: 'correct horse' });
  check(`${where}: sign in with the password set before`, [back.status, back.json?.account], [200, { id: 1, name: 'octocat' }]);
  check(`${where}: the cancel link`, (await (async () => {
    const b = new Browser();
    const s = await b.go(`${app}/auth/github`);
    const page = await b.go(s.location);
    const deny = page.text.match(/id="deny" href="([^"]+)"/)[1].replaceAll('&amp;', '&');
    return (await b.go(deny)).json;
  })()), { ok: false, error: 'sign-in was cancelled' });
}

// OpenID Connect against the same fake (FAKE_ISSUER): the built-in `oidc`
// provider, and `corp`, one the test app adds.
async function oidc(app, fake, where) {
  const host = new URL(app).host;
  const b = new Browser();
  const first = await github(b, app, 'octocat', '/after', 'oidc');
  const loc = new URL(first.start.location);
  const q = Object.fromEntries(loc.searchParams);
  check(`${where}: OIDC start uses the discovered endpoint, with a nonce`, [loc.origin + loc.pathname, q.response_type, q.scope, /^[0-9a-f]{32}$/.test(q.nonce), q.code_challenge_method],
    [`${fake}/login/oauth/authorize`, 'code', 'openid profile email', true, 'S256']);
  if (first.callback.status !== 303) console.log(first.callback.text);
  check(`${where}: OIDC sign-in (client_secret_basic, ID token and its EdDSA signature checked)`, [first.callback.status, first.callback.location, b.cookie(host, 'sid')?.length], [303, '/after', 64]);
  const me = (await b.go(`${app}/`)).json?.account;
  check(`${where}: a new account; octocat is taken, so a suffix`, /^octocat-[0-9a-f]{4}$/.test(me?.name), true);
  const again = new Browser();
  await github(again, app, 'octocat', '', 'oidc');
  check(`${where}: the same sub signs in to the same account`, (await again.go(`${app}/`)).json?.account, me);
  check(`${where}: ways in`, (await b.go(`${app}/ways`)).json?.identities, [{ provider: 'oidc', login: 'octocat' }]);
  const replay = new Browser();
  replay.jar.set(host, new Map([['oauth_state', new URL(first.approve.location).searchParams.get('state')]]));
  check(`${where}: an OIDC callback works once`, (await replay.go(first.approve.location)).json?.error, 'the sign-in expired; try again');
  const x = new Browser();
  await github(x, app, 'x', '', 'oidc');
  check(`${where}: a login that isn't a name: <provider>-<sub>`, (await x.go(`${app}/`)).json?.account?.name, 'oidc-user-3');
  const mallory = new Browser();
  const m = await github(mallory, app, 'mallory', '', 'oidc');
  check(`${where}: an ID token signed with a key the provider doesn't list`, [m.callback.status, m.callback.json?.error], [400, "oidc sign-in failed (the ID token's signature is not the provider's)"]);
  const corp = new Browser();
  const c = await github(corp, app, 'mona', '', 'corp');
  check(`${where}: a provider the app added`, [c.callback.status, /^mona-[0-9a-f]{4}$/.test((await corp.go(`${app}/`)).json?.account?.name)], [303, true]);
  const link = await github(b, app, 'mona', '', 'corp');
  check(`${where}: a corp user linked elsewhere can't be linked here`, [link.callback.status, link.callback.json?.error], [400, 'that corp account is linked to another account']);
  const link2 = await github(b, app, 'octocat', '', 'corp');
  check(`${where}: link a second provider while signed in`, [link2.callback.status, (await b.go(`${app}/ways`)).json?.identities?.map((i) => i.provider)], [303, ['corp', 'oidc']]);
}

const state = mkdtempSync(join(tmpdir(), 'gay-auth-e2e-'));
const secrets = { GITHUB_CLIENT_ID: 'cid', GITHUB_CLIENT_SECRET: 'sec', OIDC_CLIENT_ID: 'cid', OIDC_CLIENT_SECRET: 'sec', CORP_CLIENT_ID: 'cid', CORP_CLIENT_SECRET: 'sec' };
let stopFake;
try {
  const fport = await freePort();
  const fakeHost = `127.0.0.1:${fport}`;
  const fake = `http://${fakeHost}`;
  stopFake = await start('fake GitHub', gayServer, ['run', fakeDir, '--port', String(fport), '--db', join(state, 'fake.sqlite'), '--quiet'],
    { base: fake, env: { ...process.env, FAKE_CLIENT_ID: 'cid', FAKE_CLIENT_SECRET: 'sec', FAKE_ISSUER: fake } });

  const port = await freePort();
  const app = `http://127.0.0.1:${port}`;
  const env = { ...secrets, PUBLIC_URL: app, GITHUB_BASE: fake, GITHUB_API: fake, OIDC_ISSUER: fake, CORP_ISSUER: fake };
  const stop = await start('gay-server', gayServer, ['run', appDir, '--port', String(port), '--db', join(state, 'app.sqlite'), '--quiet', '--fetch-also', fakeHost],
    { base: app, env: { ...process.env, ...env } });
  try {
    await checks(app, fake, 'gay-server');
    await oidc(app, fake, 'gay-server');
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
    const vars = { ...secrets, PUBLIC_URL: wapp, GITHUB_BASE: fake, GITHUB_API: fake, OIDC_ISSUER: fake, CORP_ISSUER: fake, GAY_FETCH_ALSO: fakeHost };
    const args = ['dev', '--port', String(wport), '--ip', '127.0.0.1', '--persist-to', join(state, 'wrangler'), '--show-interactive-dev-session=false',
      ...Object.entries(vars).flatMap(([k, v]) => ['--var', `${k}:${v}`])];
    const wstop = await start('Worker (wrangler dev)', wrangler, args,
      { cwd: dist, base: wapp, env: { ...process.env, CI: '1', WRANGLER_SEND_METRICS: 'false' } });
    try {
      await checks(wapp, fake, 'Worker');
      await oidc(wapp, fake, 'Worker');
    } finally {
      await wstop();
    }
  }
} finally {
  await stopFake?.();
  rmSync(state, { recursive: true, force: true });
}
console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
