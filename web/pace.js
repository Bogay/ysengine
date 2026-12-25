// @ts-check
// When the page's loop draws. The loop runs on timers, so ticks keep their
// rate, but a browser takes only as many frames as it can show: draws beyond
// that pile up unseen, each later than the last, until almost nothing reaches
// the screen. So a frame waits until the browser has shown the one before
// (its animation frame came), and ticks go on in the meantime.

/** The longest a frame waits, in ms: a hidden page gets no animation frames. */
const LONGEST = 1000;
/** Frames in a row the browser shows in time before one may go ahead of it again. */
const IN_TIME = 10;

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
  }
}
