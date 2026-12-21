// node web/audio-bus.test.mjs: the audio buses in the browser (web/audio-bus.js)
// on a fake Web Audio: the chain each bus makes, its settings at once and
// ramped, a bus moved to another parent, and ducking while a sound plays.
// The rules that send these commands are crates/gay-formats/src/audio_buses.rs's (tested there).
import { Buses } from './audio-bus.js';

let failed = 0, cases = 0;
const check = (what, ok) => {
  cases++;
  if (!ok) { failed++; console.log(`FAIL ${what}`); }
};
const near = (a, b) => Math.abs(a - b) < 1e-6;

const param = (v = 0) => ({
  value: v, events: [],
  setValueAtTime(x, t) { this.value = x; this.events.push(['set', x, t]); },
  linearRampToValueAtTime(x, t) { this.value = x; this.events.push(['ramp', x, t]); },
  exponentialRampToValueAtTime(x, t) { this.value = x; this.events.push(['exp', x, t]); },
  cancelScheduledValues(t) { this.events.push(['cancel', t]); },
});
const node = (extra) => ({
  outs: [],
  connect(n) { this.outs.push(n); return n; },
  disconnect() { this.outs = []; },
  ...extra,
});
const ctx = {
  currentTime: 5, sampleRate: 48000, destination: node({ name: 'out' }),
  createGain() { return node({ gain: param(1) }); },
  createBiquadFilter() { return node({ type: '', frequency: param(350), Q: param(1) }); },
  createDelay(max) { return node({ max, delayTime: param(0) }); },
};
const last = (p) => p.events.at(-1);

const b = new Buses(() => ctx);
const fx = (o) => ({ highpass: null, lowpass: null, delay: null, ...o });
b.define([
  { name: 'master', parent: null, gain: 1, effects: fx({}), duck: null },
  { name: 'music', parent: 'master', gain: 1, effects: fx({}), duck: { by: 'voice', to: 0.25, attack: 0.1, release: 0.5 } },
  { name: 'sound', parent: 'master', gain: 0.5, effects: fx({}), duck: null },
  { name: 'voice', parent: 'sound', gain: 1, effects: fx({}), duck: null },
  { name: 'world', parent: 'sound', gain: 1, effects: fx({ lowpass: { freq: 800, q: Math.SQRT1_2 }, delay: { time: 0.3, feedback: 0.4, mix: 0.25 } }), duck: null },
]);
check('no nodes before a sound needs a bus', b.nodes.size === 0);

// A sound on world makes world, sound and master, chained to the speakers.
const inWorld = b.input('world');
const w = b.nodes.get('world'), s = b.nodes.get('sound'), m = b.nodes.get('master');
check('the buses above are made too', !!w && !!s && !!m && b.nodes.size === 3);
check('world\'s input is its chain', inWorld === w.input && w.input.outs[0] === w.highpass && w.highpass.outs[0] === w.lowpass);
check('world goes into sound, sound into master, master out', w.duck.outs[0] === s.input && s.duck.outs[0] === m.input && m.duck.outs[0] === ctx.destination);
check('settings at once when made', w.lowpass.frequency.value === 800 && near(w.wet.gain.value, 0.25) && near(w.dry.gain.value, 0.75) && near(w.feedback.gain.value, 0.4) && near(w.delay.delayTime.value, 0.3));
check('a lowpass Q is in dB: 0.707 is -3', near(w.lowpass.Q.value, 20 * Math.log10(Math.SQRT1_2)));
check('an effect that is off does nothing', w.highpass.frequency.value === 10 && s.lowpass.frequency.value === 24000 && s.wet.gain.value === 0);
check('sound at its level', s.gain.gain.value === 0.5);
check('an unknown bus is sound', b.input('nowhere') === s.input);

// A bus change ramps from its time: the lowpass by ratio, the gain in a line.
ctx.currentTime = 6;
b.steer({ name: 'world', gain: 0.5, effects: fx({ lowpass: { freq: 400, q: 2 } }), fade: 0.5, when: 6.2 });
check('lowpass ramps by ratio to its new cutoff', JSON.stringify(last(w.lowpass.frequency)) === JSON.stringify(['exp', 400, 6.7]));
check('gain ramps in a line', JSON.stringify(last(w.gain.gain)) === JSON.stringify(['ramp', 0.5, 6.7]));
check('the delay taken out: wet to 0, dry to 1', last(w.wet.gain)[1] === 0 && last(w.dry.gain)[1] === 1);
check('q set at its time', JSON.stringify(last(w.lowpass.Q)) === JSON.stringify(['set', 20 * Math.log10(2), 6.2]));
// A bus not made yet only keeps its settings.
b.steer({ name: 'voice', gain: 0.8, effects: fx({}), fade: 1 });
check('a bus not made keeps its settings', !b.nodes.has('voice') && b.defs.get('voice').gain === 0.8);
check('made later with them', b.make('voice').gain.gain.value === 0.8);

// Moved to another parent: reconnected there.
b.define([{ name: 'world', parent: 'master', gain: 1, effects: fx({}), duck: null }]);
check('a moved bus goes to its new parent', w.duck.outs.length === 1 && w.duck.outs[0] === m.input);
check('and takes its settings at once', last(w.gain.gain)[0] === 'set' && w.gain.gain.value === 1);

// Ducking: music ducks while a sound plays on voice, and comes back after.
ctx.currentTime = 10;
const done = b.playing('voice', 10.5);
const mu = b.nodes.get('music');
check('music ducks from the line\'s start', JSON.stringify(last(mu.duck.gain)) === JSON.stringify(['ramp', 0.25, 10.6]));
check('counted on voice and the buses above', b.active.get('voice') === 1 && b.active.get('sound') === 1 && b.active.get('master') === 1);
const two = b.playing('voice');
const n = mu.duck.gain.events.length;
done();
done(); // twice is once
check('a second line keeps it ducked', mu.duck.gain.events.length === n && b.active.get('voice') === 1);
ctx.currentTime = 12;
two();
check('the last line ended: music comes back', JSON.stringify(last(mu.duck.gain)) === JSON.stringify(['ramp', 1, 12.5]) && b.active.get('voice') === 0);
const before = mu.duck.gain.events.length;
b.playing('sound')();
check('a sound on sound doesn\'t duck music', mu.duck.gain.events.length === before);

console.log(`${cases - failed}/${cases} audio bus cases passed`);
if (failed) process.exit(1);
