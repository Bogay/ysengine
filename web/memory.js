// The game memory profiler in the browser, as crates/gay/src/tools/memprof.rs is on the
// desktop: while the profiler is on, a sample of the state's size and the
// page's wasm memory once a game second, a growth warning when the state
// keeps growing, and the report's `memory` section with the state's largest
// parts (gay_ys_host::Instance::state_memory). docs/performance.md, "Memory".
//
// The browser keeps no time-travel history, so history-bytes is 0. Every
// runtime on a page shares one wasm memory: heap-bytes is the page's.

/** Samples kept (10 minutes at one a second). */
export const SAMPLES = 600;
/** Largest parts of the state the report lists, and how deep it looks. */
export const LARGEST = 20;
export const DEPTH = 8;
/** The growth warning looks at this many samples (10 game seconds). */
export const WINDOW = 10;

/** Bytes for people: `812 B`, `14.2 KB`, `1.2 MB`. */
export function size(b) {
  if (b < 1024) return `${b} B`;
  if (b < 1024 ** 2) return `${(b / 1024).toFixed(1)} KB`;
  if (b < 1024 ** 3) return `${(b / 1024 ** 2).toFixed(1)} MB`;
  return `${(b / 1024 ** 3).toFixed(2)} GB`;
}

export class MemoryWatch {
  constructor() {
    this.on = false;
    /** {tick, stateBytes, heapBytes} */
    this.samples = [];
  }

  /** Turn sampling on (from no samples) or off. True when it just turned
   *  on (the caller starts the heap's peak again). */
  set(on) {
    const started = on && !this.on;
    if (started) this.samples = [];
    this.on = on;
    return started;
  }

  /** Add a sample. Samples at or after its tick go first: the same tick
   *  taken again, or the game went back (a rollback) and those ticks no
   *  longer happened. */
  push(s) {
    while (this.samples.length && this.samples.at(-1).tick >= s.tick) this.samples.pop();
    if (this.samples.length >= SAMPLES) this.samples.shift();
    this.samples.push(s);
  }

  last() { return this.samples.at(-1); }

  /** Whether the state grew over the last WINDOW samples, and by how much
   *  per tick (crates/gay/src/tools/memprof.rs Watch::growth). */
  growth() {
    const n = this.samples.length;
    if (n < WINDOW + 1) return { perTick: 0, from: 0, to: 0, ticks: 0, growing: false };
    const w = this.samples.slice(n - WINDOW - 1);
    const first = w[0];
    const last = w[WINDOW];
    const ticks = Math.max(1, last.tick - first.tick);
    const added = last.stateBytes - first.stateBytes;
    let rises = 0;
    for (let i = 1; i < w.length; i++) if (w[i].stateBytes > w[i - 1].stateBytes) rises++;
    // Most steps rose, and by a real amount: a game that fills up and then
    // holds steady, or goes up and down, isn't "growing".
    const growing = rises * 10 >= WINDOW * 8 && added >= 16384 && added >= 0.1 * first.stateBytes;
    return { perTick: added / ticks, from: first.stateBytes, to: last.stateBytes, ticks, growing };
  }

  /** The report's `memory` section, the same keys as the desktop's
   *  (crates/gay/src/tools/memprof.rs section): `now` is a sample taken now, `state` the
   *  runtime's state_memory answer, `peak`/`limit` the page's heap peak and
   *  limit in bytes (limit 0: none), `rate` the game's tick-rate. */
  section({ now, state, peak, limit, rate }) {
    this.push(now);
    const s = this.last();
    const g = this.growth();
    const warning = g.growing
      ? `the state grew from ${size(g.from)} to ${size(g.to)} over the last ${g.ticks} ticks (${size(Math.floor(Math.max(0, g.perTick)))}/tick) and is still growing: something keeps adding to it (see largest)`
      : null;
    return {
      runtime: 'ysc (browser)',
      tick: s.tick,
      'state-bytes': s.stateBytes,
      'state-values': state?.['state-values'] ?? null,
      'heap-bytes': s.heapBytes,
      'heap-peak-bytes': Math.max(peak, s.heapBytes),
      'heap-limit-bytes': limit > 0 ? limit : null,
      'history-bytes': 0,
      'history-states': 0,
      'sample-every-ticks': Math.max(1, rate || 0),
      samples: this.samples.map((x) => ({ tick: x.tick, 'state-bytes': x.stateBytes, 'heap-bytes': x.heapBytes, 'history-bytes': 0 })),
      largest: state?.largest ?? [],
      growth: {
        'window-ticks': g.ticks,
        'state-bytes-per-tick': Math.round(g.perTick * 10) / 10,
        'state-bytes-per-second': rate > 0 ? Math.round(g.perTick * rate) : null,
        growing: g.growing,
        warning,
      },
    };
  }
}
