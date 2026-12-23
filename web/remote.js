// Remote debugging in the browser (#906): play.html?remote=ws://PC:7781/?token=T#game
// links the game to an editor on another machine, as `gay run --remote` does on
// the desktop. crates/gay/src/remote/mod.rs has the protocol: the editor sends
// requests, one JSON object a message, and the game answers each with one
// reply, in order; it ticks, draws and takes input here.

import { mergeSceneEdit } from './engine.js';

/** How long to wait before dialling again (crates/gay/src/remote/link.rs AGAIN). */
const AGAIN_MS = 3000;
/** A link that brought nothing for this long has ended (wire.rs SILENT): the
 *  editor asks how the game is every 100 ms and pings every 2 s. */
const SILENT_MS = 8000;
/** The most updates one step request runs, and log lines kept between requests. */
const MAX_STEP = 600;
const MAX_LOGS = 1000;

/** How wide a `shot` is when the request doesn't say, and the widest it gives. */
const SHOT_WIDTH = 640;
const MAX_SHOT_WIDTH = 3840;

/** An input with nothing just pressed, released or typed: its keys and mouse
 *  buttons stay down (crates/gay-render/src/host_input.rs without_edges). */
function held(input) {
  const out = structuredClone(input);
  for (const k of ['pressed', 'released', 'repeated']) if (k in out) out[k] = {};
  if ('text' in out) out.text = '';
  if (out.mouse && typeof out.mouse === 'object') {
    for (const k of ['pressed', 'released']) if (k in out.mouse) out.mouse[k] = false;
    for (const k of ['wheel', 'wheel-x', 'clicks', 'dx', 'dy']) if (k in out.mouse) out.mouse[k] = 0;
  }
  return out;
}

/** The inputs a `step` request sends: a list, null when it sends none, or
 *  what is wrong with them. `"inputs"` is one input an update (a recording's
 *  lines; `dt` is the tick's when left out); `"input"` is the first of `n`
 *  updates', and the rest hold its keys and mouse down. */
export function sentInputs(req, n, dt) {
  const isMap = (v) => !!v && typeof v === 'object' && !Array.isArray(v);
  if (req.inputs != null) {
    if (!Array.isArray(req.inputs)) return `step: "inputs" is a list of inputs, not ${JSON.stringify(req.inputs)}`;
    if (req.inputs.length > MAX_STEP) return `step: ${req.inputs.length} inputs, and one request runs ${MAX_STEP} updates at most`;
    const bad = req.inputs.find((i) => !isMap(i));
    if (bad !== undefined) return `step: an input is a map, not ${JSON.stringify(bad)}`;
    return req.inputs.map((i) => ({ dt, ...i }));
  }
  if (req.input == null) return null;
  if (!isMap(req.input)) return `step: "input" is a map, not ${JSON.stringify(req.input)}`;
  return Array.from({ length: n }, (_, i) => ({ ...(i ? held(req.input) : req.input), dt }));
}

export class RemoteLink {
  /** `game`: the page's Game (web/engine.js); `say(text)` shows how the link is. */
  constructor(game, url, { say = () => {}, WebSocketImpl = globalThis.WebSocket } = {}) {
    if (!/^ws:\/\/[^/?#]+/.test(url)) throw new Error(`?remote wants the address the editor shows (ws://PC:PORT/?token=...), not ${url}`);
    this.game = game;
    this.url = url;
    this.shown = url.slice(5).split(/[/?#]/)[0];
    this.say = say;
    this.WS = WebSocketImpl;
    this.ws = null;
    this.held = false;
    this.logs = [];
    this.queue = Promise.resolve();
    this.heard = 0;
    // The game's log effects, for the editor while linked.
    game.onLogEffect = (text) => {
      if (!this.ws) return;
      this.logs.push({ tick: game.tick, text });
      if (this.logs.length > MAX_LOGS) this.logs.splice(0, this.logs.length - MAX_LOGS);
    };
  }

  /** Dial, and again every AGAIN_MS while it can't or after the link ends. */
  start() {
    let ws;
    try {
      ws = new this.WS(this.url);
    } catch (e) {
      this.say(`remote: can't link to ${this.shown}: ${e.message}`);
      this.again = setTimeout(() => this.start(), AGAIN_MS);
      return;
    }
    let linked = false;
    ws.onopen = () => {
      linked = true;
      this.ws = ws;
      this.heard = Date.now();
      this.say(`linked to the editor at ${this.shown}`);
      this.watch = setInterval(() => { if (Date.now() - this.heard > SILENT_MS) ws.close(); }, 1000);
    };
    ws.onmessage = (m) => {
      this.heard = Date.now();
      let req;
      try {
        req = JSON.parse(String(m.data));
      } catch (e) {
        this.send(ws, { problem: `bad request: ${e.message}` });
        return;
      }
      // One at a time, in order, so each reply follows its request.
      this.queue = this.queue.then(() => this.handle(ws, req)).catch((e) => this.send(ws, { problem: String(e?.message ?? e) }));
    };
    ws.onclose = () => {
      clearInterval(this.watch);
      if (this.ws === ws) this.unlinked();
      this.say(linked ? `the link to ${this.shown} ended; dialling again` : `can't link to ${this.shown}; trying again every ${AGAIN_MS / 1000} s`);
      this.again = setTimeout(() => this.start(), AGAIN_MS);
    };
  }

  /** The link ended: nobody holds the game now. */
  unlinked() {
    this.ws = null;
    this.logs = [];
    if (this.held) this.game.paused = false;
    this.held = false;
  }

  send(ws, reply) {
    // A reply for a link that ended goes nowhere.
    if (ws === this.ws && ws.readyState === 1) ws.send(JSON.stringify(reply));
  }

  async handle(ws, req) {
    const extra = await this.answer(req);
    if (extra) this.send(ws, await this.reply(extra));
  }

  /** Answer one request: the reply's own fields, or null for none (close). */
  async answer(req) {
    const g = this.game;
    const out = {};
    switch (req.op) {
      case 'poll': break;
      case 'pause': this.held = true; g.paused = true; break;
      case 'play': this.held = false; g.paused = false; break;
      case 'close': if (this.held) g.paused = false; this.held = false; return null;
      case 'step': {
        this.held = true;
        g.paused = true;
        const n = Math.min(MAX_STEP, Math.max(0, Math.trunc(req.ticks ?? 1)));
        const rate = g.config?.['tick-rate'] ?? 60;
        const dt = rate ? 1 / rate : 0;
        // Sent inputs take the place of the page's own (crates/gay/src/remote/serve.rs
        // sent_inputs): one an update, or one for the first update, held after it.
        const sent = sentInputs(req, n, dt);
        if (typeof sent === 'string') { out.problem = sent; break; }
        if (sent) {
          for (const input of sent) {
            if (g.error) break;
            await g.exclusive(() => g.update(input.dt, input));
          }
          // What was pressed on the page meanwhile is not part of these updates.
          g.takeInput?.(0);
        } else for (let i = 0; i < n && !g.error; i++) await g.exclusive(() => g.update(dt));
        g.render?.();
        break;
      }
      // A test starts every run from the same seed, as a recording's first line names it.
      case 'restart':
        if (g.net || g.lobbyEnv) { out.problem = 'restart: not in an online game'; break; }
        await g.start(Number.isFinite(req.seed) ? req.seed : undefined);
        break;
      case 'scene-edit': g.sceneEditPending = mergeSceneEdit(g.sceneEditPending, req.edit ?? null); break;
      case 'files': {
        const problem = await this.files(req.files ?? {});
        if (problem) out.problem = problem;
        break;
      }
      case 'shot': {
        const shot = await this.shot(Math.min(MAX_SHOT_WIDTH, Math.max(16, Math.trunc(Number(req.width) || SHOT_WIDTH))));
        if (typeof shot === 'string') out.problem = shot;
        else out.shot = shot;
        break;
      }
      case 'state':
        out.state = await (req.paths && typeof req.paths === 'object' ? g.getStatePaths(req.paths) : g.getState());
        break;
      case 'set-state':
        // A game on the core (web/core-game.js) has its state there.
        await g.exclusive(() => (g.core ? g.setState(req.state ?? null) : g.step('engine-set-state', [req.state ?? null], 'view')));
        break;
      case 'eval': {
        // The Console (crates/gay/src/host/ops.rs): YS with S bound to the state.
        const n = req.n ?? null;
        if (g.core) {
          out.eval = { n, ...await g.exclusive(() => g.console(String(req.code ?? ''), !!req.set)) };
          break;
        }
        const bind = g.hasState ? 'S =: engine-get-state()\n' : '';
        const code = req.set ? `=>: engine-set-state(${req.code})` : String(req.code ?? '');
        const r = await g.ys.eval(`!ys-0\n${bind}${code}\n`);
        if (r.error) out.eval = { n, error: r.error };
        else if (req.set) { g.take(r, 'view'); out.eval = { n, value: null }; }
        else out.eval = { n, value: r.data ?? null };
        break;
      }
      case 'debug': {
        const { op: _op, ...rest } = req;
        const r = await g.debugRequest(rest);
        if (r.state?.problem) out.problem = r.state.problem;
        if (r.value) out['debug-value'] = r.value;
        break;
      }
      case 'profile': {
        const { op: _op, ...rest } = req;
        const r = await g.profileRequest(rest);
        if (r.problem) out.problem = r.problem;
        if (r.rows) out.profile = r.rows;
        if (r.frames && rest.take) out.frames = r.frames;
        if (r.memory) out.memory = r.memory;
        if (r.report) out['profile-report'] = r.report;
        break;
      }
      default:
        out.problem = `a remote game does not answer ${JSON.stringify(req.op ?? '')}`;
    }
    return out;
  }

  /** The editor's changed text files (all it sent, crates/gay/src/remote/sync.rs):
   *  laid over the game's files, and reloaded by kind (web/project.js fileKind):
   *  new code keeps the state, scene files go as a scene edit, data
   *  starts the game again. Answers a problem, or nothing. */
  async files(all) {
    const g = this.game;
    const manifest = Object.keys(all).find((p) => /^plugins\/[^/]+\/plugin\.yaml$/.test(p));
    if (manifest) return `files: ${manifest} isn't taken over a link (a plugin's manifest can name a program to run)`;
    const before = g.overlay ?? {};
    const changed = Object.keys(all).filter((p) => before[p] !== all[p]);
    g.overlay = { ...before, ...all };
    const kind = (p) => (/\.ys$/.test(p) ? 'code' : /^data\//.test(p) ? 'data'
      : /^(scenes|prefabs|animations|tilesets|particles|vfx)\/|^input\.ya?ml$/.test(p) ? 'scene' : 'other');
    const kinds = new Set(changed.map(kind));
    if (kinds.has('data')) {
      await g.exclusive(async () => { await g.loadData(); await g.loadScenes(); g.joinDataYaml(); });
      await g.start();
      return g.error ?? null;
    }
    let problem = null;
    if (kinds.has('scene')) {
      try { await g.filesEdited(); } catch (e) { problem = e.message; }
    }
    if (kinds.has('code')) {
      await g.loadSources();
      const main = g.overlay['main.ys'] ?? await (await fetch(new URL('main.ys', g.gameUrl), { cache: 'no-cache' })).text();
      if (!await g.load(main)) problem = g.error;
    }
    return problem;
  }

  /** The game's picture now, as crates/gay/src/app/remote.rs sends it:
   *  {png (base64), size (the game's), tick}, at most `width` pixels wide and
   *  never bigger than the page draws; or a problem. */
  async shot(width = SHOT_WIDTH) {
    const g = this.game;
    const r = g.renderer;
    if (!r?.capture || typeof OffscreenCanvas === 'undefined') return 'shot: this page can\'t read its picture back';
    r.capture();
    g.render();
    const px = await r.takePixels();
    if (!px) return 'shot: nothing was drawn';
    const full = new OffscreenCanvas(px.width, px.height);
    full.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(px.data), px.width, px.height), 0, 0);
    const k = Math.min(1, width / px.width);
    const out = new OffscreenCanvas(Math.max(1, Math.round(px.width * k)), Math.max(1, Math.round(px.height * k)));
    out.getContext('2d').drawImage(full, 0, 0, out.width, out.height);
    const bytes = new Uint8Array(await (await out.convertToBlob({ type: 'image/png' })).arrayBuffer());
    let bin = '';
    for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
    return { png: btoa(bin), size: [g.config?.width ?? px.width, g.config?.height ?? px.height], tick: g.tick };
  }

  /** A reply: `extra` and the game as it is (crates/gay/src/remote/serve.rs). */
  async reply(extra) {
    const g = this.game;
    const r = { ...extra };
    if (this.logs.length) { r.logs = this.logs; this.logs = []; }
    const debugPaused = !!g.ys?.debugPaused?.();
    Object.assign(r, {
      tick: g.tick, rate: g.config?.['tick-rate'] ?? 60, config: g.config ?? {}, title: g.config?.title ?? '',
      playing: !g.paused && !debugPaused,
    });
    if (g.error) r.error = g.error;
    const d = g.ys?.debugState ? (await g.ys.debugState()).data : null;
    if (d?.on) r.debug = d;
    return r;
  }
}
