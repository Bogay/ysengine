// @ts-check
// Hosted games in the browser: the same contract as crates/gay/src/host.rs. A game's
// `game` effects open other games, each in its own ysc instance (one YS
// namespace per instance, so the games' names can't clash),
// and its `viewport` draw commands show them. Hosted games advance inside
// the hosting game's updates by its dt, so they behave the same as on the
// desktop. The renderer gets their views directly (Renderer.setHosted); the
// hosting game's YS never sees their draw commands.

import { openYs } from './ys.js';
import { freeHostMeshes, hostMeshScope, letHostMeshesGo } from './host-meshes.js';
import { loadEngine } from './wasm.js';
import { Windows } from './windows.js';

const MAX_STEPS = 5;
// How long a hosted game may take to answer before its viewport says it is
// not answering (crates/gay/src/host.rs SLOW and SLOW_OPEN).
const SLOW_MS = 2000;
const SLOW_OPEN_MS = 30000;
// Requests after which the last two pictures are not one update apart (crates/gay/src/host/child.rs).
const CUTS = new Set(['open', 'reload', 'restart', 'recall', 'set-state', 'eval']);
const SCENE_KINDS = ['scenes', 'prefabs', 'animations', 'tilesets', 'particles', 'vfx'];

// --- viewports and input routing: crates/gay-render/src/draw/ and crates/gay-render/src/host_input.rs, in
// the engine's module (web/engine/src/host.rs) ---

let wasm = null;

/** Load the engine's module, which the functions below need. Hosts.effect
 *  waits for it before the first hosted game opens. */
export async function loadRouting() {
  wasm ??= await loadEngine();
  return wasm;
}

const json = (v) => JSON.stringify(v ?? null);

/** draw::viewport_transform: a hosted game's canvas (size [w h], config
 *  scale) fitted into rect, then the camera {x y zoom}. */
export function viewportTransform(rect, [w, h], scale, camera) {
  return Array.from(wasm.viewportTransform(Float32Array.from(rect), w, h, scale, json(camera)));
}

/** draw::viewports: where a view's viewport commands land, as
 *  [{id, rect, outer, game, input, camera3d}]. `shapes` maps an id to
 *  {size, scale} (Hosts.shapes); `packed` is the view's packed bytes when
 *  there are some (crates/gay-render/src/packed.rs), read without unpacking. */
export function viewports(view, shapes, packed) {
  const s = JSON.stringify(shapes);
  return JSON.parse(packed ? wasm.hostViewportsPacked(packed, s) : wasm.hostViewports(json(view), s));
}

/** Is canvas point pt inside a placement's rect? */
export const placementContains = (p, [x, y]) => wasm.placementContains(json(p), x, y);

/** What the game at a placement gets of its host's input (host_input::routed). */
export const routed = (input, place) => JSON.parse(wasm.hostRouted(json(input), json(place)));

/** The same input with nothing just pressed, released or typed. */
export const withoutEdges = (input) => JSON.parse(wasm.hostWithoutEdges(json(input)));

/** Input that came while a hosted game was busy, and the input after it,
 *  as one (host_input::gather). */
export const gather = (old, input) => JSON.parse(wasm.hostGather(json(old), json(input)));

/** Something a turn-based game updates on. */
export const hasEdge = (input) => wasm.hostHasEdge(json(input));

/** host_input::fill_input: give a partial input the shape of a live one. */
export const fillInput = (input, dt, tick) => JSON.parse(wasm.hostFillInput(json(input), dt, tick));

/** scenes::merge_edits: a newer scene edit over an older one. */
function mergeEdits(older, newer) {
  for (const k of SCENE_KINDS) older[k] = { ...(older[k] ?? {}), ...(newer?.[k] ?? {}) };
  if (newer && 'input' in newer) older.input = newer.input;   // input.yaml, whole
  if (newer && 'fire' in newer) older.fire = newer.fire;      // an editor's ctrl+click (scene-fire)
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

/** How long a hosted game's update may run unless its open effect gives a
 *  "time-limit" (ms), as on the desktop (crates/gay/src/host.rs TIME_LIMIT_MS). */
const TIME_LIMIT_MS = 1000;

/** The "time-limit" an effect gives, in ms (a positive number), or undefined. */
const timeLimit = (e) => (typeof e['time-limit'] === 'number' && e['time-limit'] > 0 ? e['time-limit'] : undefined);

/**
 * Where an open effect's dir is (crates/gay/src/host/place.rs resolve): relative to the
 * hosting game's folder, as its fs paths are, going up with .. but not out
 * of the page's root and the game's folder; relative to the root with no ..
 * for the editor (web/edit.js). {url, fallback} (fallback: the root's folder
 * of that name, used with a warning until 0.3 when the game's has no
 * main.ys), or null for a dir that isn't allowed.
 */
export function resolveDir(rel, parent) {
  if (!rel || rel.startsWith('/') || rel.includes('\\') || /^[a-z][\w+.-]*:/i.test(rel)) return null;
  const root = new URL(parent.rootUrl);
  const parts = rel.split('/');
  const dir = `${rel.replace(/\/*$/, '')}/`;
  if (parent.edit || !parent.gameUrl) return parts.includes('..') ? null : { url: new URL(dir, root), fallback: null };
  const own = new URL(parent.gameUrl);
  if (!own.href.startsWith(root.href)) return null;
  // Worked out by name, as crates/gay/src/host/place.rs lexical does: a URL would stop
  // quietly at the server's root instead of refusing.
  const at = own.href.slice(root.href.length).split('/').filter(Boolean);
  for (const p of parts) {
    if (p === '..') { if (!at.length) return null; at.pop(); } else if (p && p !== '.') at.push(p);
  }
  const url = new URL(at.map(encodeURIComponent).join('/') + '/', root);
  const up = own.href.slice(root.href.length).split('/').filter(Boolean).length;
  return { url, fallback: parts.includes('..') ? null : new URL(dir, root), fromGame: `${'../'.repeat(up)}${rel}` };
}

/** What is wrong with an open effect's "pack" and "allow" (crates/gay/src/host_pack.rs
 *  opened), or null. The pack must be a game package the hosting game
 *  downloaded on this page (http "as" "pack" "game" true). A hosted game in
 *  the browser sends no requests at all, so "allow" grants nothing here. */
export function packProblem(e, parent) {
  if (e.pack == null) return e.allow == null ? null : 'game open: "allow" is for a game package ("pack" hash)';
  if (typeof e.pack !== 'string' || !e.pack.startsWith('sha256-')) return `game open: "pack" wants a game package's hash (sha256-...), not ${JSON.stringify(e.pack)}`;
  if (!parent.keptGames?.has(e.pack)) return `game open: ${e.pack} is not a game package this game loaded: load it with http "as" "pack" "game" true first`;
  return null;
}

/** What is wrong with an effect's "files" (crates/gay-core/src/platform.rs parse_mem_files), or null. */
export function filesProblem(files) {
  if (files == null) return null;
  if (typeof files !== 'object' || Array.isArray(files)) return 'files must be a map of relative path to text';
  let total = 0;
  for (const [name, text] of Object.entries(files)) {
    if (!name || name.includes('\\') || name.split('/').some((p) => p === '..' || p === '.') || name.startsWith('/')) {
      return `files: ${JSON.stringify(name)} must be a relative path inside the game's folder, with no ..`;
    }
    if (typeof text !== 'string') return `files: ${JSON.stringify(name)} must be text`;
    total += text.length;
    if (total > 16 << 20) return 'files: more than 16 MB of text';
  }
  return null;
}

class HostedGame {
  constructor(hosts, id, dir) {
    this.hosts = hosts;
    this.id = id;
    this.dir = dir;
    // Where its files come from (resolveDir, set on open): its folder, the
    // page root's folder of the same name, and that name from the game's folder.
    /** @type {URL | null} */ this.url = null;
    /** @type {URL | null} */ this.fallback = null;
    /** @type {string | undefined} */ this.fromGame = undefined;
    this.profiling = false;    // the host's profiler is on for it (profile effect)
    this.game = null;          // a headless engine.js Game on its own ysc instance
    this.error = null;
    this.playing = false;
    this.acc = 0;
    this.state = undefined;    // the answer to a state request
    this.sceneEdit = null;
    this.inbox = [];           // host-send messages for its next update's from-host
    this.messages = [];        // its to-host messages, for the host's next input
    this.logs = [];            // its log lines ({tick, text}), for the host's next input
    this.kept = new Map();     // name -> {id, tick, physics}
    this.version = 0;          // bumps when the view changes
    this.before = null;        // the view of the update before the last (null after a cut), for a viewport's between
    this.shown = null;         // the view the renderer has
    // Requests run one after another in this chain, and the host doesn't
    // wait for them: a game that is loading, slow or stuck never stalls it.
    this.queue = Promise.resolve();
    this.waiting = [];         // ops sent and not done: [{op, at}]
    this.held = null;          // input that came while it was busy
    this.opened = null;        // the open effect, to start it again
    this.pack = null;          // the hash of the game package it runs from, if it does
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
      if (CUTS.has(op)) this.before = null;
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
  get config() { return this.game?.writtenConfig ?? {}; }
  get rate() { return this.game?.config['tick-rate'] ?? 60; }
  get problem() { return this.error ?? this.game?.error ?? null; }
  get note() { return this.problem ?? (this.slow ? `not answering for ${this.slow} s` : null); }

  async open(effect) {
    const parent = this.hosts.parent;
    const { Game } = await import('./engine.js');
    // Its files in memory (the effect's "files": path -> text) lie over the
    // folder the page serves; the folder need not exist then.
    const memFiles = effect.files && typeof effect.files === 'object' ? { ...effect.files } : null;
    let gameUrl = this.url;
    // A game package the host downloaded (web/engine.js keptGames): all
    // its files are in memory, text as an overlay, the rest as blob: URLs.
    const pack = this.pack ? parent.keptGames.get(this.pack)?.served() : null;
    let text = memFiles?.['main.ys'] ?? pack?.overlay['main.ys'];
    if (this.pack && typeof text !== 'string') {
      this.error = `game open: the game package ${this.pack} has no main.ys`;
      this.changed();
      return;
    }
    if (typeof text !== 'string') {
      try {
        let r = await fetch(new URL('main.ys', gameUrl));
        if (r.status === 404 && this.fallback) {
          // Until 0.3: a folder the page's root has (crates/gay/src/host/place.rs resolve).
          const old = await fetch(new URL('main.ys', this.fallback));
          if (old.ok) {
            parent.log(`[host] warning: host-open ${JSON.stringify(this.dir)}: no folder ${gameUrl.pathname} in the game's folder; ` +
              `using ${this.fallback.pathname} from the page's root instead. That fallback goes away in 0.3: ` +
              `name it from the game's folder: ${JSON.stringify(this.fromGame)}`);
            [r, gameUrl] = [old, this.fallback];
          }
        }
        if (!r.ok) throw new Error(`no game at ${this.dir} (main.ys: HTTP ${r.status})`);
        text = await r.text();
      } catch (e) {
        this.error = e.message ?? String(e);
        this.changed();
        return;
      }
    }
    const opts = {
      canvas: null, gameUrl, srcUrl: parent.srcUrl, headless: true,
      name: `${parent.name}:${this.id}`, log: (t) => { parent.log(`[${this.id}] ${t}`); this.addLog(t); },
    };
    let ys;
    // A game on the core hosts core games (core-game.js `hosted`): the
    // core has the YS runtime inside. An engine.js game opens one of its own.
    if (parent.hosted) this.game = parent.hosted(opts);
    else {
      try {
        ys = openYs({ wasmUrl: parent.ys.wasmUrl });
      } catch (e) {
        this.error = `starting the hosted game: ${e.message}`;
        return;
      }
      ys.onStderr = (t) => console.warn(`[ys ${this.id}]`, t);
      this.game = new Game({ ...opts, ys });
    }
    ys = this.game.ys;
    // `requires:` checks the renderer that draws it: the page's, through any
    // hosts in between.
    this.game.hostRenderer = parent.headless ? parent.hostRenderer ?? null : parent.renderer ?? null;
    hostMeshScope(this.game, scopePrefix(this.id));
    this.game.seed = typeof effect.seed === 'number' ? effect.seed : parent.seed ?? 1;
    this.game.muted = this.hosts.mute;
    this.game.memFiles = memFiles;
    this.game.inMemory = !!pack;
    // The studio's Scene mode: the edited game runs with the studio's edits.
    this.game.overlay = pack?.overlay ?? parent.hostOverlay?.(gameUrl) ?? null;
    this.game.fileUrls = pack?.fileUrls ?? parent.hostFileUrls?.(gameUrl) ?? null;
    if (this.game.overlay && typeof this.game.overlay['main.ys'] === 'string' && typeof memFiles?.['main.ys'] !== 'string') text = this.game.overlay['main.ys'];
    this.setOverrides(effect, {});
    try {
      // How long one of its updates may run (crates/gay/src/host.rs TIME_LIMIT_MS).
      await ys.setCallLimit?.(timeLimit(effect) ?? TIME_LIMIT_MS);
      await this.game.init();
      await this.game.loadNow(text, { keepState: false });
    } catch (e) {
      this.error = e.message ?? String(e);
    }
    this.changed();
  }

  /** Hot reload: fetch its main.ys and src/*.ys again and load them,
   *  keeping the state (crates/gay/src/host/child.rs polls the files for the same). */
  reload() {
    return this.send('reload', async () => {
      const g = this.game;
      if (!g) return;
      if (!this.pack) {
        g.overlay = this.hosts.parent.hostOverlay?.(g.gameUrl) ?? g.overlay;
        g.fileUrls = this.hosts.parent.hostFileUrls?.(g.gameUrl) ?? g.fileUrls;
      }
      let text = g.memFiles?.['main.ys'] ?? g.overlay?.['main.ys'];
      if (typeof text !== 'string') {
        const r = await fetch(new URL('main.ys', g.gameUrl), { cache: 'no-cache' });
        if (!r.ok) throw new Error(`main.ys: HTTP ${r.status}`);
        text = await r.text();
      }
      await g.loadSources();
      await g.load(text, { keepState: true });
    });
  }

  setOverrides(effect, old) {
    const out = { scenes: {}, prefabs: {}, animations: {}, tilesets: {}, particles: {}, vfx: {} };
    for (const k of [...SCENE_KINDS, 'input', 'edit']) {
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
      const last = g.view;
      letHostMeshesGo(g);
      await g.hostedUpdate(fillInput(input, dt, g.tick));
      this.before = g.view === last ? null : last;
      if (g.toHost?.length) {
        this.messages.push(...g.toHost);
        g.toHost = [];
        // A turn-based host updates to read them.
        this.news = true;
      }
    }
    // A breakpoint may have paused it (crates/gay/src/host/child.rs replies with this too).
    if (this.debug) this.debug = (await g.ys.debugState()).data ?? null;
    this.changed();
  }

  /** A log line for the hosting game (at most 1000 kept between its inputs). */
  addLog(text) {
    this.logs.push({ tick: this.tick ?? 0, text: String(text) });
    if (this.logs.length > 1000) this.logs.splice(0, this.logs.length - 1000);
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
    if (this.evalAnswer !== undefined) { s.eval = this.evalAnswer; this.evalAnswer = undefined; }
    if (this.profile !== undefined) { s.profile = this.profile; this.profile = undefined; }
    if (this.frames !== undefined) { s.frames = this.frames; this.frames = undefined; }
    if (this.memory !== undefined) { s.memory = this.memory; this.memory = undefined; }
    if (this.profileReport !== undefined) { s['profile-report'] = this.profileReport; this.profileReport = undefined; }
    if (this.messages.length) { s.messages = this.messages; this.messages = []; }
    if (this.logs.length) { s.logs = this.logs; this.logs = []; }
    if (this.profiling) {
      const gpu = this.hosts.parent.gpuMs?.();
      if (gpu !== undefined) s['gpu-ms'] = gpu;
    }
    return s;
  }

  /** Its view and how a viewport fits it. */
  hostedView() {
    /** @type {any} */
    const c = this.game?.config ?? {};
    return {
      view: this.game?.view ?? [], size: [c.width ?? 800, c.height ?? 600],
      scale: typeof c.scale === 'string' ? c.scale : 'fit',
      background: c.background ?? [0.2478, 0.2478, 0.3133, 1], error: this.note,
      filter: c.filter === 'linear' ? 'linear' : 'nearest',
    };
  }

  /** hostedView with the view of the update before, for `between`: `true`
   *  when the renderer has that one already. */
  forRenderer() {
    const v = this.hostedView();
    const before = this.before && this.before === this.shown ? true : this.before;
    this.shown = v.view;
    return { ...v, before };
  }

  close() {
    // Ends a stuck runtime too (Ysc.stop); its pending requests are dropped.
    const g = this.game;
    this.game = null;
    this.playing = false;
    this.waiting = [];
    this.closed = true;
    if (!g) return;
    g.ys.stop('hosted game closed');
    g.audio?.close();
    g.physics?.free?.();
    g.videos?.close(this.hosts.parent.renderer, scopePrefix(this.id));
    freeHostMeshes(g);
    for (const k of this.kept.values()) { k.physics?.free?.(); k.videos?.free?.(); }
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
    this.windows = new Windows(parent);  // games in windows of their own (web/windows.js)
  }

  /** Close every hosted game (the page is switching to another game). */
  closeAll() {
    for (const h of this.games.values()) h.close();
    this.games.clear();
    this.windows.closeAll();
  }

  /** A hosted game answered one of the hosting game's effects since its
   *  last input: a turn-based host takes an update to see it (crates/gay/src/host.rs). */
  answered() {
    return [...this.games.values()].some((h) => h.news) || this.windows.answered();
  }

  status() {
    for (const h of this.games.values()) h.poll();
    return { ...Object.fromEntries([...this.games].map(([id, h]) => [id, h.status()])), ...this.windows.status() };
  }

  /** Does a hosted game run from the game package with this hash? */
  runsFrom(hash) {
    return [...this.games.values()].some((h) => h.pack === hash) || this.windows.runsFrom(hash);
  }

  /** The hosting game wrote .ys files: every hosted game reloads its code
   *  (unchanged code reloads too, which is harmless). */
  sourcesChanged() {
    for (const [id, h] of this.games) {
      // A runtime that died (ys.dead) starts the game again in a new one.
      h.reload().then(() => {
        if (this.games.get(id) === h && h.game?.ys.dead) this.effect({ game: 'restart', id });
      });
    }
  }

  /** {id: {size, scale}} for viewports(). */
  shapes() {
    return Object.fromEntries([...this.games].map(([id, h]) => {
      const v = h.hostedView();
      return [id, { size: v.size, scale: v.scale }];
    }));
  }

  async effect(e) {
    if (!wasm) {
      try {
        await loadRouting();
      } catch (err) {
        this.parent.log(`[host] hosted games need the engine's module: ${err.message ?? err}`);
        return;
      }
    }
    this.used = true;
    const id = e.id;
    if (typeof id !== 'string') { this.parent.log(`[host] a game effect needs an id: ${JSON.stringify(e)}`); return; }
    // A game in a window of its own, and every later effect for its id.
    if (this.windows.takes(e)) {
      if (e.game === 'open') { this.games.get(id)?.close(); this.games.delete(id); }
      this.dirty = true;
      await this.windows.effect(e);
      return;
    }
    if (e.game === 'open') this.windows.effect({ game: 'close', id });
    if (e.game === 'listen') {
      // Remote debugging (crates/gay/src/remote/) needs a listening socket.
      this.games.get(id)?.close();
      const h = new HostedGame(this, id, '');
      h.error = 'game listen: a browser can\'t wait for a game on another machine; use the desktop editor (gay edit)';
      this.games.set(id, h);
      this.dirty = true;
      return;
    }
    if (e.game === 'open') {
      this.games.get(id)?.close();
      const rel = typeof e.dir === 'string' ? e.dir : '';
      const h = new HostedGame(this, id, rel);
      this.games.set(id, h);
      this.dirty = true;
      h.opened = e;
      if (id === 'pack') {
        h.error = 'game open: the id "pack" is kept for pack:// addresses; pick another';
        return;
      }
      const packed = packProblem(e, this.parent);
      if (packed) {
        h.error = packed;
        return;
      }
      if (e.replay != null) {
        h.error = 'game open: "replay" plays a recording on the desktop only';
        return;
      }
      h.pack = e.pack ?? null;
      // A package's game has no folder: its files come from memory (open).
      const where = h.pack ? { url: new URL(`game-packs/${encodeURIComponent(h.pack)}/`, this.parent.gameUrl ?? this.parent.rootUrl), fallback: null } : resolveDir(rel, this.parent);
      const files = filesProblem(e.files);
      if (!where || files) {
        h.error = files ?? `game open: dir must be a relative path inside the root, not ${JSON.stringify(rel)}`;
        return;
      }
      Object.assign(h, where);
      const done = h.send('open', () => h.open(e));
      if (this.wait) await done;
      return;
    }
    const h = this.games.get(id);
    if (!h) { this.parent.log(`[host] no hosted game "${id}" (open it first)`); return; }
    this.dirty = true;
    // New files are a new program: a new runtime, as for a stuck game (crates/gay/src/host/child.rs too).
    const newFiles = e.game === 'restart' && e.files && JSON.stringify(e.files) !== JSON.stringify(h.opened?.files);
    if (e.game === 'restart' && (newFiles || h.stuck || h.game?.ys.dead || (!h.game && !h.busy))) {
      // Stuck, or its runtime crashed: a new runtime, opened the way it was,
      // with this restart's scenes (else the ones it had). Its kept states
      // go with the old one.
      const again = { ...h.opened };
      const old = h.game?.sceneOverrides ?? {};
      for (const k of [...SCENE_KINDS, 'input', 'edit']) again[k] = k in e ? e[k] : old[k] ?? again[k];
      if (e.files) again.files = e.files;
      if (timeLimit(e)) again['time-limit'] = timeLimit(e);
      const playing = h.playing;
      await this.effect({ ...again, game: 'open', id });
      this.games.get(id).playing = playing;
      return;
    }
    // Everything else runs after the requests before it (see send).
    const local = { play: 1, pause: 1, 'scene-edit': 1, send: 1, close: 1 };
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
      case 'send':
        h.inbox.push(e.message ?? null);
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
        if (timeLimit(e)) {
          h.opened['time-limit'] = timeLimit(e);
          await g.ys.setCallLimit?.(timeLimit(e));
        }
        // A load error stays until the code is fixed (crates/gay/src/host/child.rs too).
        if (g.loadFailed) break;
        g.error = null;
        await g.startNow(g.seed);
        break;
      case 'step': {
        const n = Math.min(10000, Math.max(0, Math.trunc(e.ticks ?? 1)));
        const dt = h.rate ? 1 / h.rate : 0;
        // "input": the first update's; the rest hold its keys and mouse down.
        const first = e.input && typeof e.input === 'object' && !Array.isArray(e.input) ? e.input : null;
        const inputs = Array.from({ length: n }, (_, i) => ({ ...(first && (i ? withoutEdges(first) : structuredClone(first))), dt }));
        if (inputs.length && h.sceneEdit) { inputs[0]['scene-edit'] = h.sceneEdit; h.sceneEdit = null; }
        if (inputs.length && h.inbox.length) { inputs[0]['from-host'] = h.inbox; h.inbox = []; }
        await h.update(inputs);
        break;
      }
      case 'keep': {
        if (!g?.hasState) break;
        const name = keyName(e.as);
        if (g.keepAs) {
          // A core game keeps the state, tick and physics itself.
          const err = g.keepAs(name);
          if (err) this.parent.log(`[host] keep: ${err}`);
          break;
        }
        const old = h.kept.get(name);
        const kid = old?.id ?? 2 ** 40 + h.kept.size + 1;
        const r = await g.ys.call('engine-keep', kid, null, null);
        if (r.error) this.parent.log(`[host] keep: ${r.error}`);
        else {
          old?.physics?.free?.();
          old?.videos?.free?.();
          h.kept.set(name, { id: kid, tick: g.tick, physics: g.physics?.copy() ?? null, videos: g.videos?.snapshot() ?? null });
        }
        break;
      }
      case 'recall': {
        if (g?.recallAs) {
          if (g.recallAs(keyName(e.as))) { h.acc = 0; h.held = null; }
          else this.parent.log(`[host] recall: nothing kept as "${keyName(e.as)}"`);
          break;
        }
        const k = h.kept.get(keyName(e.as));
        if (!g || !k) { this.parent.log(`[host] recall: nothing kept as "${keyName(e.as)}"`); break; }
        h.acc = 0;
        g.tick = k.tick;
        g.picks = [];
        g.physics?.free?.();
        g.physics = k.physics ? k.physics.copy() : null;
        if (k.videos) g.videos?.restore(k.videos);
        else g.videos?.reset();
        h.held = null;
        await g.step('engine-recall', [k.id], 'view');
        break;
      }
      case 'state':
        h.state = g ? await (e.paths ? g.getStatePaths(e.paths) : g.getState()) : null;
        break;
      case 'set-state':
        if (g?.setState) g.setState(e.state);
        else if (g) await g.step('engine-set-state', [e.state ?? null], 'view');
        break;
      case 'eval': {
        // The Console (crates/gay/src/host.rs, game/state.rs `console`):
        // YS in the game's runtime with S bound to its state.
        const n = e.n ?? null;
        if (!g) { h.evalAnswer = { n, error: 'the game is not running' }; break; }
        if (g.console) { h.evalAnswer = { n, ...g.console(e.code, e.set) }; break; }
        const bind = g.hasState ? 'S =: engine-get-state()\n' : '';
        const code = e.set ? `=>: engine-set-state(${e.code})` : String(e.code ?? '');
        const r = await g.ys.eval(`!ys-0\n${bind}${code}\n`);
        if (r.error) h.evalAnswer = { n, error: r.error };
        else if (e.set) { g.take(r, 'view'); h.evalAnswer = { n, value: null }; }
        else h.evalAnswer = { n, value: r.data ?? null };
        break;
      }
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
        if (r.frames) h.frames = r.frames;
        if (r.memory) h.memory = r.memory;
        if (r.report) h.profileReport = r.report;
        break;
      }
      default:
        this.parent.log(`[host] unknown game effect "${e.game}"`);
    }
  }

  /** Advance the playing games by one update of the host (see
   *  Hosts::advance in crates/gay/src/host.rs). pick(id, picks) answers a game's own picks. */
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
        // Turn-based: an event, its first update, or a wake it asked for
        // (update-again at once, wake-in counted in the host's dt, as
        // crates/gay/src/host/wake.rs does).
        if (g.wakeIn != null) g.wakeIn -= dt;
        const timer = g.wakeIn != null && g.wakeIn <= 1e-9;
        if (timer) g.wakeIn = null;
        if (g.again || timer || g.tick === 0 || hasEdge(first) || h.sceneEdit || g.picks.length || h.inbox.length) {
          g.again = false;
          inputs.push(first);
        }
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
      if (h.inbox.length) { inputs[0]['from-host'] = h.inbox; h.inbox = []; }
      if (g.picks.length) { inputs[0].picks = pick(id, g.picks); g.picks = []; }
      waits.push(h.send('update', () => h.update(inputs)));
    }
    if (this.wait) await Promise.all(waits);
  }

  /** Give the wgpu renderer the views that changed, and the hosted games'
   *  video frames (web/video.js, under each game's scope). */
  syncRenderer(renderer) {
    for (const [id, h] of this.games) {
      h.game?.videos?.draw(renderer, scopePrefix(id));
      if (this.sent.get(id) === h.version) continue;
      renderer.setHosted(id, JSON.stringify(h.forRenderer()));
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

  /** Is the scoped name an asset of a hosted game package that the package doesn't have?
   *  Its files are all in the page (fs.js gameFile), so there is nothing to ask the server. */
  lacks(scoped) {
    const u = unscope(scoped);
    const g = u && this.games.get(u[0])?.game;
    return !!g?.inMemory && !u[1].startsWith('pack://') && !g.fileUrls?.has(`assets/${u[1]}`);
  }

  /** The URL of a hosted game's asset (a scoped name), or null. */
  assetUrl(scoped) {
    const u = unscope(scoped);
    const g = u && this.games.get(u[0])?.game;
    // Its own assets, or its packages' for a pack:// name (web/engine.js assetUrl).
    return g ? (g.assetUrl?.(u[1]) ?? new URL(`assets/${u[1]}`, g.gameUrl)) : null;
  }
}

function keyName(v) {
  return v == null ? 'kept' : typeof v === 'string' ? v : JSON.stringify(v);
}
