// node web/audio-bus.test.mjs: the audio buses in the browser (web/audio-bus.js)
// on a fake Web Audio: the chain each bus makes, its settings at once and
// ramped, a bus moved to another parent, ducking while a sound plays, and a
// ramp cut short without cancelAndHoldAtTime (Firefox).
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
  disconnect(n) { this.outs = n ? this.outs.filter((o) => o !== n) : []; },
  ...extra,
});
const ctx = {
  currentTime: 5, sampleRate: 48000, destination: node({ name: 'out' }),
  createGain() { return node({ gain: param(1) }); },
  createBiquadFilter() { return node({ type: '', frequency: param(350), Q: param(1) }); },
  createDelay(max) { return node({ max, delayTime: param(0) }); },
  createDynamicsCompressor() {
    return node({ threshold: param(-24), knee: param(30), ratio: param(12), attack: param(0.003), release: param(0.25) });
  },
  createConvolver() { return node({ normalize: true, buffer: null }); },
  createBuffer(channels, length, rate) {
    const data = Array.from({ length: channels }, () => new Float32Array(length));
    return { channels, length, rate, data, copyToChannel(a, c) { data[c].set(a); } };
  },
};
const rooms = []; // what the reverb impulse was asked for
const impulse = (room, damp, rate, channel) => { rooms.push([room, damp, rate, channel]); return new Float32Array([channel + 1, room, damp]); };
const last = (p) => p.events.at(-1);

const b = new Buses(() => ctx, impulse);
const fx = (o) => ({ highpass: null, lowpass: null, compressor: null, delay: null, reverb: null, ...o });
const bus = (name, parent, o = {}) => ({ name, parent, volume: 1, level: 1, effects: fx({}), duck: null, ...o });
b.define([
  bus('master', null),
  bus('music', 'master', { duck: { by: 'voice', to: 0.25, attack: 0.1, release: 0.5 } }),
  bus('sound', 'master', { level: 0.5 }),
  bus('voice', 'sound'),
  bus('world', 'sound', { effects: fx({ lowpass: { freq: 800, q: Math.SQRT1_2 }, delay: { time: 0.3, feedback: 0.4, mix: 0.25 } }) }),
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
check('an effect that is off does nothing', w.highpass.frequency.value === 0 && s.lowpass.frequency.value === 24000 && s.wet.gain.value === 0 && s.feedback.gain.value === 0);
check('sound at its level', s.level.gain.value === 0.5 && s.volume.gain.value === 1);
check('an unknown bus is sound', b.input('nowhere') === s.input);

// A bus change ramps from its time: the lowpass by ratio, the gain in a line.
ctx.currentTime = 6;
const delayEvents = w.wet.gain.events.length;
b.steer({ name: 'world', volume: 0.5, effects: { lowpass: { freq: 400, q: 2 } }, fade: 0.5, when: 6.2 });
check('lowpass ramps by ratio to its new cutoff', JSON.stringify(last(w.lowpass.frequency)) === JSON.stringify(['exp', 400, 6.7]));
check('volume ramps in a line', JSON.stringify(last(w.volume.gain)) === JSON.stringify(['ramp', 0.5, 6.7]));
check('what it doesn\'t name stays: the echo, the level', w.wet.gain.events.length === delayEvents && w.level.gain.events.length === 2);
check('q set at its time', JSON.stringify(last(w.lowpass.Q)) === JSON.stringify(['set', 20 * Math.log10(2), 6.2]));
b.steer({ name: 'world', effects: { delay: null, highpass: { freq: 200, q: Math.SQRT1_2 } }, fade: 0.5 });
check('the delay taken out: wet to 0, dry to 1, then no feedback', last(w.dry.gain)[1] === 1 && JSON.stringify(last(w.feedback.gain)) === JSON.stringify(['set', 0, 6.5]));
check('a highpass turned on starts at 10 Hz', w.highpass.frequency.events.some((e) => e[0] === 'set' && e[1] === 10) && JSON.stringify(last(w.highpass.frequency)) === JSON.stringify(['exp', 200, 6.5]));
b.steer({ name: 'world', effects: { highpass: null }, fade: 0.5 });
check('and turned off ramps to 10 Hz, then 0', JSON.stringify(w.highpass.frequency.events.slice(-2)) === JSON.stringify([['exp', 10, 6.5], ['set', 0, 6.5]]));
// A level and a volume are two gains: one now leaves the other to come.
b.steer({ name: 'world', level: 0.25, fade: 0 });
check('a level doesn\'t touch the volume', JSON.stringify(last(w.volume.gain)) === JSON.stringify(['ramp', 0.5, 6.7]) && last(w.level.gain)[1] === 0.25);
// A bus not made yet only keeps its settings.
b.steer({ name: 'voice', volume: 0.8, effects: {}, fade: 1 });
check('a bus not made keeps its settings', !b.nodes.has('voice') && b.defs.get('voice').volume === 0.8);
check('made later with them', b.make('voice').volume.gain.value === 0.8);

// Moved to another parent: made again there, empty, with the buses under it.
const v = b.nodes.get('voice');
b.define([bus('sound', 'music'), bus('voice', 'sound'), bus('world', 'sound')]);
check('a moved bus is made again', s.duck.outs.length === 0 && !b.nodes.has('sound'));
check('and the buses under it', v.duck.outs.length === 0 && !b.nodes.has('voice'));
check('made anew under its new parent', b.input('voice') !== v.input && b.nodes.get('sound').duck.outs[0] === b.nodes.get('music').input);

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

// Cut short mid-attack with no cancelAndHoldAtTime (this fake has none):
// the attack is cut on its line where it has got to, and the release starts there.
ctx.currentTime = 20;
const stop = b.playing('voice');
ctx.currentTime = 20.05;
stop();
const ev = mu.duck.gain.events.slice(-3);
check('a cut attack ends where it got to', ev[0][0] === 'cancel' && ev[1][0] === 'ramp' && near(ev[1][1], 0.625) && near(ev[1][2], 20.05)
  && near(ev[2][1], 1) && near(ev[2][2], 20.55));

// The rules took a duck away: the bus comes back up even with the line still playing.
b.playing('voice');
b.define([bus('music', 'master')]);
check('a duck taken away lets the bus back up', last(mu.duck.gain)[1] === 1);

// With cancelAndHoldAtTime (Chromium) and nothing under way, a ramp still
// starts from an event at its own time: a ramp with no event before it would
// start from when it was asked for, and a duck timed for later would begin now.
{
  const held = [];
  const c3 = { ...ctx, currentTime: 0, createGain() { const g = ctx.createGain(); g.gain.cancelAndHoldAtTime = (t) => held.push(t); return g; } };
  const b3 = new Buses(() => c3);
  b3.define([bus('master', null), bus('music', 'master', { duck: { by: 'voice', to: 0.25, attack: 0.05, release: 0.1 } }),
             bus('sound', 'master'), bus('voice', 'sound')]);
  const g = b3.make('music').duck.gain;
  b3.playing('voice', 1);
  check('a duck timed for later starts from a value set then', JSON.stringify(g.events.slice(-2)) === JSON.stringify([['set', 1, 1], ['ramp', 0.25, 1.05]]) && held.length === 0);
  c3.currentTime = 1.02;
  b3.steer({ name: 'music', volume: 0.5, effects: {}, fade: 0 });
  b3.duckBy('voice', false, 1.02);
  check('one under way is held where it is', held.at(-1) === 1.02);
}

// The compressor and the reverb (#910 part 2).
ctx.currentTime = 30;
const hall = b.make('voice');
check('every bus has the compressor and reverb stages, off', hall.unsquashed.gain.value === 1 && hall.squashed.gain.value === 0 && hall.roomDry.gain.value === 1 && hall.room === null);
check('the chain: lowpass -> compressor or dry -> echo -> reverb dry -> volume', hall.lowpass.outs.includes(hall.squash) && hall.lowpass.outs.includes(hall.unsquashed)
  && hall.squashOut.outs.includes(hall.delay) && hall.delayOut.outs[0] === hall.roomDry && hall.roomDry.outs[0] === hall.volume);
const squash = { threshold: -30, knee: 10, ratio: 4, attack: 0.01, release: 0.2 };
b.steer({ name: 'voice', effects: { compressor: squash }, fade: 0.2 });
check('a compressor turned on: its settings at once', ['threshold', 'knee', 'ratio', 'attack', 'release'].every((k) => JSON.stringify(last(hall.squash[k])) === JSON.stringify(['set', squash[k], 30])));
check('and faded in over the fade', JSON.stringify(last(hall.squashed.gain)) === JSON.stringify(['ramp', 1, 30.2]) && JSON.stringify(last(hall.unsquashed.gain)) === JSON.stringify(['ramp', 0, 30.2]));
b.steer({ name: 'voice', effects: { reverb: { room: 0.8, damp: 0.3, mix: 0.4 } }, fade: 0.5 });
const r1 = hall.room;
check('a reverb is a convolver of the impulse, both channels, at the context\'s rate', !!r1 && r1.convolver.normalize === false
  && JSON.stringify(rooms.slice(-2)) === JSON.stringify([[0.8, 0.3, 48000, 0], [0.8, 0.3, 48000, 1]])
  && r1.convolver.buffer.data[0][0] === 1 && r1.convolver.buffer.data[1][0] === 2);
check('wired from the echo to the volume', hall.delayOut.outs.includes(r1.convolver) && r1.convolver.outs[0] === r1.wet && r1.wet.outs[0] === hall.volume);
check('mixed in over the fade', JSON.stringify(last(r1.wet.gain)) === JSON.stringify(['ramp', 0.4, 30.5]) && near(last(hall.roomDry.gain)[1], 0.6));
const asked = rooms.length;
b.steer({ name: 'voice', effects: { reverb: { room: 0.8, damp: 0.3, mix: 0.2 } }, fade: 0.5 });
check('the same room only moves its mix', hall.room === r1 && rooms.length === asked && last(r1.wet.gain)[1] === 0.2);
b.steer({ name: 'voice', effects: { reverb: { room: 0.2, damp: 0.3, mix: 0.2 } }, fade: 0.5 });
const r2 = hall.room;
check('another room crossfades to a new convolver', r2 !== r1 && last(r1.wet.gain)[1] === 0 && last(r2.wet.gain)[1] === 0.2 && hall.gone.length === 1);
ctx.currentTime = 31;
b.steer({ name: 'voice', effects: { reverb: null, compressor: null }, fade: 0.25 });
check('the old room left the graph once faded', hall.gone.length === 1 && hall.gone[0].convolver === r2.convolver && r1.wet.outs.length === 0
  && !hall.delayOut.outs.includes(r1.convolver) && hall.delayOut.outs.includes(r2.convolver));
check('the reverb turned off fades out, dry back to 1', hall.room === null && last(r2.wet.gain)[1] === 0 && last(hall.roomDry.gain)[1] === 1);
check('the compressor turned off fades out', last(hall.squashed.gain)[1] === 0 && last(hall.unsquashed.gain)[1] === 1);
const before2 = rooms.length;
b.steer({ name: 'voice', effects: { reverb: { room: 0.2, damp: 0.3, mix: 0.2 } }, fade: 0 });
check('turned on again: a new convolver, starting quiet', hall.room !== r2 && JSON.stringify(hall.room.wet.gain.events.find((e) => e[0] === 'set')) === JSON.stringify(['set', 0, 31]) && near(last(hall.room.wet.gain)[1], 0.2));
check('a room heard before: its impulse kept', rooms.length === before2 && hall.room.convolver.buffer === r2.convolver.buffer);
ctx.currentTime = 32;
b.input('voice');
check('a faded reverb leaves the graph when the next sound starts', hall.gone.length === 0 && !hall.delayOut.outs.includes(r2.convolver));
// An impulse is cut off once it is 90 dB down.
const tail = new Buses(() => ctx, () => new Float32Array([0.5, 0.1, 1e-5, 0]));
tail.define([bus('master', null, { effects: fx({ reverb: { room: 0.5, damp: 0.5, mix: 0.25 } }) })]);
check('an impulse cut at -90 dB', tail.make('master').room.convolver.buffer.length === 2);

// Sends (#1043): a gain from the bus's end into the bus sent to.
{
  const c5 = { ...ctx, currentTime: 0 };
  const b5 = new Buses(() => c5, impulse);
  const list = (tr, room = {}, more = []) => [bus('master', null), bus('sound', 'master'), bus('music', 'master'),
    bus('room', 'master', room), bus('tr', 'sound', tr), ...more];
  b5.define(list({ sends: { room: 0.3 } }));
  const tr = b5.make('tr'), room = b5.nodes.get('room'), s1 = tr.sends.get('room');
  check('a bus made makes the ones it sends to', !!room && tr.duck.outs.includes(s1.gain) && s1.gain.outs[0] === room.input);
  check('at its amount at once, and still into its parent', s1.gain.gain.value === 0.3 && tr.duck.outs[0] === b5.nodes.get('sound').input);
  c5.currentTime = 1;
  b5.steer({ name: 'tr', effects: {}, sends: { room: 0.5 }, fade: 0.2 });
  check('a send changed live ramps', JSON.stringify(last(s1.gain.gain)) === JSON.stringify(['ramp', 0.5, 1.2]) && tr.sends.size === 1);
  b5.steer({ name: 'tr', effects: {}, sends: { music: 1 }, fade: 0.2 });
  const s2 = tr.sends.get('music');
  check('a new one starts from none', JSON.stringify(s2.gain.gain.events.slice(-2)) === JSON.stringify([['set', 0, 1], ['ramp', 1, 1.2]]) && last(s1.gain.gain)[1] === 0.5);
  b5.define(list({ sends: { room: 0.3 } }));
  check('config again: its sends only', tr.sends.size === 1 && !tr.duck.outs.includes(s2.gain) && s2.gain.outs.length === 0 && last(s1.gain.gain)[1] === 0.3);
  b5.define(list({ sends: { room: 0.3 } }, { parent: 'sound' }));
  const s3 = tr.sends.get('room');
  check('the bus sent to made again elsewhere: sent there', b5.nodes.get('tr') === tr && s3 !== s1 && !tr.duck.outs.includes(s1.gain) && s3.gain.outs[0] === b5.nodes.get('room').input && s3.into !== room);
  b5.define(list({}, { parent: 'sound', sends: { tr: 1 } }));
  check('a send taken away', tr.sends.size === 0 && tr.duck.outs.length === 1 && b5.nodes.get('room').sends.get('tr').into === tr);
}

// Meters (#1044): an analyser for each channel, read once an update.
{
  let wave = [0.5, -0.5];
  const c6 = { ...ctx, currentTime: 0,
    createChannelSplitter() { return node({ connect(n, out) { this.outs[out] = n; } }); },
    createAnalyser() { return node({ getFloatTimeDomainData(a) { a.fill(9); for (let i = 1; i <= 480; i++) a[a.length - i] = wave[i % 2]; } }); } };
  const b6 = new Buses(() => c6, impulse);
  const list = (meter, parent = 'sound') => [bus('master', null), bus('sound', 'master'), bus('music', 'master'), bus('tr', parent, { meter })];
  b6.define(list(false));
  check('no meters, no levels', b6.levels() === null);
  b6.define(list(true));
  const eq = (a, peak, rms) => JSON.stringify(a) === JSON.stringify({ tr: { peak, rms } });
  check('a metered bus not made is silent', eq(b6.levels(), 0, 0));
  const tr = b6.make('tr');
  check('always two channels', tr.meter.stereo.channelCount === 2 && tr.meter.stereo.channelCountMode === 'explicit' && tr.meter.sides.length === 2);
  c6.currentTime = 0.01; // 480 samples on
  check('the samples since the last read, and no older', eq(b6.levels(), 0.5, 0.5));
  wave = [0, 0];
  check('the clock where it was: the same', eq(b6.levels(), 0.5, 0.5));
  c6.currentTime = 0.02;
  check('then the new ones', eq(b6.levels(), 0, 0));
  b6.define(list(true, 'music'));
  check('a bus made again is metered again', b6.make('tr') !== tr && b6.make('tr').meter.sides.length === 2);
  b6.define(list(true, 'music').slice(0, 3));
  check('a bus gone from config is no longer read', b6.levels() === null);
  b6.define(list(true, 'music'));
  b6.define(list(false, 'music'));
  check('the meter taken off', b6.levels() === null && b6.make('tr').meter === null && b6.make('tr').duck.outs.length === 1);
}

// A bus moved to another parent takes its reverbs out of the graph too.
{
  const c4 = { ...ctx, currentTime: 0 };
  const b4 = new Buses(() => c4, () => new Float32Array([0.5]));
  b4.define([bus('master', null), bus('sound', 'master'), bus('music', 'master'),
             bus('hall', 'sound', { effects: fx({ reverb: { room: 0.5, damp: 0.5, mix: 0.3 } }) })]);
  const h = b4.make('hall'), conv = h.room.convolver;
  b4.define([bus('master', null), bus('sound', 'master'), bus('music', 'master'),
             bus('hall', 'music', { effects: fx({ reverb: { room: 0.5, damp: 0.5, mix: 0.3 } }) })]);
  check('a moved bus\'s reverb leaves the graph', !b4.nodes.has('hall') && !h.delayOut.outs.includes(conv) && conv.outs.length === 0);
}

console.log(`${cases - failed}/${cases} audio bus cases passed`);
if (failed) process.exit(1);
