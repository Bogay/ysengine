// The audio buses in the browser (#910): what crates/gay-formats/src/audio_buses.rs
// decides (the `buses` and `bus` commands), built from Web Audio nodes.
// The desktop plays the same buses with rodio (crates/gay-desktop/src/audio_bus.rs)
// and the same maths (crates/gay-dsp): a BiquadFilterNode is the same filter
// as its state-variable filter, and a DelayNode with a gain fed back into it
// the same echo.
//
// A bus is a chain, input to output:
//   in -> highpass -> lowpass -> (dry + delay -> wet) -> gain -> duck -> parent's in
// with master's going to ctx.destination. Every bus has every node: an effect
// that is off sits where it does nothing (the highpass at 10 Hz, the lowpass
// at the Nyquist frequency, the echo's wet at 0), so turning one on or off
// is a ramp and nothing is reconnected.
//
// The nodes are made when a sound first needs the bus (there is no
// AudioContext before the first key press); until then a bus is its settings.

const MIN_RAMP = 0.01; // seconds: a change this fast doesn't click
const HIGHPASS_OFF = 10;
const MAX_DELAY = 2; // crates/gay-formats/src/audio_buses.rs MAX_DELAY
const Q = (q) => 20 * Math.log10(q); // a biquad's lowpass/highpass Q is in dB

/** Ramp `param` to `to` over `secs` from time `t` (on the context's clock),
 *  from wherever it is then; `exp` for a frequency (heard by ratio). */
function rampTo(param, to, t, secs, exp) {
  if (param.cancelAndHoldAtTime) param.cancelAndHoldAtTime(t);
  else { param.cancelScheduledValues(t); param.setValueAtTime(param.value, t); }
  const end = t + Math.max(secs, MIN_RAMP);
  if (exp && to > 0 && param.value > 0) param.exponentialRampToValueAtTime(to, end);
  else param.linearRampToValueAtTime(to, end);
}

/** Set `param` to `to` from `t` on, with no ramp. */
function setAt(param, to, t) {
  param.cancelScheduledValues(t);
  param.setValueAtTime(to, t);
}

export class Buses {
  constructor(context) {
    this.context = context;   // () => the AudioContext, once there is one
    this.defs = new Map();    // name -> {name, parent, gain, effects, duck}
    this.nodes = new Map();   // name -> the bus's nodes, once made
    this.active = new Map();  // name -> sounds playing on it or under it
    for (const name of ['master', 'music', 'sound']) {
      this.defs.set(name, { name, parent: name === 'master' ? null : 'master', gain: 1, effects: {}, duck: null });
    }
  }

  /** The buses, parents first: new ones, and new settings (at once) for
   *  those there. One that moved to another parent is moved. */
  define(list) {
    for (const d of list) {
      const old = this.defs.get(d.name);
      this.defs.set(d.name, d);
      const n = this.nodes.get(d.name);
      if (!n) continue;
      if (old?.parent !== d.parent) {
        n.duck.disconnect();
        n.duck.connect(this.input(d.parent));
      }
      this.apply(n, d, this.context().currentTime, 0, true);
    }
  }

  /** A `bus` command: ramp a bus's gain and effects over `fade`, from
   *  `when` on the context's clock (now when absent or past). */
  steer(c) {
    const d = this.defs.get(c.name);
    if (!d) return;
    Object.assign(d, { gain: c.gain, effects: c.effects });
    const n = this.nodes.get(c.name);
    if (!n) return;
    const ctx = this.context();
    this.apply(n, d, Math.max(c.when ?? 0, ctx.currentTime), c.fade, false);
  }

  /** The node a sound on `name` connects to (an unknown bus is `sound`),
   *  made with the buses above it if need be. */
  input(name) {
    if (!this.defs.has(name)) name = this.defs.has('sound') ? 'sound' : 'master';
    return this.make(name).input;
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
      highpass: filter('highpass', HIGHPASS_OFF),
      lowpass: filter('lowpass', ctx.sampleRate / 2),
      dry: gain(1), wet: gain(0), feedback: gain(0),
      delay: ctx.createDelay(MAX_DELAY + 0.01),
      gain: gain(1), duck: gain(1),
    };
    n.input.connect(n.highpass).connect(n.lowpass);
    n.lowpass.connect(n.dry).connect(n.gain);
    n.lowpass.connect(n.delay).connect(n.wet).connect(n.gain);
    n.delay.connect(n.feedback).connect(n.delay);
    n.gain.connect(n.duck).connect(d.parent ? this.input(d.parent) : ctx.destination);
    this.nodes.set(name, n);
    this.apply(n, d, ctx.currentTime, 0, true);
    return n;
  }

  /** Head the nodes for a bus's settings, from `t`, over `fade` (`snap`: at once). */
  apply(n, d, t, fade, snap) {
    const ctx = this.context();
    const to = (param, v, exp) => (snap ? setAt(param, v, t) : rampTo(param, v, t, fade, exp));
    const fx = d.effects ?? {};
    to(n.gain.gain, d.gain);
    const hp = fx.highpass, lp = fx.lowpass;
    to(n.highpass.frequency, hp ? Math.max(hp.freq, HIGHPASS_OFF) : HIGHPASS_OFF, true);
    if (hp) setAt(n.highpass.Q, Q(hp.q), t);
    to(n.lowpass.frequency, lp ? Math.min(lp.freq, ctx.sampleRate / 2) : ctx.sampleRate / 2, true);
    if (lp) setAt(n.lowpass.Q, Q(lp.q), t);
    const e = fx.delay;
    if (e) {
      setAt(n.delay.delayTime, e.time, t);
      to(n.feedback.gain, e.feedback);
    }
    to(n.wet.gain, e ? e.mix : 0);
    to(n.dry.gain, e ? 1 - e.mix : 1);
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
}
