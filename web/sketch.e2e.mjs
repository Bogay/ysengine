// node web/sketch.e2e.mjs: the sketch (web/sketch.html, sketch/main.ys). It
// starts web/serve.py on a free port and checks, in Playwright's Chromium (run
// with NODE_PATH=$(npm root -g)), that:
//   - the page opens the starter game beside its code, playing;
//   - typing with Live on loads the change into the running game (host-eval),
//     and F5 starts it afresh;
//   - Share puts the code in the address, and that link opens the same code;
//   - Assets copies a picked image into the game's assets/ (play/assets/),
//     the game finds it, and it is still there after a reload.
// Needs web/engine/pkg (scripts/build-web.sh).
import { spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = fileURLToPath(new URL('..', import.meta.url));

const freePort = () => new Promise((ok) => {
  const s = createServer().listen(0, '127.0.0.1', () => { const { port } = s.address(); s.close(() => ok(port)); });
});
const port = await freePort();
const server = spawn('python3', ['web/serve.py', String(port)], { cwd: root, stdio: 'ignore' });
const base = `http://localhost:${port}/web/`;

let failed = 0, cases = 0;
const check = (what, ok, detail = '') => {
  cases++;
  if (!ok) failed++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok ? '' : `: ${detail}`}`);
};

const browser = await chromium.launch();
try {
  for (let i = 0; i < 50; i++) {   // the server is up
    try { if ((await fetch(base)).ok) break; } catch { /* not yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  const ctx = await browser.newContext({ viewport: { width: 1200, height: 760 } });
  await ctx.grantPermissions(['clipboard-read', 'clipboard-write'], { origin: `http://localhost:${port}` });
  const p = await ctx.newPage();
  const errors = [];
  p.on('pageerror', (e) => errors.push(e.message));
  // A key of the sketch's state.
  const get = (pg, k) => pg.evaluate(async (key) => (await window.game.ys.eval(`!ys-0\n=>: get(engine-get-state() "${key}")\n`)).data, k);
  const ready = async (pg) => {
    await pg.waitForFunction(() => window.game?.hasState, null, { timeout: 120000 });
    await pg.waitForTimeout(1500);
  };

  await p.goto(`${base}sketch.html`);
  await ready(p);
  check('the starter game opens', /defn view/.test(await get(p, 'code')));
  const playing = await p.evaluate(() => window.game.hosts.status().play?.status);
  check('and plays beside it', playing === 'playing', playing);

  // Line 8 is SPEED =: 120 (34 rows of 18.9 px from y 50).
  await p.mouse.click(300, 189);
  await p.keyboard.press('End');
  await p.keyboard.type('0');
  await p.waitForTimeout(2000);
  const [code, note, err] = [await get(p, 'code'), await get(p, 'note'), await get(p, 'error')];
  check('typing changes the code', code.includes('SPEED =: 1200'), code.slice(0, 120));
  check('and Live loads it into the game', note === 'loaded as you typed' && err == null, `${note} ${err}`);
  const tick = await p.evaluate(() => window.game.hosts.status().play?.tick);
  await p.keyboard.press('F5');
  await p.waitForTimeout(1200);
  const tick2 = await p.evaluate(() => window.game.hosts.status().play?.tick);
  check('F5 starts it afresh', (await get(p, 'note')) === 'started afresh' && tick2 < tick, `${tick} -> ${tick2}`);

  await p.mouse.click(578, 22);   // Share
  await p.waitForTimeout(1500);
  const url = await p.evaluate(() => location.href);
  check('Share puts the code in the address', /#code=[\w-]+$/.test(url), url.slice(0, 120));
  check('and says the link was copied', /^link copied/.test(await get(p, 'note')), await get(p, 'note'));
  const q = await ctx.newPage();
  await q.goto(url);
  await ready(q);
  check('the link opens the same code', (await get(q, 'code')) === code);

  // Assets: a 1x1 PNG picked in the file chooser.
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFBQIAX8jx0gAAAABJRU5ErkJggg==', 'base64');
  const [chooser] = await Promise.all([q.waitForEvent('filechooser'), q.mouse.click(1044, 22)]);
  await chooser.setFiles({ name: 'hero.png', mimeType: 'image/png', buffer: png });
  await q.waitForTimeout(2000);
  check('Assets adds the picked file', /^added to assets/.test(await get(q, 'note')) && (await get(q, 'assets'))?.includes('hero.png'), `${await get(q, 'note')} ${await get(q, 'assets')}`);
  const hosted = () => q.evaluate(() => [...(window.game.hosts.games.get('play')?.game?.fileUrls?.keys() ?? [])]);
  check('and the game finds it by name', (await hosted()).includes('assets/hero.png'), String(await hosted()));
  await q.reload();
  await ready(q);
  check('it is kept in the browser', (await get(q, 'assets'))?.includes('hero.png') && (await hosted()).includes('assets/hero.png'), `${await get(q, 'assets')} ${await hosted()}`);
  check('no uncaught page errors', errors.length === 0, errors.join('; '));
} finally {
  await browser.close();
  server.kill();
}
console.log(`${cases - failed}/${cases} sketch checks passed`);
process.exit(failed ? 1 : 0);
