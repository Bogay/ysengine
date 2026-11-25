// Hosted games in the browser: the same contract as src/host.rs. A game's
// `game` effects open other games, each in a second Web Worker with its own
// ys.wasm (one YS namespace per runtime, so the games' names can't clash),
// and its `viewport` draw commands show them. Hosted games advance inside
// the hosting game's updates by its dt, so they behave the same as on the
// desktop. The renderer gets their views directly (Renderer.setHosted); the
// hosting game's YS never sees their draw commands.

import { openYs } from './ys.js';

const MAX_STEPS = 5;
// How long a hosted game may take to answer before its viewport says it is
// not answering (src/host.rs SLOW and SLOW_OPEN).
const SLOW_MS = 2000;
const SLOW_OPEN_MS = 30000;
const IDENTITY = [1, 0, 0, 1, 0, 0];
const SCENE_KINDS = ['scenes', 'prefabs', 'animations', 'tilesets', 'particles', 'vfx'];

// --- the viewport's geometry: the same as src/draw.rs ---

export const applyXf = (m, [x, y]) => [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];

export const compose = (o, i) => [
  o[0] * i[0] + o[2] * i[1], o[1] * i[0] + o[3] * i[1],
  o[0] * i[2] + o[2] * i[3], o[1] * i[2] + o[3] * i[3],
  o[0] * i[4] + o[2] * i[5] + o[4], o[1] * i[4] + o[3] * i[5] + o[5],
];

export function invert(m) {
  const det = m[0] * m[3] - m[1] * m[2];
  if (Math.abs(det) < 1e-12) return null;
  const [a, b, c, d] = [m[3] / det, -m[1] / det, -m[2] / det, m[0] / det];
  return [a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])];
}

export function groupTransform(cmd) {
  const [ox, oy] = Array.isArray(cmd.origin) ? cmd.origin : [0, 0];
  const [sx, sy] = Array.isArray(cmd.scale) ? cmd.scale : [cmd.scale ?? 1, cmd.scale ?? 1];
  const rot = cmd.rot ?? 0;
  const [s, c] = [Math.sin(rot), Math.cos(rot)];
  const [a, b, cc, d] = [c * sx, s * sx, -s * sy, c * sy];
  const [tx, ty] = [(cmd.x ?? 0) + ox, (cmd.y ?? 0) + oy];
  return [a, b, cc, d, tx - (a * ox + cc * oy), ty - (b * ox + d * oy)];
}

/** draw::viewport_transform: a hosted game's canvas (size [w h], config
 *  scale) fitted into rect, then the camera {x y zoom}. */
export function viewportTransform([x, y, w, h], [gw0, gh0], scale, camera) {
  const gw = Math.max(1, gw0), gh = Math.max(1, gh0);
  const fit = Math.min(w / gw, h / gh);
  let sx = fit, sy = fit;
  if (scale === 'stretch') { sx = w / gw; sy = h / gh; }
  else if (['integer', 'pixel', 'pixel-perfect'].includes(scale) && fit >= 1) sx = sy = Math.floor(fit);
  const num = (k, d) => (typeof camera?.[k] === 'number' ? camera[k] : d);
  const z = num('zoom', 1);
  const zoom = z > 0 ? z : 1;
  const [px, py] = [num('x', 0), num('y', 0)];
  const [cx, cy] = [x + w / 2, y + h / 2];
  const [a, d] = [zoom * sx, zoom * sy];
  return [a, 0, 0, d, cx - a * (gw / 2 + px), cy - d * (gh / 2 + py)];
}

/** draw::viewports: where a view's viewport commands land. `hosted` maps
 *  an id to {size, scale}. */
export function viewports(view, hosted) {
  const out = [];
  const walk = (cmds, xf) => {
    for (const c of cmds) {
      if (!c || typeof c !== 'object') continue;
      if (Array.isArray(c.group)) walk(c.group, compose(xf, groupTransform(c)));
      else if (typeof c.viewport === 'string') {
        const g = hosted.get(c.viewport);
        if (!g || !Array.isArray(c.rect) || c.rect.length !== 4) continue;
        const m = viewportTransform(c.rect, g.size, g.scale, c.camera);
        out.push({ id: c.viewport, rect: c.rect, outer: xf, game: compose(xf, m), input: c.input === true });
      }
    }
  };
  walk(view, IDENTITY);
  return out;
}

export function placementContains(p, pt) {
  const inv = invert(p.outer);
  if (!inv) return false;
  const [x, y] = applyXf(inv, pt);
  const [rx, ry, rw, rh] = p.rect;
  return x >= rx && y >= ry && x < rx + rw && y < ry + rh;
}

export function toGame(p, pt) {
  const inv = invert(p.game);
  return inv ? applyXf(inv, pt) : pt;
}

// --- input routing: the same as src/host.rs ---

export function routed(input, place) {
  if (!place) return {};
  const out = {};
  for (const k of ['keys', 'pressed', 'released', 'repeated', 'text', 'paste', 'pads']) {
    if (k in input) out[k] = structuredClone(input[k]);
  }
  const m = input.mouse ?? {};
  const at = [m.x ?? 0, m.y ?? 0];
  const [gx, gy] = toGame(place, at);
  const mouse = { x: gx, y: gy };
  if (placementContains(place, at)) {
    for (const k of ['down', 'pressed', 'released', 'wheel', 'wheel-x', 'clicks']) if (k in m) mouse[k] = m[k];
    // The motion in its own canvas pixels (a hosted game can't lock the pointer).
    const [px, py] = toGame(place, [at[0] - (m.dx ?? 0), at[1] - (m.dy ?? 0)]);
    if (m.dx || m.dy) { mouse.dx = gx - px; mouse.dy = gy - py; }
  } else {
    for (const k of ['keys', 'pressed', 'released', 'repeated']) {
      const set = out[k];
      if (set && typeof set === 'object') for (const name of Object.keys(set)) if (name.startsWith('mouse-')) delete set[name];
    }
  }
  out.mouse = mouse;
  // Fingers on its canvas, in its coordinates (one that slides off is gone).
  out.touches = (input.touches ?? []).filter((t) => placementContains(place, [t.x, t.y])).map((t) => {
    const [x, y] = toGame(place, [t.x, t.y]);
    return { ...t, x, y };
  });
  return out;
}

export function withoutEdges(input) {
  const i = structuredClone(input);
  for (const k of ['pressed', 'released', 'repeated']) i[k] = {};
  i.text = '';
  delete i.paste;
  if (i.mouse) {
    for (const k of ['pressed', 'released']) if (k in i.mouse) i.mouse[k] = false;
    for (const k of ['wheel', 'wheel-x', 'clicks', 'dx', 'dy']) if (k in i.mouse) i.mouse[k] = 0;
  }
  if (Array.isArray(i.touches)) i.touches = i.touches.filter((t) => t.released !== true).map((t) => ({ ...t, pressed: false }));
  return i;
}

/** Input that came while a hosted game was busy, and the input after it,
 *  as one (src/host.rs gather). */
export function gather(old, input) {
  const out = structuredClone(input);
  for (const k of ['pressed', 'released', 'repeated']) {
    if (old[k] && typeof old[k] === 'object') out[k] = { ...old[k], ...(out[k] ?? {}) };
  }
  for (const k of ['text', 'paste']) {
    if (typeof old[k] === 'string' && old[k]) out[k] = old[k] + (out[k] ?? '');
  }
  const om = old.mouse, m = out.mouse;
  if (om && m) {
    for (const k of ['pressed', 'released']) if (om[k] === true) m[k] = true;
    for (const k of ['wheel', 'wheel-x', 'dx', 'dy']) if (om[k]) m[k] = om[k] + (m[k] ?? 0);
    if ((om.clicks ?? 0) > (m.clicks ?? 0)) m.clicks = om.clicks;
  }
  // Touches keep their presses and releases; one that ended in between
  // shows once, released.
  if (Array.isArray(old.touches)) {
    const now = [...(out.touches ?? [])];
    for (const t of old.touches) {
      const n = now.find((n) => n.id === t.id);
      if (n) {
        for (const k of ['pressed', 'released']) if (t[k] === true) n[k] = true;
      } else now.push({ ...t, released: true });
    }
    out.touches = now.sort((a, b) => a.id - b.id);
  }
  return out;
}

export function hasEdge(input) {
  const nonempty = (k) => input[k] && typeof input[k] === 'object' && Object.keys(input[k]).length > 0;
  return nonempty('pressed') || nonempty('repeated') || (typeof input.text === 'string' && input.text !== '') ||
    (input.touches ?? []).some((t) => t.pressed === true || t.released === true);
}

/** main.rs fill_input: give a partial input the shape of a live one. */
export function fillInput(input, dt, tick) {
  input.dt ??= dt;
  input.tick = tick;
  for (const k of ['keys', 'pressed', 'released', 'repeated']) input[k] ??= {};
  input.mouse ??= {};
  for (const [k, v] of [['x', 0], ['y', 0], ['down', false], ['pressed', false], ['released', false], ['wheel', 0], ['wheel-x', 0], ['clicks', 0],
    ['dx', 0], ['dy', 0], ['locked', false]]) {
    input.mouse[k] ??= v;
  }
  input.text ??= '';
  input.pads ??= [];
  input.touches ??= [];
  return input;
}

/** scenes::merge_edits: a newer scene edit over an older one. */
function mergeEdits(older, newer) {
  for (const k of SCENE_KINDS) older[k] = { ...(older[k] ?? {}), ...(newer?.[k] ?? {}) };
  if (newer && 'input' in newer) older.input = newer.input;   // input.yaml, whole
  return older;
}

/** What a hosted game's sprites, atlases and fonts are called inside the
 *  renderer: draw::scope_prefix. */
export const scopePrefix = (id) => `\u0001${id}\u0001`;

/** Split a scoped asset name into [id, file], or null. */
export function unscope(name) {
  if (!name.startsWith('\u0001')) return null;
  const i = name.indexOf('\u0001', 1);
  return i < 0 ? null : [name.slice(1, i), name.slice(i + 1)];
}

// --- the hosted games ---

class HostedGame {
  constructor(hosts, id, dir) {
    Object.assign(this, { hosts, id, dir });
    this.game = null;          // a headless engine.js Game in its own worker
    this.error = null;
    this.playing = false;
    this.acc = 0;
    this.state = undefined;    // the answer to a state request
    this.sceneEdit = null;
    this.kept = new Map();     // name -> {id, tick, physics}
    this.version = 0;          // bumps when the view changes
    // Requests run one after another in this chain, and the host doesn't
    // wait for them: a game that is loading, slow or stuck never stalls it.
    this.queue = Promise.resolve();
    this.waiting = [];         // ops sent and not done: [{op, at}]
    this.held = null;          // input that came while it was busy
    this.opened = null;        // the open effect, to start it again
    this.slow = 0;             // whole seconds it has not answered for, as shown
    this.news = false;         // an effect was answered since the host's last input
  }

  get busy() { return this.waiting.length > 0; }
  get waited() { return this.busy ? performance.now() - this.waiting[0].at : 0; }
  // Opening and reloading compile the whole game, which takes a while.
  get patience() { return ['open', 'reload'].includes(this.waiting[0]?.op) ? SLOW_OPEN_MS : SLOW_MS; }
  get stuck() { return this.busy && this.waited >= this.patience; }

  /** Run fn after the requests before it; the promise is for waiters. */
  send(op, fn) {
    const w = { op, at: performance.now() };
    this.waiting.push(w);
    const run = async () => {
      try { await fn(); } catch (e) { this.error = e.message ?? String(e); }
      if (op !== 'update') this.news = true;
      const i = this.waiting.indexOf(w);
      if (i >= 0) this.waiting.splice(i, 1);
      this.slow = 0;
      this.changed();
    };
    this.queue = this.queue.then(run);
    return this.queue;
  }

  /** Say on its viewport when it has not answered for a while. */
  poll() {
    if (!this.stuck) return;
    const secs = Math.floor(this.waited / 1000);
    if (secs !== this.slow) { this.slow = secs; this.changed(); }
  }

  get tick() { return this.game?.tick ?? 0; }
  get config() { return this.game?.hasConfig ? this.game.config : {}; }
  get rate() { return this.game?.config['tick-rate'] ?? 60; }
  get problem() { return this.error ?? this.game?.error ?? null; }
  get note() { return this.problem ?? (this.slow ? `not answering for ${this.slow} s` : null); }

  async open(effect) {
    const parent = this.hosts.parent;
    const { Game } = await import('./engine.js');
    const gameUrl = new URL(`${this.dir.replace(/\/*$/, '')}/`, parent.rootUrl);
    let ys;
    try {
      ys = openYs({ wasmUrl: parent.ys.wasmUrl, runtime: parent.ys.kind });
    } catch (e) {
      this.error = `starting the hosted game: ${e.message}`;
      return;
    }
    ys.onStderr = (t) => console.warn(`[ys ${this.id}]`, t);
    this.game = new Game({
      ys, canvas: null, gameUrl, srcUrl: parent.srcUrl, headless: true,
      name: `${parent.name}:${this.id}`, log: (t) => parent.log(`[${this.id}] ${t}`),
    });
    // `requires:` checks the renderer that draws it: the page's, through any
    // hosts in between (null is Canvas 2D).
    this.game.hostRenderer = parent.headless ? parent.hostRenderer ?? null : parent.renderer ?? null;
    this.game.seed = typeof effect.seed === 'number' ? effect.seed : parent.seed ?? 1;
    this.game.muted = this.hosts.mute;
    this.game.onAsset = () => parent.render();
    this.setOverrides(effect, {});
    try {
      await this.game.init();
      const r = await fetch(new URL('main.ys', gameUrl));
      if (!r.ok) throw new Error(`no game at ${this.dir} (main.ys: HTTP ${r.status})`);
      await this.game.loadNow(await r.text(), { keepState: false });
    } catch (e) {
      this.error = e.message ?? String(e);
    }
    this.changed();
  }

  /** Hot reload: fetch its main.ys and src/*.ys again and load them,
   *  keeping the state (src/host.rs polls the files for the same). */
  reload() {
    return this.send('reload', async () => {
      const g = this.game;
      if (!g) return;
      const r = await fetch(new URL('main.ys', g.gameUrl), { cache: 'no-cache' });
      if (!r.ok) throw new Error(`main.ys: HTTP ${r.status}`);
      const text = await r.text();
      await g.loadSources();
      await g.load(text, { keepState: true });
    });
  }

  setOverrides(effect, old) {
    const out = { scenes: {}, prefabs: {}, animations: {}, tilesets: {}, particles: {}, vfx: {} };
    for (const k of [...SCENE_KINDS, 'input']) {
      const v = effect[k];
      if (v && typeof v === 'object' && !Array.isArray(v)) out[k] = v;
      else if (v == null && old?.[k]) out[k] = old[k];
    }
    this.game.sceneOverrides = out;
  }

  changed() { this.version++; this.hosts.dirty = true; }

  async update(inputs) {
    const g = this.game;
    if (!g) return;
    const dt = g.config['tick-rate'] ? 1 / g.config['tick-rate'] : 0;
    for (const input of inputs) {
      if (g.error || !g.hasState || g.ys.debugPaused?.()) break;
      await g.hostedUpdate(fillInput(input, dt, g.tick));
    }
    // A breakpoint may have paused it (src/host.rs replies with this too).
    if (this.debug) this.debug = (await g.ys.debugState()).data ?? null;
    this.changed();
  }

  status() {
    const problem = this.problem;
    const s = { status: problem ? 'error' : this.playing ? 'playing' : 'paused', tick: this.tick, config: this.config };
    if (problem) s.error = problem;
    if (this.busy) s.busy = true;
    this.news = false;
    if (this.state !== undefined) { s.state = this.state; this.state = undefined; }
    if (this.debug) s.debug = this.debug;
    if (this.debugValue !== undefined) { s['debug-value'] = this.debugValue; this.debugValue = undefined; }
    if (this.profile !== undefined) { s.profile = this.profile; this.profile = undefined; }
    if (this.profiling) {
      const gpu = this.hosts.parent.gpuMs?.();
      if (gpu !== undefined) s['gpu-ms'] = gpu;
    }
    return s;
  }

  /** For Renderer.setHosted and the Canvas 2D viewport. */
  hostedView() {
    const c = this.game?.config ?? {};
    return {
      view: this.game?.view ?? [], size: [c.width ?? 800, c.height ?? 600],
      scale: typeof c.scale === 'string' ? c.scale : 'fit',
      background: c.background ?? [0.2478, 0.2478, 0.3133, 1], error: this.note,
      filter: c.filter === 'linear' ? 'linear' : 'nearest',
    };
  }

  close() {
    // Ends a stuck worker too (Ys.stop); its pending requests are dropped.
    const g = this.game;
    this.game = null;
    this.playing = false;
    this.waiting = [];
    this.closed = true;
    if (!g) return;
    g.ys.stop('hosted game closed');
    g.audio?.close();
    g.physics?.free?.();
    for (const k of this.kept.values()) k.physics?.free?.();
    this.kept.clear();
  }
}

export class Hosts {
  constructor(parent) {
    this.parent = parent;          // the hosting engine.js Game
    this.games = new Map();
    this.used = false;
    this.dirty = false;
    this.mute = false;
    this.sent = new Map();         // id -> version given to the renderer
    // Wait for every request (as replays and shots do on the desktop). The
    // page doesn't: requests run in each game's own queue.
    this.wait = false;
  }

  /** Close every hosted game (the page is switching to another game). */
  closeAll() {
    for (const h of this.games.values()) h.close();
    this.games.clear();
  }

  /** A hosted game answered one of the hosting game's effects since its
   *  last input: a turn-based host takes an update to see it (src/host.rs). */
  answered() {
    return [...this.games.values()].some((h) => h.news);
  }

  status() {
    for (const h of this.games.values()) h.poll();
    return Object.fromEntries([...this.games].map(([id, h]) => [id, h.status()]));
  }

  /** The hosting game wrote .ys files: every hosted game reloads its code
   *  (unchanged code reloads too, which is harmless). */
  sourcesChanged() {
    for (const [id, h] of this.games) {
      // ys.wasm doesn't give memory back: after a few loads the runtime
      // runs out (4 GB) and exits. Then the game starts again in a new one.
      h.reload().then(() => {
        if (this.games.get(id) === h && h.game?.ys.dead) this.effect({ game: 'restart', id });
      });
    }
  }

  /** {id: {size, scale}} for viewports(). */
  shapes() {
    return new Map([...this.games].map(([id, h]) => {
      const v = h.hostedView();
      return [id, { size: v.size, scale: v.scale }];
    }));
  }

  async effect(e) {
    this.used = true;
    const id = e.id;
    if (typeof id !== 'string') { this.parent.log(`[host] a game effect needs an id: ${JSON.stringify(e)}`); return; }
    if (e.game === 'open') {
      this.games.get(id)?.close();
      const rel = typeof e.dir === 'string' ? e.dir : '';
      const h = new HostedGame(this, id, rel);
      this.games.set(id, h);
      this.dirty = true;
      h.opened = e;
      if (!rel || rel.startsWith('/') || /^[a-z]+:/i.test(rel) || rel.split('/').includes('..')) {
        h.error = `game open: dir must be a relative path inside the root, not ${JSON.stringify(rel)}`;
        return;
      }
      const done = h.send('open', () => h.open(e));
      if (this.wait) await done;
      return;
    }
    const h = this.games.get(id);
    if (!h) { this.parent.log(`[host] no hosted game "${id}" (open it first)`); return; }
    this.dirty = true;
    if (e.game === 'restart' && (h.stuck || h.game?.ys.dead || (!h.game && !h.busy))) {
      // Stuck, or its runtime crashed: a new worker, opened the way it was,
      // with this restart's scenes (else the ones it had). Its kept states
      // go with the old one.
      const again = { ...h.opened };
      const old = h.game?.sceneOverrides ?? {};
      for (const k of [...SCENE_KINDS, 'input']) again[k] = k in e ? e[k] : old[k] ?? again[k];
      const playing = h.playing;
      await this.effect({ ...again, game: 'open', id });
      this.games.get(id).playing = playing;
      return;
    }
    // Everything else runs after the requests before it (see send).
    const local = { play: 1, pause: 1, 'scene-edit': 1, close: 1 };
    if (!(e.game in local)) {
      const done = h.send(e.game, () => this.request(h, e));
      if (this.wait) await done;
      return;
    }
    switch (e.game) {
      case 'play': h.playing = !h.error; break;
      case 'pause': h.playing = false; h.acc = 0; h.held = null; break;
      case 'scene-edit':
        h.sceneEdit = mergeEdits(h.sceneEdit ?? {}, e.edit);
        break;
      case 'close':
        h.close();
        this.games.delete(id);
        break;
    }
  }

  /** Carry out a request effect, in the game's queue. */
  async request(h, e) {
    const g = h.game;
    if (h.closed) return;
    switch (e.game) {
      case 'restart':
        if (!g) break;
        h.setOverrides(e, g.sceneOverrides);
        h.acc = 0; h.sceneEdit = null; h.held = null;
        // A load error stays until the code is fixed (src/host.rs too).
        if (g.loadFailed) break;
        g.error = null;
        await g.startNow(g.seed);
        break;
      case 'step': {
        const n = Math.min(10000, Math.max(0, Math.trunc(e.ticks ?? 1)));
        const dt = h.rate ? 1 / h.rate : 0;
        const inputs = Array.from({ length: n }, () => ({ dt }));
        if (inputs.length && h.sceneEdit) { inputs[0]['scene-edit'] = h.sceneEdit; h.sceneEdit = null; }
        await h.update(inputs);
        break;
      }
      case 'keep': {
        if (!g?.hasState) break;
        const name = keyName(e.as);
        const old = h.kept.get(name);
        const kid = old?.id ?? 2 ** 40 + h.kept.size + 1;
        const r = await g.ys.call('engine-keep', kid, null, null);
        if (r.error) this.parent.log(`[host] keep: ${r.error}`);
        else {
          old?.physics?.free?.();
          h.kept.set(name, { id: kid, tick: g.tick, physics: g.physics?.copy() ?? null });
        }
        break;
      }
      case 'recall': {
        const k = h.kept.get(keyName(e.as));
        if (!g || !k) { this.parent.log(`[host] recall: nothing kept as "${keyName(e.as)}"`); break; }
        h.acc = 0;
        g.tick = k.tick;
        g.picks = [];
        g.physics?.free?.();
        g.physics = k.physics ? k.physics.copy() : null;
        h.held = null;
        await g.step('engine-recall', [k.id], 'view');
        break;
      }
      case 'state':
        h.state = g ? await (e.paths ? g.getStatePaths(e.paths) : g.getState()) : null;
        break;
      case 'set-state':
        if (g) await g.step('engine-set-state', [e.state ?? null], 'view');
        break;
      case 'debug': {
        if (!g) break;
        const { game: _g, id: _i, ...req } = e;
        const r = await g.debugRequest(req);
        h.debug = r.state?.on ? r.state : null;
        if (r.state?.problem) this.parent.log(`[host] ${r.state.problem}`);
        if (r.value) h.debugValue = r.value;
        break;
      }
      case 'profile': {
        if (!g) break;
        if (typeof e.on === 'boolean') h.profiling = e.on;
        const r = await g.profileRequest(e);
        if (r.problem) this.parent.log(`[host] ${r.problem}`);
        if (r.rows) h.profile = r.rows;
        break;
      }
      default:
        this.parent.log(`[host] unknown game effect "${e.game}"`);
    }
  }

  /** Advance the playing games by one update of the host (see
   *  Hosts::advance in src/host.rs). pick(id, picks) answers a game's own picks. */
  async advance(input, dt, places, pick) {
    const waits = [];
    for (const [id, h] of this.games) {
      const g = h.game;
      if (!h.playing || h.problem) continue;
      const rate = h.rate;
      const place = [...places].reverse().find((p) => p.id === id && p.input);
      let first = routed(input, place);
      if (h.held) { first = gather(h.held, first); h.held = null; }
      if (h.busy || !g) {
        // Still on its last request: keep the input, and the time up to
        // MAX_STEPS updates' worth, for when it is done.
        h.held = first;
        if (rate > 0) h.acc = Math.min(h.acc + dt, MAX_STEPS / rate);
        continue;
      }
      const inputs = [];
      if (rate === 0) {
        if (hasEdge(first) || h.sceneEdit || g.picks.length) inputs.push(first);
      } else {
        const hdt = 1 / rate;
        h.acc += dt;
        while (h.acc + 1e-9 >= hdt && inputs.length < MAX_STEPS) {
          h.acc -= hdt;
          const i = inputs.length ? withoutEdges(first) : structuredClone(first);
          i.dt = hdt;
          inputs.push(i);
        }
        if (inputs.length === MAX_STEPS) h.acc = 0;
        if (!inputs.length && hasEdge(first)) h.held = first;
      }
      if (!inputs.length) continue;
      if (h.sceneEdit) { inputs[0]['scene-edit'] = h.sceneEdit; h.sceneEdit = null; }
      if (g.picks.length) { inputs[0].picks = pick(id, g.picks); g.picks = []; }
      waits.push(h.send('update', () => h.update(inputs)));
    }
    if (this.wait) await Promise.all(waits);
  }

  /** Give the wgpu renderer the views that changed. */
  syncRenderer(renderer) {
    for (const [id, h] of this.games) {
      if (this.sent.get(id) === h.version) continue;
      renderer.setHosted(id, JSON.stringify(h.hostedView()));
      this.sent.set(id, h.version);
    }
    for (const id of [...this.sent.keys()]) {
      if (!this.games.has(id)) { renderer.setHosted(id, 'null'); this.sent.delete(id); }
    }
  }

  /** The host's shaders with every hosted game's, under scoped names. */
  shaders(own) {
    const out = { ...(own ?? {}) };
    for (const [id, h] of this.games) {
      for (const [k, v] of Object.entries(h.game?.shaders ?? {})) out[`${scopePrefix(id)}${k}`] = v;
    }
    return out;
  }

  /** The host's particle systems with every hosted game's, scoped. */
  particles(own) {
    const out = { ...(own ?? {}) };
    for (const [id, h] of this.games) {
      for (const [k, v] of Object.entries(h.game?.particles ?? {})) out[`${scopePrefix(id)}${k}`] = v;
    }
    return out;
  }

  /** The URL of a hosted game's asset (a scoped name), or null. */
  assetUrl(scoped) {
    const u = unscope(scoped);
    const g = u && this.games.get(u[0])?.game;
    return g ? new URL(`assets/${u[1]}`, g.gameUrl) : null;
  }
}

function keyName(v) {
  return v == null ? 'kept' : typeof v === 'string' ? v : JSON.stringify(v);
}
