// @ts-check
// When the page's loop draws. The loop runs on timers, so ticks keep their
// rate, but a browser takes only as many frames as it can show: draws beyond
// that pile up unseen, each later than the last, until almost nothing reaches
// the screen. So a frame waits until the browser has shown the one before
// (its animation frame came), and ticks go on in the meantime.
// A tick due just before the screen refreshes waits for the refresh: a timer
// lands on either side of it by chance, and then one refresh shows two frames
// and the next none.

/** The longest a frame waits, in ms: a hidden page gets no animation frames. */
const LONGEST = 1000;
/** Frames in a row the browser shows in time before one may go ahead of it again. */
const IN_TIME = 10;
/** A tick due less than this before a refresh waits for it, in ms: browsers
 *  run a timer up to 4 ms late. */
const NEAR = 5;
/** And, once ticks wait, until it is due this much before one. */
const NEAR_STILL = 7;
/** So does one due this little after it. */
const AFTER = 1;
/** How late a refresh's animation frame may come, in ms. */
const LATE = 2;
/** Gaps between refreshes the screen's rate is taken from. */
const GAPS = 15;
/** A gap this many ms off the usual one is uneven. */
const UNEVEN = 1;

/** The screen's ms from one refresh to the next, or 0 when its refreshes come
 *  unevenly (a computer that can't keep up, a variable refresh rate): then
 *  nobody knows when the next one is, and waiting for it does harm. */
export function steady(gaps) {
  const period = [...gaps].sort((a, b) => a - b)[gaps.length >> 1];
  const off = gaps.filter((g) => Math.abs(g - period) > UNEVEN).length;
  return off > gaps.length / 10 ? 0 : period;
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
    this.refreshed = 0;    // when the screen's last refresh came (its animation frame's time)
    this.period = 0;       // ms from one refresh to the next, 0 until it is known
    /** @type {number[]} */
    this.gaps = [];
    this.watching = false;
    this.beside = false;   // ticks are waiting for the refresh
  }

  /** Watch the screen's refreshes for as long as frames are drawn. */
  watch() {
    if (this.watching) return;
    this.watching = true;
    this.refreshed = 0;
    this.gaps.length = 0;
    const seen = (t = performance.now()) => {
      if (this.refreshed) {
        this.gaps.push(t - this.refreshed);
        if (this.gaps.length > GAPS) this.gaps.shift();
        this.period = this.gaps.length < GAPS ? 0 : steady(this.gaps);
      }
      this.refreshed = t;
      if (this.last && performance.now() - this.last.at < LONGEST) requestAnimationFrame(seen);
      else { this.watching = false; this.period = 0; }
    };
    requestAnimationFrame(seen);
  }

  /** When the refresh comes (in performance.now()'s time) that the tick due
   *  at `due` waits for, 0 when it waits for none. It goes by when the tick was
   *  due, which is steady, not by when its timer ran. `tick` is the ms from one
   *  tick to the next: with several ticks to a refresh none waits, since each
   *  refresh has a new frame anyway. */
  near(due, tick) {
    const { period } = this;
    if (!period || period > 1.2 * tick) {
      this.beside = false;
      return 0;
    }
    const next = this.refreshed + period * Math.ceil((due - AFTER - this.refreshed) / period);
    this.beside = next - due < Math.min(this.beside ? NEAR_STILL : NEAR, period / 2);
    // Its animation frame may have come already.
    return this.beside && next > this.refreshed + AFTER ? next : 0;
  }

  /** Wait out the refresh that the tick due at `due` is beside. */
  async settle(due, tick) {
    const next = this.near(due, tick);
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
