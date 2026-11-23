// node web/audio.test.mjs: the volume effect's levels in web/audio.js, the
// same cases as src/audio.rs (volume_levels, volume_effect_keeps_levels).
import { GameAudio, isOneShot, isVolumeEffect, voiceId, withLevels } from './audio.js';

let failed = 0, cases = 0;
const check = (what, ok) => {
  cases++;
  if (!ok) { failed++; console.log(`FAIL ${what}`); }
};
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

const start = { master: 1, music: 1, sound: 1 };
let r = withLevels(start, { master: 0.5, music: 0.25 });
check('named groups change', same(r.levels, { master: 0.5, music: 0.25, sound: 1 }) && r.note === null);
r = withLevels(r.levels, { sound: 7, master: -1 });
check('left-out groups stay, levels clamp', same(r.levels, { master: 0, music: 0.25, sound: 1 }));
const l = r.levels;
r = withLevels(l, { sfx: 0.5, music: 'loud', sound: 0.5 });
check('bad entries are reported', r.note.includes('"sfx"') && r.note.includes('"music"'));
check('the rest still apply', same(r.levels, { ...l, sound: 0.5 }));
r = withLevels(l, 0.5);
check('not a map: unchanged, with a note', same(r.levels, l) && r.note !== null);
check('start levels unchanged', same(start, { master: 1, music: 1, sound: 1 }));

check('volume effect', isVolumeEffect({ volume: { music: 0.5 } }));
check('a sound with a volume is not', !isVolumeEffect({ sound: 'hit', volume: 0.5 }));
check('a music with a volume is not', !isVolumeEffect({ music: 'theme', volume: 0.5 }));

const logs = [];
const a = new GameAudio({ gameUrl: 'http://x/', log: (m) => logs.push(m) });
a.volume({ volume: { music: 0.5 } });
a.volume({ volume: { master: 0.8 } });
check('levels add up', same(a.levels, { master: 0.8, music: 0.5, sound: 1 }));
check('music gain uses music and master', Math.abs(a.musicGain(0.5) - 0.2) < 1e-9);
a.volume({ volume: { sfx: 1 } });
a.volume({ volume: { sfx: 1 } });
check('a bad volume effect is logged once', logs.length === 1);

// Voices (src/audio.rs parse_voices, voices_by_id).
check('a loop is its own voice', voiceId({ sound: 'rain', loop: true }) === 'rain');
check('an id names the voice', voiceId({ sound: 'engine', id: 'car', loop: true }) === 'car');
check('a number is an id', voiceId({ sound: 'hit', id: 3 }) === '3');
check('a plain sound is a one-shot', isOneShot({ sound: 'hit' }) && !isOneShot({ sound: 'hit', id: 'x' }));

// A fake WebAudio, enough to follow what the voices do.
const params = () => ({
  value: 0, events: [],
  setValueAtTime(v) { this.value = v; this.events.push(['set', v]); },
  linearRampToValueAtTime(v, t) { this.events.push(['ramp', v, t]); this.value = v; },
  cancelScheduledValues() {},
});
const started = [];
const node = (extra) => ({ connect(n) { return n; }, ...extra });
globalThis.AudioContext = class {
  constructor() { this.state = 'running'; this.currentTime = 10; this.destination = node({}); }
  resume() { return Promise.resolve(); }
  createBufferSource() {
    const src = node({ playbackRate: params(), loop: false, stopped: null });
    src.start = () => started.push(src);
    src.stop = (t) => { src.stopped = t ?? 0; };
    return src;
  }
  createGain() { return node({ gain: params() }); }
  createStereoPanner() { return node({ pan: params() }); }
  decodeAudioData() { return Promise.resolve({ fake: true }); }
};
globalThis.fetch = async () => ({ ok: true, arrayBuffer: async () => new ArrayBuffer(4) });
const tick = () => new Promise((r) => setTimeout(r, 0));

const b = new GameAudio({ gameUrl: 'http://x/', log: (m) => logs.push(m) });
b.sound({ sound: 'rain', loop: true }); // before unlock: waits
await tick();
check('a loop waits for unlock', started.length === 0 && b.voices.has('rain'));
b.sound({ sound: 'hit', id: 'h' }); // a one-shot voice before unlock is dropped
b.unlock();
await tick();
check('unlock starts the waiting loop', started.length === 1 && started[0].loop === true);
check('the dropped one-shot voice is gone', !b.voices.has('h') || b.voices.get('h').ended);
b.sound({ sound: 'engine', id: 'car', loop: true, fade: 0.5 });
await tick();
const car = b.voices.get('car');
check('a fade starts at silence', same(car.gain.gain.events[0], ['set', 0]) && car.gain.gain.events[1][2] === 10.5);
b.sound({ sound: 'engine', id: 'car', loop: true, pitch: 1.5, pan: -0.5, volume: 0.5 });
check('the same id steers it live', started.length === 2 && car.src.playbackRate.value === 1.5 && car.panner.pan.value === -0.5 && car.gain.gain.value === 0.5);
b.volume({ volume: { sound: 0.5 } });
check('the levels reach live voices', car.gain.gain.value === 0.25);
b.stop({ 'sound-stop': 'car', fade: 0.3 });
check('sound-stop fades it out', car.src.stopped === 10.3 && car.gain.gain.value === 0 && !b.voices.has('car'));
b.sound({ sound: 'horn', id: 'x' });
await tick();
const horn = b.voices.get('x').src;
b.sound({ sound: 'bell', id: 'x' });
check('another sound under an id replaces it', horn.stopped != null && b.voices.get('x').name === 'bell');
b.stopVoices();
check('a restart stops every voice', b.voices.size === 0 && started[0].stopped != null);
b.stop({ 'sound-stop': [1] });
check('a bad sound-stop is logged', logs.at(-1).includes('bad sound-stop'));

// Music crossfade.
b.music({ music: 'theme' });
await tick();
const theme = b.track;
b.music({ music: 'boss', fade: 1.5 });
await tick();
check('the old track fades out', theme.source.stopped === 11.5 && theme.gain.gain.value === 0);
check('the new one fades in', same(b.track.gain.gain.events[0], ['set', 0]) && b.track.gain.gain.events[1][2] === 11.5);

console.log(`audio: ${cases - failed}/${cases} passed`);
if (failed) process.exit(1);
