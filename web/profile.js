// The profile files in the browser, as crates/gay/src/tools/profiler.rs makes them on the
// desktop: the report (`--profile-out`), collapsed stacks (`--flame
// x.folded`) and Chrome trace events (`--trace`), from ysc's
// profile_take_all (crates/gay-ys-host). docs/performance.md, "For agents".

/** Calls the timeline keeps (the last ones), as on the desktop. */
export const TRACE_CALLS = 500_000;

/** gay-ys-host's profile_take_all JSON, each place mapped by place(file,
 *  line) -> {file, line} (null: the engine's own code). Paths that land
 *  on the same place add up. */
export function makeProfile(all, place) {
  const at = (r) => place(r.file, r.line) ?? { file: 'engine', line: 0 };
  const rowsBy = new Map();
  for (const r of all?.functions ?? []) {
    const p = at(r);
    const key = `${r.name}\0${p.file}\0${p.line}`;
    const old = rowsBy.get(key);
    if (old) { old.calls += r.calls; old['total-ms'] += r['total-ms']; old['self-ms'] += r['self-ms']; }
    else rowsBy.set(key, { name: r.name, file: p.file, line: p.line, calls: r.calls, 'total-ms': r['total-ms'], 'self-ms': r['self-ms'] });
  }
  const rows = [...rowsBy.values()].sort((a, b) => b['self-ms'] - a['self-ms'] || a.name.localeCompare(b.name));
  const stacks = [];
  const index = new Map();
  const moved = [];
  for (const n of all?.stacks ?? []) {
    const p = at(n);
    const parent = n.parent == null ? null : moved[n.parent] ?? null;
    const key = `${parent}\0${n.name}\0${p.file}\0${p.line}`;
    const i = index.get(key);
    if (i != null) {
      const m = stacks[i];
      m.calls += n.calls; m['total-ms'] += n['total-ms']; m['self-ms'] += n['self-ms'];
      moved.push(i);
    } else {
      index.set(key, stacks.length);
      moved.push(stacks.length);
      stacks.push({ id: stacks.length, parent, name: n.name, file: p.file, line: p.line, calls: n.calls, 'total-ms': n['total-ms'], 'self-ms': n['self-ms'] });
    }
  }
  const calls = (all?.calls ?? []).map(([n, s, d]) => [moved[n], s, d]).filter((c) => c[0] != null);
  return { rows, stacks, calls, spans: all?.spans ?? [], dropped: all?.dropped ?? 0, ticks: 0 };
}

/** Line `line` of the prelude program (`!ys-0`, then the modules joined)
 *  as {file: 'prelude/<module>.ys', line in it}, or null (crates/gay/src/tools/profiler.rs
 *  prelude_place). `modules` is [[file name, lines], ...] in load order
 *  (the engine module's prelude_modules). */
export function preludePlace(modules, line) {
  // Line 1 is the `!ys-0` header.
  let n = line - 1;
  for (const [file, lines] of modules) {
    if (n < 0) return null;
    if (n >= 1 && n <= lines) return { file: `prelude/${file}`, line: n };
    n -= lines;
  }
  return null;
}

/** The report: the same keys as crates/gay/src/tools/profiler.rs report(). Other sections
 *  (frames, memory) go in with extra. */
export function makeReport({ runtime, profile, gpu = null, ...extra }) {
  return {
    version: 1,
    runtime,
    ticks: profile.ticks,
    'ys-ms': profile.rows.reduce((a, r) => a + r['self-ms'], 0),
    ...extra,
    gpu,
    functions: profile.rows,
    stacks: profile.stacks,
  };
}

const label = (n) => (n.file ? (n.line > 0 ? `${n.name} ${n.file}:${n.line}` : `${n.name} ${n.file}`) : n.name);

/** Collapsed stacks: `outer main.ys:3;inner main.ys:9 1234` (self time in
 *  microseconds), for speedscope, inferno and flamegraph.pl. */
export function folded(profile) {
  const s = profile.stacks;
  const labels = s.map((n) => label(n).replaceAll(';', ':'));
  let out = '';
  s.forEach((n, i) => {
    const us = Math.round(n['self-ms'] * 1000);
    if (!us) return;
    const path = [];
    for (let at = i; at != null; at = s[at].parent) path.push(labels[at]);
    out += `${path.reverse().join(';')} ${us}\n`;
  });
  return out;
}

/** Chrome trace events (Perfetto, chrome://tracing): a slice per span (tick)
 *  and per YS call, in microseconds from the first. */
export function traceJson(profile, title) {
  // A loop, not Math.min(...starts): a long take has more calls than a
  // call may have arguments.
  let t0 = Infinity;
  for (const c of profile.calls) if (c[1] < t0) t0 = c[1];
  for (const s of profile.spans) if (s[1] < t0) t0 = s[1];
  if (t0 === Infinity) t0 = 0;
  const us = (ms) => Math.round((ms - t0) * 1e6) / 1e3;
  const dur = (ms) => Math.round(ms * 1e6) / 1e3;
  const slices = [];
  for (const [name, start, d] of profile.spans) {
    slices.push([start, d, { name, cat: 'tick', ph: 'X', ts: us(start), dur: dur(d), pid: 1, tid: 1 }]);
  }
  for (const [i, start, d] of profile.calls) {
    const n = profile.stacks[i];
    if (!n) continue;
    const at = n.line > 0 ? `${n.file}:${n.line}` : n.file;
    slices.push([start, d, { name: n.name, cat: 'ys', ph: 'X', ts: us(start), dur: dur(d), pid: 1, tid: 1, args: { at } }]);
  }
  slices.sort((a, b) => a[0] - b[0] || b[1] - a[1]);
  return {
    traceEvents: [
      { name: 'process_name', ph: 'M', pid: 1, args: { name: title } },
      { name: 'thread_name', ph: 'M', pid: 1, tid: 1, args: { name: 'YS' } },
      ...slices.map((s) => s[2]),
    ],
    displayTimeUnit: 'ms',
    otherData: { 'dropped-calls': profile.dropped },
  };
}
