// node tests/server/level-hub.e2e.mjs: level-hub in a real browser (Playwright
// Chromium), signing in with a password and with the fake GitHub
// (plugins/auth/fake-github), on gay-server and as a Cloudflare Worker
// under `wrangler dev`. The fake always runs on gay-server; --fetch-also
// (GAY_FETCH_ALSO on the Worker) lets the app reach it.
//
// Flows: sign up, out and in; a wrong password; the per-name limit; GitHub
// sign-in making an account; linking GitHub to a password account and
// signing in with either; denying consent; a tampered state; a form posted
// from another site refused; uploading a level (with htmx when it loads, the
// CSRF token in its header); a screenshot of it; a link code traded for an
// API token, which uploads a level and a screenshot through the API.
//
// Needs Playwright with Chromium (NODE_PATH=$(npm root -g) in cloud
// sessions). GAY_SERVER (default target/release/gay-server) runs the native
// one; the Worker needs wrangler (WRANGLER=path, or on PATH) and is skipped
// without it. htmx comes from unpkg; HTMX_JS=path/to/htmx.min.js (2.0.4)
// serves it from disk instead, where unpkg can't be reached.
import { spawn, execFileSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { createServer as httpServer } from 'node:http';
import { createRequire } from 'node:module';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { skip } from '../../web/test-skip.mjs';

const require = createRequire(import.meta.url);
const here = fileURLToPath(new URL('.', import.meta.url));
const root = join(here, '../..');
const appDir = join(root, 'examples/server/level-hub');
const fakeDir = join(root, 'plugins/auth/fake-github');
const gayServer = resolve(process.env.GAY_SERVER || join(root, 'target/release/gay-server'));
if (!existsSync(gayServer)) {
  skip('server-binary', `no ${gayServer} (cargo build --release -p gay-server)`);
  process.exit(0);
}
let chromium;
try {
  ({ chromium } = require('playwright'));
} catch {
  skip('playwright', 'no Playwright (NODE_PATH=$(npm root -g))');
  process.exit(0);
}
const HTMX_URL = 'https://unpkg.com/htmx.org@2.0.4/dist/htmx.min.js';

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

const LEVEL = { name: 'First steps', width: 3, height: 2, tiles: [[1, 0, 1], [0, 2, 0]] };
// A picture of 1x1.
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==', 'base64');

async function checks(browser, app, fake, evil, where) {
  const fresh = async () => {
    const ctx = await browser.newContext();
    if (process.env.HTMX_JS) {
      const js = readFileSync(process.env.HTMX_JS);
      await ctx.route(HTMX_URL, (r) => r.fulfill({ body: js, contentType: 'text/javascript', headers: { 'access-control-allow-origin': '*' } }));
    }
    return [ctx, await ctx.newPage()];
  };
  const text = (page, sel) => page.locator(sel).first().innerText().catch(() => null);
  const path = (page) => new URL(page.url()).pathname;

  // A password account: sign up (from a page that needs one), out, in.
  const [annCtx, ann] = await fresh();
  await ann.goto(`${app}/new`);
  check(`${where}: a page that needs an account goes to sign-in`, path(ann), '/sign-in');
  await ann.goto(`${app}/sign-up?next=/new`);
  await ann.fill('input[name=name]', 'ann');
  await ann.fill('input[name=password]', 'correct horse');
  await ann.click('#submit');
  check(`${where}: sign up, and back to where it was going`, [path(ann), await text(ann, '#me')], ['/new', 'ann']);
  await ann.click('#sign-out');
  check(`${where}: sign out`, await ann.locator('#me').count(), 0);
  await ann.goto(`${app}/sign-in`);
  await ann.fill('input[name=name]', 'ann');
  await ann.fill('input[name=password]', 'wrong horse');
  await ann.click('#submit');
  check(`${where}: a wrong password`, await text(ann, '#error'), 'wrong name or password');
  await ann.fill('input[name=password]', 'correct horse');
  await ann.click('#submit');
  check(`${where}: sign in`, await text(ann, '#me'), 'ann');

  // Five tries a minute for one name, from anywhere.
  const [limCtx, lim] = await fresh();
  await lim.goto(`${app}/sign-up`);
  await lim.fill('input[name=name]', 'bo');
  await lim.fill('input[name=password]', 'correct horse');
  await lim.click('#submit');
  await lim.click('#sign-out');
  // The limit counts in clock minutes: with little of this one left, the tries would fall
  // in two of them and none be refused. Start them in the next.
  const left = 60_000 - Date.now() % 60_000;
  if (left < 30_000) await new Promise((ok) => setTimeout(ok, left + 100));
  let said;
  for (let i = 0; i < 6; i++) {
    await lim.goto(`${app}/sign-in`);
    await lim.fill('input[name=name]', 'bo');
    await lim.fill('input[name=password]', 'wrong horse');
    await lim.click('#submit');
    said = await text(lim, '#error');
  }
  check(`${where}: the 6th wrong try for a name in a minute is refused`, /^too many tries; wait \d+ seconds$/.test(said), true);
  await limCtx.close();

  // Link GitHub to ann's account in settings.
  await ann.goto(`${app}/settings`);
  await ann.click('#link-github');
  check(`${where}: the fake GitHub's page`, new URL(ann.url()).origin, fake);
  await ann.click('#as-octocat');
  check(`${where}: linked, back in settings`, [path(ann), await text(ann, '#ways')], ['/settings', 'A password\ngithub: octocat Unlink']);

  // Sign in with GitHub, in a new browser: the linked account.
  const [ghCtx, gh] = await fresh();
  await gh.goto(`${app}/sign-in`);
  await gh.click('#github');
  await gh.click('#as-octocat');
  check(`${where}: GitHub signs in to the linked account`, await text(gh, '#me'), 'ann');
  await ghCtx.close();

  // A GitHub user nobody has linked gets a new account.
  const [monaCtx, mona] = await fresh();
  await mona.goto(`${app}/sign-in`);
  await mona.click('#github');
  await mona.click('#as-mona');
  check(`${where}: GitHub makes an account`, await text(mona, '#me'), 'mona');
  await monaCtx.close();

  // Deny consent, and a state that isn't this browser's.
  const [denyCtx, deny] = await fresh();
  await deny.goto(`${app}/sign-in`);
  await deny.click('#github');
  await deny.click('#deny');
  check(`${where}: cancelled at GitHub`, [path(deny), await text(deny, '#error')], ['/auth/github/callback', 'sign-in was cancelled']);
  await deny.goto(`${app}/auth/github`);
  const approve = await deny.locator('#as-mona').getAttribute('href');
  const back = await (await fetch(new URL(approve, fake), { redirect: 'manual' })).headers.get('location');
  const tampered = new URL(back);
  tampered.searchParams.set('state', 'f'.repeat(32));
  await deny.goto(tampered.href);
  check(`${where}: a tampered state`, await text(deny, '#error'), 'the sign-in expired; try again');
  await denyCtx.close();

  // A form on another site (another port is the same site, so the cookie goes too).
  await ann.goto(`${evil}/?to=${encodeURIComponent(`${app}/settings/tokens`)}`);
  const [resp] = await Promise.all([ann.waitForNavigation(), ann.click('#go')]);
  check(`${where}: a form posted from another page is refused`, [resp.status(), await ann.innerText('body')], [403, '{"error":"refused (a request from another site)"}']);

  // Upload a level: a bad one first (htmx shows the error in place), then a good one.
  await ann.goto(`${app}/new`);
  const htmx = await ann.evaluate(() => typeof window.htmx === 'object');
  await ann.fill('textarea[name=level]', JSON.stringify({ ...LEVEL, width: 4 }));
  await ann.click('#upload button');
  await ann.waitForFunction(() => document.querySelector('#error')?.textContent.length > 0);
  check(`${where}: a bad level is refused${htmx ? ' (htmx, in place)' : ' (no htmx: the page again)'}`, [path(ann), await text(ann, '#error')], ['/new', 'each row has width numbers 0 to 9']);
  await ann.fill('textarea[name=level]', JSON.stringify(LEVEL));
  await Promise.all([ann.waitForURL(/\/levels\/\d+$/), ann.click('#upload button')]);
  check(`${where}: a level uploaded`, [await text(ann, 'h1'), await text(ann, '.grid')], ['First steps', '101\n020']);
  if (!htmx) skip('htmx', `${where}: htmx didn't load, so its error in place went untested (set HTMX_JS where unpkg can't be reached)`);

  // A screenshot on the level's page: not a picture first, then one.
  const at = path(ann);
  const file = (name, mimeType, buffer) => ann.setInputFiles('input[name=picture]', { name, mimeType, buffer });
  await file('shot.png', 'image/png', Buffer.from('<svg onload=alert(1)>'));
  await ann.click('#send-picture');
  check(`${where}: a file that only says it is a PNG is refused`, [await text(ann, '#error'), await ann.locator('#picture').count()], ['a screenshot is a PNG, JPEG or WebP file', 0]);
  await file('shot.bin', 'application/octet-stream', PNG);
  await Promise.all([ann.waitForURL(`${app}${at}`), ann.click('#send-picture')]);
  await ann.waitForFunction(() => document.querySelector('#picture')?.naturalWidth > 0, null, { timeout: 5000 }).catch(() => {});
  check(`${where}: a screenshot shows on the page`, await ann.locator('#picture').evaluate((i) => [i.naturalWidth, i.naturalHeight]).catch(() => null), [1, 1]);
  const shown = await fetch(`${app}${at}/picture`);
  check(`${where}: with the type its bytes have`, [shown.status, shown.headers.get('content-type'), Buffer.from(await shown.arrayBuffer()).equals(PNG)], [200, 'image/png', true]);

  // A game: a link code from settings, traded for a token, which uploads.
  await ann.goto(`${app}/settings`);
  await ann.click('#link-code');
  const code = await text(ann, '#secret');
  const linked = await (await fetch(`${app}/api/link`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ code, label: 'my game' }) })).json();
  check(`${where}: a game trades the code for a token`, [linked.ok, linked.account], [true, { id: 1, name: 'ann' }]);
  const auth = { authorization: `Bearer ${linked.token}`, 'content-type': 'application/json' };
  const up = await fetch(`${app}/api/levels`, { method: 'POST', headers: auth, body: JSON.stringify({ ...LEVEL, name: 'From the game' }) });
  const { id } = await up.json();
  check(`${where}: the game uploads with its token`, up.status, 201);
  const got = await (await fetch(`${app}/api/levels/${id}`)).json();
  check(`${where}: and anyone reads it`, [got.name, got.owner, got.tiles], ['From the game', 'ann', LEVEL.tiles]);
  const put = (headers, body) => fetch(`${app}/api/levels/${id}/picture`, { method: 'PUT', headers, body });
  check(`${where}: a screenshot needs a token`, (await put({ 'content-type': 'image/png' }, PNG)).status, 401);
  const sent = await put({ ...auth, 'content-type': 'image/png' }, PNG);
  check(`${where}: the game sends a screenshot`, [sent.status, (await (await fetch(`${app}/api/levels/${id}`)).json()).picture], [200, `/levels/${id}/picture`]);
  check(`${where}: over 2 MB it is refused`, (await put({ ...auth, 'content-type': 'image/png' }, Buffer.alloc(2 * 1024 * 1024 + 1))).status, 413);
  check(`${where}: another's token can't delete it`, (await fetch(`${app}/api/levels/${id}`, { method: 'DELETE', headers: { authorization: 'Bearer gh_nope' } })).status, 401);
  check(`${where}: its owner's can`, (await fetch(`${app}/api/levels/${id}`, { method: 'DELETE', headers: auth })).status, 204);
  check(`${where}: and its screenshot is gone`, (await fetch(`${app}/levels/${id}/picture`)).status, 404);
  // SQLite finds level 2 for "02" too, and the next level gets the freed id.
  const post = async () => (await (await fetch(`${app}/api/levels`, { method: 'POST', headers: auth, body: JSON.stringify(LEVEL) })).json()).id;
  const pic = (at, more) => fetch(`${app}${at}`, { headers: { ...auth, 'content-type': 'image/png' }, ...more });
  const again = await post();
  check(`${where}: a screenshot sent to 0${again} is level ${again}'s`, [(await (await pic(`/api/levels/0${again}/picture`, { method: 'PUT', body: PNG })).json()).picture, (await pic(`/levels/${again}/picture`)).status], [`/levels/${again}/picture`, 200]);
  check(`${where}: level 0${again} deletes level ${again}`, [(await pic(`/api/levels/0${again}`, { method: 'DELETE' })).status, (await pic(`/levels/${again}/picture`)).status], [204, 404]);
  const next = await post();
  check(`${where}: the next level gets its id and not its screenshot`, [next, (await pic(`/levels/${next}/picture`)).status, (await pic(`/levels/0${next}/picture`)).status], [again, 404, 404]);
  await pic(`/api/levels/${next}`, { method: 'DELETE' });
  await ann.goto(`${app}/`);
  check(`${where}: the home page lists the level`, await text(ann, '#levels'), 'First steps by ann (3×2)');
  await annCtx.close();
}

const state = mkdtempSync(join(tmpdir(), 'level-hub-e2e-'));
const secrets = { GITHUB_CLIENT_ID: 'cid', GITHUB_CLIENT_SECRET: 'sec' };
// Another site's page: a form that posts to ?to= (no token, with the cookie).
const evilServer = httpServer((req, res) => {
  const to = new URL(req.url, 'http://x').searchParams.get('to') ?? '';
  res.setHeader('content-type', 'text/html');
  res.end(`<form method=post action="${to.replace(/"/g, '')}"><input name=label value=stolen><button id=go>Go</button></form>`);
});
await new Promise((ok) => evilServer.listen(0, '127.0.0.1', ok));
const evil = `http://127.0.0.1:${evilServer.address().port}`;
const browser = await chromium.launch();
let stopFake;
try {
  const fport = await freePort();
  const fakeHost = `127.0.0.1:${fport}`;
  const fake = `http://${fakeHost}`;
  stopFake = await start('fake GitHub', gayServer, ['run', fakeDir, '--port', String(fport), '--db', join(state, 'fake.sqlite'), '--quiet'],
    { base: fake, env: { ...process.env, FAKE_CLIENT_ID: 'cid', FAKE_CLIENT_SECRET: 'sec' } });

  const port = await freePort();
  const app = `http://127.0.0.1:${port}`;
  const env = { ...secrets, PUBLIC_URL: app, GITHUB_BASE: fake, GITHUB_API: fake };
  const stop = await start('gay-server', gayServer, ['run', appDir, '--port', String(port), '--db', join(state, 'app.sqlite'), '--quiet', '--fetch-also', fakeHost],
    { base: app, env: { ...process.env, ...env } });
  try {
    await checks(browser, app, fake, evil, 'gay-server');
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
    const vars = { ...secrets, PUBLIC_URL: wapp, GITHUB_BASE: fake, GITHUB_API: fake, GAY_FETCH_ALSO: fakeHost };
    const args = ['dev', '--port', String(wport), '--ip', '127.0.0.1', '--persist-to', join(state, 'wrangler'), '--show-interactive-dev-session=false',
      ...Object.entries(vars).flatMap(([k, v]) => ['--var', `${k}:${v}`])];
    const wstop = await start('Worker (wrangler dev)', wrangler, args,
      { cwd: dist, base: wapp, env: { ...process.env, CI: '1', WRANGLER_SEND_METRICS: 'false' } });
    try {
      await checks(browser, wapp, fake, evil, 'Worker');
    } finally {
      await wstop();
    }
  }
} finally {
  await browser.close();
  await stopFake?.();
  evilServer.close();
  rmSync(state, { recursive: true, force: true });
}
console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
