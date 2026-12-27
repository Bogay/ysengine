// @ts-check
// The "sound", "sound-make", "sound-stop", "music", "volume", "bus" and "listener" effects in the browser.
// The rules are the engine's own (crates/gay-formats/src/audio_rules.rs's Mixer, the one the
// desktop plays from, as AudioRules in the engine's wasm module): which
// voice an effect steers, what replaces what, fades, crossfades, levels,
// what waits for audio. This file only carries out what they decide with
// Web Audio: fetching and decoding assets/<name>.(wav|ogg|mp3), the nodes,
// the ramps and the buses (web/audio-bus.js). It tells the rules when a voice ends, when a file is
// missing and when a sound loaded while audio could not play.
//
// Browsers only start audio after a user gesture, so the AudioContext is
// created and resumed from unlock(), which the engine calls on key and mouse
// presses. Until then the rules drop one-shots and keep the music and the
// loops waiting.
//
// The engine's module is loaded on the first audio effect (on ysc it is
// already loaded, for the runtime); effects that come before it are kept
// in order.

import { loadEngine } from './wasm.js';
import { Buses } from './audio-bus.js';

let ctx = null; // one AudioContext for every game on the page
const MIN_RAMP = 0.01; // seconds: a live change this fast doesn't click

const running = () => ctx?.state === 'running';

/** The value at time x of a curve of [time, value] points: straight lines
 *  between them, held before the first and after the last. */
function valueAt(pts, x) {
  if (x <= pts[0][0]) return pts[0][1];
  for (let i = 1; i < pts.length; i++) {
    const [t0, v0] = pts[i - 1], [t1, v1] = pts[i];
    if (x <= t1) return t1 > t0 ? v0 + (v1 - v0) * (x - t0) / (t1 - t0) : v1;
  }
  return pts.at(-1)[1];
}

/** Where in `buf` a play or start command begins: its `from` seconds
 *  (crates/gay-formats/src/audio_rules.rs), round the loop for one that
 *  loops, else at most the end. One with `from` and no `at` that starts
 *  `late` seconds after it was asked for (its file was loading) starts that
 *  much further in, so it stays with what it follows (a video). */
export function startOffset(buf, c, late = 0) {
  // `late` is wall time: the sound has moved on by it times its pitch.
  const from = c.from > 0 ? c.from + (c.at == null && late > 0 ? late * (c.pitch || 1) : 0) : 0;
  if (!from || !(buf.duration > 0)) return 0;
  return c.loop ? from % buf.duration : Math.min(from, buf.duration);
}

/** Ramp a voice's gain to `to` over `secs` from time `at` on ctx's clock
 *  (at once when it is absent or past; never before the voice starts).
 *  The ramp may begin in the middle of an earlier one, or before one still
 *  to come (a steer with `at` from a later tick, a level change now), so
 *  the entry keeps what it has scheduled (`base`, the gain it starts with,
 *  and `ramps`) and writes the param's events from that time on again with
 *  the new ramp among them, as the desktop's voices carry out their queued
 *  changes in time order. Returns when the ramp ends. */
function gainTo(e, to, secs, at) {
  const now = ctx.currentTime;
  const t = Math.max(at ?? now, now, e.base[0]);
  const r = { t, to, end: t + Math.max(secs, MIN_RAMP) };
  const i = e.ramps.findIndex((o) => o.t > t);
  if (i < 0) e.ramps.push(r); else e.ramps.splice(i, 0, r);
  const p = e.gain.gain;
  p.cancelScheduledValues(t);
  if (e.base[0] >= t) p.setValueAtTime(e.base[1], e.base[0]);
  let pts = [e.base];
  for (const o of e.ramps) {
    const v = valueAt(pts, o.t);
    pts = pts.filter(([x]) => x < o.t);
    pts.push([o.t, v], [o.end, o.to]);
    if (o.t >= t) {
      p.linearRampToValueAtTime(v, o.t); // the curve so far, up to o.t
      p.linearRampToValueAtTime(o.to, o.end);
    }
  }
  // Forget what is over: the curve then starts from the last ramp begun.
  let k = -1;
  e.ramps.forEach((o, j) => { if (o.t <= now) k = j; });
  if (k >= 0) {
    const o = e.ramps[k];
    const from = o.end <= now ? now : o.t;
    e.base = [from, valueAt(pts, from)];
    e.ramps = e.ramps.slice(o.end <= now ? k + 1 : k);
  }
  return r.end;
}

export class GameAudio {
  constructor({ gameUrl, log, assetUrl }) {
    this.gameUrl = gameUrl;
    this.log = log;
    // assets/<file>, or a package's file for a pack:// name (web/engine.js assetUrl).
    this.assetUrl = assetUrl ?? ((file) => new URL(`assets/${file}`, gameUrl));
    this.rules = null;        // AudioRules, once the module is loaded
    this.module = null;       // the module itself (a bus's reverb impulse)
    this.queue = [];          // calls waiting for it
    this.loading = false;
    this.off = false;         // the module could not load
    this.muted = false;
    this.closed = false;
    this.wasRunning = false;  // what the rules were last told
    this.buffers = new Map(); // name -> Promise<AudioBuffer|null>
    this.made = new Map();    // name -> {rate, channels, samples}: sound-make's sounds
    this.musicKey = null;     // the key the music track plays under
    this.nodes = new Map();   // key -> { want: {gain, pitch, pan}, src?, gain?, panner? }
    this.recordings = new Map(); // fs request id -> {stop, dropped}: buses being recorded
    this.busGraph = new Buses(() => ctx, (...a) => this.module.reverbImpulse(...a)); // where sounds go: master, music, sound and the game's
  }

  /** Run fn(rules) and carry out the commands it returns, now or once the
   *  module has loaded. */
  with(fn) {
    if (this.rules) return this.call(fn);
    if (this.off || this.closed) return;
    this.queue.push(fn);
    if (this.loading) return;
    this.loading = true;
    loadEngine().then((m) => {
      if (this.closed) return;
      this.module = m;
      this.rules = new m.AudioRules();
      if (this.muted) this.apply(this.rules.setMuted(true));
      for (const f of this.queue.splice(0)) this.call(f);
    }, (e) => {
      this.off = true;
      this.queue = [];
      this.log(`[audio] off: ${e.message ?? e}`);
    });
  }

  call(fn) {
    const r = this.rules;
    if (running() !== this.wasRunning) {
      this.wasRunning = running();
      this.apply(r.setRunning(this.wasRunning));
    }
    this.apply(fn(r));
  }

  /** One effect; any that isn't about audio is ignored. `quiet`: catching
   *  up on past ticks (no one-shots). `muted`: a hosted game its host muted.
   *  `tick`: the nominal time (seconds) of the tick that made it, for a
   *  sound with `at` (undefined in a turn-based game). */
  effect(fx, quiet = false, muted = false, tick = undefined) {
    if (!('sound' in fx || 'sound-make' in fx || 'sound-stop' in fx || 'music' in fx || 'volume' in fx || 'bus' in fx || 'listener' in fx)) return;
    const text = JSON.stringify(fx);
    this.with((r) => r.effect(text, quiet, muted, tick, ctx?.currentTime));
  }

  /** config()'s `buses:` (null when it has none): build them, or change
   *  them after a hot reload. */
  buses(spec) {
    const text = JSON.stringify(spec ?? null);
    if (text === this.busSpec) return;
    this.busSpec = text;
    this.with((r) => r.buses(text));
  }

  /** Call from a user gesture (key or mouse press). */
  unlock() {
    if (this.closed) return;
    if (!ctx) {
      const AC = globalThis.AudioContext ?? globalThis.webkitAudioContext;
      if (!AC) return;
      try { ctx = new AC(); } catch { return; }
    }
    const sync = () => { if (this.rules) this.call(() => '[]'); };
    if (ctx.state === 'suspended') ctx.resume().then(sync, () => {});
    sync();
  }

  /** Mute or unmute (the REPL's :mute). */
  setMuted(muted) {
    this.muted = muted;
    if (this.rules) this.call((r) => r.setMuted(muted));
  }

  /** Stop every voice at once (the game restarts), and drop its recordings. */
  stopVoices() {
    this.dropRecordings();
    if (this.rules || this.queue.length) this.with((r) => r.stopVoices());
  }

  dropRecordings() {
    for (const r of this.recordings.values()) { r.dropped = true; r.stop?.(); }
    this.recordings.clear();
  }

  /** Record what `bus` plays as a WAV file (an fs write of its sound, web/fs.js
   *  `laterAnswer`), from now, up to `secs` seconds. Once it records, `ended` is a
   *  promise of `{wav, secs}`. Null, here or there, when the game restarted. */
  async record(id, bus, secs) {
    if (this.recordings.has(id)) throw new Error(`${JSON.stringify(id)} is still recording`);
    const own = { stop: null, dropped: false, stopped: false };
    this.recordings.set(id, own);
    try {
      const m = await loadEngine();
      if (!running() || this.muted) throw new Error('no sound here to record (the page plays none before the first click or key press, or it is muted)');
      if (!this.busGraph.defs.has(bus)) throw new Error(`${JSON.stringify(bus)} is no bus (use master, music, sound or one of config's buses)`);
      const { stop, ended } = await this.busGraph.record(bus, secs);
      own.stop = stop;
      if (own.stopped || own.dropped) stop();
      if (own.dropped) return null;
      return { ended: ended.then((samples) => {
        if (own.dropped) return null;
        this.recordings.delete(id);
        const head = m.wavHeader(ctx.sampleRate, 2, samples.length / 2);
        const wav = new Uint8Array(head.length + samples.byteLength);
        wav.set(head);
        wav.set(new Uint8Array(samples.buffer), head.length); // little-endian, as every browser's machine is
        return { wav, secs: samples.length / 2 / ctx.sampleRate };
      }) };
    } catch (e) {
      if (own.dropped) return null;
      this.recordings.delete(id);
      throw e;
    }
  }

  /** End a recording now, with what it has; false when there is none of that id. */
  stopRecording(id) {
    const own = this.recordings.get(id);
    if (!own) return false;
    own.stopped = true;
    own.stop?.();
    return true;
  }

  /** The game is going away: stop its music and voices for good. */
  close() {
    this.dropRecordings();
    if (this.rules) this.call((r) => r.close());
    this.busGraph.close();
    this.closed = true;
    this.queue = [];
  }

  /** Can a sound that has just loaded play? */
  audible() { return running() && this.rules.audible(); }

  /** The music for the next update's input.music: `{name, pos, playing}`
   *  (pos: seconds into the track, after its loop), or null without music.
   *  playing is false while the track waits for the first key or click, is
   *  still loading, or the page's audio is suspended. */
  music() {
    const name = this.rules?.track();
    if (!name) return null;
    const e = this.musicKey != null ? this.nodes.get(this.musicKey) : null;
    if (!e?.src || e.startedAt === undefined || e.name !== name) return { name, pos: 0, playing: false };
    let pos = Math.max(0, ctx.currentTime - e.startedAt);
    const len = e.src.buffer?.duration;
    if (len > 0) pos %= len;
    return { name, pos, playing: running() };
  }

  /** How loud the metered buses are, for the next update's input.audio:
   *  `{levels: {voice: {peak, rms}}}`, or null without any. */
  levels() {
    const levels = this.busGraph.levels();
    return levels && { levels };
  }

  /** Give an update's input what this machine's audio knows, where the input
   *  doesn't say already: input.music and input.audio. */
  fill(input) {
    const music = this.music(), audio = this.levels();
    if (music && !input.music) input.music = music;
    if (audio && !input.audio) input.audio = audio;
  }

  /** Carry out the rules' commands (JSON text). */
  apply(text) {
    for (const c of JSON.parse(text)) {
      if (c.op === 'note') this.log(c.text);
      else if (c.op === 'make') this.make(c);
      else if (c.op === 'play') this.play(c);
      else if (c.op === 'start') this.start(c);
      else if (c.op === 'set') this.set(c);
      else if (c.op === 'stop') this.stop(c);
      else if (c.op === 'buses') this.rebuilt(this.busGraph.define(c.buses));
      else if (c.op === 'bus') this.busGraph.steer(c);
    }
  }

  /** Buses made again (moved to another parent) start empty: the voices
   *  and music on them stop, and the rules hear they ended. */
  rebuilt(names) {
    for (const [, e] of this.nodes) {
      if (!names.has(e.bus) || !e.src) continue;
      try { e.src.stop(); } catch {}
    }
  }

  /** Keep a sound made from samples (sound-make) under its name: later
   *  plays of that name use it, in place of any file. */
  make(c) {
    this.made.set(c.name, c);
    this.buffers.delete(c.name);
    this.buffers.delete(`video:${c.name}`);
  }

  /** Fetch and decode a sound once; null when it is missing or can't be
   *  decoded. A made sound is copied into an AudioBuffer instead. */
  buffer(c) {
    // A video's sound tries the video's own track too, so it is kept apart
    // from a plain sound of the same name that found nothing.
    const video = String(c.id ?? '').startsWith('video:');
    const key = video ? `video:${c.name}` : c.name;
    let p = this.buffers.get(key);
    const made = this.made.get(c.name);
    if (!p && made) {
      const n = made.samples.length / made.channels;
      const buf = ctx.createBuffer(made.channels, n, made.rate);
      for (let ch = 0; ch < made.channels; ch++) {
        const data = buf.getChannelData(ch);
        for (let i = 0; i < n; i++) data[i] = made.samples[i * made.channels + ch];
      }
      p = Promise.resolve(buf);
      this.buffers.set(key, p);
    }
    if (!p) {
      p = (async () => {
        // A video's sound (the voice video:ID) is the file beside it, else
        // the video's own sound track (crates/gay-core/src/videos.rs).
        const files = video && !/\.webm$/.test(c.name) ? [...c.files, `${c.name}.webm`] : c.files;
        for (const file of files) {
          try {
            const url = this.assetUrl(file);
            if (!url) continue;
            const r = await fetch(url);
            if (!r.ok) continue;
            return await ctx.decodeAudioData(await r.arrayBuffer());
          } catch (e) {
            // A video with no sound track is no mistake.
            if (!(video && file.endsWith('.webm'))) this.log(`sound ${c.name}: ${e.message ?? e}`);
            return null;
          }
        }
        // A video's sound is optional: none is no mistake.
        if (!video) this.log(c.missing);
        return null;
      })();
      this.buffers.set(key, p);
    }
    return p;
  }

  /** The nodes for one sound: source, gain and (unless 0 for good) panner,
   *  into its bus. While it plays it counts on that bus (for ducking), from
   *  `when` on ctx's clock. */
  connect(buf, { gain, pitch, pan }, loop, panner, bus, when) {
    const src = ctx.createBufferSource();
    src.buffer = buf;
    src.loop = loop;
    src.playbackRate.value = pitch;
    const g = ctx.createGain();
    g.gain.value = gain;
    let node = src.connect(g);
    let p = null;
    if (panner && ctx.createStereoPanner) {
      p = ctx.createStereoPanner();
      p.pan.value = pan;
      node = node.connect(p);
    }
    node.connect(this.busGraph.input(bus));
    const done = this.busGraph.playing(bus, when);
    src.addEventListener?.('ended', done);
    return { src, gain: g, panner: p };
  }

  /** A one-shot. */
  async play(c) {
    const asked = ctx.currentTime;
    const buf = await this.buffer(c);
    if (!buf || !this.audible()) return;
    // `when` (a sound with `at`) is on ctx's clock; one in the past (the
    // file was still loading) starts at once.
    // `from`: that many seconds into it, and as far on as the file took to load.
    this.connect(buf, c, false, c.pan !== 0, c.bus, c.when).src.start(c.when ?? 0, startOffset(buf, c, ctx.currentTime - asked));
  }

  /** A voice or the music: the rules hear when it ends. */
  async start(c) {
    const asked = ctx.currentTime;
    const entry = { want: { gain: c.gain, pitch: c.pitch, pan: c.pan }, name: c.name, bus: c.bus };
    this.nodes.set(c.key, entry);
    if (c.music) this.musicKey = c.key;
    const buf = await this.buffer(c);
    if (this.nodes.get(c.key) !== entry) return; // stopped while loading
    if (!buf || !this.audible()) {
      this.nodes.delete(c.key);
      if (buf) this.rules.unstarted(c.key);
      else this.rules.ended(c.key);
      return;
    }
    // Steered while loading: the latest wishes count.
    // `when` (a voice with `at`) is on ctx's clock; once past, at once.
    const when = Math.max(c.when ?? 0, ctx.currentTime);
    const n = this.connect(buf, entry.want, c.loop, !c.music, c.bus, when);
    entry.base = [when, entry.want.gain];
    entry.ramps = [];
    if (c.fade > 0) {
      n.gain.gain.setValueAtTime(0, when);
      n.gain.gain.linearRampToValueAtTime(entry.want.gain, when + c.fade);
      entry.base = [when, 0];
      entry.ramps = [{ t: when, to: entry.want.gain, end: when + c.fade }];
    }
    n.src.onended = () => {
      if (this.nodes.get(c.key) !== entry) return;
      this.nodes.delete(c.key);
      this.rules.ended(c.key);
    };
    Object.assign(entry, n);
    n.src.start(when, startOffset(buf, c, when - asked));
    entry.startedAt = when;
  }

  /** Steer a voice or the music: at once, or at `when` (an effect with
   *  `at`, on ctx's clock), where the gain's ramp begins too. One still
   *  loading starts with the latest wishes. */
  set(c) {
    const e = this.nodes.get(c.key);
    if (!e) return;
    e.want = { gain: c.gain, pitch: c.pitch, pan: c.pan };
    if (!e.src) return;
    gainTo(e, c.gain, c.fade, c.when);
    const t = Math.max(c.when ?? 0, ctx.currentTime, e.base[0]);
    e.src.playbackRate.setValueAtTime(c.pitch, t);
    if (e.panner) e.panner.pan.setValueAtTime(c.pan, t);
  }

  /** Fade out over `fade` from now, or from `when`, then stop for good. */
  stop(c) {
    const e = this.nodes.get(c.key);
    this.nodes.delete(c.key);
    if (!e?.src) return;
    // Stopped before it starts (it waits for its `at`): it never plays.
    const at = Math.max(c.when ?? 0, ctx.currentTime);
    const end = at < e.base[0] ? at : gainTo(e, 0, c.fade, c.when);
    try { e.src.stop(end); } catch {}
  }
}
