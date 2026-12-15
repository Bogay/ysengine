// Per-tick timing history, as crates/gay/src/tools/frames.rs keeps it on the desktop: the
// last KEEP ticks' tick-ms / ys-ms / frame-ms / gpu-ms, the spikes among
// them, and the `frames` report section (docs/performance.md, For agents).

export const KEEP = 600;

const round3 = (x) => Math.round(x * 1000) / 1000;

/** The value at percentile p (nearest rank) of sorted v. */
export function pct(v, p) {
  if (!v.length) return 0;
  const rank = Math.ceil((p / 100) * v.length);
  return v[Math.min(Math.max(rank, 1), v.length) - 1];
}

export class FrameHistory {
  constructor() {
    this.samples = [];
    this.rate = 0;
  }

  setRate(rate) { this.rate = rate || 0; }

  /** One tick's budget in ms (16.7 at 60 ticks per second). */
  budgetMs() { return 1000 / (this.rate > 0 ? this.rate : 60); }

  /** Tick `tick` (after the update) took tickMs, ysMs of it in YS. A tick
   *  that runs again (a rollback) replaces it and the ticks after it. */
  tick(tick, tickMs, ysMs) {
    this.truncateAfter(Math.max(0, tick - 1));
    if (tick === 0) this.samples = [];
    if (this.samples.length >= KEEP) this.samples.shift();
    this.samples.push({ tick, tickMs, ysMs, frameMs: null, gpuMs: null });
  }

  /** A frame interval of ms, while the newest tick was on screen. */
  frame(ms) {
    const s = this.samples.at(-1);
    if (s) s.frameMs = s.frameMs == null ? ms : Math.max(s.frameMs, ms);
  }

  /** The GPU's frame time, read while the newest tick was on screen. */
  gpu(ms) {
    const s = this.samples.at(-1);
    if (s) s.gpuMs = s.gpuMs == null ? ms : Math.max(s.gpuMs, ms);
  }

  truncateAfter(tick) {
    while (this.samples.length && this.samples.at(-1).tick > tick) this.samples.pop();
  }

  clear() { this.samples = []; }

  sorted(f) {
    return this.samples.map(f).filter((x) => x != null).sort((a, b) => a - b);
  }

  frameLimit() {
    return Math.max(1.5 * this.budgetMs(), 2 * pct(this.sorted((s) => s.frameMs), 50));
  }

  why(s, limit) {
    if (s.tickMs > this.budgetMs()) return 'tick';
    if (s.frameMs != null && s.frameMs > limit) return 'frame';
    return null;
  }

  /** [{tick, why}], oldest first. */
  spikes() {
    const limit = this.frameLimit();
    return this.samples.flatMap((s) => { const why = this.why(s, limit); return why ? [{ tick: s.tick, why }] : []; });
  }

  stat(f) {
    const v = this.sorted(f);
    if (!v.length) return null;
    const max = v.at(-1);
    return {
      avg: round3(v.reduce((a, b) => a + b, 0) / v.length),
      p50: round3(pct(v, 50)), p95: round3(pct(v, 95)), p99: round3(pct(v, 99)),
      max: round3(max),
      'max-tick': this.samples.find((s) => f(s) === max)?.tick ?? null,
    };
  }

  /** The `frames` report section, as crates/gay/src/tools/frames.rs writes it. */
  report() {
    const limit = this.frameLimit();
    const opt = (x) => (x == null ? null : round3(x));
    const row = (s) => ({ tick: s.tick, 'tick-ms': round3(s.tickMs), 'ys-ms': round3(s.ysMs), 'frame-ms': opt(s.frameMs), 'gpu-ms': opt(s.gpuMs) });
    return {
      'budget-ms': round3(this.budgetMs()),
      'spike-frame-ms': round3(limit),
      count: this.samples.length,
      'first-tick': this.samples[0]?.tick ?? null,
      'last-tick': this.samples.at(-1)?.tick ?? null,
      summary: {
        'tick-ms': this.stat((s) => s.tickMs),
        'ys-ms': this.stat((s) => s.ysMs),
        'frame-ms': this.stat((s) => s.frameMs),
        'gpu-ms': this.stat((s) => s.gpuMs),
      },
      spikes: this.samples.flatMap((s) => { const why = this.why(s, limit); return why ? [{ ...row(s), why }] : []; }),
      ticks: this.samples.map(row),
    };
  }
}
