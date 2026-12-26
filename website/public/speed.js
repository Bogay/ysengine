// /speed/: line charts of the numbers the Performance workflow (.github/workflows/perf.yml)
// adds to nightly.jsonl on the repository's `metrics` branch, one line of JSON a night.
const DATA = 'https://raw.githubusercontent.com/Bogay/ysengine/metrics/nightly.jsonl';
const NIGHTS = 90;
// The chart's width in CSS pixels, so its text keeps its size on a phone.
const W = Math.min(842, document.getElementById('charts').clientWidth - 18), H = 240, LEFT = 52, RIGHT = 16, TOP = 14, BOTTOM = 26;

// The scenes of perf/scenes.yaml, each with a colour of its own; one that isn't here is only in the table.
const SCENES = [
  ['eaveline-castle-town', 'Eaveline, castle town'],
  ['saltmarch-400', 'Saltmarch, 400 units'],
  ['rulewright-big-works', 'Rulewright, big works'],
];
const scenes = (key) => SCENES.map(([id, name]) => ({ name, at: (n) => n.scenes?.[id]?.[key] }));
const CHARTS = [
  { title: 'Instructions, against the last release', about: '1 is what the release takes for the same scene.', line: 1,
    text: (v) => v.toFixed(3), series: scenes('ratio') },
  { title: 'Time of an update, in milliseconds', about: 'A frame at 60 a second has 16.7 ms for the update and the drawing.',
    text: (v) => `${v.toFixed(1)} ms`, zero: true, series: scenes('ms') },
  { title: 'Size of the browser engine, in megabytes', about: 'As it is downloaded, gzipped.',
    text: (v) => `${v.toFixed(2)} MB`, zero: true, series: [{ name: 'Engine', at: (n) => n.wasm && n.wasm.gzip / 1e6 }] },
];

const el = (tag, props = {}, ...kids) => {
  const e = Object.assign(document.createElement(tag), props);
  e.append(...kids);
  return e;
};
const svg = (tag, attrs, ...kids) => {
  const e = document.createElementNS('http://www.w3.org/2000/svg', tag);
  for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v);
  e.append(...kids);
  return e;
};
const day = (n) => new Date(n.at).toLocaleDateString('en-GB', { day: 'numeric', month: 'short', timeZone: 'UTC' });

// Round steps for about four lines across the chart.
function ticks(lo, hi) {
  const raw = (hi - lo) / 4, p = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 5, 10].map((m) => m * p).find((s) => s >= raw);
  const first = Math.floor(lo / step + 1e-9), last = Math.ceil(hi / step - 1e-9);
  return { step, at: Array.from({ length: last - first + 1 }, (_, i) => (first + i) * step) };
}

function chart({ title, about, text, series, zero, line }, nights) {
  const drawn = series.map((s, i) => ({ ...s, i, values: nights.map(s.at) })).filter((s) => s.values.some(Number.isFinite));
  const all = drawn.flatMap((s) => s.values).filter(Number.isFinite);
  if (!all.length) return null;
  // At least 5 % to each side of the line at 1, so that a wobble doesn't look like a cliff.
  if (line) all.push(line * 0.95, line * 1.05);
  const { step, at } = ticks(zero ? 0 : Math.min(...all), Math.max(...all));
  const lo = at[0], hi = at.at(-1);
  const x = (i) => (nights.length < 2 ? (LEFT + W - RIGHT) / 2 : LEFT + ((W - LEFT - RIGHT) * i) / (nights.length - 1));
  const y = (v) => TOP + ((H - TOP - BOTTOM) * (hi - v)) / (hi - lo);
  const plot = svg('svg', { viewBox: `0 0 ${W} ${H}`, role: 'img', 'aria-label': `${title}: the table below has the numbers`, tabindex: 0 });
  const places = Math.max(0, -Math.floor(Math.log10(step) + 1e-9));
  for (const v of at) {
    plot.append(svg('line', { x1: LEFT, x2: W - RIGHT, y1: y(v), y2: y(v), class: v === line ? 'release' : 'grid' }));
    plot.append(svg('text', { x: LEFT - 8, y: y(v) + 4, 'text-anchor': 'end' }, v.toFixed(places)));
  }
  const shown = [...new Set([0, Math.floor((nights.length - 1) / 2), nights.length - 1])];
  for (const i of shown) {
    const anchor = nights.length < 2 ? 'middle' : i === 0 ? 'start' : i === nights.length - 1 ? 'end' : 'middle';
    plot.append(svg('text', { x: x(i), y: H - 6, 'text-anchor': anchor }, day(nights[i])));
  }
  for (const s of drawn) {
    // A missing night, and for a ratio a new release to compare with, starts a new piece of line.
    let d = '', pen = false;
    s.values.forEach((v, i) => {
      if (!Number.isFinite(v)) { pen = false; return; }
      if (line && i && nights[i].reference !== nights[i - 1].reference) pen = false;
      d += `${pen ? 'L' : 'M'}${x(i).toFixed(1)} ${y(v).toFixed(1)}${pen ? '' : 'h0'}`;
      pen = true;
    });
    const last = s.values.findLastIndex(Number.isFinite);
    plot.append(svg('path', { d, class: `s${s.i + 1}` }));
    plot.append(svg('circle', { cx: x(last), cy: y(s.values[last]), r: 4, class: `s${s.i + 1}` }));
  }

  // The pointer or the arrow keys pick a night; the box beside it has every value.
  const cross = svg('line', { y1: TOP, y2: H - BOTTOM, class: 'cross', visibility: 'hidden' });
  const box = el('div', { className: 'tip', hidden: true });
  box.setAttribute('role', 'status');
  const key = (s) => el('span', { className: `key s${s.i + 1}` });
  let at_ = nights.length - 1;
  const pick = (i) => {
    at_ = Math.max(0, Math.min(nights.length - 1, i));
    const n = nights[at_];
    cross.setAttribute('x1', x(at_));
    cross.setAttribute('x2', x(at_));
    cross.setAttribute('visibility', 'visible');
    box.replaceChildren(
      el('b', {}, `${day(n)}, ${String(n.commit).slice(0, 8)}`),
      ...drawn.map((s) => el('div', {}, key(s), `${s.name}: ${Number.isFinite(s.values[at_]) ? text(s.values[at_]) : 'no number'}`)),
      ...(line ? [el('div', {}, `against ${n.reference}`)] : []));
    box.hidden = false;
    const left = (x(at_) / W) * 100;
    box.style.left = left > 50 ? 'auto' : `calc(${left}% + 12px)`;
    box.style.right = left > 50 ? `calc(${100 - left}% + 12px)` : 'auto';
  };
  const leave = () => { box.hidden = true; cross.setAttribute('visibility', 'hidden'); };
  plot.append(cross);
  plot.addEventListener('pointermove', (e) => {
    const r = plot.getBoundingClientRect();
    const at = ((e.clientX - r.left) / r.width) * W;
    pick(Math.round(((at - LEFT) / (W - LEFT - RIGHT)) * (nights.length - 1)));
  });
  plot.addEventListener('pointerleave', leave);
  plot.addEventListener('focus', () => pick(at_));
  plot.addEventListener('blur', leave);
  plot.addEventListener('keydown', (e) => {
    const by = { ArrowLeft: -1, ArrowRight: 1 }[e.key];
    if (by) { e.preventDefault(); pick(at_ + by); }
  });

  const legend = el('p', { className: 'legend' }, ...drawn.map((s) => el('span', {}, key(s), s.name)));
  return el('section', {}, el('h2', {}, title), el('p', {}, about), ...(drawn.length > 1 ? [legend] : []), el('div', { className: 'plot' }, plot, box));
}

function table(nights) {
  const ids = [...new Set(nights.flatMap((n) => Object.keys(n.scenes ?? {})))];
  const row = (tag, cells) => el('tr', {}, ...cells.map((c) => el(tag, {}, c ?? '')));
  const num = (v, places) => (Number.isFinite(v) ? v.toFixed(places) : '');
  const details = document.getElementById('nights');
  details.querySelector('thead').append(row('th', ['Night', 'Engine', 'Against', ...ids.flatMap((id) => [`${id}, instructions`, `${id}, ms`]), 'Browser engine, MB']));
  details.querySelector('tbody').append(...nights.toReversed().map((n) => row('td', [
    n.at.slice(0, 10), String(n.commit).slice(0, 8), n.reference,
    ...ids.flatMap((id) => [num(n.scenes?.[id]?.ratio, 3), num(n.scenes?.[id]?.ms, 2)]), num(n.wasm?.gzip / 1e6, 2)])));
  details.hidden = false;
}

async function main() {
  const note = document.getElementById('speed-note');
  const r = await fetch(DATA).catch(() => null);
  if (r?.status === 404) { note.textContent = 'No night has been measured yet.'; return; }
  if (!r?.ok) { note.textContent = 'The numbers could not be loaded. They are on GitHub, so try again later.'; return; }
  const lines = (await r.text()).split('\n').filter((l) => l.trim());
  // Other machines may add lines too; the charts are the nightly runs'.
  const nights = lines.map((l) => JSON.parse(l)).filter((n) => n.source === 'nightly').slice(-NIGHTS);
  if (!nights.length) { note.textContent = 'No night has been measured yet.'; return; }
  document.getElementById('charts').append(...CHARTS.map((c) => chart(c, nights)).filter(Boolean));
  table(nights);
  const last = nights.at(-1);
  note.textContent = `Last measured on ${last.at.slice(0, 10)}, against ${last.reference}.`;
}
main();
