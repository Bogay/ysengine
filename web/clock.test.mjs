// node web/clock.test.mjs: the cases of tests/input/clock.json in the
// browser: when the page's loop (Game.run in web/engine.js) updates a game, on a
// clock, timers and a screen of the test's own. A case gives the game's
// `tick-rate` and may have
//   late      how late every timer runs, in ms
//   hold      timers run only at whole multiples of this, as on a hidden page
//   refresh   ms from one refresh of the screen to the next (none without it)
//   phase     when the first refresh comes (one `refresh` in, without it)
//   slow      {update: ms}: updates that take long; "all" is every other one
//   effects   {update: effect}: what an update returns; "0" is init's
//   until     when it ends, in ms
// and `updates` lists the ms each update ran at, with `input.woke` when it has one
// (only the `last` few when the case says so).
import { readFileSync } from 'node:fs';
import { Game } from './engine.js';
import { nodeEngine } from './node-engine.mjs';

await nodeEngine();

const CASES = JSON.parse(readFileSync(new URL('../tests/input/clock.json', import.meta.url), 'utf8'));
const real = { setImmediate };

let now = 0, timers = [], frames = [], id = 0;
Object.defineProperty(globalThis, 'performance', { value: { now: () => now } });

async function run(c) {
  now = 0; timers = []; frames = [];
  const late = c.late ?? 0, start = 1000;
  now = start;
  const ends = start + c.until;
  globalThis.setTimeout = /** @type {any} */ ((f, ms = 0, ...args) => {
    let at = now + Math.max(0.1, ms) + late;   // time always goes on a little
    if (c.hold) at = Math.ceil(at / c.hold) * c.hold;
    timers.push({ at, id: ++id, run: () => f(...args) });
    return id;
  });
  globalThis.clearTimeout = /** @type {any} */ ((i) => { timers = timers.filter((t) => t.id !== i); });
  // Without a screen (a page that isn't shown) no animation frame ever comes.
  globalThis.requestAnimationFrame = (f) => frames.push(f);

  const canvas = { getBoundingClientRect: () => ({ left: 0, top: 0, width: 800, height: 600 }) };
  const game = new Game({ canvas, gameUrl: new URL('http://localhost/games/t/'), srcUrl: new URL('http://localhost/src/'), headless: true, log: () => {} });
  Object.assign(game.config, { 'tick-rate': c['tick-rate'] });
  game.headless = false;   // the loop of a game on a page
  game.render = () => {};
  const updates = [];
  game.update = async () => {
    const n = updates.length + 1, woke = game.woke;
    updates.push(woke ? [Math.round(now - start), woke] : Math.round(now - start));
    game.woke = null;
    now += c.slow?.[n] ?? c.slow?.all ?? 0;
    game.schedule(c.effects?.[n] ?? {});
  };
  game.schedule(c.effects?.[0] ?? {});
  const over = game.run();
  let refresh = start + (c.phase ?? c.refresh ?? Infinity);
  for (;;) {
    // What was waiting for the last timer or refresh goes on.
    for (let i = 0; i < 3; i++) await new Promise((r) => real.setImmediate(r));
    timers.sort((a, b) => a.at - b.at || a.id - b.id);
    const timer = timers[0]?.at ?? Infinity;
    if (Math.min(timer, refresh) > ends) break;
    if (refresh <= timer) {
      now = Math.max(now, refresh);
      refresh += c.refresh;
      for (const f of frames.splice(0)) f(now);
    } else {
      now = Math.max(now, timer);
      timers.shift().run();
    }
  }
  game.running = false;
  for (let i = 0; i < 5; i++) { for (const t of timers.splice(0)) t.run(); for (const f of frames.splice(0)) f(now); await new Promise((r) => real.setImmediate(r)); }
  await over;
  return c.last ? updates.slice(-c.last) : updates;
}

let failed = 0;
for (const c of CASES) {
  const got = JSON.stringify(await run(c)), want = JSON.stringify(c.updates);
  if (got === want) continue;
  failed++;
  console.log(`FAIL ${c.name}\n  got  ${got}\n  want ${want}`);
}
console.log(`clock: ${CASES.length - failed} of ${CASES.length} pass`);
process.exit(failed ? 1 : 0);
