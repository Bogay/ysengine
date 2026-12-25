// node web/pace.test.mjs: when the page's loop draws (web/pace.js), with a
// screen of its own that shows a frame when the test says so, and which ticks
// wait for the screen's refresh.
import { FramePace, steady } from './pace.js';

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

// Ticks beside a refresh wait for it: a screen of 60 Hz whose last refresh was at 1000.
{
  const p = new FramePace(() => {});
  const at = (due, tick = 16.7) => Math.round(p.near(due, tick) * 10) / 10;
  check('no wait before the rate is known', at(1015), 0);
  p.refreshed = 1000;
  p.period = 16.7;
  check('well clear of a refresh', [at(1003), at(1008)], [0, 0]);
  check('just before one', at(1015), 1016.7);
  check('a hair after one that has not been seen', at(1017.2), 1016.7);
  p.refreshed = 1016.7;
  check('not when it has come', [at(1015), at(1017.2)], [0, 0]);
  p.refreshed = 1000;
  check('waiting starts at 5 ms', [at(1008), at(1011)], [0, 0]);
  check('and goes on until 7 ms', [at(1013), at(1011), at(1009), at(1011)], [1016.7, 1016.7, 0, 0]);
  p.period = 6.9;   // 144 Hz
  check('at most half a period', [at(1003), at(1005)], [0, 1006.9]);
  // No rate to go by when the refreshes come unevenly.
  const at60 = Array(14).fill(16.7);
  check('an even screen', steady([...at60, 16.6]), 16.7);
  check('one it missed, and one late', [steady([...at60, 33.4]), steady([...at60, 21])], [16.7, 16.7]);
  check('one that misses every third', steady(Array(5).fill([16.7, 16.7, 33.4]).flat()), 0);
  check('an uneven one', steady([8, 25, 17, 12, 21, 16, 17, 9, 24, 17, 14, 19, 17, 11, 22]), 0);
  // Two ticks to a refresh: each refresh has a frame without waiting.
  p.refreshed = 1000;
  p.period = 33.3;
  check('no wait with several ticks to a refresh', [at(1030), at(1030, 33.3)], [0, 1033.3]);
  // The wait ends without an animation frame too.
  p.refreshed = performance.now();
  p.period = 20;
  const t = performance.now();
  await p.settle(p.refreshed + 19, 20);
  check('a refresh that never comes', performance.now() - t < 200, true);
}

console.log(failed ? `${failed} failed` : 'pace: ok');
process.exit(failed ? 1 : 0);
