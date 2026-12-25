// node web/mcp.e2e.mjs [old]: `gay mcp --listen` (docs/mcp.md) plays games on a real browser page.
// Needs web/engine/pkg (scripts/build-web.sh engine), target/release/gay (GAY_ENGINE names another
// build) and Playwright with Chromium (run with NODE_PATH=$(npm root -g)). `old` runs the pages on
// engine.js's own game flow (?core=0).
//
// It is the agent, over stdin and stdout, and the person, with Playwright's keyboard: steps go at
// the game's speed, a person's keys end up in the recording, which plays back the same on the
// desktop engine, saves stay in memory, an edited file reaches the page, a link the agent leaves
// alone stays up, and an error, a quit and a reloaded page leave the session usable.
import { spawn } from 'node:child_process';
import { cpSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const root = fileURLToPath(new URL('..', import.meta.url));
const GAY = process.env.GAY_ENGINE ?? join(root, 'target/release/gay');
const OLD = process.argv[2] === 'old';
const wait = (ms) => new Promise((r) => setTimeout(r, ms));

const MOVER = `!ys-0
defn config()::
  title: Mover
  width: 320
  height: 180
  tick-rate: 60

defn init(env):
  =>: hash-map("x" 0 "seed" env.seed "score" get-in(env.saves ["main" "score"]))

defn update(s in):
  cond:
    in.pressed.l: fx(s {"log" "hello"})
    in.pressed.q: fx(s {"quit" true})
    in.pressed.k: fx(s {"save" {"score" s.x}})
    in.keys.right: assoc(s "x" (s.x + 1))
    else: s

defn view(s)::
- rect:: vector(s.x 80 10 10)
  color: '#ff0000'
`;

const TURNS = `!ys-0
defn config()::
  title: Turns
  width: 320
  height: 180
  tick-rate: 0

defn init(env):
  =>: hash-map("moves" 0 "slides" 0)

defn update(s in):
  cond:
    in.pressed.right: fx(assoc(s "moves" (s.moves + 1)) {"update-again" true})
    ((in.woke == "again") && (s.slides < 3)): fx(assoc(s "slides" (s.slides + 1)) {"update-again" true})
    else: s

defn view(s)::
- text:: vector(8 8 str(s.moves))
`;

let failed = 0;
function check(what, ok, saw = '') {
  console.log(ok ? `ok   ${what}` : `FAIL ${what}: ${typeof saw === 'string' ? saw : JSON.stringify(saw).slice(0, 600)}`);
  if (!ok) failed++;
}

/** An MCP client of one `gay mcp`. */
class Session {
  constructor(...args) {
    this.p = spawn(GAY, ['mcp', ...args], { stdio: ['pipe', 'pipe', 'ignore'] });
    this.n = 0;
    this.waiting = new Map();
    this.stray = [];
    createInterface({ input: this.p.stdout }).on('line', (line) => {
      let m;
      try { m = JSON.parse(line); } catch { this.stray.push(line); return; }
      this.waiting.get(m.id)?.(m);
    });
  }

  send(m) { this.p.stdin.write(`${JSON.stringify(m)}\n`); }

  ask(method, params) {
    const id = ++this.n;
    this.send({ jsonrpc: '2.0', id, method, params });
    return new Promise((ok) => this.waiting.set(id, ok));
  }

  async hello() {
    const params = { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'test', version: '1' } };
    this.about = (await this.ask('initialize', params)).result.instructions;
    this.send({ jsonrpc: '2.0', method: 'notifications/initialized' });
    return this;
  }

  async call(name, args = {}) {
    const { result } = await this.ask('tools/call', { name, arguments: args });
    return result.isError ? { refused: result.content[0].text } : { ...result.structuredContent, content: result.content };
  }

  async close() {
    const ended = new Promise((ok) => this.p.on('exit', ok));
    this.p.stdin.end();
    await ended;
  }
}

const tmp = mkdtempSync(join(tmpdir(), 'gay-mcp-web-'));
function folder(name, text) {
  mkdirSync(join(tmp, name), { recursive: true });
  writeFileSync(join(tmp, name, 'main.ys'), text);
  return join(tmp, name);
}

/** The page of the session's `link`, once it is linked. */
async function open(browser, s) {
  const { page: url } = await s.call('link');
  const page = await browser.newPage({ viewport: { width: 800, height: 600 } });
  page.said = [];
  page.on('console', (m) => page.said.push(m.text()));
  page.on('pageerror', (e) => page.said.push(`pageerror: ${e.message}`));
  await page.goto(url + (OLD ? '&core=0' : ''));
  for (let i = 0; i < 600 && !(await s.call('link')).linked; i++) await wait(100);
  return page;
}

const browser = await chromium.launch();
try {
  const mover = folder('mover', MOVER);
  let s = await new Session('--listen', '0', mover).hello();
  let r = await s.call('link', { qr: true });
  check('link has the page, and its QR code', /^http:.*\/\?remote=ws/.test(r.page) && r.qr.split('\n').length > 15 && !r.linked, r);
  check('a step says how to link', /no game is linked/.test((await s.call('step')).refused));
  const page = await open(browser, s);
  check('it runs on the page asked for', page.said.some((t) => t.includes("engine.js's own game flow")) === OLD, page.said);

  // A slot the player has: the game starts with it, and it stays as it is.
  const slot = () => page.evaluate(() => localStorage.getItem(`gay-engine:${window.game.name}:main`));
  await page.evaluate(() => localStorage.setItem(`gay-engine:${window.game.name}:main`, '{"score":9}'));
  r = await s.call('step', { ticks: 60, keys: ['right'], paths: { x: 'x', score: 'score' } });
  check('the page starts over with its save slots and steps', r.restarted && r.ran === 60 && r.values?.x === 60 && r.values.score === 9, r);
  let began = Date.now();
  r = await s.call('step', { ticks: 120, keys: ['right'], paths: { x: 'x' } });
  check('120 updates take about two seconds', Date.now() - began > 1800 && Date.now() - began < 4000 && r.values.x === 180, Date.now() - began);
  r = await s.call('step', { keys: ['l'], picture: true });
  check('logs come, and a picture', r.logs?.[0] === 'hello' && r.content.some((c) => c.type === 'image'), r);
  r = await s.call('eval', { code: 'S.x + 1' });
  check('eval reads the state', r.value === 181, r);
  await wait(10500);
  r = await s.call('state');
  check('the link stays up while the agent thinks, and the game stands still', !r.restarted && r.tick === 181, r);

  const playing = s.call('play', { seconds: 2 });
  await wait(700);
  await page.keyboard.down('ArrowRight');
  await wait(600);
  await page.keyboard.up('ArrowRight');
  r = await playing;
  const { x } = (await s.call('state', { paths: { x: 'x' } })).state;
  check('a person\'s keys move it', x > 200 && x < 240, x);
  check('play says what ran and what was pressed', r.ran > 60 && r.ran < 150 && r.pressed.join() === 'right', r);
  await page.keyboard.press('ArrowRight', { delay: 100 });
  r = await s.call('step', { ticks: 5, paths: { x: 'x' } });
  check('their keys do nothing once it is held', r.values.x === x, r);
  r = await s.call('recording', { out: 'person.jsonl' });
  check('the recording with the person plays back the same here', r.same === true, r);

  await s.call('step', { keys: ['k'] });
  const kept = await page.evaluate(() => window.game.saves().main.score);
  check('a save stays in memory', (await slot()) === '{"score":9}' && kept === x, [await slot(), kept]);
  await s.call('restart', { seed: 7 });
  r = (await s.call('state')).state;
  check('a restart takes a seed and the slots of before', r.seed === 7 && r.score === 9 && r.x === 0, r);

  await s.call('step', { ticks: 5, keys: ['right'] });
  const edit = async (text) => { await wait(1100); folder('mover', text); await wait(600); };
  await edit(MOVER.replace('s.x + 1)', 's.x + 5)'));
  r = await s.call('step', { ticks: 2, keys: ['right'], paths: { x: 'x' } });
  check('an edited file reaches the page', r.reloaded && r.values.x === 15, r);
  await edit(MOVER.replace('s.x + 1)', 's.x + S.y)'));
  r = await s.call('step', { ticks: 2, keys: ['right'] });
  check('a mistake is told', !!r.error, r);
  await edit(MOVER);
  r = await s.call('step', { ticks: 2, keys: ['right'], paths: { x: 'x' } });
  check('and gone once fixed', !r.error && r.values?.x === 17, r);

  r = await s.call('step', { ticks: 5, keys: ['q'] });
  check('a quit is told and stops the step', r.quit && r.ran === 1, r);
  check('after which nothing runs', /has quit/.test((await s.call('step')).refused));
  await s.call('restart');
  r = await s.call('step', { ticks: 3 });
  check('until a restart', r.tick === 3, r);

  await page.reload();
  await wait(500);
  for (let i = 0; i < 300 && !(await s.call('link')).linked; i++) await wait(100);
  r = await s.call('step', { ticks: 3 });
  if (r.refused) r = await s.call('step', { ticks: 3 });
  check('a reloaded page starts over', r.restarted && r.tick === 3, r);
  await page.close();
  await wait(500);
  check('a closed page is told', /no game is linked/.test((await s.call('step')).refused));
  check('what it did can still be saved', (await s.call('recording', { out: 'gone.jsonl' })).updates === 3);
  check('nothing but the protocol on stdout', s.stray.length === 0, s.stray);
  await s.close();

  s = await new Session('--listen', '0', folder('turns', TURNS)).hello();
  let p = await open(browser, s);
  r = await s.call('step', { keys: ['right'], paths: { slides: 'slides', moves: 'moves' } });
  check('a turn runs with the updates it asks for', r.values?.slides === 3 && r.values.moves === 1 && r.ran === 1, r);
  r = await s.call('recording', { out: 'turns.jsonl' });
  check('and plays back', r.same === true && r.updates === 5, r);
  await s.close();
  await wait(4000);
  const last = await p.evaluate(() => [document.getElementById('status').textContent, window.game.paused]);
  check('when the session ends the page says so, and the game goes on', /has ended/.test(last[0]) && last[1] === false && !p.said.some((t) => t.includes('trying again')), [last, p.said]);
  await p.close();

  // A real game with physics, sounds and a tile map.
  cpSync(join(root, 'examples/games/ledge'), join(tmp, 'ledge'), { recursive: true });
  s = await new Session('--listen', '0', join(tmp, 'ledge')).hello();
  p = await open(browser, s);
  for (const keys of [['right'], ['right', 'space'], ['left'], ['right', 'space']]) r = await s.call('step', { ticks: 60, keys });
  check('ledge runs without an error', !r.error && r.tick === 240, r);
  r = await s.call('recording', { out: 'ledge.jsonl' });
  check('and its recording plays back the same here', r.same === true, r);
  await p.close();
  await s.close();
} finally {
  await browser.close();
  rmSync(tmp, { recursive: true, force: true });
}
console.log(failed ? `${failed} failed` : 'all passed');
process.exit(failed ? 1 : 0);
