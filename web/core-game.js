// The page's game on the game core: gay-core's `Game`, the one the desktop
// runs, inside the engine's wasm module (WebGame, web/engine/src/game.rs), in
// place of engine.js's own copy of the game flow. play.html?core=1 uses it;
// web/ENGINE.md has the plan it is a step of.
//
// The core loads the game's files, runs init and update, steps physics and
// keeps the save slots. This class keeps what only a page can do, all of it
// engine.js's own code: the events that make the input, drawing with the
// renderer, sounds, and the storage the slots are kept in.
//
// An `http` request is the core's too (its checks, how many are out, which
// input answers it); the page only sends what the core hands it, with
// http.js's `send`.
//
// An `fs` request is carried out by the page, as before (fs.js: the folders
// are the browser's storage): the core hands over what the game asked, and
// the answers go in with a later input.
//
// A `pick` is answered by the page's renderer, and the page's vault keeps the
// secrets the core's requests use (secrets.js).
//
// A game that hosts other games (`game` effects, `viewport`) does so through
// host.js, as before, and each hosted game is a core game of its own
// (`hosted`): a headless CoreGame that host.js steps on the input it routes.
//
// The debugger and the profiler are the core's (`debugRequest`,
// `profileRequest`).
//
// A pack that comes over `http` is checked, mounted and kept by the page
// (`sendHttp`), and the page's `?server.NAME=URL` go to the core.
//
// Videos, notifications and sources are the page's, as on engine.js
// (video.js, notify.js, web/engine/src/source.rs): the core hands their
// effects back, and what they answer goes in with the input.
//
// Online play: the connection and the bookkeeping stay engine.js's and
// net.js's, and the ticks run on the core (`coreOnline`).
import { Game, fontList, isSourceEffect, playerLocales, serverOverrides } from './engine.js';
import { hostMeshEffect } from './host-meshes.js';
import { pageFolder, send } from './http.js';
import { gameFile } from './fs.js';
import { netEnv } from './net.js';
import { loadEngine } from './wasm.js';
import { feedCanvases } from './gpu.js';

const SAVE_PREFIX = 'gay-engine:';

/** Whether the core reads `path` of a game's folder: its code, data and
 *  scene files, and the fonts in assets/ (it measures text with them). The
 *  renderer fetches the other assets itself, and nothing reads a recording. */
export function coreReads(path) {
  if (path.endsWith('.jsonl')) return false;
  if (!path.startsWith('assets/') && !/^plugins\/[^/]+\/assets\//.test(path)) return true;
  return /\.(ttf|otf)$/i.test(path);
}

/** The effects the core has carried out itself, or that this mode leaves out:
 *  the page's `effect` must not see them. */
const NOT_THE_PAGES = ['physics', 'locale', 'pick', 'fs', 'load', 'http', 'secret'];

/** The debugger's part of a YS runtime, and the limit on one call, as host.js,
 *  remote.js, frame.js and engine.js ask it (ysc.js), answered by the game's core, whose runtime is inside. */
function coreDebugger(game) {
  return {
    setCallLimit: async (ms) => { game.timeLimit = ms; game.core?.setTimeLimit(ms); },
    debugPaused: () => !!game.core?.debugPaused(),
    debugState: async () => ({ data: game.core ? JSON.parse(game.core.debugState()) : null }),
  };
}

/** What host.js asks of a hosted game's YS runtime (engine.js games have one
 *  each), for a game whose runtime is inside its core. */
function coreRuntime(game) {
  return {
    ...coreDebugger(game),
    stop: () => { game.hasState = false; game.core?.free(); game.core = null; },
  };
}

/** What engine.js's online play asks of the page's YS runtime
 *  (`ys.call('engine-hash', ...)` and the rollback calls), answered by the
 *  game's core: the lobby, lockstep and rollback bookkeeping stay engine.js's
 *  and web/net.js's, and the game they drive is the core's. Each answers
 *  `{data}` or `{error}`, as ysc.js does. */
function coreOnline(game, call) {
  const why = (error) => (error ? { error } : { data: null });
  const calls = {
    'engine-hash': (tick, old) => ({ data: game.core.stateHash(tick, old ?? undefined) ?? null }),
    'engine-hash-frame': (id, tick, old) => ({ data: game.core.frameHash(id, tick, old ?? undefined) ?? null }),
    'engine-hashed-state': (tick) => ({ data: JSON.parse(game.core.hashedState(tick)) }),
    'engine-snap': (id) => why(game.core.snap(id)),
    'engine-load': (id) => why(game.core.load(id)),
    'engine-drop-frames': (ids) => { game.core.dropFrames(Float64Array.from(ids)); return { data: null }; },
    'engine-advance': (input) => game.coreAdvance(input),
  };
  return async (name, ...args) => {
    if (!(name in calls)) return call(name, ...args);
    if (!game.core) return { error: 'the game is not loaded' };
    try {
      const r = calls[name](...args);
      game.notes();
      return r;
    } catch (e) {
      // A trap in the module (a panic) leaves the game unusable.
      return { error: `${e?.message ?? e}` };
    }
  };
}

export class CoreGame extends Game {
  /** Without `ys` it is a hosted game (host.js): the core has its runtime. */
  constructor(opts) {
    super(opts);
    if (!opts.ys) this.ys = coreRuntime(this);
    // The page's own runtime runs no game here: the debugger is the core's.
    else Object.assign(this.ys, coreDebugger(this), { call: coreOnline(this, this.ys.call.bind(this.ys)) });
  }

  /** A game this one hosts, for host.js: a core game too. `opts` are
   *  engine.js Game's, without a YS runtime. */
  hosted(opts) {
    const g = new CoreGame({ ...opts, ys: null });
    g.hostFiles = () => this.filesUnder(opts.gameUrl);
    return g;
  }

  /** The files under the folder at `url` among this game's, by their paths
   *  from there; null when the folder is not in the game's. A web export
   *  lists a hosted game's files only in the hosting game's files.json. */
  filesUnder(url) {
    const [dir, base] = [String(url), String(this.gameUrl)];
    if (!dir.startsWith(base) || dir === base) return null;
    const under = decodeURIComponent(dir.slice(base.length));
    const out = new Map();
    for (const [path, bytes] of this.coreFiles ?? []) if (path.startsWith(under)) out.set(path.slice(under.length), bytes);
    return out.size ? out : null;
  }

  async init() {
    await super.init();
    // The core keeps the requests: the page's own queue (http.js Http) only
    // lends its picture keeper, and the run loop asks the core what waits.
    this.http.waiting = () => !!this.core && !this.error && this.core.httpWaiting();
    this.http.answer = () => {};
  }

  /** The game's files the core reads, path -> bytes (game/files.json lists
   *  them: serve.py and `gay bundle --web` write it), with engine.js's own
   *  sources. A hosted game's files in memory (the open effect's `files`, a
   *  studio's edits, a game package) lie over the folder's, which need not
   *  be there then. */
  async loadSources() {
    await super.loadSources();
    /** @type {Map<string, Uint8Array>} */
    const files = new Map();
    const mem = { ...this.overlay, ...this.memFiles };
    const r = await gameFile(this, 'files.json', { cache: 'no-cache' });
    if (r.ok) {
      const listed = (await r.json()).map(([path]) => path).filter(coreReads);
      await Promise.all(listed.map(async (path) => {
        const f = await fetch(new URL(path.split('/').map(encodeURIComponent).join('/'), this.gameUrl), { cache: 'no-cache' });
        if (!f.ok) throw new Error(`${path}: HTTP ${f.status}`);
        files.set(path, new Uint8Array(await f.arrayBuffer()));
      }));
    } else if (r.status === 404 && this.hostFiles?.()) {
      for (const [path, bytes] of this.hostFiles()) files.set(path, bytes);
    } else if (r.status !== 404) {
      throw new Error(`files.json: HTTP ${r.status} (the game core needs the list of the game's files)`);
    } else if (!this.inMemory) {
      // A folder served with a sources.json alone (the studio's Open URL): its
      // code, scenes and data as engine.js read them. What else it has, a
      // font say, nothing tells.
      for (const [path, text] of Object.entries(this.memoryFiles(await loadEngine()))) {
        if (path !== 'main.ys' && typeof text === 'string') files.set(path, new TextEncoder().encode(text));
      }
    }
    // A game package's fonts come as blob: URLs.
    await Promise.all([...(this.fileUrls ?? [])].filter(([path]) => coreReads(path)).map(async ([path, url]) => {
      files.set(path, new Uint8Array(await (await fetch(url)).arrayBuffer()));
    }));
    for (const [path, text] of Object.entries(mem)) if (typeof text === 'string') files.set(path, new TextEncoder().encode(text));
    this.coreFiles = files;
  }

  /** Load the game on the core with `text` as its main.ys. A game that is
   *  running keeps its state (hot reload: the core compiles what changed, as
   *  `gay run` does when a file changes) unless `keepState` is false. */
  async loadNow(text, { keepState = true } = {}) {
    this.sourceText = text;
    const t0 = performance.now();
    const m = await loadEngine();
    m.WebGame.setLocales(JSON.stringify(playerLocales()));
    const files = new m.WebFiles();
    for (const [path, bytes] of this.coreFiles) if (path !== 'main.ys') files.add(path, bytes);
    files.add('main.ys', new TextEncoder().encode(text));
    // What a config's `requires:` can name and this page lacks (physics is the core's own).
    m.WebGame.setMissing(JSON.stringify(await this.missingCapabilities(['gamepad', 'clipboard', 'audio'])));
    m.WebGame.setServers(JSON.stringify(serverOverrides(globalThis.location?.search)));
    this.notes = () => { for (const line of JSON.parse(m.WebGame.takeNotes())) this.log(line); };
    const reload = keepState && !!this.core && this.hasState;
    if (reload) {
      try {
        this.core.reload(files);
      } catch (e) {
        // A trap in the module (a panic) leaves the game unusable.
        this.notes();
        this.error = `reload: ${e?.message ?? e}`;
        return false;
      }
    } else {
      this.core?.free();
      this.core = null;
      this.hasState = false;
      try {
        // A host's scenes in place of the files' (host.js setOverrides).
        this.core = m.WebGame.open(files, this.seed ?? 1, JSON.stringify(this.saves()), this.sceneOverrides ? JSON.stringify(this.sceneOverrides) : undefined,
          this.pageEnv?.params ? JSON.stringify(this.pageEnv.params) : undefined, this.moreEnv());
      } catch (e) {
        this.notes();
        this.error = String(e?.message ?? e);
        this.loadFailed = true;
        this.render();
        return false;
      }
      this.core.setLive(!this.headless);
      if (!this.headless) this.core.setPage(pageFolder());
      if (this.timeLimit) this.core.setTimeLimit(this.timeLimit);
    }
    this.notes();
    this.stats.loadMs = performance.now() - t0;
    this.error = this.core.error() ?? null;
    this.loadFailed = this.core.loadFailed();
    this.reported = new Set();
    const cfg = JSON.parse(this.core.flatConfig());
    this.writtenConfig = JSON.parse(this.core.config());   // what a hosting game sees
    if (cfg && typeof cfg === 'object') {
      this.config = { ...this.config, ...cfg };
      if (this.desk && this.config['window-moves'] === true) this.desk.used = true;
      this.readOverrides(cfg);   // for assetUrl; the core said the warnings
      this.audio.buses(cfg.buses ?? null);
      this.configRate = this.config['tick-rate'];
    }
    this.shaders = JSON.parse(this.core.shaders()) ?? {};
    this.sentShaders = null;
    this.syncShaders();
    this.particles = JSON.parse(this.core.particles()) ?? {};
    this.particlesVersion++;
    this.renderer?.setFontFallbacks?.(JSON.stringify(fontList(this.config.fonts).fallbacks));
    this.renderer?.setScaling(String(this.config.scale ?? 'fit'));
    this.renderer?.setFilter?.(String(this.config.filter ?? 'nearest'));
    const hdr = this.renderer?.setHdr?.(this.config.hdr === true);
    if (hdr) this.log(`config: ${hdr}`);
    const see = this.renderer?.setTransparent?.(this.config.transparent === true);
    if (see) this.log(`config: ${see}`);
    if (this.headless) {
      // A hosted game: its host's renderer draws it.
    } else if (this.nativeRes) this.layout();
    else {
      this.canvas.width = this.logical().width;
      this.canvas.height = this.logical().height;
    }
    // The kept state drawn by the new view(), or a game that starts.
    if (reload) { this.tick = this.core.tick(); this.takeView(); }
    else if (!this.error) this.started();
    this.render();
    return !this.error;
  }

  /** The core ran init: take its view and what it asked the page for. */
  started() {
    this.starts++;
    this.hasState = true;
    this.tick = 0;
    this.fsEvents = {};
    this.watches.clear();
    this.sourceSet?.reset();
    this.notifier?.reset();
    this.videos?.reset();
    this.takeView();
    this.keepSaved();
    this.sendHttp();
    this.syncSecrets();
    this.fsRequests = JSON.parse(this.core.takeFs());
    this.picks = JSON.parse(this.core.takePicks());
    // A hosted game hosts none itself, as on engine.js.
    this.gameFx = this.headless ? [] : JSON.parse(this.core.initGames());
    // Init's meshes are there for the first frame; a hosted game's go to
    // its host's renderer, so a game opened paused shows them too.
    for (const fx of JSON.parse(this.core.takeInitMeshes())) {
      if (this.headless) hostMeshEffect(this, fx); else this.renderer?.meshEffect(JSON.stringify(fx));
    }
    this.followCore();
    this.audio.stopVoices();
    for (const fx of [...JSON.parse(this.core.initWake()), ...JSON.parse(this.core.initPage())]) this.carry(fx);
  }

  /** What the page's loop reads and the core decides: the tick rate (a
   *  `tick-rate` effect changes it inside the core) and whether a `load`
   *  waits for the next input, which a turn-based game updates for. */
  followCore() {
    const rate = this.core.tickRate();
    if (rate !== this.config['tick-rate']) this.config['tick-rate'] = this.rateOverride = rate;
    this.loadRequests = this.core.loadWaiting() ? ['core'] : [];
  }

  /** The view the core drew: packed for the page's renderer, or as a
   *  hosted game's draw commands for its host's viewport (host.js hostedView). */
  takeView() {
    this.viewLate = false;
    if (this.headless) this.view = JSON.parse(this.core.view());
    else this.viewBytes = this.core.viewPacked();
  }

  async startNow(seed = this.seed ?? 1) {
    if (!this.core) return;
    if (this.sceneOverrides) this.core.setOverrides(JSON.stringify(this.sceneOverrides));
    // Online, init sees env.net and no save slots, so every machine starts
    // the same; with a relay it sees env.lobby (engine.js initEnv).
    const n = this.net;
    this.core.setOnline(n ? JSON.stringify(netEnv(n.lock.me, n.lock.players, n.start)) : undefined,
      this.lobbyEnv ? JSON.stringify(this.lobbyEnv) : undefined, JSON.stringify(n || this.headless ? {} : this.saves()));
    if (this.far) this.core.keepInputs(!this.far.silent);
    this.core.restart(seed);
    this.error = this.core.error() ?? null;
    if (!this.error) this.started();
    this.render();
  }

  /** After the core changed the state outside an update: what the page shows of it. */
  changed() {
    this.notes();
    this.error = this.core.error() ?? null;
    this.tick = this.core.tick();
    this.takeView();
  }

  async getStatePaths(paths) {
    return this.core && this.hasState ? JSON.parse(this.core.statePaths(JSON.stringify(paths ?? null))) : null;
  }

  /** Replace the state (a host's `set-state`). */
  setState(state) {
    this.core.setState(JSON.stringify(state ?? null));
    this.changed();
  }

  /** The Console (a host's `eval`): `{value}` or `{error}`. */
  console(code, set) {
    const r = JSON.parse(this.core.console(String(code ?? ''), !!set));
    this.changed();
    return r;
  }

  /** The core's debugger (engine.js debugRequest's answer: `{state, value}`). */
  async debugRequest(req = {}) {
    if (!this.core) return { state: { on: false, paused: false, problem: 'the game is not loaded' } };
    const r = JSON.parse(this.core.debug(JSON.stringify(req)));
    // A step ran some of the game's code.
    this.changed();
    return r;
  }

  /** The core's profiler (engine.js profileRequest's answer). The frame
   *  times are the page's own (`stats.frames`), as on engine.js. */
  async profileRequest({ on, take, report, trace } = {}) {
    const frames = take && this.frameHistory() ? JSON.parse(this.stats.frames.report()) : undefined;
    if (on === true) this.frameHistory()?.clear();
    if (!this.core) return { problem: 'the game is not loaded', frames };
    const r = JSON.parse(this.core.profile(JSON.stringify({ on, take, report, trace }), this.stats.gpuMs ?? undefined, this.config.title ?? 'GAY Engine'));
    this.notes();
    if ('tracing' in r) this.profileTracing = r.tracing;
    if (on === false) this.profileTracing = false;
    if (!r.report) return { rows: r.rows, frames, memory: r.memory };
    const { functions, stacks, gpu, ...sums } = r.report;
    return { rows: r.rows, folded: r.folded, trace: r.trace, frames, memory: r.memory, report: { ...sums, frames, memory: r.memory, gpu, functions, stacks } };
  }

  /** Keep the state as `name` (a host's `keep`); why not, when it can't. */
  keepAs(name) {
    const err = this.core.keep(name) ?? null;
    if (!err) {
      this.keptVideos ??= new Map();
      this.keptVideos.get(name)?.free?.();
      this.keptVideos.set(name, this.videos?.snapshot() ?? null);
    }
    return err;
  }

  /** Env keys from the page besides env.params (JSON text): the studio's
   *  `edit`, the sketch's `sketch`. */
  moreEnv() {
    const { params: _, ...env } = { ...this.pageEnv, ...(this.edit ? { edit: this.edit } : {}) };
    return Object.keys(env).length ? JSON.stringify(env) : undefined;
  }

  /** Go back to the state kept as `name` (a host's `recall`); false when nothing is. */
  recallAs(name) {
    if (!this.core.recall(name)) return false;
    this.picks = [];
    const videos = this.keptVideos?.get(name);
    if (videos) this.videos?.restore(videos); else this.videos?.reset();
    this.changed();
    return true;
  }

  /** The slots the core wrote, into the page's storage (as engine.js `save`). */
  keepSaved() {
    for (const [slot, data] of JSON.parse(this.core.takeSaved())) this.keepSlot(slot, data);
  }

  /** Keep one slot (data null: forget it). */
  keepSlot(slot, data) {
    if (this.far) { this.far.save(slot, data); return; }
    const at = `${SAVE_PREFIX}${this.name}:${slot}`;
    try {
      if (data == null) localStorage.removeItem(at);
      else localStorage.setItem(at, JSON.stringify(data));
    } catch (e) {
      this.log(`save: ${e.message}`);
    }
  }

  /** Send the requests the core has ready, each with fetch (http.js `send`:
   *  the body's limits and the answer are the engine's), and hand the answer
   *  back. The core puts it in a later update's input.http, and drops it when
   *  the game started again meanwhile. */
  sendHttp() {
    const core = this.core;
    const reqs = JSON.parse(core.takeHttp());
    // What the core said meanwhile (a refused request among them), as the
    // desktop prints it to stderr.
    this.notes();
    if (!reqs.length) return;
    loadEngine().then((m) => {
      for (const [n, r] of reqs) {
        const failed = (e) => m.httpFailed(`${e?.message ?? e}`);
        const wanted = () => this.core === core;
        // An `"as" "pack"` answer is checked and kept by the page, as on
        // engine.js: an asset pack is mounted for the renderer (loadPack), a
        // game package kept for host-open-pack (game-packs.js), one kept
        // already answers with no download, and an update fetches what changed.
        const http = this.http;
        const delta = http.deltaGame && ((req, f, p, clock) => http.deltaGame(req, f, p, clock, wanted));
        const progress = ({ got, size }) => { if (wanted()) core.httpProgress(n, got, size ?? 0); };
        const sent = Promise.resolve(r.pack?.game ? http.keptGame?.(r.pack, wanted) : null).then((kept) => kept ??
          // The core has filled in the secrets a header names.
          send(m, r, http.fetchFn ?? globalThis.fetch.bind(globalThis), http.image, http.pack, progress, delta, wanted));
        sent.then((a) => JSON.stringify(a), failed).then((a) => {
          // A page that loaded the game again has freed this core.
          if (this.core === core) core.httpDone(n, a);
        });
      }
    });
  }

  /** The page's vault behind the core's secrets (secrets.js, as engine.js
   *  uses it): keep what the game set, and read them all the first time a
   *  request names one, which is when a passkey would ask the player. The
   *  requests that waited go out (or fail with why) once the vault answered. */
  syncSecrets() {
    const core = this.core;
    for (const [name, value, most, make] of JSON.parse(core.takeSecrets())) {
      const kept = make ? this.secrets().make(name, most) : this.secrets().set(name, value, most);
      kept.then((err) => { if (err) this.log(`[secret] ${err}`); });
    }
    if (!core.secretsWanted()) return;
    const opened = (all, locked) => {
      if (this.core !== core) return;
      core.secretsOpened(JSON.stringify(all), locked);
      this.sendHttp();
    };
    this.secrets().all().then((all) => opened(all), (e) => opened({}, `${e?.message ?? e}`));
  }

  async getState() {
    return this.core && this.hasState ? JSON.parse(this.core.state()) : null;
  }

  /** One update on the core: the input the page's events made goes in, the
   *  view comes back packed for the renderer, and the effects left for the
   *  page are carried out by engine.js's `effect`. `shown` false: no frame
   *  will show it, so its view waits (engine.js freshView). */
  async update(dt, sent, shown = true) {
    if (this.error || !this.hasState || this.core.debugPaused()) return;
    if (this.viewLate && this.viewWanted()) {
      await this.freshView();
      if (this.error) return;
    }
    feedCanvases(this);
    const t0 = performance.now();
    const input = sent ?? this.takeInput(dt);
    // What the game asked of its files last time, answered by the page's
    // folder (engine.js answerFs): the core passes input.fs on as it is.
    const core = this.core;
    await this.answerFs(input);
    if (this.core !== core || this.error) return;
    if (this.sceneEditPending) {
      // Scene files a linked editor changed (web/remote.js).
      input['scene-edit'] = this.sceneEditPending;
      this.sceneEditPending = null;
    }
    if (this.pageInbox?.length) { input['from-host'] = this.pageInbox; this.pageInbox = []; }
    if (this.cmds.length && !this.cmdSent) {
      input.cmd = this.cmds[0].c;
      this.cmdSent = true;
    }
    // The games it hosts (host.js): the effects waiting are carried out,
    // input.games says how each one is, and `places` is where the view shows them.
    const places = await this.hostBefore(input);
    if (this.core !== core || this.error) return;
    // What the game asked to pick in the view it last drew: the renderer's answer.
    this.answerPicks(input);
    this.answerSources(input);
    this.answerNotify(input);
    if (this.lobby) input.lobby = this.lastLobby = this.lobby.snapshot();
    this.videoTick(input, dt);
    if (!this.coreStep(input, t0, shown || 'scene-edit' in input)) return;
    // Its hosted games advance by this update's dt, on the input routed to them.
    await this.hostAfter(input, dt, places);
    this.timedTick(t0);
  }

  /** One update of a hosted game, on the input its host routed to it
   *  (host.js; `update` takes the page's input instead). */
  async hostedUpdate(input) {
    if (this.error || !this.hasState || this.core.debugPaused()) return;
    const t0 = performance.now();
    this.videoTick(input, input.dt);
    if (!this.coreStep(input, t0)) return;
    this.timedTick(t0);
  }

  /** engine.js's online loop runs a tick with `step('engine-tick', [input])`
   *  (lockstep: an update on every player's input) and draws the state that
   *  rollback's ticks left with `step('engine-redraw')`. */
  async step(fn, args, what) {
    if (fn === 'engine-tick') {
      this.core.setCatchingUp(this.catchingUp());
      this.coreStep(args[0], performance.now());
      // The loop counts the tick itself when it ran.
      if (!this.error) this.tick = this.core.tick() - 1;
    } else if (fn === 'engine-redraw') {
      const t0 = performance.now();
      this.core.render();
      this.stats.lastMs = performance.now() - t0;
      this.notes();
      this.error = this.core.error() ?? null;
      this.takeView();
    } else await super.step(fn, args, what);
  }

  /** Rollback: one tick without view (engine.js rollbackRun, which sorts
   *  the effects it answers by kind). The core has applied the ones that
   *  are part of a frame (physics, tick-rate, locale), except `video`, which
   *  is the page's. */
  coreAdvance(input) {
    this.core.setNow(performance.now());
    this.core.setCatchingUp(this.catchingUp());
    const fx = JSON.parse(this.core.advance(JSON.stringify(input)));
    const error = this.core.error();
    if (error) return { error: error.replace(/^update\(\): /, '') };
    this.followCore();
    this.syncSecrets();
    return { data: { fx } };
  }

  /** A rollback tick's `save` waits until the tick is
   *  settled (engine.js rollbackSettle), and then it is the core's to carry
   *  out, as the ones an update makes are. */
  effect(fx) {
    if (!this.net?.rollback || !this.core || !('save' in fx || '_save' in fx)) return super.effect(fx);
    for (const f of JSON.parse(this.core.commitSaves(JSON.stringify([fx])))) super.effect(f);
    this.keepSaved();
    this.sendHttp();
  }

  /** The core's update on `input`, and what it left for the page. False
   *  when the module trapped. `shown` false leaves the view for later. */
  coreStep(input, t0, shown = true) {
    this.core.setNow(performance.now());
    let fx;
    try {
      fx = JSON.parse(this.core.update(JSON.stringify(input), shown));
    } catch (e) {
      // A trap in the module (a panic) leaves the game unusable.
      this.error = `update(): ${e?.message ?? e}`;
      return false;
    }
    this.stats.lastMs = performance.now() - t0;
    // With the answers the core gave the game.
    if (this.far) this.far.input(JSON.parse(this.core.lastInput()));
    this.error = this.core.error() ?? null;
    // A window's size comes from its canvas in the view, which may be new this tick.
    if (!shown && !this.error && fx.some((f) => 'window' in f)) {
      this.core.render();
      this.error = this.core.error() ?? null;
      shown = true;
    }
    if (shown) this.takeView(); else this.viewLate = !this.error;
    this.tick = this.core.tick();
    // A linked editor or the studio changed a particle file while the game plays.
    if (input['scene-edit']) {
      this.particles = JSON.parse(this.core.particles()) ?? {};
      this.particlesVersion++;
    }
    this.followCore();
    this.keepSaved();
    this.sendHttp();
    this.syncSecrets();
    this.fsRequests.push(...JSON.parse(this.core.takeFs()));
    this.picks.push(...JSON.parse(this.core.takePicks()));
    for (const f of fx) this.carry(f);
    return true;
  }

  /** Carry out an effect the core left for the page, as engine.js `take`: a
   *  hosted game (headless) hosts none itself, and its to-host messages wait
   *  for its host (host.js reads `toHost`). */
  carry(f) {
    if (isSourceEffect(f)) this.sourceEffect(f);
    else if ('video' in f) this.videoEffect(f);
    else if (typeof f.notify === 'string') this.notifyEffect(f);
    else if ('game' in f) { if (!this.headless) this.gameFx.push(f); }
    else if ('to-host' in f) { if (this.headless) (this.toHost ??= []).push(f['to-host']); else this.onToHost?.(f['to-host']); }
    else if ('pack-forget' in f) { if (!this.headless) this.keptGames.forget(f['pack-forget']); }
    else if (!NOT_THE_PAGES.some((k) => k in f)) this.effect(f);
  }
}
