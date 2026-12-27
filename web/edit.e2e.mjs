// node web/edit.e2e.mjs: the studio (web/edit.html, the scene editor as a whole
// page) and its Games dialog (editor/src/27-studio.ys, web/edit.js). It starts
// web/serve.py on a free port and checks, in Playwright's Chromium (run with
// NODE_PATH=$(npm root -g); `old` runs it on ?core=0), that:
//   - edit.html#snake opens the game through serve.py's /fs/, with the Code tool;
//   - the toolbar's Games button opens the dialog, and Make a copy keeps a
//     copy in this browser and opens it (#copy/<id>, edits in IndexedDB);
//   - Download zip hands over the game's files, and the editor shows the
//     page's answer (input.from-host);
//   - Open zip... opens a zip as a copy of its own; Remove copy forgets it;
//   - an unknown #ref opens the first game and says so.
// Needs web/engine/pkg (scripts/build-web.sh).
import { spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { fileURLToPath } from 'node:url';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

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

// Where the dialog's widgets are at 1200x760 (27-studio.ys ed-studio-body).
const GAMES = [1102, 22], COPY_NAME = [520, 520], COPY = [897, 520], ZIP = [302, 592], OPEN_ZIP = [450, 592], REMOVE = [597, 592], FILTER = [600, 121], ROW1 = [400, 157];

const browser = await chromium.launch();
try {
  for (let i = 0; i < 50; i++) {   // the server is up
    try { if ((await fetch(base)).ok) break; } catch { /* not yet */ }
    await new Promise((r) => setTimeout(r, 100));
  }
  const ctx = await browser.newContext({ viewport: { width: 1200, height: 760 }, acceptDownloads: true });
  // Downloads, not the save picker (headless shows none).
  await ctx.addInitScript(() => { delete window.showSaveFilePicker; });
  const p = await ctx.newPage();
  // As in web/sketch.e2e.mjs: heard of before the click, or a slow runner misses the chooser.
  p.on('filechooser', () => {});
  const errors = [];
  p.on('pageerror', (e) => errors.push(e.message));
  const ready = async (pg = p) => {
    await pg.waitForFunction(() => window.game?.hasState && /editing|no game/.test(document.getElementById('status').textContent), null, { timeout: 120000 });
    await pg.waitForTimeout(1000);
  };
  const status = (pg = p) => pg.$eval('#status', (e) => e.textContent);
  const hash = () => p.evaluate(() => decodeURIComponent(location.hash));
  const click = (xy) => p.mouse.click(...xy);
  const reloads = (fn) => Promise.all([p.waitForEvent('load', { timeout: 60000 }), fn()]);
  // The editor's state, and waiting on it: a slow runner draws the dialog (and takes typed keys)
  // a few frames late, so fixed sleeps clicked and typed into nothing.
  const state = (key) => p.evaluate(async (k) => (await window.game.getState())?.[k], key);
  const until = async (what, fn, ms = 30000) => {
    const start = Date.now();
    while (!(await fn())) {
      if (Date.now() - start > ms) throw new Error(`timed out waiting for ${what}`);
      await p.waitForTimeout(100);
    }
  };
  const openGames = async () => {
    await click(GAMES);
    await until('the Games dialog', async () => (await state('studio-open')) === true);
    await p.waitForTimeout(200);
  };
  const typeInto = async (xy, key, text) => {
    await click(xy);
    await p.waitForTimeout(100);
    await p.keyboard.type(text);
    await until(`${key} to read ${JSON.stringify(text)}`, async () => (await state(key)) === text);
  };

  await p.goto(`${base}edit.html${CORE}#snake`);
  await ready();
  check('a listed game opens through serve.py', /examples\/games\/snake: Save writes its files/.test(await status()), await status());
  const info = await p.evaluate(() => window.game.edit.studio);
  const code = await p.evaluate(async () => {
    const g = window.game, code = '=>: boolean(some(\\(_ == "code") ed-tools()))';
    const r = g.core ? g.console(code) : await g.ys.eval(`!ys-0\n${code}\n`);
    return r.value ?? r.data ?? r;
  });
  check('the Code tool is there', code === true, JSON.stringify(code));
  check('the page lists the games', info.games.some((g) => g.name === 'pong') && info.ref === 'snake' && info.saves === 'disk', JSON.stringify(info).slice(0, 200));

  await openGames();
  await typeInto(COPY_NAME, 'studio-copy-name', 'My snake');
  await reloads(() => click(COPY));
  await ready();
  check('Make a copy opens the copy', await hash() === '#copy/my-snake', await hash());
  check('which keeps its saves in this browser', /saves stay in this browser/.test(await status()), await status());
  const copies = await p.evaluate(() => JSON.parse(localStorage.getItem('gay-engine-studio-copies')));
  check('the copy is listed', copies.length === 1 && copies[0].from === 'snake' && copies[0].title === 'My snake', JSON.stringify(copies));

  await openGames();
  const [dl] = await Promise.all([p.waitForEvent('download', { timeout: 30000 }), click(ZIP)]);
  const zipDir = mkdtempSync(join(tmpdir(), 'gay-edit-e2e-'));
  process.on('exit', () => rmSync(zipDir, { recursive: true, force: true }));
  const zipPath = join(zipDir, 'my-snake.zip');
  await dl.saveAs(zipPath);
  check('Download zip names it for the copy', dl.suggestedFilename() === 'my-snake.zip', dl.suggestedFilename());
  const zip = readFileSync(zipPath);
  check('and has the game\'s files', zip.includes('main.ys') && zip.includes('assets/eat.wav'));
  await p.waitForTimeout(500);
  const note = await p.evaluate(async () => (await window.game.getState())['studio-note']);
  check('the editor shows the page\'s answer', /^my-snake\.zip: \d+ files/.test(String(note)), JSON.stringify(note));

  const [fc] = await Promise.all([p.waitForEvent('filechooser', { timeout: 20000 }), click(OPEN_ZIP)]);
  await reloads(() => fc.setFiles(zipPath));
  await ready();
  check('Open zip opens it as a copy of its own', await hash() === '#copy/my-snake-2', await hash());
  const zcopy = await p.evaluate(() => JSON.parse(localStorage.getItem('gay-engine-studio-copies')).find((c) => c.zip));
  check('which says where it came from', zcopy?.zip === 'my-snake.zip', JSON.stringify(zcopy));

  await openGames();
  await typeInto(FILTER, 'studio-filter', 'from my-snake.zip');
  await p.waitForTimeout(300);
  await click(ROW1);
  await until('a copy picked in the list', async () => String(await state('studio-pick')).startsWith('copy/'));
  await reloads(() => click(REMOVE));
  await ready();
  const left = await p.evaluate(() => JSON.parse(localStorage.getItem('gay-engine-studio-copies')).map((c) => c.id));
  check('Remove copy forgets the open copy and opens another game', JSON.stringify(left) === '["my-snake"]' && !(await hash()).startsWith('#copy/my-snake-2'), `${left} ${await hash()}`);

  const q = await ctx.newPage();
  await q.goto(`${base}edit.html${CORE}#copy/nope`);
  await ready(q);
  check('an unknown game opens another and says so', /no game copy\/nope here/.test(await status(q)), await status(q));
  check('no uncaught page errors', errors.length === 0, errors.join('; '));
} finally {
  await browser.close();
  server.kill();
}
console.log(`${cases - failed}/${cases} studio checks passed`);
process.exit(failed ? 1 : 0);
