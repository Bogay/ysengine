// node web/pace.test.mjs: when the page's loop draws (web/pace.js), with a
// screen of its own that shows a frame when the test says so. Which ticks wait
// for the screen's refresh is tested in crates/gay-shell/src/refresh.rs.
import { FramePace, rest } from './pace.js';
import { nodeEngine } from './node-engine.mjs';

await nodeEngine();

let failed = 0;
const check = (what, got, want) => {
  if (JSON.stringify(got) === JSON.stringify(want)) return;
  failed++;
  console.log(`FAIL ${what}\n  got  ${JSON.stringify(got)}\n  want ${JSON.stringify(want)}`);
};

let waiting = [];
globalThis.requestAnimationFrame = (f) => waiting.push(f);
const show = () => { for (const f of waiting.splice(0)) f(); };

let draws = 0;
const pace = new FramePace(() => { draws++; });
const tick = (ms = 0) => { pace.due = true; return pace.draw(ms); };

check('nothing due, nothing drawn', [await pace.draw(), draws], [false, 0]);

// A browser that keeps up: every tick is drawn.
for (let i = 0; i < 3; i++) { await tick(); show(); }
check('a screen in time', draws, 3);

// One frame goes ahead, and only one until the screen is in time again.
draws = 0;
check('ahead once', [await tick(), await tick(), await tick(), draws], [true, true, false, 2]);
show();
check('the frame left out is still due', [await pace.draw(), draws], [true, 3]);
check('a late screen gives no spare back', [await tick(), draws], [false, 3]);
show();
for (let i = 0; i < 11; i++) { await tick(); show(); }
draws = 5;
check('ten frames in time do', [await tick(), await tick(), await tick(), draws], [true, true, false, 7]);

// It waits for the screen, no longer than told.
setTimeout(show, 5);
const t = performance.now();
check('shown while it waits', [await pace.draw(500), draws], [true, 8]);
check('and not longer', performance.now() - t < 250, true);
check('not shown in time', [await tick(10), draws], [false, 8]);

// A hidden page gets no animation frames: a draw a second.
pace.last.at -= 2000;
check('a hidden page', [await pace.draw(), await tick(), draws], [true, false, 9]);

// A tick beside a refresh waits for it, but not for ever when it doesn't come.
{
  const p = new FramePace(() => {});
  const start = performance.now();
  for (let i = 0; i <= 15; i++) p.refresh.came(start + i * 20);
  const tick = async (due) => { const t = performance.now(); await p.settle(due, 0.02); return performance.now() - t; };
  check('no wait well clear of a refresh', await tick(start + 310) < 50, true);
  const waited = await tick(start + 319);
  check('a refresh that never comes', [waited > 100, waited < 600], [true, true]);
}

// The wait between two rounds: a page that is shown goes on without a timer when nothing is left
// to wait, and lets what already waits in the browser run first. A hidden page keeps to timers.
{
  const real = globalThis.setTimeout;
  let timers = [];
  globalThis.setTimeout = /** @type {any} */ ((f, ms) => { timers.push(ms); return real(f, ms); });
  const waits = async (visibilityState, wait) => {
    globalThis.document = /** @type {any} */ ({ visibilityState });
    timers = [];
    await rest(wait);
    return timers;
  };
  check('no timer without a wait', await waits('visible', () => 0), []);
  check('a timer for the rest of a wait', await waits('visible', () => 3), [3]);
  check('a timer on a hidden page', await waits('hidden', () => 0), [0]);
  let rounds = 0;
  await Promise.all([1, 2].map(async () => { for (let i = 0; i < 50; i++) { await rest(() => 0); rounds++; } }));
  check('two games on a page', rounds, 100);
  delete globalThis.document;
  globalThis.setTimeout = real;
}

console.log(failed ? `${failed} failed` : 'pace: ok');
process.exit(failed ? 1 : 0);
