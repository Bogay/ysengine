// @ts-check
// The F1 overlay in the browser, as `gay run` has it (docs/commands.md "Dev
// tools"): F1 shows and hides it, PageUp and PageDown scroll the state.
// crates/gay-ys-host/src/overlay.rs keeps the numbers and makes the draw
// commands for both; this file has the keys and hands it what the page knows.
// It also makes engine://performance.json, the record a game can hand its player.
// There is no F2 here: the browser keeps no states to step back to.

/** Lines PageUp and PageDown scroll, as in crates/gay/src/tools/devtools.rs. */
const PAGE = 10;
/** How often a game that stands still (turn-based, paused) draws the overlay again, in ms. */
const AGAIN_MS = 250;

export class PerfOverlay {
  /** @param {any} game the page's Game (engine.js) or CoreGame (core-game.js) */
  constructor(game) {
    this.game = game;
    this.shown = false;
    this.fetching = false;   // the state is on its way
    this.timer = 0;
  }

  /** A key went down; true when it is the overlay's, so the game must not see it. */
  keyDown(e) {
    if (e.key === 'F1') {
      if (!e.repeat) this.show(!this.shown);
      return true;
    }
    if (!this.shown || (e.key !== 'PageUp' && e.key !== 'PageDown')) return false;
    this.game.frameHistory()?.scroll(e.key === 'PageUp' ? -PAGE : PAGE);
    if (this.still()) this.game.render();
    return true;
  }

  show(on) {
    this.shown = on;
    if (!on) {
      clearTimeout(this.timer);
      this.memory(false);
      if (!this.game.gpuLost) this.game.renderer?.hideOverlay();
    }
    this.game.render();
  }

  /** Nothing else draws the game again soon. */
  still() {
    return !this.game.config['tick-rate'] || this.game.paused;
  }

  /** The memory lines. The game's memory is sampled while the overlay shows
   *  (or the profiler is on). */
  memory(on) {
    const { game } = this;
    if (game.core) return game.core.memoryLines(on);
    if (!game.ys?.stateBytes) return [];
    const mem = game.memoryWatch();
    mem.set(on || !!game.profiling);
    return mem.overlay();
  }

  /** The text of engine://performance.json (crates/gay-ys-host/src/record.rs),
   *  or undefined when the game's config doesn't ask for it. */
  async record() {
    const { game } = this;
    const frames = game.config['performance-record'] === true && game.frameHistory();
    if (!frames) return undefined;
    const [state, heap] = game.core ? game.core.memoryNow() : await game.memorySample().then((s) => [s.stateBytes, s.heapBytes]);
    return frames.record(game.config.title ?? 'GAY Engine', game.config.version ?? undefined, game.config['tick-rate'] || 0,
      game.renderer?.gpuTiming, state, heap);
  }

  /** Before a frame is drawn: the renderer draws the overlay over it. */
  draw() {
    const { game } = this;
    const frames = this.shown && game.frameHistory();
    if (!frames) return;
    const now = performance.now();
    if (!this.fetching && game.hasState && frames.wantsState(game.tick, now)) this.fetch(frames);
    const net = game.rollbackText();
    const { width, height } = game.logical();
    // A font pixel is a CSS pixel: more than one of the canvas's on a dense screen.
    const css = game.canvas.getBoundingClientRect?.().width || game.canvas.width;
    game.renderer.showOverlay(frames, game.packed ?? undefined, game.packed ? undefined : JSON.stringify(game.view ?? null),
      width, height, game.canvas.width, game.canvas.height, game.tick, now,
      Math.max(1, Math.round(game.canvas.width / css)), !!game.paused, [...this.memory(true), ...(net ? [net] : [])]);
    clearTimeout(this.timer);
    if (this.still()) this.timer = setTimeout(() => { if (this.shown && game.running) game.render(); }, AGAIN_MS);
  }

  /** The game's state, between its updates. */
  async fetch(frames) {
    const { game } = this;
    this.fetching = true;
    try {
      const [state, tick] = await game.exclusive(async () => [await game.getState(), game.tick]);
      frames.setState(JSON.stringify(state ?? null), tick, performance.now());
    } finally {
      this.fetching = false;
    }
  }
}
