// The "sound", "sound-make", "sound-stop", "music" and "volume" effects in the browser.
// The rules are the engine's own (src/audio_rules.rs's Mixer, the one the
// desktop plays from, as AudioRules in the engine's wasm module): which
// voice an effect steers, what replaces what, fades, crossfades, levels,
// what waits for audio. This file only carries out what they decide with
// Web Audio: fetching and decoding assets/<name>.(wav|ogg|mp3), the nodes
// and the ramps. It tells the rules when a voice ends, when a file is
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

let ctx = null; // one AudioContext for every game on the page
const MIN_RAMP = 0.01; // seconds: a live change this fast doesn't click

const running = () => ctx?.state === 'running';

/** Ramp an AudioParam from where it is now to value over secs. */
function ramp(param, value, secs) {
  const t = ctx.currentTime;
  param.cancelScheduledValues(t);
  param.setValueAtTime(param.value, t);
  param.linearRampToValueAtTime(value, t + Math.max(secs, MIN_RAMP));
}

export class GameAudio {
  constructor({ gameUrl, log, assetUrl }) {
    Object.assign(this, { gameUrl, log });
    // assets/<file>, or a package's file for a pack:// name (web/engine.js assetUrl).
    this.assetUrl = assetUrl ?? ((file) => new URL(`assets/${file}`, gameUrl));
    this.rules = null;        // AudioRules, once the module is loaded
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
    if (!('sound' in fx || 'sound-make' in fx || 'sound-stop' in fx || 'music' in fx || 'volume' in fx)) return;
    const text = JSON.stringify(fx);
    this.with((r) => r.effect(text, quiet, muted, tick, ctx?.currentTime));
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

  /** Stop every voice at once (the game restarts). */
  stopVoices() {
    if (this.rules || this.queue.length) this.with((r) => r.stopVoices());
  }

  /** The game is going away: stop its music and voices for good. */
  close() {
    if (this.rules) this.call((r) => r.close());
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

  /** Carry out the rules' commands (JSON text). */
  apply(text) {
    for (const c of JSON.parse(text)) {
      if (c.op === 'note') this.log(c.text);
      else if (c.op === 'make') this.make(c);
      else if (c.op === 'play') this.play(c);
      else if (c.op === 'start') this.start(c);
      else if (c.op === 'set') this.set(c);
      else if (c.op === 'stop') this.stop(c);
    }
  }

  /** Keep a sound made from samples (sound-make) under its name: later
   *  plays of that name use it, in place of any file. */
  make(c) {
    this.made.set(c.name, c);
    this.buffers.delete(c.name);
  }

  /** Fetch and decode a sound once; null when it is missing or can't be
   *  decoded. A made sound is copied into an AudioBuffer instead. */
  buffer(c) {
    let p = this.buffers.get(c.name);
    const made = !c.music && this.made.get(c.name);
    if (!p && made) {
      const n = made.samples.length / made.channels;
      const buf = ctx.createBuffer(made.channels, n, made.rate);
      for (let ch = 0; ch < made.channels; ch++) {
        const data = buf.getChannelData(ch);
        for (let i = 0; i < n; i++) data[i] = made.samples[i * made.channels + ch];
      }
      p = Promise.resolve(buf);
      this.buffers.set(c.name, p);
    }
    if (!p) {
      p = (async () => {
        for (const file of c.files) {
          try {
            const url = this.assetUrl(file);
            if (!url) continue;
            const r = await fetch(url);
            if (!r.ok) continue;
            return await ctx.decodeAudioData(await r.arrayBuffer());
          } catch (e) {
            this.log(`sound ${c.name}: ${e.message ?? e}`);
            return null;
          }
        }
        this.log(c.missing);
        return null;
      })();
      this.buffers.set(c.name, p);
    }
    return p;
  }

  /** The nodes for one sound: source, gain and (unless 0 for good) panner. */
  connect(buf, { gain, pitch, pan }, loop, panner) {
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
    node.connect(ctx.destination);
    return { src, gain: g, panner: p };
  }

  /** A one-shot. */
  async play(c) {
    const buf = await this.buffer(c);
    if (!buf || !this.audible()) return;
    // `when` (a sound with `at`) is on ctx's clock; one in the past (the
    // file was still loading) starts at once.
    this.connect(buf, c, false, c.pan !== 0).src.start(c.when ?? 0);
  }

  /** A voice or the music: the rules hear when it ends. */
  async start(c) {
    const entry = { want: { gain: c.gain, pitch: c.pitch, pan: c.pan }, name: c.name };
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
    const n = this.connect(buf, entry.want, c.loop, !c.music);
    // `when` (a voice with `at`) is on ctx's clock; once past, at once.
    const when = Math.max(c.when ?? 0, ctx.currentTime);
    if (c.fade > 0) {
      n.gain.gain.setValueAtTime(0, when);
      n.gain.gain.linearRampToValueAtTime(entry.want.gain, when + c.fade);
    }
    n.src.onended = () => {
      if (this.nodes.get(c.key) !== entry) return;
      this.nodes.delete(c.key);
      this.rules.ended(c.key);
    };
    Object.assign(entry, n);
    n.src.start(when);
    entry.startedAt = when;
  }

  set(c) {
    const e = this.nodes.get(c.key);
    if (!e) return;
    e.want = { gain: c.gain, pitch: c.pitch, pan: c.pan };
    if (!e.src) return;
    ramp(e.gain.gain, c.gain, c.fade);
    e.src.playbackRate.value = c.pitch;
    if (e.panner) e.panner.pan.value = c.pan;
  }

  stop(c) {
    const e = this.nodes.get(c.key);
    this.nodes.delete(c.key);
    if (!e?.src) return;
    ramp(e.gain.gain, 0, c.fade);
    try { e.src.stop(ctx.currentTime + Math.max(c.fade, MIN_RAMP)); } catch {}
  }
}
