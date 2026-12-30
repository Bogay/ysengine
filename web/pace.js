// @ts-check
import { loadedEngine } from './wasm.js';

// When the page's loop draws. The loop runs on timers, so ticks keep their
// rate, but a browser takes only as many frames as it can show: draws beyond
// that pile up unseen, each later than the last, until almost nothing reaches
// the screen. So a frame waits until the browser has shown the one before
// (its animation frame came), and ticks go on in the meantime.
// A tick due just before the screen refreshes waits for the refresh: a timer
// lands on either side of it by chance, and then one refresh shows two frames
// and the next none (crates/gay-shell/src/refresh.rs decides which).

/** The longest a frame waits, in ms: a hidden page gets no animation frames. */
const LONGEST = 1000;
/** Frames in a row the browser shows in time before one may go ahead of it again. */
const IN_TIME = 10;
/** How late a refresh's animation frame may come, in ms. */
const LATE = 2;

/** @type {MessageChannel | undefined} */
let channel;
/** @type {(() => void)[]} */
let hopping = [];

/** Let the browser do what waits (input, messages, the screen) and go on at once after it. */
function hop() {
  if (!channel) {
    channel = new MessageChannel();
    channel.port1.onmessage = () => { for (const go of hopping.splice(0)) go(); };
  }
  const { port2 } = channel;
  return new Promise((r) => { hopping.push(() => r(undefined)); port2.postMessage(0); });
}

/** Turns a late loop gives the browser. A file is loaded in a few steps, each a turn of its own:
 *  with one turn a frame, files loaded one after another take three times as long in a slow game. */
const TURNS = 4;

/** The loop's wait between two rounds: `wait` says how many ms are left, and with none left the
 *  browser still gets its turn. A browser makes a timer that a timer started wait 4 ms or more,
 *  also one of 0 ms, which a slow game would lose every frame. A message has no such wait, and a
 *  timer started from one is on time. A hidden page keeps to timers, so that the browser can slow
 *  it down.
 *  @param {() => number} wait */
export async function rest(wait) {
  if (globalThis.document?.visibilityState === 'visible') {
    let left = TURNS;
    do await hop(); while (--left && wait() <= 0);
    if (wait() <= 0) return;
  }
  await new Promise((r) => setTimeout(r, wait()));
}

export class FramePace {
  /** @param {() => void | Promise<void>} render draws the game as it is */
  constructor(render) {
    this.render = render;
    this.due = false;      // something changed since the last draw
    /** @type {{ at: number, shown: boolean, late: boolean, wait: Promise<boolean> } | null} */
    this.last = null;      // the last frame drawn
    // A frame may go ahead of the browser once, so a tick a hair before the
    // screen's own doesn't miss it. A browser that is behind has to keep up
    // for a while first, or every spare frame would be one more in the pile.
    this.inTime = IN_TIME;
    this.watching = false;
  }

  /** Which ticks wait for the screen's refresh (WebRefresh, web/engine/src/shell.rs). Null until
   *  the engine's module has loaded. */
  get refresh() {
    const m = this.screen ? null : loadedEngine();
    if (m) this.screen = new m.WebRefresh();
    return this.screen;
  }

  /** Watch the screen's refreshes for as long as frames are drawn. */
  watch() {
    if (this.watching) return;
    this.watching = true;
    const seen = (t = performance.now()) => {
      this.refresh?.came(t);
      if (this.last && performance.now() - this.last.at < LONGEST) requestAnimationFrame(seen);
      else { this.watching = false; this.refresh?.stop(); }
    };
    requestAnimationFrame(seen);
  }

  /** Wait out the refresh that the tick due at `due` is beside, in a game
   *  that ticks every `dt` seconds. */
  async settle(due, dt) {
    const next = this.refresh?.near(due, dt);
    if (!next) return;
    await new Promise((r) => {
      const timer = setTimeout(r, Math.max(0, next + LATE - performance.now()));
      requestAnimationFrame(() => { clearTimeout(timer); r(undefined); });
    });
  }

  /** Draw if something is due, once the last frame has been shown; false
   *  when it hasn't been within ms, and the frame stays due. */
  async draw(ms = 0) {
    if (!this.due || !(await this.turn(ms))) return false;
    this.due = false;
    await this.render();
    this.drawn();
    return true;
  }

  /** Whether a frame due now would be drawn at once. */
  free() {
    return !this.last || this.last.shown || this.inTime >= IN_TIME;
  }

  async turn(ms) {
    const { last } = this;
    if (!last || last.shown) {
      this.inTime = last?.late ? 0 : this.inTime + 1;
      return true;
    }
    if (this.inTime >= IN_TIME) {
      this.inTime = 0;
      return true;
    }
    last.late = true;
    ms = Math.min(ms, last.at + LONGEST - performance.now());
    if (ms > 0) {
      let timer;
      const late = new Promise((r) => { timer = setTimeout(r, ms, false); });
      const shown = await Promise.race([last.wait, late]);
      clearTimeout(timer);
      if (shown) return true;
    }
    return performance.now() - last.at >= LONGEST;
  }

  drawn() {
    if (!globalThis.requestAnimationFrame) return;   // a test in node
    const last = { at: performance.now(), shown: false, late: false, wait: Promise.resolve(true) };
    last.wait = new Promise((r) => {
      requestAnimationFrame(() => {
        last.shown = true;
        r(true);
      });
    });
    this.last = last;
    this.watch();
  }
}
