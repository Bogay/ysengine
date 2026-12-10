// node web/studio.e2e.mjs: the studio page (web/index.html) in a real browser.
// Needs web/engine/pkg (scripts/build-web.sh) and Playwright with Chromium
// (run with NODE_PATH=$(npm root -g)). It starts web/serve.py on a free
// port and checks that:
//   - the game list comes from games.json, one entry per game, with each
//     game's title and about from its config;
//   - an edit to main.ys reloads the game keeping its state, is kept in
//     the page (IndexedDB) across a reload, and shows as edited;
//   - a new src/*.ys file loads, and the REPL sees what it defines;
//   - an edit to a scene file reaches the running game as a scene edit, and
//     a scene file that doesn't parse leaves the game's scenes as they were;
//   - Revert all puts every file back.
import { spawn } from 'node:child_process';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { readdirSync, existsSync } from 'node:fs';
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
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}${ok || !detail ? '' : `: ${detail}`}`);
};

for (let i = 0; i < 100; i++) {
  try { if ((await fetch(base)).ok) break; } catch { /* not yet */ }
  await new Promise((r) => setTimeout(r, 100));
}

const browser = await chromium.launch();
try {
  const page = await browser.newPage({ viewport: { width: 1400, height: 900 } });
  const errors = [];
  page.on('pageerror', (e) => errors.push(String(e).slice(0, 300)));
  const ready = () => page.waitForFunction(() => window.game?.hasState || window.game?.error, null, { timeout: 120000 });
  const out = () => page.evaluate(() => document.getElementById('out').innerText);
  /** Put text in the open file, as typing would. */
  const type = (text) => page.evaluate((t) => {
    const v = window.studio.view;
    v.dispatch({ changes: { from: 0, to: v.state.doc.length, insert: t } });
  }, text);
  const waitOut = (re) => page.waitForFunction((src) => new RegExp(src).test(document.getElementById('out').innerText), re.source, { timeout: 60000 });

  await page.goto(`${base}index.html#hello`);
  await ready();
  check('hello runs', await page.evaluate(() => !!window.game.hasState && !window.game.error));

  // The game list.
  await page.click('#open-games');
  const items = await page.$$eval('#game-list .game-item', (bs) => bs.map((b) => b.innerText));
  const games = readdirSync(new URL('../games/', import.meta.url)).filter((n) => existsSync(new URL(`../games/${n}/main.ys`, import.meta.url)));
  check(`the list has every game (${games.length})`, items.length === games.length, `${items.length}`);
  check('each entry has its about', items.every((t) => t.split('\n').length >= 2 && t.split('\n').at(-1).length > 20), JSON.stringify(items.slice(0, 3)));
  await page.fill('#game-filter', 'parallax');
  const found = await page.$$eval('#game-list .game-item', (bs) => bs.map((b) => b.dataset.name));
  check('the filter finds a game by its about', found.includes('skyline'), JSON.stringify(found));
  await page.click('#close-games');

  // Code: hot reload keeping the state.
  await page.evaluate(() => window.game.exclusive(async () => {
    await window.game.ys.eval('!ys-0\n=>: engine-set-state(assoc(engine-get-state() "size" 99))\n');
  }));
  const main = await page.evaluate(() => window.studio.view.state.doc.toString());
  await type(main.replace("defn color-of(s): '#7cc4ff'", "defn color-of(s): '#ff00aa'"));
  await waitOut(/reloaded \(\d+ ms\), state kept/);
  const after = await page.evaluate(async () => {
    const r = await window.game.ys.eval('!ys-0\n=>: vector(color-of(nil) get(engine-get-state() \"size\"))\n');
    return r.data;
  });
  check('main.ys edit reloads: the new color-of', after?.[0] === '#ff00aa', JSON.stringify(after));
  check('and the state is kept', after?.[1] === 99, JSON.stringify(after));
  check('the file shows as edited', await page.evaluate(() => document.querySelector('#tree [data-path="main.ys"]').textContent.includes('●')));

  // Kept across a reload.
  await page.reload();
  await ready();
  const kept = await page.evaluate(() => window.studio.view.state.doc.toString());
  check('the edit is still there after a reload', kept.includes("'#ff00aa'"));
  const runs = await page.evaluate(async () => (await window.game.ys.eval('!ys-0\n=>: color-of(nil)\n')).data);
  check('and the game runs it', runs === '#ff00aa', JSON.stringify(runs));

  // A new file.
  await page.click('#new-file');
  await page.fill('#new-file-name', 'scenes/x.txt');
  await page.press('#new-file-name', 'Enter');
  check('a file the studio can\'t run is refused', /the studio makes code/.test(await page.textContent('#new-file-problem')));
  await page.fill('#new-file-name', 'src/extra.ys');
  await page.press('#new-file-name', 'Enter');
  await page.waitForFunction(() => window.studio.project.isNew('src/extra.ys'));
  // The new file's tab shows its starter text before typing, or the typing
  // lands in main.ys's editor and the starter text replaces it.
  await page.waitForFunction(() => document.querySelector('#tree [aria-current="true"]')?.dataset.path === 'src/extra.ys' && !window.studio.view.state.doc.toString().includes('defn'));
  await type('!ys-0\n\ndefn extra(): 42\n');
  // Both reloads (the new file, then its text) are done once the game's sources have it.
  await page.waitForFunction(() => window.game.sources.some((s) => s.text.includes('defn extra')) && /reloaded \(\d+ ms\)[^]*reloaded \(\d+ ms\)/.test(document.getElementById('out').innerText), null, { timeout: 60000 });
  await page.evaluate(() => window.studio.flush(false));
  await page.evaluate(() => window.game.exclusive(() => {}));
  await page.fill('#in', 'extra()');
  await page.press('#in', 'Enter');
  await page.waitForFunction(() => /extra\(\)\n/.test(document.getElementById('out').innerText), null, { timeout: 30000 });
  await page.waitForTimeout(500);
  const said = await out();
  check('a new src/ file loads and the REPL sees it', /extra\(\)\n42\s*$/.test(said), said.slice(-300));

  // Scene files.
  await page.goto(`${base}index.html#maze`);
  await page.waitForFunction(() => window.studio.project?.name === 'maze' && window.game?.name === 'maze');
  await ready();
  await page.evaluate(() => window.studio.openFile('scenes/level.yaml'));
  const level = await page.evaluate(() => window.studio.view.state.doc.toString());
  await type(level.replace('smoothing: 8', 'smoothing: 3'));
  await waitOut(/sent to the game as a scene edit: scenes\/level\.yaml/);
  check('the scene edit reached the game', await page.evaluate(() => window.game.scenes.scenes.level.camera.smoothing === 3));
  await type('camera: [');
  await page.waitForFunction(() => /level\.yaml/.test([...document.querySelectorAll('#out .err')].map((d) => d.textContent).join('\n')), null, { timeout: 30000 });
  check('a broken scene file keeps the scenes the game has', await page.evaluate(() => window.game.scenes.scenes.level?.camera?.smoothing === 3));
  check('the game is still running', await page.evaluate(() => !window.game.error));

  // Revert all.
  await page.click('#revert-all');
  await page.click('#revert-all');
  await page.waitForFunction(() => window.studio.project.edits.size === 0);
  check('Revert all leaves no edits in maze', true);
  check('and the scene is the site\'s again', await page.waitForFunction(() => window.studio.view.state.doc.toString().includes('smoothing: 8'), null, { timeout: 10000 }).then(() => true, () => false));
  check('and so is the running game\'s', await page.waitForFunction(() => window.game.scenes.scenes.level?.camera?.smoothing === 8, null, { timeout: 10000 }).then(() => true, () => false));
  await page.goto(`${base}index.html#hello`);
  await ready();
  await page.click('#revert-all');
  await page.click('#revert-all');
  await page.waitForFunction(() => window.studio.project.edits.size === 0);
  check('hello is the site\'s again', await page.waitForFunction(() => window.studio.view.state.doc.toString().includes("'#7cc4ff'"), null, { timeout: 10000 }).then(() => true, () => false));

  check('no uncaught page errors', !errors.length, JSON.stringify(errors));
} finally {
  await browser.close();
  server.kill();
}
console.log(`${cases - failed}/${cases} passed`);
process.exit(failed ? 1 : 0);
