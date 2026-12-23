// node tests/server/github-sign-in.e2e.mjs: the GitHub sign-in demo in a real
// browser (Playwright Chromium) with the fake GitHub
// (plugins/auth/fake-github), on gay-server and as a Cloudflare Worker under
// `wrangler dev`. The fake always runs on gay-server; --fetch-also
// (GAY_FETCH_ALSO on the Worker) lets the app reach it.
//
// Flows: sign in (an account named after the login), the page after a
// reload, sign out and back in to the same account, cancel at GitHub, a
// tampered state, "Forget me" (the next sign-in is a new account), and the
// nightly run forgetting accounts (gay-server only: `--test-scheduled`).
//
// Needs Playwright with Chromium (NODE_PATH=$(npm root -g) in cloud
// sessions). GAY_SERVER (default target/release/gay-server) runs the native
// one; the Worker needs wrangler (WRANGLER=path, or on PATH) and is skipped
// without it.
import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { skip } from '../../web/test-skip.mjs';
import { check, findGayServer, findWrangler, finish, freePort, root, start, wranglerDev, wranglerEnv } from './harness.mjs';

const require = createRequire(import.meta.url);
const appDir = join(root, 'examples/server/github-sign-in');
const fakeDir = join(root, 'plugins/auth/fake-github');
const gayServer = findGayServer();
let chromium;
try {
  ({ chromium } = require('playwright'));
} catch {
  skip('playwright', 'no Playwright (NODE_PATH=$(npm root -g))');
  process.exit(0);
}

// Start a server, wait until it answers, and give back a stop function.
async function checks(browser, app, fake, where) {
  const fresh = async () => {
    const ctx = await browser.newContext();
    return [ctx, await ctx.newPage()];
  };
  const text = (page, sel) => page.locator(sel).first().innerText().catch(() => null);
  const path = (page) => new URL(page.url()).pathname;
  const signIn = async (page, user) => {
    await page.goto(`${app}/`);
    await page.click('#github');
    check(`${where}: ${user}: the fake GitHub's page`, new URL(page.url()).origin, fake);
    await page.click(`#as-${user}`);
  };

  const [ctx, page] = await fresh();
  await signIn(page, 'octocat');
  check(`${where}: signed in, an account named after the login`,
    [path(page), await text(page, '#who'), await text(page, '#login')], ['/', 'Signed in as octocat.', 'octocat']);
  const subject = await text(page, '#subject');
  check(`${where}: GitHub's user id is kept`, /^\d+$/.test(subject ?? ''), true);
  await page.reload();
  check(`${where}: still signed in after a reload`, await text(page, '#who'), 'Signed in as octocat.');
  const me = await page.evaluate(async () => (await fetch('/api/me')).json());
  check(`${where}: /api/me`, me, { account: { id: 1, name: 'octocat' } });
  await page.click('#sign-out');
  check(`${where}: sign out`, [await page.locator('#who').count(), await page.locator('#github').count()], [0, 1]);
  await signIn(page, 'octocat');
  check(`${where}: signing in again finds the same account`,
    await page.evaluate(async () => (await fetch('/api/me')).json()), { account: { id: 1, name: 'octocat' } });

  // Forget me: the account goes, with its sessions in other browsers.
  const [otherCtx, other] = await fresh();
  await signIn(other, 'octocat');
  check(`${where}: signed in in another browser too`, await text(other, '#who'), 'Signed in as octocat.');
  await page.click('#forget');
  check(`${where}: forgotten, signed out`, await page.locator('#github').count(), 1);
  await other.reload();
  check(`${where}: and signed out in the other browser`, [await other.locator('#who').count(), await other.locator('#github').count()], [0, 1]);
  await otherCtx.close();
  await signIn(page, 'octocat');
  check(`${where}: signing in after "Forget me" makes the account again`, await text(page, '#who'), 'Signed in as octocat.');
  await ctx.close();

  // Cancel at GitHub, and a state that isn't this browser's.
  const [denyCtx, deny] = await fresh();
  await deny.goto(`${app}/`);
  await deny.click('#github');
  await deny.click('#deny');
  check(`${where}: cancelled at GitHub`, [path(deny), await text(deny, '#error')],
    ['/auth/github/callback', 'Signing in failed (sign-in was cancelled).']);
  await deny.goto(`${app}/auth/github`);
  const approve = await deny.locator('#as-mona').getAttribute('href');
  const back = (await fetch(new URL(approve, fake), { redirect: 'manual' })).headers.get('location');
  const tampered = new URL(back);
  tampered.searchParams.set('state', 'f'.repeat(32));
  await deny.goto(tampered.href);
  check(`${where}: a tampered state`, await text(deny, '#error'), 'Signing in failed (the sign-in expired; try again).');
  await denyCtx.close();
}

const state = mkdtempSync(join(tmpdir(), 'github-sign-in-e2e-'));
const secrets = { GITHUB_CLIENT_ID: 'cid', GITHUB_CLIENT_SECRET: 'sec' };
const browser = await chromium.launch();
let stopFake;
try {
  const fport = await freePort();
  const fakeHost = `127.0.0.1:${fport}`;
  const fake = `http://${fakeHost}`;
  ({ stop: stopFake } = await start('fake GitHub', gayServer, ['run', fakeDir, '--port', String(fport), '--db', join(state, 'fake.sqlite'), '--quiet'],
    { base: fake, env: { ...process.env, FAKE_CLIENT_ID: 'cid', FAKE_CLIENT_SECRET: 'sec' } }));

  const port = await freePort();
  const app = `http://127.0.0.1:${port}`;
  // KEEP_DAYS=0: the nightly run forgets every account made before it.
  const env = { ...secrets, PUBLIC_URL: app, GITHUB_BASE: fake, GITHUB_API: fake, KEEP_DAYS: '0' };
  const { stop } = await start('gay-server', gayServer, ['run', appDir, '--port', String(port), '--db', join(state, 'app.sqlite'), '--quiet',
    '--fetch-also', fakeHost, '--test-scheduled'], { base: app, env: { ...process.env, ...env } });
  try {
    await checks(browser, app, fake, 'gay-server');
    // The nightly run, then a signed-in page whose account it forgot.
    const ctx = await browser.newContext();
    const p = await ctx.newPage();
    await p.goto(`${app}/`);
    await p.click('#github');
    await p.click('#as-mona');
    check('gay-server: mona signed in', await p.locator('#who').innerText(), 'Signed in as mona.');
    await new Promise((ok) => setTimeout(ok, 5));
    const ran = await fetch(`${app}/__scheduled?cron=${encodeURIComponent('0 4 * * *')}`);
    check('gay-server: the nightly run', ran.status, 200);
    await p.reload();
    check('gay-server: a forgotten account is signed out', [await p.locator('#who').count(), await p.locator('#github').count()], [0, 1]);
    await ctx.close();
  } finally {
    await stop();
  }

  const wrangler = findWrangler();
  if (wrangler) {
    const dist = join(state, 'dist');
    execFileSync(gayServer, ['build', appDir, '--target', 'workers', '--out', dist], { stdio: 'inherit' });
    const wport = await freePort();
    const wapp = `http://127.0.0.1:${wport}`;
    const vars = { ...secrets, PUBLIC_URL: wapp, GITHUB_BASE: fake, GITHUB_API: fake, GAY_FETCH_ALSO: fakeHost };
    const args = wranglerDev(wport, join(state, 'wrangler'), ...Object.entries(vars).flatMap(([k, v]) => ['--var', `${k}:${v}`]));
    const { stop: wstop } = await start('Worker (wrangler dev)', wrangler, args,
      { cwd: dist, base: wapp, env: wranglerEnv() });
    try {
      await checks(browser, wapp, fake, 'Worker');
    } finally {
      await wstop();
    }
  }
} finally {
  await browser.close();
  await stopFake?.();
  rmSync(state, { recursive: true, force: true });
}
finish();
