// The studio's bottom panel (web/studio.js): beside the Console (the REPL)
// and Problems, the game's Log (errors link to their lines), the Profiler
// (ysc's profiler, as `:profile` and the desktop's --profile-out), Memory
// (the state's size over time and its largest parts) and Frames (each
// tick's time, the engine module's FrameHistory). Each pane draws only
// while it shows.
import { loadedEngine } from './wasm.js';

/** Bytes for people: `812 B`, `14.2 KB` (crates/gay-ys-host/src/memory.rs size). */
const size = (b) => loadedEngine().memorySize(b);

/** Where a line of text names a place in a game file: [{from, to, path,
 *  line, col}] for each `path.ys:LINE(:COL)` (also .yaml, .yml, .json,
 *  .yarn) that has(path) knows. */
export function placesIn(text, has = () => true) {
  const out = [];
  const re = /((?:[\w.-]+\/)*[\w.-]+\.(?:ys|ya?ml|json|yarn)):(\d+)(?::(\d+))?/g;
  for (let m; (m = re.exec(text));) {
    const path = m[1].replace(/^\.\//, '');
    if (!has(path)) continue;
    out.push({ from: m.index, to: m.index + m[0].length, path, line: Number(m[2]), col: m[3] ? Number(m[3]) : 1 });
  }
  return out;
}

/** Rows of a profile report's functions, the slowest (self time) first. */
export function profileRows(report, n = 200) {
  return [...(report?.functions ?? [])].sort((a, b) => b['self-ms'] - a['self-ms']).slice(0, n);
}

const ms = (x) => (x == null ? '-' : x < 10 ? x.toFixed(2) : x.toFixed(1));

/**
 * The panes. game() is the running game (or null), open(path, {line, col})
 * opens a file at a place, has(path) says whether the project has a file,
 * save(name, text) downloads one, shown(pane id) whether it shows now.
 */
export class Panels {
  constructor({ $, game, open, has, save, shown }) {
    Object.assign(this, { $, game, open, has, save, shown });
    this.unseen = 0;          // errors logged while the Log pane was hidden
    this.mem = [];            // [{tick, stateBytes, heapBytes}], the Memory pane's own samples
    this.profiling = false;
    this.report = null;       // the last profile's report and files
    $('profile-start').onclick = () => this.profileStart();
    $('profile-stop').onclick = () => this.profileStop();
    $('profile-save').onclick = () => this.profileSave();
    $('memory-largest').onclick = () => this.largest();
    $('frames-chart').onclick = (e) => this.pickTick(e);
    setInterval(() => this.tickPanes(), 500);
  }

  // ---- Log ----
  log(text, cls = '') {
    const box = this.$('log');
    const div = document.createElement('div');
    div.className = cls;
    let at = 0;
    for (const p of placesIn(text, this.has)) {
      div.append(text.slice(at, p.from));
      const a = document.createElement('a');
      a.href = '#';
      a.className = 'place';
      a.textContent = text.slice(p.from, p.to);
      a.onclick = (e) => { e.preventDefault(); this.open(p.path, { line: p.line, col: p.col }); };
      div.append(a);
      at = p.to;
    }
    div.append(text.slice(at));
    const stick = box.scrollTop + box.clientHeight >= box.scrollHeight - 4;
    box.append(div);
    while (box.childElementCount > 2000) box.firstElementChild.remove();
    if (stick) box.scrollTop = box.scrollHeight;
    if (cls === 'err' && !this.shown('log')) {
      this.unseen++;
      this.$('log-tab').textContent = `Log ${this.unseen}`;
      this.$('log-tab').classList.add('has-errors');
    }
  }

  /** The Log pane shows: its errors are seen. */
  logShown() {
    this.unseen = 0;
    this.$('log-tab').textContent = 'Log';
    this.$('log-tab').classList.remove('has-errors');
    const box = this.$('log');
    box.scrollTop = box.scrollHeight;
  }

  clearLog() { this.$('log').replaceChildren(); this.logShown(); }

  /** A new game: its samples and profile are gone. */
  reset() {
    this.mem = [];
    this.profiling = false;
    this.report = null;
    this.$('memory-parts').replaceChildren();
    this.renderProfile();
  }

  tickPanes() {
    if (this.shown('memory')) this.sampleMemory();
    if (this.shown('frames')) this.drawFrames();
    if (this.shown('profiler') && this.profiling) this.renderProfile();
  }

  // ---- Profiler ----
  async profileStart() {
    const g = this.game();
    if (!g) return;
    const r = await g.profileStart();
    if (r.problem) { this.$('profile-note').textContent = r.problem; return; }
    this.profiling = true;
    this.startTick = g.tick;
    this.report = null;
    this.renderProfile();
  }

  async profileStop() {
    const g = this.game();
    if (!g || !this.profiling) return;
    this.profiling = false;
    const r = await g.profileStop();
    if (r.problem) { this.$('profile-note').textContent = r.problem; return; }
    this.report = r;
    this.renderProfile();
  }

  profileSave() {
    if (!this.report) return;
    this.save('profile.json', JSON.stringify(this.report.report, null, 2));
    this.save('flame.folded', this.report.folded);
    this.save('trace.json', JSON.stringify(this.report.trace));
  }

  renderProfile() {
    const $ = this.$;
    $('profile-start').hidden = this.profiling;
    $('profile-stop').hidden = !this.profiling;
    $('profile-save').hidden = !this.report;
    const g = this.game();
    const rep = this.report?.report;
    $('profile-note').textContent = this.profiling
      ? `profiling: ${Math.max(0, (g?.tick ?? 0) - (this.startTick ?? 0))} ticks so far. Stop shows where the time went.`
      : rep ? `${rep.ticks} ticks, ${ms(rep['ys-ms'])} ms in YS. A place opens its line; Save files keeps profile.json, flame.folded and trace.json (open trace.json in Perfetto).`
        : 'Start, play a while, then Stop: each function\'s time, slowest first (the same report as gay run --profile-out).';
    const table = $('profile-rows');
    table.replaceChildren();
    if (!rep) return;
    const head = document.createElement('tr');
    for (const h of ['function', 'place', 'calls', 'self ms', 'total ms']) {
      const th = document.createElement('th');
      th.textContent = h;
      head.append(th);
    }
    table.append(head);
    for (const r of profileRows(rep)) {
      const tr = document.createElement('tr');
      const cell = (v) => { const td = document.createElement('td'); td.textContent = v; tr.append(td); return td; };
      cell(r.name);
      const place = cell('');
      const where = r.line > 0 ? `${r.file}:${r.line}` : r.file;
      if (r.line > 0 && this.has(r.file)) {
        const a = document.createElement('a');
        a.href = '#';
        a.className = 'place';
        a.textContent = where;
        a.onclick = (e) => { e.preventDefault(); this.open(r.file, { line: r.line, col: 1 }); };
        place.append(a);
      } else place.textContent = where;
      cell(String(r.calls)).className = 'num';
      cell(ms(r['self-ms'])).className = 'num';
      cell(ms(r['total-ms'])).className = 'num';
      table.append(tr);
    }
  }

  // ---- Memory ----
  async sampleMemory() {
    const g = this.game();
    if (!g?.hasState || g.error || !g.ys.stateBytes || this.sampling) return;
    this.sampling = true;
    try {
      const s = await g.exclusive(() => g.memorySample());
      if (this.mem.length && this.mem.at(-1).tick > s.tick) this.mem = [];   // restarted
      if (!this.mem.length || this.mem.at(-1).tick !== s.tick) this.mem.push(s);
      if (this.mem.length > 240) this.mem.shift();
      this.drawMemory();
    } catch (e) {
      this.$('memory-note').textContent = `memory: ${e.message ?? e}`;
    } finally {
      this.sampling = false;
    }
  }

  drawMemory() {
    const s = this.mem.at(-1);
    if (!s) return;
    const first = this.mem[0];
    const ticks = s.tick - first.tick;
    const grew = s.stateBytes - first.stateBytes;
    this.$('memory-note').textContent = `state ${size(s.stateBytes)} · page heap ${size(s.heapBytes)} · tick ${s.tick}` +
      (ticks > 0 ? ` · ${grew >= 0 ? '+' : '−'}${size(Math.abs(grew))} over the last ${ticks} ticks` : '');
    chart(this.$('memory-chart'), this.mem.map((m) => m.stateBytes), { color: '#7cc4ff' });
  }

  async largest() {
    const g = this.game();
    if (!g?.hasState || !g.ys.stateMemory) return;
    const got = (await g.exclusive(() => g.ys.stateMemory())).data;
    const list = this.$('memory-parts');
    list.replaceChildren();
    for (const p of got?.largest ?? []) {
      const row = document.createElement('div');
      row.className = 'part';
      const what = p.kind ? `${p.kind}${p.items != null ? ` of ${p.items}` : ''}` : '';
      row.textContent = `${size(p.bytes).padStart(9)}  ${String(Math.round((p.share ?? 0) * 100)).padStart(3)}%  ${p.at || '(the whole state)'}  ${what}`;
      list.append(row);
    }
    if (!list.childElementCount) list.textContent = 'No part of the state is big enough to list.';
  }

  // ---- Frames ----
  drawFrames() {
    const g = this.game();
    const f = g?.stats?.frames;
    if (!f) return;
    const r = JSON.parse(f.report());
    const samples = r.ticks;
    const budget = r['budget-ms'];
    const t = r.summary['tick-ms'];
    const fr = r.summary['frame-ms'];
    this.$('frames-note').textContent = !samples.length ? 'No ticks yet (a turn-based game ticks when something happens).'
      : `${samples.length} ticks · tick p50 ${ms(t?.p50)} ms, p95 ${ms(t?.p95)}, max ${ms(t?.max)} (tick ${t?.['max-tick']})` +
        (fr ? ` · frame p50 ${ms(fr.p50)} ms, max ${ms(fr.max)}` : '') +
        ` · budget ${ms(budget)} ms · ${r.spikes.length} spike${r.spikes.length === 1 ? '' : 's'}`;
    this.frameRows = samples;
    const spikes = new Set(r.spikes.map((s) => s.tick));
    chart(this.$('frames-chart'), samples.map((s) => s['tick-ms']), {
      color: '#9be39b', line: budget, bars: true,
      hot: samples.map((s) => spikes.has(s.tick)),
      second: samples.map((s) => s['frame-ms']),
      cap: Math.max(2 * budget, 1.5 * (t?.p95 ?? 0), 1.5 * (fr?.p95 ?? 0)),
    });
  }

  pickTick(e) {
    const rows = this.frameRows;
    if (!rows?.length) return;
    const c = e.currentTarget;
    const i = Math.min(rows.length - 1, Math.max(0, Math.floor((e.offsetX / c.clientWidth) * rows.length)));
    const s = rows[i];
    this.$('frames-pick').textContent = `tick ${s.tick}: ${ms(s['tick-ms'])} ms (YS ${ms(s['ys-ms'])})` +
      (s['frame-ms'] != null ? `, frame ${ms(s['frame-ms'])} ms` : '') + (s['gpu-ms'] != null ? `, GPU ${ms(s['gpu-ms'])} ms` : '');
  }
}

/** A small chart of values (oldest left) on a canvas: a line, or bars;
 *  `line` draws a level across (the budget), `hot` marks bars red,
 *  `second` is a second series drawn as a line. */
function chart(canvas, values, { color, line = null, bars = false, hot = null, second = null, cap = null }) {
  const dpr = globalThis.devicePixelRatio || 1;
  const w = Math.max(1, canvas.clientWidth), h = Math.max(1, canvas.clientHeight);
  if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
  }
  const c = canvas.getContext('2d');
  c.setTransform(dpr, 0, 0, dpr, 0, 0);
  c.clearRect(0, 0, w, h);
  if (!values.length) return;
  // cap: the most the scale goes to (higher ones reach the top), so one
  // slow start-up frame doesn't flatten the rest.
  const most = Math.max(...values, ...(second ?? []).filter((v) => v != null), line ?? 0);
  const top = (cap != null ? Math.min(most, cap) : most) * 1.1 || 1;
  const y = (v) => Math.max(1, h - (v / top) * (h - 2) - 1);
  const step = w / values.length;
  if (bars) {
    values.forEach((v, i) => {
      c.fillStyle = hot?.[i] ? '#ff8a8a' : color;
      c.fillRect(i * step, y(v), Math.max(1, step - (step > 3 ? 1 : 0)), h - y(v));
    });
  } else {
    c.strokeStyle = color;
    c.lineWidth = 1.5;
    c.beginPath();
    values.forEach((v, i) => (i ? c.lineTo(i * step + step / 2, y(v)) : c.moveTo(step / 2, y(v))));
    c.stroke();
  }
  if (second?.some((v) => v != null)) {
    c.strokeStyle = 'rgba(216, 220, 230, 0.55)';
    c.lineWidth = 1;
    c.beginPath();
    let on = false;
    second.forEach((v, i) => {
      if (v == null) { on = false; return; }
      if (on) c.lineTo(i * step + step / 2, y(v)); else c.moveTo(i * step + step / 2, y(v));
      on = true;
    });
    c.stroke();
  }
  if (line != null) {
    c.strokeStyle = 'rgba(255, 200, 120, 0.8)';
    c.setLineDash([4, 3]);
    c.beginPath();
    c.moveTo(0, y(line));
    c.lineTo(w, y(line));
    c.stroke();
    c.setLineDash([]);
  }
}
