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
//   - Scene mode runs the scene editor on the studio's files: it sees the
//     studio's edits, its saves become edits that reach the game, and an
//     effect file opens in the VFX graph;
//   - Revert all puts every file back;
//   - the Profiler lists functions with their places, Memory and Frames
//     show the state's size and the tick times, and an error in the Log
//     links its place;
//   - a copy of a game keeps its own edits, Download .zip has every file
//     with the edits, and a game folder opens by URL;
//   - a .zip opens through the engine's archive reader as a game whose
//     files (its images too) are all its own.
import { spawn, spawnSync } from 'node:child_process';
import { createServer } from 'node:net';
import { createRequire } from 'node:module';
import { readdirSync, existsSync, readFileSync } from 'node:fs';
import { zipFiles } from './zip.js';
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
  // What the game and the studio say goes in the Log pane.
  const waitOut = (re) => page.waitForFunction((src) => new RegExp(src).test(document.getElementById('log').innerText), re.source, { timeout: 60000 });

  await page.goto(`${base}index.html#hello`);
  await ready();
  check('hello runs', await page.evaluate(() => !!window.game.hasState && !window.game.error));

  // The game list.
  await page.click('#open-games');
  const items = await page.$$eval('#game-list .game-item', (bs) => bs.map((b) => b.innerText));
  const games = readdirSync(new URL('../examples/games/', import.meta.url)).filter((n) => existsSync(new URL(`../examples/games/${n}/main.ys`, import.meta.url)));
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
  await page.waitForFunction(() => window.game.sources.some((s) => s.text.includes('defn extra')) && /reloaded \(\d+ ms\)[^]*reloaded \(\d+ ms\)/.test(document.getElementById('log').innerText), null, { timeout: 60000 });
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
  await page.waitForFunction(() => /level\.yaml/.test([...document.querySelectorAll('#log .err')].map((d) => d.textContent).join('\n')), null, { timeout: 30000 });
  check('a broken scene file keeps the scenes the game has', await page.evaluate(() => window.game.scenes.scenes.level?.camera?.smoothing === 3));
  check('the game is still running', await page.evaluate(() => !window.game.error));

  // Scene mode: the scene editor on the studio's files.
  await type(level.replace('smoothing: 8', 'smoothing: 5'));
  await page.evaluate(() => window.studio.flush(false));
  await page.click('#mode-scene');
  await page.evaluate(() => window.studio.sceneEditor());
  check('Scene mode pauses the game', await page.evaluate(() => window.game.paused));
  const noCode = await page.evaluate(() => window.studio.sceneCommand({ cmd: 'tool', tool: 'code' }));
  check('the embedded editor has no Code tool', noCode?.ok === false && /no tool/.test(noCode.error ?? ''), JSON.stringify(noCode));
  const opened = await page.evaluate(() => window.studio.sceneCommand({ cmd: 'open', scene: 'level' }));
  check('a command opens the level', opened?.ok === true, JSON.stringify(opened));
  const hostedSees = await page.waitForFunction(() => {
    const g = document.querySelector('#scene iframe').contentWindow.game;
    const h = [...(g.hosts.games?.values() ?? [])][0]?.game;
    return h?.overlay?.['scenes/level.yaml']?.includes('smoothing: 5');
  }, null, { timeout: 60000 }).then(() => true, () => false);
  check('the game the editor runs has the studio\'s edits', hostedSees);
  const saved = await page.evaluate(async () => [
    await window.studio.sceneCommand({ cmd: 'add', entity: { id: 'studio-gem', pos: [48, 48] } }),
    await window.studio.sceneCommand({ cmd: 'save' }),
  ]);
  check('the editor adds and saves', saved.every((r) => r?.ok === true), JSON.stringify(saved));
  const savedText = await page.evaluate(() => window.studio.project.read('scenes/level.yaml'));
  check('its save is a studio edit', savedText.includes('studio-gem'), savedText.slice(0, 200));
  check('made over the studio\'s own edit', savedText.includes('smoothing: 5'));
  await page.click('#mode-play');
  check('Play mode runs the game again', await page.evaluate(() => !window.game.paused));
  check('the saved scene reached the game', await page.waitForFunction(() => (window.game.scenes.scenes.level?.entities ?? []).some((e) => e.id === 'studio-gem'), null, { timeout: 30000 }).then(() => true, () => false));
  check('the open tab shows the save', await page.evaluate(() => window.studio.view.state.doc.toString().includes('studio-gem')));
  check('a scene file offers Open in Scene', await page.evaluate(() => !document.getElementById('in-scene').hidden && document.getElementById('in-scene').textContent === 'Open in Scene'));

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

  // Code intelligence (web/code-intel.js): the engine's lint, completion,
  // go to definition and format, on the text as it is typed.
  const hello = await page.evaluate(() => window.studio.view.state.doc.toString());
  await page.click('#problems-tab');
  await type(hello.replace('color:: color-of(s)', 'color:: colour-of(s)'));
  const flagged = await page.waitForSelector('.cm-lintRange-error', { timeout: 30000 }).then(() => true, () => false);
  check('an unknown name is marked in the editor', flagged);
  await page.waitForFunction(() => /colour-of/.test(document.getElementById('problems').innerText), null, { timeout: 30000 }).catch(() => {});
  const listed = await page.$$eval('#problems .problem-row', (rs) => rs.map((r) => r.innerText));
  check('and listed in Problems', listed.some((r) => r.includes('main.ys:') && r.includes('colour-of')), JSON.stringify(listed));
  check('the Problems tab counts it', /Problems \d+/.test(await page.textContent('#problems-tab')));
  await page.click('#problems .problem-row.error');
  const lineText = await page.evaluate(() => { const s = window.studio.view.state; return s.doc.lineAt(s.selection.main.head).text; });
  check('a click on a problem goes to its line', lineText.includes('colour-of'), lineText);

  await type(hello.replace('color:: color-of(s)', 'color:: color-o(s)'));
  await page.evaluate(() => {
    const v = window.studio.view;
    const at = v.state.doc.toString().indexOf('color-o(s)') + 'color-o'.length;
    v.dispatch({ selection: { anchor: at } });
    v.focus();
  });
  await page.keyboard.press('Control+Space');
  const offered = await page.waitForSelector('.cm-tooltip-autocomplete', { timeout: 15000 }).then((e) => e.innerText(), () => '');
  check('completion offers the game\'s own names', offered.includes('color-of'), offered.slice(0, 200));
  await page.keyboard.press('Escape');

  await type(hello);
  const at = (needle) => page.evaluate((n) => window.studio.view.state.doc.toString().indexOf(n) + 1, needle);
  await page.evaluate((pos) => window.studio.goToDef('main.ys', pos), await at('color-of(s)\n'));
  const def = await page.evaluate(() => { const s = window.studio.view.state; return s.doc.lineAt(s.selection.main.head).text; });
  check('go to definition finds the game\'s defn', def.startsWith('defn color-of'), def);
  await page.evaluate((pos) => window.studio.goToDef('main.ys', pos), await at('clamp('));
  await page.waitForFunction(() => [...document.querySelectorAll('.tab[aria-selected="true"] .tab-name')].some((b) => b.title === 'prelude.ys'), null, { timeout: 10000 }).catch(() => {});
  const pre = await page.evaluate(() => { const s = window.studio.view.state; return [s.doc.lineAt(s.selection.main.head).text, s.readOnly]; });
  check('and a prelude function opens the prelude, read-only', pre[0].startsWith('defn clamp') && pre[1], JSON.stringify(pre));
  await page.evaluate(() => window.studio.openFile('main.ys'));
  check('the tab comes back with its text', await page.evaluate((h) => window.studio.view.state.doc.toString() === h, hello));

  await type(hello.replace('SPEED =: 220', 'SPEED =: 220   ') + '\n\n');
  await page.evaluate(() => window.studio.formatActive());
  const formatted = await page.evaluate(() => window.studio.view.state.doc.toString());
  check('Format lays the file out as gay fmt does', formatted === hello, JSON.stringify(formatted.slice(-40)));
  await page.waitForFunction(() => window.studio.project.edits.size === 0, null, { timeout: 10000 }).catch(() => {});
  check('formatted back to the site\'s text, so no edit is left', await page.evaluate(() => window.studio.project.edits.size === 0));

  // The bottom panel: Log, Profiler, Memory and Frames.
  await page.click('#profiler-tab');
  await page.click('#profile-start');
  await page.waitForTimeout(1500);
  await page.click('#profile-stop');
  await page.waitForFunction(() => document.querySelectorAll('#profile-rows tr').length > 1, null, { timeout: 30000 }).catch(() => {});
  const prof = await page.evaluate(() => ({
    rows: document.querySelectorAll('#profile-rows tr').length - 1,
    places: [...document.querySelectorAll('#profile-rows a.place')].map((a) => a.textContent),
    note: document.getElementById('profile-note').textContent,
  }));
  check('the profiler lists functions', prof.rows > 0, JSON.stringify(prof));
  check('with links to their lines in the game', prof.places.some((p) => /^main\.ys:\d+$/.test(p)), JSON.stringify(prof.places.slice(0, 5)) + await page.evaluate(() => document.getElementById('profile-rows').innerText.slice(0, 600)));
  if (prof.places.length) {
    const at = prof.places.find((p) => /^main\.ys:/.test(p));
    await page.click(`#profile-rows a.place >> text="${at}"`);
    const line = Number(at.split(':')[1]);
    check('a click opens the line', await page.evaluate((n) => window.studio.view.state.doc.lineAt(window.studio.view.state.selection.main.head).number === n, line));
  }
  await page.click('#memory-tab');
  check('Memory shows the state\'s size', await page.waitForFunction(() => /^state \d/.test(document.getElementById('memory-note').textContent), null, { timeout: 15000 }).then(() => true, () => false),
    await page.textContent('#memory-note'));
  await page.click('#memory-largest');
  check('and its largest parts', await page.waitForFunction(() => document.getElementById('memory-parts').textContent.length > 0, null, { timeout: 15000 }).then(() => true, () => false));
  await page.click('#frames-tab');
  check('Frames shows the tick times', await page.waitForFunction(() => /\d+ ticks · tick p50/.test(document.getElementById('frames-note').textContent), null, { timeout: 15000 }).then(() => true, () => false),
    await page.textContent('#frames-note'));
  // A YS error names its place, which opens the line.
  await page.evaluate(() => window.studio.openFile('main.ys'));
  const good = await page.evaluate(() => window.studio.view.state.doc.toString());
  await type(`${good.trimEnd()}\n\ndefn view(s): nope-not-a-fn(s)\n`);
  await page.click('#repl-tab');
  const linked = await page.waitForFunction(() => [...document.querySelectorAll('#log .err a.place')].map((a) => a.textContent), null, { timeout: 30000 })
    .then((h) => h.jsonValue(), () => []);
  check('an error in the Log links its place', linked.some((p) => p.startsWith('main.ys:')), JSON.stringify(linked));
  check('and the Log tab counts it while hidden', /^Log \d+/.test(await page.textContent('#log-tab')), await page.textContent('#log-tab'));
  await type(good);
  await page.evaluate(() => window.studio.flush(true));

  // An effect file opens in the VFX graph.
  await page.goto(`${base}index.html#sparks`);
  await page.waitForFunction(() => window.studio.project?.name === 'sparks' && window.game?.name === 'sparks');
  await ready();
  await page.evaluate(() => window.studio.openFile('particles/fire.yaml'));
  check('an effect file offers the VFX graph', await page.textContent('#in-scene') === 'VFX graph');
  const fx = await page.evaluate(async () => {
    const replies = [];
    const g = await window.studio.sceneEditor();
    for (const c of [{ cmd: 'vfx-show', vfx: 'particles/fire' }, { cmd: 'tool', tool: 'vfx-graph' }]) replies.push(await g.command(c));
    return replies;
  });
  check('it opens in the VFX graph', fx.every((r) => r?.ok === true) && fx[1].tool === 'vfx-graph', JSON.stringify(fx).slice(0, 300));
  await page.click('#mode-play');

  // Copies: a game of your own from one in the list.
  await page.goto(`${base}index.html#hello`);
  await page.waitForFunction(() => window.studio.project?.name === 'hello' && window.game?.name === 'hello');
  await ready();
  await page.evaluate(() => window.studio.openFile('main.ys'));
  const hello0 = await page.evaluate(() => window.studio.view.state.doc.toString());
  await type(hello0.replace("'#7cc4ff'", "'#00ff00'"));
  await page.evaluate(() => window.studio.flush(false));
  const made = await page.evaluate(() => window.studio.copyGame('My Hello'));
  await page.waitForFunction(() => window.studio.project?.name === 'copy/my-hello' && window.game?.hasState);
  check('a copy opens under its own name', made?.id === 'my-hello' && await page.evaluate(() => location.hash === '#copy/my-hello'), JSON.stringify(made));
  check('with the edits made so far', (await page.evaluate(() => window.studio.project.read('main.ys'))).includes("'#00ff00'"));
  check('and runs them', await page.evaluate(() => window.game.ys.eval('color-of(S)').then((r) => r.data)) === '#00ff00');
  await page.evaluate(() => window.studio.openFile('main.ys'));
  await type(hello0.replace("'#7cc4ff'", "'#0000ff'"));
  await page.evaluate(() => window.studio.flush(false));
  await page.goto(`${base}index.html#hello`);
  await page.waitForFunction(() => window.studio.project?.name === 'hello' && window.game?.hasState);
  check('the game keeps its own edits', (await page.evaluate(() => window.studio.project.read('main.ys'))).includes("'#00ff00'"));
  await page.click('#open-games');
  check('the game list shows the copy', await page.isVisible('#copy-list [data-name="copy/my-hello"]'));
  await page.click('#copy-list [data-name="copy/my-hello"]');
  await page.waitForFunction(() => window.studio.project?.name === 'copy/my-hello' && window.game?.hasState);
  check('and the copy keeps its', (await page.evaluate(() => window.studio.project.read('main.ys'))).includes("'#0000ff'"));

  // Download .zip: every file, with the edits.
  const [download] = await Promise.all([page.waitForEvent('download'), page.click('#download-zip')]);
  const zipPath = await download.path();
  const unzipped = spawnSync('python3', ['-I', '-c', 'import json,sys,zipfile; z=zipfile.ZipFile(sys.argv[1]); print(json.dumps([z.namelist(), z.read("main.ys").decode()]))', zipPath], { encoding: 'utf8' });
  const [names, zippedMain] = JSON.parse(unzipped.stdout || '[[], ""]');
  check('the zip is named for the game', download.suggestedFilename() === 'copy-my-hello.zip', download.suggestedFilename());
  check('and has its files, with the edits', names.includes('main.ys') && zippedMain.includes("'#0000ff'"), JSON.stringify(names));
  await page.evaluate(() => window.studio.removeCopy('my-hello'));
  await page.waitForFunction(() => window.studio.project?.name === 'hello');
  check('a deleted copy is gone, its game opens', await page.evaluate(() => !JSON.parse(localStorage.getItem('gay-engine-studio-copies')).length));
  await page.evaluate(() => window.studio.project.revertAll());

  // Open a folder by URL.
  const folder = new URL('../examples/games/pong/', base).href;
  await page.goto(`${base}index.html?open=${encodeURIComponent(folder)}`);
  await page.waitForFunction((u) => window.studio.project?.name === `url:${u}` && window.game?.hasState, folder, { timeout: 120000 });
  check('a folder opens by URL', await page.evaluate(() => !window.game.error && window.studio.project.paths().includes('main.ys')));
  check('and the address names it', await page.evaluate((u) => decodeURIComponent(location.hash) === `#url:${u}` && !location.search.includes('open='), folder));
  check('its saves are its own, not the listed game\'s', await page.evaluate(() => window.game.name.startsWith('url-') && window.game.name !== 'pong'));

  // Open a .zip: the engine's archive reader, every file the project's own.
  const walk = (dir, pre = '') => readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory()
    ? walk(`${dir}/${e.name}`, `${pre}${e.name}/`) : [[`sprites/${pre}${e.name}`, readFileSync(`${dir}/${e.name}`)]]));
  const zipped = zipFiles(walk(`${root}examples/games/sprites`).map(([p, b]) => [p, new Uint8Array(b)]));
  await page.click('#open-games');
  await page.setInputFiles('#open-zip', { name: 'sprites.zip', mimeType: 'application/zip', buffer: Buffer.from(zipped) });
  await page.waitForFunction(() => window.studio.project?.name?.startsWith('copy/sprites') && (window.game?.hasState || window.game?.error), null, { timeout: 120000 });
  await page.waitForTimeout(1500);
  const z = await page.evaluate(() => ({
    error: window.game.error, paths: window.studio.project.paths(), own: [...(window.game.fileUrls?.keys() ?? [])],
    title: document.getElementById('game-name').textContent, log: document.getElementById('log').textContent,
  }));
  check('a zip opens as a game of its own', !z.error && z.paths.includes('main.ys') && z.paths.includes('assets/sheet.png'), JSON.stringify(z).slice(0, 300));
  check('its images reach the game from the zip', z.own.includes('assets/sheet.png') && !/sheet\.png[^\n]*(404|HTTP)/.test(z.log), JSON.stringify(z.own));
  check('it takes its title from its config', z.title !== 'sprites' && z.title.length > 0, z.title);
  check('the game list shows it', await page.evaluate(() => JSON.parse(localStorage.getItem('gay-engine-studio-copies')).some((c) => c.zip === 'sprites.zip')));
  await page.click('#open-games');
  await page.setInputFiles('#open-zip', { name: 'nothing.zip', mimeType: 'application/zip', buffer: Buffer.from(zipFiles([['a.txt', 'x']])) });
  check('a zip with no game says so', await page.waitForFunction(() => /nothing\.zip: no main\.ys/.test(document.getElementById('log').textContent), null, { timeout: 10000 }).then(() => true, () => false));
  await page.evaluate(async () => { for (const c of JSON.parse(localStorage.getItem('gay-engine-studio-copies'))) await window.studio.removeCopy(c.id); });

  check('no uncaught page errors', !errors.length, JSON.stringify(errors));
} finally {
  await browser.close();
  server.kill();
}
console.log(`${cases - failed}/${cases} passed`);
process.exit(failed ? 1 : 0);
