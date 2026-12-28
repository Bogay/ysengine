// The docs search box in the top bar (content/views/layout.yaml).
//
// The matching is YS (search.ys beside this file), run by a wasm module with
// only the YS runtime (web/search, built by `scripts/build-web.sh search`;
// the Website workflow puts it at /search/). The index is /docs/search.json,
// which main.ys makes from the docs, the API and the galleries' cards. All three load when the page is idle,
// or at once when the box gets focus or `/` is pressed, so the box is
// usually ready before anyone types.
//
// Keys: `/` focuses the box; arrows move through the results; Enter opens
// one; Esc closes the list (and a second Esc leaves the box).

const LIMIT = 20;
const box = document.getElementById('search');
const list = document.getElementById('search-results');

let loading = null;
let ys = null;
let entries = [];

function load() {
  loading ??= (async () => {
    const t0 = performance.now();
    const [mod, src, index] = await Promise.all([
      import('/search/gay_search_web.js'),
      fetch('/search.ys').then(ok).then((r) => r.text()),
      fetch('/docs/search.json').then(ok).then((r) => r.json()),
    ]);
    await mod.default();
    const rt = new mod.Ys();
    rt.load('search.ys', src);
    rt.call('search-load', JSON.stringify([index]));
    entries = index;
    ys = rt;
    list.dataset.loadMs = Math.round(performance.now() - t0);
  })();
  return loading;
}

function ok(r) {
  if (!r.ok) throw new Error(`${r.url}: ${r.status}`);
  return r;
}

// --- Results -------------------------------------------------------------

let active = -1;
let timer = 0;
let asked = '';

function show(open) {
  list.hidden = !open;
  box.setAttribute('aria-expanded', String(open));
}

function note(text) {
  list.replaceChildren(Object.assign(document.createElement('li'), { className: 'note', textContent: text }));
  active = -1;
  show(true);
}

// `text` with the characters at `marks` (character positions, as YS counts
// them) in <mark>.
function marked(text, marks) {
  const out = document.createDocumentFragment();
  const chars = Array.from(text);
  const at = new Set(marks);
  let run = '';
  let on = false;
  const flush = () => {
    if (run) out.append(on ? Object.assign(document.createElement('mark'), { textContent: run }) : run);
    run = '';
  };
  chars.forEach((c, i) => {
    if (at.has(i) !== on) {
      flush();
      on = !on;
    }
    run += c;
  });
  flush();
  return out;
}

// The text around character `at`, about 90 characters.
function snippet(text, at) {
  const chars = Array.from(text);
  const from = at == null ? 0 : Math.max(0, at - 30);
  const cut = chars.slice(from, from + 90).join('');
  return (from > 0 ? '…' : '') + cut + (from + 90 < chars.length && !cut.endsWith('…') ? '…' : '');
}

function render(results) {
  if (!results || results.length === 0) {
    note('No matches');
    return;
  }
  list.replaceChildren(
    ...results.map((r, k) => {
      const e = entries[r.i];
      const li = document.createElement('li');
      li.id = `search-result-${k}`;
      li.setAttribute('role', 'option');
      const a = document.createElement('a');
      a.href = e.u;
      a.tabIndex = -1;
      const h = document.createElement('strong');
      h.append(marked(e.h, r.h));
      a.append(h);
      if (e.p !== e.h) a.append(Object.assign(document.createElement('span'), { className: 'page', textContent: e.p }));
      if (e.b) a.append(Object.assign(document.createElement('span'), { className: 'text', textContent: snippet(e.b, r.b) }));
      li.append(a);
      return li;
    }),
  );
  select(0);
  show(true);
}

function select(k) {
  const items = list.querySelectorAll('[role=option]');
  if (items.length === 0) return;
  active = (k + items.length) % items.length;
  items.forEach((li, i) => li.setAttribute('aria-selected', String(i === active)));
  box.setAttribute('aria-activedescendant', items[active].id);
  items[active].scrollIntoView({ block: 'nearest' });
}

async function run() {
  const q = box.value.trim();
  asked = q;
  if (!q) {
    show(false);
    return;
  }
  if (!ys) {
    note('Loading search…');
    try {
      await load();
    } catch (err) {
      console.warn('search:', err);
      note('Search is not available here (see website/public/search.js).');
      return;
    }
    if (asked !== q) return;
  }
  const t0 = performance.now();
  const results = JSON.parse(ys.call('search', JSON.stringify([q, LIMIT])));
  list.dataset.ms = (performance.now() - t0).toFixed(1);
  render(results);
}

// --- Events --------------------------------------------------------------

box.addEventListener('input', () => {
  clearTimeout(timer);
  timer = setTimeout(run, 50);
});

box.addEventListener('focus', () => {
  load().catch(() => {});
  if (box.value.trim() && list.children.length) show(true);
});

box.addEventListener('keydown', (ev) => {
  if (ev.key === 'ArrowDown' || ev.key === 'ArrowUp') {
    ev.preventDefault();
    if (list.hidden) run();
    else select(active + (ev.key === 'ArrowDown' ? 1 : -1));
  } else if (ev.key === 'Enter') {
    const a = list.querySelectorAll('[role=option] a')[Math.max(active, 0)];
    if (a && !list.hidden) {
      ev.preventDefault();
      location.href = a.href;
    }
  } else if (ev.key === 'Escape') {
    if (!list.hidden) show(false);
    else box.blur();
  }
});

document.addEventListener('keydown', (ev) => {
  if (ev.key !== '/' || ev.ctrlKey || ev.metaKey || ev.altKey) return;
  const t = ev.target;
  if (t instanceof HTMLElement && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName))) return;
  ev.preventDefault();
  box.focus();
  box.select();
});

document.addEventListener('pointerdown', (ev) => {
  if (!ev.target.closest?.('.search')) show(false);
});

// Get it ready while the page is idle.
(window.requestIdleCallback ?? ((f) => setTimeout(f, 1500)))(() => load().catch(() => {}), { timeout: 4000 });
