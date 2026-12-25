// node web/pictures.mjs --examples DIR [--old-examples DIR --old-engine DIR] [...]: a picture
// of every game of gay-engine-examples in Chrome with WebGPU, and what changed in it.
//
//   --examples DIR      the games: folders with a main.ys and a gallery.yaml
//   --engine DIR        the engine: target/release/gay, web/engine/pkg and web/physics/pkg in
//                       it (default: this checkout)
//   --old-examples DIR, --old-engine DIR   another day's, to compare with
//   --only A,B          these games only
//   --out DIR           default out/pictures: new/, old/, compare/ and summary.md
//   --limit SECS        for one picture, 120 by default
//
// Each game plays its gallery.yaml's `shot:` steps (the ones of its gallery screenshot) in
// its own web export, from seed 1, and is drawn once. A run draws both days on one machine,
// so no reference pictures are kept, and a change of the browser changes both sides.
//
// A game fails (exit 1) when its page stops with an error, or when its picture is far closer
// to one flat colour than the desktop's (`gay shot`) of the same moment: a shader or pipeline
// the browser refuses leaves its draws out, often without a word in the console. A game may be
// dark by design, hence the desktop's picture and not a number for all. Differences between the
// days are findings to look at, never failures: games change every day.
//
// Needs Playwright with Chromium (run with NODE_PATH=$(npm root -g)) and a software Vulkan
// driver for `gay shot` (lavapipe). The pictures are small and drawn once, since Chromium's software
// adapter takes many seconds for a big 3D frame; a game too slow even so gets no picture,
// which the summary says.
import { execFile } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { createRequire } from 'node:module';
import { extname, join, normalize, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { parseArgs, promisify } from 'node:util';
import { load as loadYaml } from './vendor/js-yaml.mjs';

const { chromium } = createRequire(import.meta.url)('playwright');
const root = fileURLToPath(new URL('..', import.meta.url));
const { values: opts } = parseArgs({ options: {
  examples: { type: 'string' }, engine: { type: 'string', default: root },
  'old-examples': { type: 'string' }, 'old-engine': { type: 'string' },
  only: { type: 'string' }, out: { type: 'string', default: 'out/pictures' }, limit: { type: 'string', default: '120' },
} });
if (!opts.examples || !opts['old-examples'] !== !opts['old-engine']) {
  console.error('usage: node web/pictures.mjs --examples DIR [--engine DIR] [--old-examples DIR --old-engine DIR] [--only A,B] [--out DIR] [--limit SECS]');
  process.exit(2);
}
const LIMIT = Number(opts.limit) * 1000;
const out = resolve(opts.out);
const side = (name, examples, engine) => ({ name, examples: resolve(examples), engine: resolve(engine) });
const now = side('new', opts.examples, opts.engine);
const before = opts['old-examples'] ? side('old', opts['old-examples'], opts['old-engine']) : null;

/** The room a page has: a game that isn't resizable fits into it. */
const ROOM = { width: 480, height: 300 };
/** One flat colour: this much more of the picture than on the desktop, or all of either. */
const FLATTER = 0.4, FLAT = 0.999;
/** A day-to-day difference worth a look: this share of the pixels, each off by more than OFF levels. */
const CHANGED = 0.005, OFF = 24;

// Needs its own engine build (its native plugin compiled in), which has no web export.
const SKIP = new Set(['gaugeloft']);
const only = opts.only?.split(',');
const games = readdirSync(now.examples)
  .filter((g) => !SKIP.has(g) && (!only || only.includes(g)) && existsSync(`${now.examples}/${g}/main.ys`) && existsSync(`${now.examples}/${g}/gallery.yaml`))
  .sort();
const missing = only?.filter((g) => !games.includes(g)) ?? [];
if (missing.length || !games.length) {
  console.error(`no such game: ${missing.join(', ') || opts.examples}`);
  process.exit(2);
}

const gay = async (engine, args, cwd = engine) => (await promisify(execFile)(`${engine}/target/release/gay`, args, { cwd, maxBuffer: 1 << 26, timeout: LIMIT })).stdout;
/** What a command that failed said last. */
const said = (e) => String(e.killed ? 'out of time' : e.stderr || e.message).trim().split('\n').pop().slice(0, 300);

/** The game's own input recording: its gallery screenshot's, by the examples' tool. */
async function recording(examples, game, file) {
  const shot = loadYaml(readFileSync(`${examples}/${game}/gallery.yaml`, 'utf8'))?.shot ?? {};
  if (shot.input) writeFileSync(file, readFileSync(`${examples}/${game}/${shot.input}`));
  else await gay(now.engine, ['script', 'tools/make_input.ys', file, ...(shot.steps ?? ['60']).map(String)], examples);
}

const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.wasm': 'application/wasm', '.svg': 'image/svg+xml' };
/** Serves a folder on a free port. */
async function serve(dir) {
  const server = createServer((req, res) => {
    const path = normalize(decodeURIComponent(new URL(req.url, 'http://x').pathname)).replace(/\/$/, '/index.html');
    let body;
    try { body = readFileSync(join(dir, path)); } catch { return res.writeHead(404).end(); }
    res.setHeader('content-type', TYPES[extname(path)] ?? 'application/octet-stream').end(body);
  });
  await new Promise((ok) => server.listen(0, '127.0.0.1', ok));
  return server;
}

/** In the page: play the inputs without drawing, then draw one frame and read it back. */
async function playAndDraw({ seed, inputs, room }) {
  const g = window.game;
  if (g.config.resizable) { g.layout(room.width, room.height); g.layout = () => {}; }
  const draw = g.render;
  g.render = () => {};
  await g.start(seed);
  for (const input of inputs) {
    if (g.error) break;
    await g.exclusive(() => g.update(input.dt, input));
  }
  g.render = draw;
  if (g.error) return { error: g.error };
  // The renderer asks for pictures and fonts as it meets them: let them land.
  g.render();
  await new Promise((r) => setTimeout(r, 2000));
  let px = null;
  // takePixels gives up after 20 s, and a slow frame may take longer: ask until time is up.
  while (!px) {
    g.renderer.capture();
    g.render();
    try { px = await g.renderer.takePixels(); } catch (e) { if (!/never finished/.test(String(e))) return { error: String(e) }; }
  }
  const c = document.createElement('canvas');
  c.width = px.width; c.height = px.height;
  c.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(px.data), px.width, px.height), 0, 0);
  return { error: g.error ?? null, png: c.toDataURL() };
}

/** A game's picture in Chrome: {png (a data URL)}, {error} or {slow}. */
async function shoot(where, game, inputs) {
  const dir = `${out}/web/${where.name}-${game}`;
  const started = Date.now();
  let server, context;
  try {
    await gay(where.engine, ['bundle', `${where.examples}/${game}`, '--out', dir, '--web']);
    server = await serve(dir);
    context = await browser.newContext({ viewport: ROOM });
    const page = await context.newPage();
    const errors = [];
    page.on('pageerror', (e) => errors.push(String(e)));
    page.on('console', (m) => { if (m.type() === 'error' && !/Failed to load resource/.test(m.text())) errors.push(m.text()); });
    // The page draws nothing on its own once the game is there: each frame is work queued
    // before the one that is wanted.
    await page.addInitScript(() => {
      const raf = window.requestAnimationFrame.bind(window);
      window.requestAnimationFrame = (f) => (window.game?.hasState ? 0 : raf(f));
      setInterval(() => { if (window.game) window.game.paused = true; }, 5);
    });
    const work = (async () => {
      await page.goto(`http://localhost:${server.address().port}/?renderer=webgpu&res=native&offscreen&mute`);
      await page.waitForFunction(() => window.game?.hasState || window.game?.error, null, { timeout: LIMIT, polling: 100 });
      const [{ seed = 1 }, ...rest] = inputs;
      return page.evaluate(playAndDraw, { seed, inputs: rest, room: ROOM });
    })();
    work.catch(() => {});   // after the time limit its page is closed under it
    let timer;
    const late = new Promise((ok) => { timer = setTimeout(() => ok({ slow: true }), LIMIT); });
    const got = await Promise.race([work, late]).finally(() => clearTimeout(timer));
    return { ...got, error: got.error ?? errors[0]?.slice(0, 300) ?? null, took: (Date.now() - started) / 1000 };
  } catch (e) {
    return { error: said(e), took: (Date.now() - started) / 1000 };
  } finally {
    await context?.close();
    server?.close();
    rmSync(dir, { recursive: true, force: true });
  }
}

const dataUrl = (file) => `data:image/png;base64,${readFileSync(file, 'base64')}`;
const savePng = (file, url) => writeFileSync(file, Buffer.from(url.split(',')[1], 'base64'));

/** In a page: the share of each picture in its commonest colour, all at the first one's size. */
async function flatness(urls) {
  const shares = [];
  let size = null;
  for (const url of urls) {
    const bitmap = await createImageBitmap(await (await fetch(url)).blob());
    size ??= [bitmap.width, bitmap.height];
    const c = new OffscreenCanvas(...size).getContext('2d');
    c.imageSmoothingQuality = 'high';
    c.drawImage(bitmap, 0, 0, ...size);
    const { data } = c.getImageData(0, 0, ...size);
    const seen = new Map();
    for (let i = 0; i < data.length; i += 4) {
      const k = (data[i] >> 3) << 10 | (data[i + 1] >> 3) << 5 | data[i + 2] >> 3;
      seen.set(k, (seen.get(k) ?? 0) + 1);
    }
    shares.push(Math.max(...seen.values()) / (data.length / 4));
  }
  return shares;
}

/** In a page: how much of two pictures differs, and both side by side with the difference. */
async function compare({ old, now, off }) {
  const [a, b] = await Promise.all([old, now].map(async (u) => createImageBitmap(await (await fetch(u)).blob())));
  const w = Math.max(a.width, b.width), h = Math.max(a.height, b.height);
  const c = document.createElement('canvas');
  c.width = w * 3 + 16; c.height = h;
  const g = c.getContext('2d');
  g.fillStyle = '#fff';
  g.fillRect(0, 0, c.width, h);
  g.drawImage(a, 0, 0);
  g.drawImage(b, w + 8, 0);
  const [pa, pb] = [g.getImageData(0, 0, w, h), g.getImageData(w + 8, 0, w, h)];
  const mark = new ImageData(w, h);
  let n = 0;
  for (let i = 0; i < pa.data.length; i += 4) {
    const d = Math.max(...[0, 1, 2].map((k) => Math.abs(pa.data[i + k] - pb.data[i + k])));
    if (d > off) n++;
    mark.data.set(d > off ? [220, 0, 60, 255] : [235, 235, 235, 255], i);
  }
  g.putImageData(mark, (w + 8) * 2, 0);
  return { share: n / (w * h), png: c.toDataURL() };
}

/** One game: {game, status ('ok', 'FAIL', 'changed' or 'no picture'), note, took}. */
async function check(game, tools) {
  const started = Date.now();
  const row = (status, note = '') => ({ game, status, note, took: (Date.now() - started) / 1000 });
  const rec = `${out}/input/${game}.jsonl`, desk = `${out}/desktop/${game}.png`;
  let inputs;
  try {
    await recording(now.examples, game, rec);
    inputs = readFileSync(rec, 'utf8').trim().split('\n').map((l) => JSON.parse(l));
  } catch (e) { return row('FAIL', `its recording: ${said(e)}`); }
  const got = await shoot(now, game, inputs);
  if (got.error) return row('FAIL', got.error);
  if (got.slow) return row('no picture', `not drawn in ${opts.limit} s on a software GPU`);
  savePng(`${out}/new/${game}.png`, got.png);
  let shares;
  try {
    await gay(now.engine, ['shot', `${now.examples}/${game}`, '--input', rec, '--out', desk, '--saves', `${out}/saves/${game}`]);
    shares = await tools.evaluate(flatness, [got.png, dataUrl(desk)]);
  } catch (e) { return row('FAIL', `gay shot: ${said(e)}`); }
  const [web, desktop] = shares.map((s) => `${Math.round(s * 100)}%`);
  if (shares[0] >= FLAT || shares[1] >= FLAT || shares[0] - shares[1] > FLATTER) {
    return row('FAIL', `${web} of the picture is one colour in Chrome, ${desktop} on the desktop`);
  }
  if (!before || !existsSync(`${before.examples}/${game}/main.ys`)) return row('ok', before ? 'a new game' : '');
  // The new steps on both days, so a changed recording alone doesn't differ.
  const old = await shoot(before, game, inputs);
  if (!old.png || old.error) return row('changed', `no picture of the day before: ${old.error ?? 'too slow'}`);
  savePng(`${out}/old/${game}.png`, old.png);
  const { share, png } = await tools.evaluate(compare, { old: old.png, now: got.png, off: OFF });
  if (share <= CHANGED) return row('ok');
  savePng(`${out}/compare/${game}.png`, png);
  return row('changed', `${(share * 100).toFixed(1)}% of the picture, compare/${game}.png`);
}

rmSync(out, { recursive: true, force: true });
for (const d of ['new', 'old', 'compare', 'input', 'desktop', 'saves', 'web']) mkdirSync(`${out}/${d}`, { recursive: true });
const browser = await chromium.launch({ args: ['--enable-unsafe-webgpu'] });
const rows = [];
try {
  const todo = [...games];
  // Two at a time: a software frame already uses every core.
  await Promise.all([1, 2].map(async () => {
    const tools = await browser.newPage();
    for (let game = todo.shift(); game; game = todo.shift()) {
      const r = await check(game, tools);
      rows.push(r);
      console.log(`${r.status.padEnd(10)}  ${game.padEnd(20)} ${r.took.toFixed(1).padStart(6)}s  ${r.note}`);
    }
  }));
} finally {
  await browser.close();
}
rmSync(`${out}/web`, { recursive: true, force: true });
rmSync(`${out}/saves`, { recursive: true, force: true });

const count = (status) => rows.filter((r) => r.status === status).length;
const line = `${rows.length} games: ${count('FAIL')} failed, ${count('changed')} changed, ${count('no picture')} without a picture`;
const order = ['FAIL', 'changed', 'no picture', 'ok'];
rows.sort((a, b) => order.indexOf(a.status) - order.indexOf(b.status) || (a.game < b.game ? -1 : 1));
const cell = (s) => s.replace(/\s+/g, ' ').replaceAll('|', '\\|');
writeFileSync(`${out}/summary.md`, [
  '### Pictures of the examples in Chrome', '', `${line}.`, '',
  '| game | result | |', '|---|---|---|', ...rows.map((r) => `| ${r.game} | ${r.status} | ${cell(r.note)} |`), '',
].join('\n'));
console.log(`\n${line}; ${out}/summary.md`);
process.exit(count('FAIL') ? 1 : 0);
