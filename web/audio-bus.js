// @ts-check
// The audio buses in the browser (#910): what crates/gay-formats/src/audio_buses.rs
// decides (the `buses` and `bus` commands), built from Web Audio nodes.
// The desktop plays the same buses with rodio (crates/gay-desktop/src/audio_bus.rs)
// and the same maths (crates/gay-dsp): a BiquadFilterNode is the same filter
// as its state-variable filter, a DelayNode with a gain fed back into it the
// same echo, a DynamicsCompressorNode the same curve and makeup gain, and a
// ConvolverNode of the reverb's impulse (made by that same code, in the wasm
// module) the same reverb.
//
// A bus is a chain, input to output:
//   in -> highpass -> lowpass -> (dry or compressor) -> (dry + delay -> wet)
//      -> (dry + reverb) -> volume -> level -> duck -> parent's in
// with master's going to ctx.destination. `volume` is the game's gain for the
// bus and `level` the player's (the volume effect), two nodes so that a change
// to one never undoes a change to the other still to come. Every bus has every
// node: an effect that is off sits where it does nothing (the highpass at 0 Hz,
// the lowpass at the Nyquist frequency, the echo's wet at 0), so turning one on
// or off is a ramp (from or to the desktop's 10 Hz and 0.45 of the sample rate,
// where its filters stop) and nothing is reconnected.
//
// A bus with sends also goes, from its duck through a gain for each, into the
// buses it names, which are made with it. A metered bus also goes, from its
// duck, into an AnalyserNode for each of its two channels, which `levels` reads,
// and one being recorded into an AudioWorkletNode (web/audio-tap.js).
//
// Two differences, both small: the compressor looks 6 ms ahead, so a bus with
// one is that much later than on the desktop, and a reverb whose room or
// damping changes crossfades to a new, empty convolver over the fade (its
// tail starts again), where the desktop moves its one reverb there.
//
// The nodes are made when a sound first needs the bus (there is no
// AudioContext before the first key press); until then a bus is its settings.

const MIN_RAMP = 0.01; // seconds: a change this fast doesn't click
const HIGHPASS_OFF = 10; // where the desktop's highpass stops; 0 does nothing here
const TOP = 0.45; // of the sample rate: the highest cutoff, where the lowpass stops
const MAX_DELAY = 2; // crates/gay-formats/src/audio_buses.rs MAX_DELAY
const Q = (q) => 20 * Math.log10(q); // a biquad's lowpass/highpass Q is in dB
const QUIET = 3e-5; // -90 dB: where a reverb's impulse is cut off
const METER_SIZE = 4096; // samples a meter keeps: 85 ms at 48 kHz, more than an update at 12 a second
const ROOMS = 8; // impulses kept, for rooms set again

/** Where `param` is at time `t`, by the ramp this file last gave it. */
function valueAt(param, t) {
  const r = param.ramp;
  if (!r || t >= r.t1) return r ? r.v1 : param.value;
  if (t <= r.t0) return r.v0;
  const k = (t - r.t0) / (r.t1 - r.t0);
  return r.exp ? r.v0 * Math.pow(r.v1 / r.v0, k) : r.v0 + (r.v1 - r.v0) * k;
}

/** Ramp `param` to `to` over `secs` from time `t` (on the context's clock),
 *  from wherever it is then; `exp` for a frequency (heard by ratio). */
function rampTo(param, to, t, secs, exp) {
  const from = valueAt(param, t);
  const under = param.ramp && param.ramp.t0 < t && t < param.ramp.t1;
  if (under && param.cancelAndHoldAtTime) param.cancelAndHoldAtTime(t);
  else if (under) {
    // No hold (Firefox): cut the ramp under way at t on the line it was on.
    param.cancelScheduledValues(t);
    if (param.ramp.exp && from > 0) param.exponentialRampToValueAtTime(from, t);
    else param.linearRampToValueAtTime(from, t);
  } else {
    // Nothing under way: the ramp starts from an event at t. With no event
    // before it, a ramp starts from when it was asked for (or 0), not t.
    param.cancelScheduledValues(t);
    param.setValueAtTime(from, t);
  }
  const end = t + Math.max(secs, MIN_RAMP);
  const geo = exp && to > 0 && from > 0;
  if (geo) param.exponentialRampToValueAtTime(to, end);
  else param.linearRampToValueAtTime(to, end);
  param.ramp = { t0: t, v0: from, t1: end, v1: to, exp: geo };
  return end;
}

/** Set `param` to `to` from `t` on, with no ramp. */
function setAt(param, to, t) {
  param.cancelScheduledValues(t);
  param.setValueAtTime(to, t);
  param.ramp = { t0: t, v0: to, t1: t, v1: to, exp: false };
}

export class Buses {
  constructor(context, impulse) {
    this.context = context;   // () => the AudioContext, once there is one
    this.impulse = impulse;   // (room, damp, rate, channel) => Float32Array: a reverb's wet sound
    this.defs = new Map();    // name -> {name, parent, volume, level, effects, duck, sends, meter}
    this.nodes = new Map();   // name -> the bus's nodes, once made
    this.active = new Map();  // name -> sounds playing on it or under it
    this.heard = new Map();   // metered bus -> its level when last read
    this.heardAt = 0;         // when that was, on the context's clock
    this.samples = null;      // what a meter's samples are read into
    this.rooms = new Map();   // "rate room damp" -> the reverb's impulse as an AudioBuffer
    for (const name of ['master', 'music', 'sound']) {
      this.defs.set(name, { name, parent: name === 'master' ? null : 'master', volume: 1, level: 1, effects: {}, duck: null, sends: {} });
    }
  }

  /** The buses, parents first. A bus moved to another parent (or under
   *  one that moved) is made again there, empty, as on the desktop: the
   *  names of those are returned, so the voices on them can be stopped. The
   *  rest ramp to their new settings. Ducking follows what plays. */
  define(list) {
    const rebuilt = new Set();
    for (const d of list) {
      const old = this.defs.get(d.name);
      this.defs.set(d.name, { ...d, effects: { ...d.effects }, sends: { ...d.sends } });
      const n = this.nodes.get(d.name);
      if (!n) continue;
      if (old?.parent !== d.parent || rebuilt.has(d.parent)) {
        n.duck.disconnect();
        for (const s of n.sends.values()) s.gain.disconnect();
        for (const stop of n.taps) stop();
        for (const g of n.gone) this.unhook(n, g);
        if (n.room) this.unhook(n, n.room);
        this.nodes.delete(d.name);
        rebuilt.add(d.name);
        continue;
      }
      this.apply(n, this.defs.get(d.name), this.context().currentTime, 0, false, true);
    }
    const now = this.context()?.currentTime ?? 0;
    // A bus config dropped plays on, but sends nowhere and has no meter.
    const listed = new Set(list.map((d) => d.name));
    for (const d of this.defs.values()) {
      if (listed.has(d.name)) continue;
      d.sends = {};
      d.meter = false;
    }
    for (const [name, n] of [...this.nodes]) {
      this.route(n, this.defs.get(name).sends, now);
      this.meter(n, this.defs.get(name).meter);
    }
    for (const d of this.defs.values()) {
      const n = this.nodes.get(d.name);
      if (!n) continue;
      const on = d.duck && (this.active.get(d.duck.by) ?? 0) > 0;
      const to = on ? d.duck.to : 1;
      const heading = n.duck.gain.ramp?.v1 ?? n.duck.gain.value;
      if (heading !== to) rampTo(n.duck.gain, to, now, on ? d.duck.attack : (d.duck?.release ?? 0), false);
    }
    return rebuilt;
  }

  /** Send node `n` to the buses in `sends` and no others: drop the sends it
   *  has to any other, or to one that was made again, and ramp the rest. */
  route(n, sends, t) {
    for (const [to, s] of n.sends) {
      if (to in sends && this.nodes.get(to) === s.into) continue;
      n.duck.disconnect(s.gain);
      s.gain.disconnect();
      n.sends.delete(to);
    }
    this.sendAt(n, sends, (param, v) => rampTo(param, v, t, 0, false));
  }

  /** Head the sends of `n` for their new amounts; a new one starts from none.
   *  The rules let no send make a loop, so making the bus it goes to ends. */
  sendAt(n, sends, to) {
    for (const [name, amount] of Object.entries(sends)) {
      let s = n.sends.get(name);
      if (!s) {
        const into = this.make(name);
        const gain = this.context().createGain();
        gain.gain.value = 0;
        n.duck.connect(gain).connect(into.input);
        n.sends.set(name, s = { gain, into });
      }
      to(s.gain.gain, amount);
    }
  }

  /** Put a meter on node `n`, or take it off: always two channels, as the
   *  desktop plays, so a mono sound reads the same as there. */
  meter(n, on) {
    if (!!on === !!n.meter) return;
    if (!on) {
      n.duck.disconnect(n.meter.stereo);
      n.meter = null;
      return;
    }
    const ctx = this.context();
    const stereo = ctx.createGain();
    stereo.channelCount = 2;
    stereo.channelCountMode = 'explicit';
    const split = ctx.createChannelSplitter(2);
    n.duck.connect(stereo).connect(split);
    const sides = [0, 1].map((c) => {
      const a = ctx.createAnalyser();
      a.fftSize = METER_SIZE;
      split.connect(a, c);
      return a;
    });
    n.meter = { stereo, sides };
  }

  /** How loud the metered buses came out since the last call, for the next
   *  update's input.audio: `{name: {peak, rms}}`, or null without any. Two
   *  calls at the same time on the audio clock read the same. */
  levels() {
    const names = [...this.defs.values()].filter((d) => d.meter).map((d) => d.name);
    if (!names.length) return null;
    const ctx = this.context();
    const now = ctx?.currentTime ?? 0;
    if (now === this.heardAt) return Object.fromEntries(names.map((n) => [n, this.heard.get(n) ?? { peak: 0, rms: 0 }]));
    const count = Math.max(1, Math.min(METER_SIZE, Math.round((now - this.heardAt) * ctx.sampleRate)));
    this.heardAt = now;
    this.samples ??= new Float32Array(METER_SIZE);
    const round = (x) => Math.round(x * 1e4) / 1e4;
    this.heard = new Map(names.map((name) => {
      let peak = 0, sum = 0;
      for (const side of this.nodes.get(name)?.meter?.sides ?? []) {
        side.getFloatTimeDomainData(this.samples); // the newest last
        for (let i = METER_SIZE - count; i < METER_SIZE; i++) {
          const x = Math.abs(this.samples[i]);
          if (x > peak) peak = x;
          sum += x * x;
        }
      }
      return [name, { peak: round(peak), rms: round(Math.sqrt(sum / (2 * count))) }];
    }));
    return Object.fromEntries(this.heard);
  }

  /** Load the recorder into `ctx`, once. One that failed is asked for again next
   *  time, by another address: the browser keeps a worklet's failure by its URL. */
  loadTap(ctx) {
    const url = new URL('./audio-tap.js', import.meta.url);
    if (ctx.gayTapFailed) url.search = `retry=${ctx.gayTapFailed}`;
    return ctx.gayTap ??= ctx.audioWorklet.addModule(url).catch((e) => {
      ctx.gayTap = null;
      ctx.gayTapFailed = (ctx.gayTapFailed ?? 0) + 1;
      throw e;
    });
  }

  /** Record what bus `name` plays, from now, up to `secs` seconds: `ended` is
   *  a promise of its samples as 16-bit left and right, in turn. It ends
   *  early at `stop()`, and when the bus is made again elsewhere. */
  async record(name, secs) {
    const ctx = this.context();
    if (!ctx.audioWorklet) throw new Error('this page can\'t record sound (no AudioWorklet: it needs https)');
    await this.loadTap(ctx);
    const n = this.make(name);
    const tap = new AudioWorkletNode(ctx, 'gay-tap', {
      outputChannelCount: [1], channelCount: 2, channelCountMode: 'explicit',
      processorOptions: { frames: Math.round(secs * ctx.sampleRate) },
    });
    const parts = [];
    const stop = () => tap.port.postMessage('stop');
    const ended = new Promise((resolve) => {
      tap.port.onmessage = ({ data }) => {
        if (data) { parts.push(data); return; }
        n.taps.delete(stop);
        try { n.duck.disconnect(tap); } catch { /* the bus was made again */ }
        tap.disconnect();
        const all = new Int16Array(parts.reduce((sum, p) => sum + p.length, 0));
        let at = 0;
        for (const p of parts) { all.set(p, at); at += p.length; }
        resolve(all);
      };
    });
    n.taps.add(stop);
    n.duck.connect(tap).connect(ctx.destination); // its output is silent: it runs only while it leads somewhere
    return { stop, ended };
  }

  /** A `bus` command: ramp what it names (volume, level, effects, sends) over
   *  `fade`, from `when` on the context's clock (now when absent or past). */
  steer(c) {
    const d = this.defs.get(c.name);
    if (!d) return;
    const change = { effects: c.effects ?? {}, sends: c.sends ?? {} };
    if (c.volume != null) d.volume = change.volume = c.volume;
    if (c.level != null) d.level = change.level = c.level;
    Object.assign(d.effects, change.effects);
    Object.assign(d.sends, change.sends);
    const n = this.nodes.get(c.name);
    if (!n) return;
    const ctx = this.context();
    this.apply(n, change, Math.max(c.when ?? 0, ctx.currentTime), c.fade, false, false);
  }

  /** The node a sound on `name` connects to (an unknown bus is `sound`),
   *  made with the buses above it if need be. */
  input(name) {
    if (!this.defs.has(name)) name = this.defs.has('sound') ? 'sound' : 'master';
    this.sweep();
    return this.make(name).input;
  }

  /** Reverbs faded out by now leave the graph. */
  sweep() {
    const now = this.context().currentTime;
    for (const n of this.nodes.values()) {
      n.gone = n.gone.filter((g) => g.end > now || (this.unhook(n, g), false));
    }
  }

  unhook(n, g) {
    n.delayOut.disconnect(g.convolver);
    g.convolver.disconnect();
    g.wet.disconnect();
  }

  /** A reverb's impulse, both channels, cut off once it is 90 dB down. */
  impulseOf(room, damp) {
    const key = `${this.context().sampleRate} ${room} ${damp}`; // a convolver takes only its context's rate
    let buf = this.rooms.get(key);
    if (buf) {
      this.rooms.delete(key); // to the back: used last
      this.rooms.set(key, buf);
      return buf;
    }
    const ctx = this.context(), rate = ctx.sampleRate;
    const chans = [this.impulse(room, damp, rate, 0), this.impulse(room, damp, rate, 1)];
    let len = 1;
    for (const c of chans) for (let i = c.length - 1; i >= len; i--) if (Math.abs(c[i]) > QUIET) { len = i + 1; break; }
    buf = ctx.createBuffer(2, len, rate);
    chans.forEach((c, i) => buf.copyToChannel(c.subarray(0, len), i));
    this.rooms.set(key, buf);
    if (this.rooms.size > ROOMS) this.rooms.delete(this.rooms.keys().next().value);
    return buf;
  }

  make(name) {
    let n = this.nodes.get(name);
    if (n) return n;
    const ctx = this.context();
    const d = this.defs.get(name);
    const gain = (v) => { const g = ctx.createGain(); g.gain.value = v; return g; };
    const filter = (type, f) => { const b = ctx.createBiquadFilter(); b.type = type; b.frequency.value = f; b.Q.value = Q(Math.SQRT1_2); return b; };
    n = {
      input: gain(1),
      highpass: filter('highpass', 0),
      lowpass: filter('lowpass', ctx.sampleRate / 2),
      squash: ctx.createDynamicsCompressor(), unsquashed: gain(1), squashed: gain(0), squashOut: gain(1),
      dry: gain(1), wet: gain(0), feedback: gain(0),
      delay: ctx.createDelay(MAX_DELAY + 0.01), delayOut: gain(1),
      roomDry: gain(1),
      room: null, // the reverb playing: {room, damp, convolver, wet}
      gone: [],   // reverbs fading out: {convolver, wet, end}
      volume: gain(1), level: gain(1), duck: gain(1),
      meter: null, // {stereo, sides: an analyser for each channel}, on a metered bus
      taps: new Set(), // the stop() of each recording being made of it
      sends: new Map(), // the bus sent to -> {gain, into: that bus's nodes}
      on: { highpass: false, lowpass: false, compressor: false, delay: false, reverb: false },
      idleAt: {}, // when an effect turned off stops: its filter steps to doing nothing
    };
    n.input.connect(n.highpass).connect(n.lowpass);
    n.lowpass.connect(n.unsquashed).connect(n.squashOut);
    n.lowpass.connect(n.squash).connect(n.squashed).connect(n.squashOut);
    n.squashOut.connect(n.dry).connect(n.delayOut);
    n.squashOut.connect(n.delay).connect(n.wet).connect(n.delayOut);
    n.delay.connect(n.feedback).connect(n.delay);
    n.delayOut.connect(n.roomDry).connect(n.volume);
    n.volume.connect(n.level).connect(n.duck).connect(d.parent ? this.input(d.parent) : ctx.destination);
    this.nodes.set(name, n);
    this.apply(n, d, ctx.currentTime, 0, true, true);
    this.sendAt(n, d.sends, (param, v) => setAt(param, v, ctx.currentTime));
    this.meter(n, d.meter);
    const on = d.duck && (this.active.get(d.duck.by) ?? 0) > 0;
    if (on) rampTo(n.duck.gain, d.duck.to, ctx.currentTime, d.duck.attack, false);
    return n;
  }

  /** Head the nodes for what `s` names (volume, level, sends, and the effects it
   *  has keys for; `all`: every effect, a missing one off), from `t`, over
   *  `fade` (`snap`: at once). */
  apply(n, s, t, fade, snap, all) {
    const ctx = this.context();
    const top = ctx.sampleRate * TOP, nyquist = ctx.sampleRate / 2;
    const to = (param, v, exp) => (snap ? (setAt(param, v, t), t) : rampTo(param, v, t, fade, exp));
    if (s.volume != null) to(n.volume.gain, s.volume);
    if (s.level != null) to(n.level.gain, s.level);
    if (!all) this.sendAt(n, s.sends ?? {}, to);
    const fx = s.effects ?? {};
    const has = (k) => all || k in fx;
    // A filter turned on starts from where the desktop's starts; one turned
    // off ramps there, then steps to where it does nothing at all.
    const filter = (kind, node, off, idle) => {
      if (!has(kind)) return;
      const f = fx[kind];
      const p = node.frequency;
      if (f) {
        // Off and done: start from where it stops. Still heading off: from where it is.
        if (!n.on[kind] && t >= (n.idleAt[kind] ?? 0)) setAt(p, off, t);
        n.on[kind] = true;
        to(p, Math.min(Math.max(f.freq, HIGHPASS_OFF), top), true);
        setAt(node.Q, Q(f.q), t);
      } else if (snap) {
        n.on[kind] = false;
        setAt(p, idle, t);
      } else if (n.on[kind]) {
        n.on[kind] = false;
        const end = to(p, off, true);
        p.setValueAtTime(idle, end); // the ramp's record stays: it holds until then
        n.idleAt[kind] = end;
      }
    };
    filter('highpass', n.highpass, HIGHPASS_OFF, 0);
    filter('lowpass', n.lowpass, top, nyquist);
    if (has('compressor')) {
      // Its settings change at once; it fades in and out over the fade.
      const c = fx.compressor;
      if (c) for (const k of ['threshold', 'knee', 'ratio', 'attack', 'release']) setAt(n.squash[k], c[k], t);
      n.on.compressor = !!c;
      to(n.unsquashed.gain, c ? 0 : 1);
      to(n.squashed.gain, c ? 1 : 0);
    }
    if (has('delay')) {
      const e = fx.delay;
      if (e) {
        setAt(n.delay.delayTime, e.time, t);
        // Turned on: the feedback at once, as on the desktop; on: ramped.
        if (n.on.delay) to(n.feedback.gain, e.feedback);
        else setAt(n.feedback.gain, e.feedback, t);
      }
      n.on.delay = !!e;
      to(n.dry.gain, e ? 1 - e.mix : 1);
      const end = to(n.wet.gain, e ? e.mix : 0);
      // Off: the loop stops feeding back once the echo is out, so it empties.
      if (!e) setAt(n.feedback.gain, 0, end);
    }
    if (has('reverb')) this.reverb(n, fx.reverb, t, to);
    this.sweep();
  }

  /** Head the reverb for `v` (off when null): a new room (or one turned on,
   *  which starts quiet, as the desktop's does) is a new convolver, faded in
   *  as the one before fades out; the same room only moves its mix. */
  reverb(n, v, t, to) {
    const ctx = this.context();
    const r = n.room;
    if (v && r && n.on.reverb && r.room === v.room && r.damp === v.damp) {
      to(r.wet.gain, v.mix);
    } else {
      if (r) n.gone.push({ convolver: r.convolver, wet: r.wet, end: to(r.wet.gain, 0) });
      n.room = null;
      if (v) {
        const buf = this.impulseOf(v.room, v.damp);
        const convolver = ctx.createConvolver();
        convolver.normalize = false; // the impulse is the reverb's own level
        convolver.buffer = buf;
        const wet = ctx.createGain();
        wet.gain.value = 0;
        n.delayOut.connect(convolver).connect(wet).connect(n.volume);
        n.room = { room: v.room, damp: v.damp, convolver, wet };
        to(wet.gain, v.mix);
      }
    }
    n.on.reverb = !!v;
    to(n.roomDry.gain, v ? 1 - v.mix : 1);
  }

  /** A sound starts on `name` at `when` (now when absent or past): it
   *  counts there and on the buses above until the returned function is
   *  called (once), and the buses ducked by any of them duck. */
  playing(name, when) {
    if (!this.defs.has(name)) name = 'sound';
    const chain = [];
    for (let b = name; b; b = this.defs.get(b)?.parent) chain.push(b);
    const ctx = this.context();
    const count = (delta, t) => {
      for (const b of chain) {
        const was = this.active.get(b) ?? 0;
        const now = Math.max(0, was + delta);
        this.active.set(b, now);
        if ((was > 0) !== (now > 0)) this.duckBy(b, now > 0, t);
      }
    };
    count(1, Math.max(when ?? 0, ctx.currentTime));
    let done = false;
    return () => {
      if (done) return;
      done = true;
      count(-1, ctx.currentTime);
    };
  }

  /** Something started (`on`) or stopped playing on bus `by`: the buses it
   *  ducks head down to their `to`, or back up. */
  duckBy(by, on, t) {
    for (const d of this.defs.values()) {
      if (d.duck?.by !== by) continue;
      const n = this.make(d.name);
      rampTo(n.duck.gain, on ? d.duck.to : 1, t, on ? d.duck.attack : d.duck.release, false);
    }
  }

  /** The game is going away: its buses leave the shared context. */
  close() {
    for (const n of this.nodes.values()) {
      n.duck.disconnect();
      for (const g of n.gone) this.unhook(n, g);
      if (n.room) this.unhook(n, n.room);
    }
    this.nodes.clear();
  }
}
