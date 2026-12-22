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
// host.js, as before: the hosting game runs on the core, and each hosted game
// is still an engine.js game of its own.
//
// Not on the core yet, so not in this mode: packs over http,
// online play, hot reload that keeps the state, and the dev tools that ask
// the YS runtime (debugger, profiler).
import { Game, fontList } from './engine.js';
import { send } from './http.js';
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
const NOT_THE_PAGES = ['physics', 'locale', 'pick', 'fs', 'load', 'http', 'source', 'video', 'notify', 'secret', 'game', 'pack-forget', 'to-host'];

export class CoreGame extends Game {
  /** The game's files the core reads, path -> bytes (game/files.json lists
   *  them: serve.py and `gay bundle --web` write it). */
  async init() {
    await super.init();
    // The core keeps the requests: the page's own queue (http.js Http) only
    // lends its picture keeper, and the run loop asks the core what waits.
    this.http.waiting = () => !!this.core && !this.error && this.core.httpWaiting();
    this.http.answer = () => {};
    /** @type {Map<string, Uint8Array>} */
    this.coreFiles = new Map();
    const r = await fetch(new URL('files.json', this.gameUrl), { cache: 'no-cache' });
    if (!r.ok) throw new Error(`files.json: HTTP ${r.status} (the game core needs the list of the game's files)`);
    const listed = (await r.json()).map(([path]) => path).filter(coreReads);
    await Promise.all(listed.map(async (path) => {
      const f = await fetch(new URL(path.split('/').map(encodeURIComponent).join('/'), this.gameUrl), { cache: 'no-cache' });
      if (!f.ok) throw new Error(`${path}: HTTP ${f.status}`);
      this.coreFiles.set(path, new Uint8Array(await f.arrayBuffer()));
    }));
  }

  /** Open the game on the core with `text` as its main.ys. The state is not
   *  kept over a reload yet: the game starts again. */
  async loadNow(text) {
    this.sourceText = text;
    const t0 = performance.now();
    const m = await loadEngine();
    m.WebGame.setLocales(JSON.stringify(typeof navigator === 'undefined' ? [] : [...(navigator.languages ?? [])]));
    const files = new m.WebFiles();
    for (const [path, bytes] of this.coreFiles) if (path !== 'main.ys') files.add(path, bytes);
    files.add('main.ys', new TextEncoder().encode(text));
    this.core?.free();
    this.core = null;
    this.hasState = false;
    this.notes = () => { for (const line of JSON.parse(m.WebGame.takeNotes())) this.log(line); };
    try {
      this.core = m.WebGame.open(files, this.seed ?? 1, JSON.stringify(this.saves()));
    } catch (e) {
      this.notes();
      this.error = String(e?.message ?? e);
      this.loadFailed = true;
      this.render();
      return false;
    }
    this.core.setLive(!this.headless);
    this.notes();
    this.stats.loadMs = performance.now() - t0;
    this.error = this.core.error() ?? null;
    this.loadFailed = !!this.error;
    this.reported = new Set();
    const cfg = JSON.parse(this.core.config());
    if (cfg && typeof cfg === 'object') {
      this.config = { ...this.config, ...cfg };
      this.hasConfig = true;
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
    if (this.nativeRes) this.layout();
    else {
      this.canvas.width = this.logical().width;
      this.canvas.height = this.logical().height;
    }
    if (!this.error) this.started();
    this.render();
    return !this.error;
  }

  /** The core ran init: take its view and what it asked the page for. */
  started() {
    this.hasState = true;
    this.tick = 0;
    this.viewBytes = this.core.viewPacked();
    this.keepSaved();
    this.sendHttp();
    this.syncSecrets();
    this.fsRequests = JSON.parse(this.core.takeFs());
    this.picks = JSON.parse(this.core.takePicks());
    // A hosted game hosts none itself, as on engine.js.
    this.gameFx = this.headless ? [] : JSON.parse(this.core.initGames());
    this.audio.stopVoices();
    for (const fx of JSON.parse(this.core.initWake())) this.schedule(fx);
  }

  async startNow(seed = this.seed ?? 1) {
    if (!this.core) return;
    this.core.restart(seed);
    this.error = this.core.error() ?? null;
    if (!this.error) this.started();
    this.render();
  }

  /** The slots the core wrote, into the page's storage (as engine.js `save`). */
  keepSaved() {
    for (const [slot, data] of JSON.parse(this.core.takeSaved())) {
      const at = `${SAVE_PREFIX}${this.name}:${slot}`;
      try {
        if (data == null) localStorage.removeItem(at);
        else localStorage.setItem(at, JSON.stringify(data));
      } catch (e) {
        this.log(`save: ${e.message}`);
      }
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
        // The core has filled in the secrets a header names.
        const sent = send(m, r, this.http.fetchFn ?? globalThis.fetch.bind(globalThis), this.http.image, null, null, null, () => this.core === core);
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
    for (const [name, value, most] of JSON.parse(core.takeSecrets())) {
      this.secrets().set(name, value, most).then((err) => { if (err) this.log(`[secret] ${err}`); });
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
   *  page are carried out by engine.js's `effect`. */
  async update(dt) {
    if (this.error || !this.hasState) return;
    feedCanvases(this);
    const t0 = performance.now();
    const input = this.takeInput(dt);
    // What the game asked of its files last time, answered by the page's
    // folder (engine.js answerFs): the core passes input.fs on as it is.
    const core = this.core;
    await this.answerFs(input);
    if (this.core !== core || this.error) return;
    if (this.pageInbox?.length) { input['from-host'] = this.pageInbox; this.pageInbox = []; }
    // The games it hosts (host.js): the effects waiting are carried out,
    // input.games says how each one is, and `places` is where the view shows them.
    const places = await this.hostBefore(input);
    if (this.core !== core || this.error) return;
    // What the game asked to pick in the view it last drew: the renderer's answer.
    this.answerPicks(input);
    this.core.setNow(performance.now());
    let fx;
    try {
      fx = JSON.parse(this.core.update(JSON.stringify(input)));
    } catch (e) {
      // A trap in the module (a panic) leaves the game unusable.
      this.error = `update(): ${e?.message ?? e}`;
      return;
    }
    this.stats.lastMs = performance.now() - t0;
    this.error = this.core.error() ?? null;
    this.viewBytes = this.core.viewPacked();
    this.tick = this.core.tick();
    this.keepSaved();
    this.sendHttp();
    this.syncSecrets();
    this.fsRequests.push(...JSON.parse(this.core.takeFs()));
    this.picks.push(...JSON.parse(this.core.takePicks()));
    for (const f of fx) {
      // As engine.js `take`: a hosted game (headless) hosts none itself, and
      // its to-host messages wait for its host (host.js reads `toHost`).
      if ('game' in f) { if (!this.headless) this.gameFx.push(f); }
      else if ('to-host' in f) { if (this.headless) (this.toHost ??= []).push(f['to-host']); else this.onToHost?.(f['to-host']); }
      else if (!NOT_THE_PAGES.some((k) => k in f)) this.effect(f);
    }
    // Its hosted games advance by this update's dt, on the input routed to them.
    await this.hostAfter(input, dt, places);
    this.timedTick(t0);
  }
}
