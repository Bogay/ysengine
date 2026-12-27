// node web/audio.test.mjs: what web/audio.js still does itself, carrying out
// the rules' commands with Web Audio (a fake one here): voices that wait for
// a key press, fades, live steering, stops, crossfades, missing files. The
// rules are crates/gay-formats/src/audio_rules.rs's (tested there); here they come from the
// engine's module, so this is skipped when web/engine/pkg is not built
// (scripts/build-web.sh).
import { readFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { GameAudio, startOffset } from './audio.js';
import { loadEngine } from './wasm.js';
import { skip } from './test-skip.mjs';

let failed = 0, cases = 0;
const check = (what, ok) => {
  cases++;
  if (!ok) { failed++; console.log(`FAIL ${what}`); }
};
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

const pkg = new URL('engine/pkg/', import.meta.url);
if (!existsSync(new URL('gay_engine_web_bg.wasm', pkg))) {
  skip('web-pkg', 'web/engine/pkg is not built (scripts/build-web.sh)');
  process.exit(0);
}

// A fake Web Audio, enough to follow what the voices do.
const param = () => ({
  value: 0, events: [],
  setValueAtTime(v, t) { this.value = v; this.events.push(['set', v, t]); },
  linearRampToValueAtTime(v, t) { this.events.push(['ramp', v, t]); this.value = v; },
  exponentialRampToValueAtTime(v, t) { this.events.push(['exp', v, t]); this.value = v; },
  cancelScheduledValues(t) { this.events.push(['cancel', t]); },
});
const started = [];
const node = (extra) => ({ connect(n) { return n; }, disconnect() {}, ...extra });
globalThis.AudioContext = class {
  constructor() { globalThis.fakeCtx = this; this.state = 'suspended'; this.currentTime = 10; this.sampleRate = 48000; this.destination = node({}); }
  resume() { this.state = 'running'; return Promise.resolve(); }
  createBufferSource() {
    const src = node({ playbackRate: param(), loop: false, stopped: null });
    src.start = (when, offset) => { src.when = when; src.offset = offset; started.push(src); };
    src.stop = (t) => { src.stopped = t ?? 0; };
    return src;
  }
  createGain() { return node({ gain: param() }); }
  createBuffer(channels, length, sampleRate) {
    const data = Array.from({ length: channels }, () => new Float32Array(length));
    return { made: true, numberOfChannels: channels, length, sampleRate, duration: length / sampleRate, getChannelData: (c) => data[c] };
  }
  createStereoPanner() { return node({ pan: param() }); }
  createBiquadFilter() { return node({ frequency: param(), Q: param() }); }
  createDelay() { return node({ delayTime: param() }); }
  createDynamicsCompressor() { return node({ threshold: param(), knee: param(), ratio: param(), attack: param(), release: param() }); }
  decodeAudioData(b) { return b.byteLength === 5 ? Promise.reject(new Error('no sound track')) : Promise.resolve({ bytes: b.byteLength, duration: 2 }); }
};
// The engine's module from disk; game assets: every name but "gone" is there.
const fetched = [];
globalThis.fetch = async (url) => {
  const u = new URL(url);
  if (u.protocol === 'file:') {
    const bytes = await readFile(u);
    return { ok: true, arrayBuffer: async () => bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) };
  }
  fetched.push(u.pathname);
  // speech and silent are videos with no sound file beside them; silent has no sound track.
  const away = u.pathname.includes('/gone.') || /\/(speech|silent)\.(wav|ogg|mp3)$/.test(u.pathname);
  return { ok: !away, arrayBuffer: async () => new ArrayBuffer(u.pathname.endsWith('/silent.webm') ? 5 : 4) };
};
await loadEngine(); // so the waits below need not wait for it
const near = (a, b) => Math.abs(a - b) < 1e-6;
const settle = async () => { for (let i = 0; i < 20; i++) await new Promise((r) => setTimeout(r, 0)); };

const logs = [];
const a = new GameAudio({ gameUrl: 'http://x/', log: (m) => logs.push(m) });
const live = (key) => a.nodes.get(key);

a.effect({ music: 'theme' }); // before a key press: waits
a.effect({ sound: 'rain', loop: true }); // waits too
a.effect({ sound: 'hit' }); // a one-shot is dropped
a.effect({ sound: 'hit', id: 'h' }); // so is a one-shot voice
await settle();
check('nothing plays before a key press', started.length === 0 && fetched.length === 0);
check('input.music waits with playing false', same(a.music(), { name: 'theme', pos: 0, playing: false }));
a.unlock();
await settle();
check('input.music plays from 0 after the key press', same(a.music(), { name: 'theme', pos: 0, playing: true }));
fakeCtx.currentTime = 12.5;
check('input.music is the clock since the start, after the loop', same(a.music(), { name: 'theme', pos: 0.5, playing: true }));
fakeCtx.currentTime = 10;
check('a key press starts the music and the loop', started.length === 2 && started.every((s) => s.loop));
check('only their files are fetched', same(fetched.sort(), ['/assets/rain.wav', '/assets/theme.wav']));

a.effect({ sound: 'engine', id: 'car', loop: true, fade: 0.5 });
await settle();
const carKey = [...a.nodes.keys()].at(-1);
const car = live(carKey);
check('a fade starts at silence', same(car.gain.gain.events[0], ['set', 0, 10]) && car.gain.gain.events[1][2] === 10.5);
a.effect({ sound: 'engine', id: 'car', loop: true, pitch: 1.5, pan: -0.5, volume: 0.5 });
check('the same id steers it live', started.length === 3 && car.src.playbackRate.value === 1.5
  && car.panner.pan.value === -0.5 && car.gain.gain.value === 0.5);
a.effect({ volume: { sound: 0.5 } });
check('a level is its bus\'s: the voice keeps its own gain', car.gain.gain.value === 0.5 && a.busGraph.nodes.get('sound').level.gain.value === 0.5);
a.effect({ 'sound-stop': 'car', fade: 0.3 });
check('sound-stop fades it out', near(car.src.stopped, 10.3) && car.gain.gain.value === 0 && !a.nodes.has(carKey));

a.effect({ sound: 'horn', id: 'x' });
a.effect({ sound: 'horn', id: 'x', volume: 0.25 }); // steered while it loads
await settle();
const hornKey = [...a.nodes.keys()].at(-1);
const horn = live(hornKey);
check('a change while loading counts', horn.gain.gain.value === 0.25);
a.effect({ sound: 'bell', id: 'x' });
await settle();
check('another sound under an id replaces it', horn.src.stopped != null && !a.nodes.has(hornKey));
horn.src.onended?.();
check('the replaced voice ending changes nothing', a.nodes.size === 3);

a.effect({ sound: 'gone', loop: true });
a.effect({ sound: 'gone', loop: true });
await settle();
check('a missing file is noted once', logs.filter((l) => l.includes('no assets/gone')).length === 1);

// `from`: that far into the sound (each fake file is 2 s long).
a.effect({ sound: 'talk', id: 'from', from: 1.5 });
a.effect({ sound: 'hum', id: 'round', loop: true, from: 3 });
a.effect({ sound: 'tick', from: 5 });
await settle();
const offsets = started.slice(-3).map((s) => s.offset);
check(`from: 1.5 s in, round a 2 s loop, at most the end (${offsets})`, same(offsets, [1.5, 1, 2]));
a.effect({ 'sound-stop': 'from' });
a.effect({ 'sound-stop': 'round' });
await settle();
// A video's sound: the file beside it, else the video's own track; one
// with none says nothing.
logs.length = 0;
// A plain sound of that name finds nothing, which the video's doesn't keep.
a.effect({ sound: 'speech' });
await settle();
check('a plain sound with no file says so', logs.length === 1);
logs.length = 0;
a.effect({ sound: 'speech', id: 'video:t' });
a.effect({ sound: 'silent', id: 'video:s' });
await settle();
check('a video with no file beside it plays its own track', fetched.includes('/assets/speech.webm') && [...a.nodes.values()].some((n) => n.name === 'speech' && n.src));
check('one with no track either says nothing', fetched.includes('/assets/silent.webm') && logs.length === 0);
a.effect({ 'sound-stop': 'video:t' });

// A file that loaded late starts that much further in, to stay with what
// it follows; one timed with `at` doesn't.
check('late: further in', startOffset({ duration: 10 }, { from: 2, at: null }, 0.5) === 2.5);
check('late with at: as asked', startOffset({ duration: 10 }, { from: 2, at: 0.01 }, 0.5) === 2);
check('late from 0: from 0', startOffset({ duration: 10 }, { from: 0, at: null }, 0.5) === 0);

a.stopVoices();
check('a restart stops every voice, the music plays on', a.nodes.size === 1 && started[1].stopped != null && started[0].stopped == null);

const theme = live([...a.nodes.keys()][0]);
a.effect({ music: 'boss', fade: 1.5 });
await settle();
check('the old track fades out', theme.src.stopped === 11.5 && theme.gain.gain.value === 0);
const boss = live([...a.nodes.keys()][0]);
check('the new one fades in', same(boss.gain.gain.events[0], ['set', 0, 10]) && boss.gain.gain.events[1][2] === 11.5);

a.setMuted(true);
check('mute stops the music', boss.src.stopped != null && a.nodes.size === 0);
a.setMuted(false);
await settle();
check('unmute starts it again', a.nodes.size === 1 && started.at(-1).loop);

a.effect({ 'sound-stop': [1] });
a.effect({ 'sound-stop': [1] });
check('a bad effect is noted once', logs.filter((l) => l.includes('bad sound-stop')).length === 1);

a.effect({ music: null });
check('no music, no input.music', a.music() === null);
{
  const input = {};
  a.fill(input);
  check('no meters, no input.audio', same(input, {}));
}

// `at`: placed on the context's clock from the tick's nominal time, a fixed
// latency ahead (crates/gay-formats/src/audio_rules.rs Timeline), while other sounds start at once.
fakeCtx.currentTime = 20;
a.effect({ sound: 'kick', at: 0.01 }, false, false, 2);
fakeCtx.currentTime = 20.13; // the next step's tick ran a little late
a.effect({ sound: 'kick', at: 0 }, false, false, 2.125);
a.effect({ sound: 'kick' }, false, false, 2.125);
await settle();
const kicks = started.slice(-3).map((s) => s.when);
check('at times one-shots by the tick, not by when it ran', near(kicks[0], 20.06) && near(kicks[1], 20.175) && kicks[2] === 0);
fakeCtx.currentTime = 20.25;
a.effect({ sound: 'pad', id: 'p', at: 0.02, fade: 0.5 }, false, false, 2.25);
await settle();
const pad = live([...a.nodes.keys()].at(-1));
check('a voice with at starts, and fades in, then', near(pad.src.when, 20.32) && near(pad.gain.gain.events[1][2], 20.82));
// A steer with `at` from a later tick (the timeline puts tick 2.375 at
// 20.425) cuts into the fade-in where it has got to, and sets the pitch then.
fakeCtx.currentTime = 20.38;
pad.gain.gain.events = [];
a.effect({ sound: 'pad', id: 'p', at: 0.01, volume: 0.5, pitch: 2 }, false, false, 2.375);
const ev = pad.gain.gain.events;
const cut = ev.find((x) => x[0] === 'ramp' && near(x[2], 20.435));
check('a steer with at ramps from the fade-in then', ev[0][0] === 'cancel' && near(ev[0][1], 20.435) && cut && near(cut[1], 0.23)
  && same(ev.at(-1).slice(0, 2), ['ramp', 0.5]) && near(ev.at(-1)[2], 20.445));
check('and sets the pitch then', near(pad.src.playbackRate.events.at(-1)[2], 20.435) && pad.src.playbackRate.value === 2);
// A level change is the bus's: the voice's steer still to come is left alone.
ev.length = 0;
a.effect({ volume: { sound: 0.25 } });
check('a level change leaves the steer to come', ev.length === 0 && a.busGraph.nodes.get('sound').level.gain.value === 0.25);
// A change of the voice now comes before it: the steer still to come is written again after it.
a.effect({ sound: 'pad', id: 'p', volume: 0.25, pitch: 2 });
check('a change now keeps the steer to come', ev.filter((x) => x[0] === 'ramp').length === 4
  && same(ev.at(-3).slice(0, 2), ['ramp', 0.25]) && near(ev.at(-1)[2], 20.445) && near(ev.at(-1)[1], 0.5));
// sound-stop with `at` and a fade: the fade begins then, and the source stops after it.
fakeCtx.currentTime = 20.5;
a.effect({ 'sound-stop': 'p', at: 0.02, fade: 0.1 }, false, false, 2.5);
check('sound-stop with at fades out then', near(pad.src.stopped, 20.67) && pad.gain.gain.value === 0);
// Another sound under a playing voice's id: the old one stops when the new one starts.
a.effect({ sound: 'pad', id: 'q' });
await settle();
const q = live([...a.nodes.keys()].at(-1));
fakeCtx.currentTime = 20.62;
a.effect({ sound: 'lead', id: 'q', at: 0 }, false, false, 2.625);
await settle();
check('a replaced voice stops when the new one starts', near(q.src.stopped, 20.685) && near(started.at(-1).when, 20.675));
// Stopped at once while it waits for its `at`: it never plays.
a.effect({ 'sound-stop': 'q' });
check('a voice stopped before its start never plays', near(started.at(-1).stopped, 20.62));
fakeCtx.currentTime = 20.25;
a.effect({ sound: 'kick', at: 0 }, false, false);
await settle();
check('a turn-based game times at from now', near(started.at(-1).when, 20.3));
fakeCtx.currentTime = 10;

// sound-make: a sound from samples, played under its name instead of a file.
a.effect({ 'sound-make': 'blip', rate: 8000, channels: 2, samples: [0.5, -0.5, 0.25, 2] });
a.effect({ sound: 'blip' });
await settle();
const blip = started.at(-1).buffer;
check('a made sound plays from its samples', blip?.made && blip.sampleRate === 8000 && blip.length === 2
  && same([...blip.getChannelData(0)], [0.5, 0.25]) && same([...blip.getChannelData(1)], [-0.5, 1]));
check('and fetches no file', !fetched.some((f) => f.includes('blip')));
a.effect({ 'sound-make': 'blip', samples: [0.125] });
a.effect({ sound: 'blip', id: 'b' });
await settle();
check('making it again replaces it', same([...started.at(-1).buffer.getChannelData(0)], [0.125]));
a.effect({ 'sound-make': 'blip', samples: [] });
await settle();
check('a bad sound-make is noted', logs.some((l) => l.includes('sound-make: "blip" has 0 samples')));

// A made sound as music: looped, its length known from the samples, so input.music.pos wraps exactly.
a.effect({ 'sound-make': 'song', rate: 22050, channels: 1, samples: new Array(33075).fill(0.5) }); // 1.5 s
fakeCtx.currentTime = 100;
a.effect({ music: 'song' });
await settle();
const song = started.at(-1);
check('a made sound plays as music, looped, with no file', song.loop && song.buffer?.made && song.buffer.duration === 1.5 && !fetched.some((f) => f.includes('song')));
check('input.music starts at 0', same(a.music(), { name: 'song', pos: 0, playing: true }));
fakeCtx.currentTime = 101.75;
check('input.music wraps at the made sound\'s length', same(a.music(), { name: 'song', pos: 0.25, playing: true }));
a.effect({ 'sound-make': 'song', rate: 22050, channels: 1, samples: [0.1] });
check('making it again leaves the playing track alone', a.music().pos === 0.25 && a.nodes.size > 0 && song.stopped === null);
a.effect({ music: null });
fakeCtx.currentTime = 10;

// A voice with pos is panned to its side of the listener, and follows a listener effect.
a.effect({ sound: 'engine', id: 'placed', loop: true, pos: [3, 0, 0] });
await settle();
const placed = live([...a.nodes.keys()].at(-1));
check('a sound with pos pans to its side', placed.panner.pan.value === 1);
a.effect({ listener: [0, 0, 0], target: [1, 0, 0] });
check('a listener effect steers it', Math.abs(placed.panner.pan.value) < 1e-6);

a.close();
a.effect({ music: 'theme' });
await settle();
check('closed for good', a.nodes.size === 0);


// A recording and a restart: whenever it comes, the new start hears nothing of it.
{
  const a = new GameAudio({ url: (p) => p, log: () => {} });
  a.unlock?.();
  fakeCtx.state = 'running';
  let made, stops = 0;
  a.busGraph.record = () => new Promise((ok, no) => { made = { ok, no }; });
  const tape = () => ({ stop: () => { stops++; }, ended: Promise.resolve(new Int16Array(4)) });
  const ask = async (then) => {
    made = null;
    const r = a.record('b', 'master', 1);
    while (!made) await new Promise((ok) => setTimeout(ok));
    then();
    return r;
  };
  const kept = await ask(() => made.ok(tape()));
  check('a recording gives its file', (await kept.ended).wav.length === 44 + 8 && !a.stopRecording('b'));
  check('a restart while it starts ends it', (await ask(() => { a.stopVoices(); made.ok(tape()); })) === null && stops === 1);
  check('nor is its error told', (await ask(() => { a.stopVoices(); made.no(new Error('x')); })) === null);
  let end;
  const cut = await ask(() => made.ok({ ...tape(), ended: new Promise((ok) => { end = ok; }) }));
  a.stopVoices();
  end(new Int16Array(4));
  check('nor its file', (await cut.ended) === null && stops === 2);
}

console.log(`audio: ${cases - failed}/${cases} passed`);
if (failed) process.exit(1);
