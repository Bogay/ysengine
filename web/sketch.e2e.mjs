// node web/sketch.e2e.mjs: the sketch (web/sketch.html, examples/sketch/main.ys). It
// starts web/serve.py on a free port and checks, in Playwright's Chromium (run
// with NODE_PATH=$(npm root -g); `old` runs it on ?core=0), that:
//   - the page opens the starter game beside its code, playing;
//   - typing with Live on loads the change into the running game (host-eval),
//     and F5 starts it afresh;
//   - Share puts the code in the address, and that link opens the same code;
//   - Assets copies a picked image into the game's assets/ (play/assets/),
//     the game finds it, and it is still there after a reload;
//   - Draw paints pixel art, Save puts it in play/assets/ (PNG and
//     .pixel.yaml) and the running game draws it at once.
//   - Sound makes an effect, Save keeps it in play/data/sfx.yaml and the
//     game, opened again, reads it in env.data.
// Needs web/engine/pkg (scripts/build-web.sh).
import { spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { deflateRawSync } from 'node:zlib';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = fileURLToPath(new URL('..', import.meta.url));

// `old`: the page on engine.js's own game flow (?core=0).
const CORE = process.argv.includes('old') ? '?core=0' : '';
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
  const get = (pg, k) => pg.evaluate(async (key) => (await window.game.getState())?.[key], k);
  // Until the page's game has run n more ticks.
  const ticks = async (pg, n) => {
    const t = (await pg.evaluate(() => window.game.tick)) + n;
    await pg.waitForFunction((end) => window.game.tick >= end, t, { timeout: 30000, polling: 10 });
  };
  const ready = async (pg) => {
    await pg.waitForFunction(() => window.game?.hasState, null, { timeout: 120000 });
    await pg.waitForTimeout(1500);
  };

  await p.goto(`${base}sketch.html${CORE}`);
  await ready(p);
  check('the starter game opens', /defn view/.test(await get(p, 'code')));
  const playing = await p.evaluate(() => window.game.hosts.status().play?.status);
  check('and plays beside it', playing === 'playing', playing);

  // Line 8 is SPEED =: 120 (34 rows of 18.9 px from y 50).
  await p.mouse.click(300, 189);
  await p.keyboard.press('End');
  await p.keyboard.type('0');
  await p.waitForTimeout(2000);
  // A busy runner loads it later: wait for the note a while longer.
  for (let t = 0; t < 50 && (await get(p, 'note')) !== 'loaded as you typed'; t++) await p.waitForTimeout(200);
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
  for (let t = 0; t < 50 && !/^link copied/.test(await get(p, 'note')); t++) await p.waitForTimeout(200);
  const url = await p.evaluate(() => location.href);
  check('Share puts the code in the address', /#code=[\w-]+$/.test(url), url.slice(0, 120));
  check('and says the link was copied', /^link copied/.test(await get(p, 'note')), await get(p, 'note'));
  const q = await ctx.newPage();
  // Playwright catches a file chooser only once it knows that someone listens. Told at the click,
  // a slow runner may open the chooser first, and then the test never hears of it.
  q.on('filechooser', () => {});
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
  for (let t = 0; t < 50 && !(await get(q, 'assets'))?.includes('hero.png'); t++) await q.waitForTimeout(200);
  check('it is kept in the browser', (await get(q, 'assets'))?.includes('hero.png') && (await hosted()).includes('assets/hero.png'), `${await get(q, 'assets')} ${await hosted()}`);

  // Draw: a game that draws sprite1, then a picture of that name saved.
  const drawCode = ['!ys-0', 'defn config()::', '  title: Draw check', '  width: 320', '  height: 240', "  background: '#1d2b53'",
    'defn init(env): hash-map("sfx" vec(sort(keys(get-in(env ["data" "sfx"] {})))))', 'defn update(s in): s', 'defn view(s)::', '- sprite: sprite1', '  x: 100', '  y: 60', '  w: 128', '  h: 128', ''].join('\n');
  await p.close();
  await q.close();   // one page at a time from here: a third renderer may not start
  const link = deflateRawSync(Buffer.from(drawCode)).toString('base64').replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
  const d = await ctx.newPage();
  d.on('pageerror', (e) => errors.push(e.message));
  d.on('console', (m) => { if (/error|fail/i.test(m.text()) && !/404|GL Driver/.test(m.text())) console.log(`  [page] ${m.text().slice(0, 200)}`); });
  await d.goto(`${base}sketch.html${CORE}#code=${link}`);
  await ready(d);
  const reddish = () => d.evaluate(async () => {
    window.game.renderer.capture();
    window.game.render();
    const px = await window.game.renderer.takePixels();
    let n = 0;
    for (let y = 0; y < px.height; y++) for (let x = Math.floor(px.width / 2); x < px.width; x++) {
      const i = (y * px.width + x) * 4;
      if (Math.abs(px.data[i] - 240) < 12 && Math.abs(px.data[i + 1] - 96) < 12 && Math.abs(px.data[i + 2] - 90) < 12) n++;
    }
    return n;
  });
  const before = await reddish();
  await d.mouse.click(666, 22);   // Draw
  // Wait for the editor, then a few frames for it to be drawn: a busy runner is slow to.
  for (let t = 0; t < 100 && (await get(d, 'draw')) == null; t++) await d.waitForTimeout(100);
  await d.waitForTimeout(600);
  await ticks(d, 3);
  check('Draw shows the pixel editor', (await get(d, 'draw')) != null);
  // The game sees the mouse once a tick: on a busy runner a whole drag made
  // between two ticks is one press, so each step waits for the game to see it.
  const ink = async () => (await get(d, 'draw'))?.doc?.ink;
  const ink0 = await ink();
  for (let t = 0; t < 5 && (await ink()) === ink0; t++) {
    await d.mouse.click(536, 274);  // the red ink
    await ticks(d, 2);
  }
  check('a click picks the ink', (await ink()) !== ink0, `${ink0} -> ${await ink()}`);
  await d.mouse.move(100, 300);
  await d.mouse.down();
  await ticks(d, 2);
  for (let i = 0; i <= 20; i++) {
    await d.mouse.move(100 + i * 15, 300 + i * 10);
    await ticks(d, 1);
  }
  await d.mouse.up();
  await ticks(d, 2);
  await d.waitForTimeout(300);
  await d.mouse.click(435, 67);   // Save
  await d.waitForTimeout(2500);
  check('Save says where it went', /^saved sprite1\.png/.test(await get(d, 'note')), await get(d, 'note'));
  const kept = await d.evaluate(() => ['play/assets/sprite1.png', 'play/assets/sprite1.pixel.yaml'].map((p) => window.game.folder.project.has(p)));
  check('the PNG and the picture are kept', kept.every(Boolean), String(kept));
  let after = await reddish();
  for (let t = 0; t < 50 && after <= 100; t++) { await d.waitForTimeout(200); after = await reddish(); }
  check('and the game draws it at once', before === 0 && after > 100, `${before} -> ${after}`);

  // Sound: an effect made from a preset and saved to data/sfx.yaml, which
  // the game (opened again) finds in env.data.
  await d.mouse.click(752, 22);   // Sound
  for (let t = 0; t < 50 && (await get(d, 'sound')) == null; t++) await d.waitForTimeout(100);
  await d.waitForTimeout(800);
  await ticks(d, 3);
  check('Sound shows the sound effect editor', (await get(d, 'sound')) != null && (await get(d, 'draw')) == null);
  await d.mouse.click(229, 107);  // New: coin
  await ticks(d, 2);
  await d.waitForTimeout(500);
  await d.mouse.click(173, 67);   // Save
  await ticks(d, 2);
  await d.waitForTimeout(2500);
  for (let t = 0; t < 50 && !/^saved data\/sfx\.yaml/.test(await get(d, 'note')); t++) await d.waitForTimeout(200);
  check('Save says where it went', /^saved data\/sfx\.yaml/.test(await get(d, 'note')), await get(d, 'note'));
  const yaml = await d.evaluate(() => window.game.folder.project.overlay()['play/data/sfx.yaml'] ?? '');
  check('the effects are kept as numbers', /^coin1:\n\s+arp: /m.test(yaml), yaml.slice(0, 200));
  const heard = await d.evaluate(async () => (await window.game.hosts.games.get('play').game.getState()).sfx);
  check('and the game finds them in env.data', JSON.stringify(heard) === '["coin1"]', JSON.stringify(heard));
  check('no uncaught page errors', errors.length === 0, errors.join('; '));
} finally {
  await browser.close();
  server.kill();
}
console.log(`${cases - failed}/${cases} sketch checks passed`);
process.exit(failed ? 1 : 0);
