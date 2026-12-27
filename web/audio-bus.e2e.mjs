// node web/audio-bus.e2e.mjs: the audio buses (web/audio-bus.js) in a real
// browser's Web Audio, rendered offline (an OfflineAudioContext, so no sound
// card is needed): a lowpass on a bus muffles a high tone, a delay echoes,
// a compressor turns a loud tone down as the desktop's does, a reverb plays
// its impulse, a send reaches the bus it names, a meter reads a bus, a recording keeps its samples, a level reaches a bus, and music ducks while something plays on the bus
// that ducks it. web/audio-bus.test.mjs checks the same code on a fake Web
// Audio; this one checks the real nodes do what it asks of them.
//
// Needs Playwright with Chromium.
import { createServer } from 'node:http';
import { createRequire } from 'node:module';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';

const require = createRequire(import.meta.url);
const { chromium } = require('playwright');
const web = fileURLToPath(new URL('.', import.meta.url));

let tapAsked = 0;
const server = createServer(async (req, res) => {
  const path = new URL(req.url, 'http://x').pathname;
  if (path === '/') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end('<!doctype html><script type="module">import { Buses } from "./audio-bus.js"; window.Buses = Buses;</script>');
    return;
  }
  // The recorder's first load fails, as on a bad connection.
  if (path === '/audio-tap.js' && !tapAsked++) { res.writeHead(503).end(); return; }
  try {
    const body = await readFile(`${web}${path.slice(1)}`);
    res.writeHead(200, { 'content-type': 'text/javascript' });
    res.end(body);
  } catch {
    res.writeHead(404).end();
  }
}).listen(0);
const port = server.address().port;

// A render that never finishes fails the check rather than holding it up.
const limit = setTimeout(() => { console.log('FAIL audio buses: no result in 60 s'); process.exit(1); }, 60_000);
limit.unref();
const browser = await chromium.launch();
let failed = 0;
try {
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${port}/`);
  await page.waitForFunction(() => window.Buses);
  const r = await page.evaluate(async () => {
    const rate = 48000, secs = 3;
    const ctx = new OfflineAudioContext(1, rate * secs, rate);
    const b = new window.Buses(() => ctx);
    const none = { highpass: null, lowpass: null, compressor: null, delay: null, reverb: null };
    b.define([
      { name: 'master', parent: null, volume: 1, level: 1, effects: none, duck: null },
      { name: 'music', parent: 'master', volume: 1, level: 1, effects: none, duck: { by: 'voice', to: 0.25, attack: 0.05, release: 0.1 } },
      { name: 'sound', parent: 'master', volume: 1, level: 1, effects: none, duck: null },
      { name: 'voice', parent: 'sound', volume: 1, level: 1, effects: none, duck: null },
    ]);
    // Music: a 220 Hz tone all along; a silent "line" on voice from 1 s to 2 s.
    const tone = (f, bus, from, to) => {
      const o = ctx.createOscillator();
      o.frequency.value = f;
      const g = ctx.createGain();
      g.gain.value = 0.5;
      o.connect(g).connect(b.input(bus));
      o.start(from);
      o.stop(to);
      return o;
    };
    tone(220, 'music', 0, secs);
    const line = ctx.createConstantSource();
    line.offset.value = 0;
    line.connect(b.input('voice'));
    const done = b.playing('voice', 1);
    // The page hears 'ended' late in an offline render: stop counting at 2 s by hand.
    ctx.suspend(2).then(() => { done(); ctx.resume(); });
    line.start(1);
    line.stop(2);
    const buf = await ctx.startRendering();
    const d = buf.getChannelData(0);
    const rms = (a, z) => {
      let s = 0;
      for (let i = a * rate; i < z * rate; i++) s += d[i] * d[i];
      return Math.sqrt(s / ((z - a) * rate));
    };
    // Filters and echo on a second context (the first is spent).
    const c2 = new OfflineAudioContext(1, rate * 2, rate);
    const b2 = new window.Buses(() => c2);
    b2.define([{ name: 'world', parent: 'master', volume: 1, level: 1, effects: { ...none, lowpass: { freq: 600, q: Math.SQRT1_2 } }, duck: null },
               { name: 'cave', parent: 'master', volume: 0.5, level: 1, effects: { ...none, delay: { time: 0.25, feedback: 0.5, mix: 0.5 } }, duck: null }]);
    const hiss = c2.createOscillator();
    hiss.frequency.value = 6000;
    hiss.connect(b2.input('world'));
    hiss.start(0);
    hiss.stop(1);
    const click = c2.createBuffer(1, 48, rate);
    click.getChannelData(0).fill(1);
    const cs = c2.createBufferSource();
    cs.buffer = click;
    cs.connect(b2.input('cave'));
    cs.start(1.2);
    const buf2 = await c2.startRendering();
    const e = buf2.getChannelData(0);
    let s = 0;
    for (let i = 0.5 * rate; i < rate; i++) s += e[i] * e[i];
    // Chromium's delay in a loop comes round a render quantum (128 samples) late.
    const peak = (a, z) => { let m = 0; for (let i = a * rate; i < z * rate; i++) m = Math.max(m, Math.abs(e[i])); return m; };
    // The compressor and the reverb on a third. The reverb's impulse here is
    // one echo of 0.5 at 50 ms (the game's is crates/gay-dsp's, from the
    // wasm module): the convolver must play it as it is, not normalised.
    const c3 = new OfflineAudioContext(1, rate * 2, rate);
    const echo = () => { const a = new Float32Array(rate / 10); a[rate / 20] = 0.5; return a; };
    const b3 = new window.Buses(() => c3, echo);
    b3.define([{ name: 'loud', parent: 'master', volume: 1, level: 1, duck: null,
                 effects: { ...none, compressor: { threshold: -30, knee: 0, ratio: 20, attack: 0.001, release: 0.1 } } },
               { name: 'hall', parent: 'master', volume: 1, level: 1, duck: null,
                 effects: { ...none, reverb: { room: 0.5, damp: 0.5, mix: 0.5 } } }]);
    const loud = c3.createOscillator();
    loud.frequency.value = 220;
    const half = c3.createGain();
    half.gain.value = 0.5;
    loud.connect(half).connect(b3.input('loud'));
    loud.start(0);
    loud.stop(1);
    const cs3 = c3.createBufferSource();
    cs3.buffer = click;
    cs3.connect(b3.input('hall'));
    cs3.start(1.2);
    const buf3 = await c3.startRendering();
    const f = buf3.getChannelData(0);
    let q = 0;
    for (let i = 0.5 * rate; i < rate * 0.9; i++) q += f[i] * f[i];
    // A soft knee: the docs' `compressor: -20` (knee 30, ratio 12).
    const c4 = new OfflineAudioContext(1, rate, rate);
    const b4 = new window.Buses(() => c4, echo);
    b4.define([{ name: 'soft', parent: 'master', volume: 1, level: 1, duck: null,
                 effects: { ...none, compressor: { threshold: -20, knee: 30, ratio: 12, attack: 0.003, release: 0.25 } } }]);
    const tone4 = c4.createOscillator();
    tone4.frequency.value = 220;
    const half4 = c4.createGain();
    half4.gain.value = 0.5;
    tone4.connect(half4).connect(b4.input('soft'));
    tone4.start(0);
    const g = (await c4.startRendering()).getChannelData(0);
    let q4 = 0;
    for (let i = 0.6 * rate; i < rate; i++) q4 += g[i] * g[i];
    // Sends: a click dry on its bus, and part of it, after the bus's volume,
    // into another that delays it.
    const c5 = new OfflineAudioContext(1, rate, rate);
    const b5 = new window.Buses(() => c5, echo);
    b5.define([{ name: 'cave', parent: 'master', volume: 1, level: 1, duck: null, sends: {},
                 effects: { ...none, delay: { time: 0.25, feedback: 0, mix: 1 } } },
               { name: 'tr', parent: 'master', volume: 0.5, level: 1, duck: null, sends: { cave: 0.4 }, effects: none }]);
    const cs5 = c5.createBufferSource();
    cs5.buffer = click;
    cs5.connect(b5.input('tr'));
    cs5.start(0.1);
    const h = (await c5.startRendering()).getChannelData(0);
    // A meter: a mono tone at half its volume, read 50 ms apart.
    const c6 = new OfflineAudioContext(2, rate, rate);
    const b6 = new window.Buses(() => c6, echo);
    b6.define([{ name: 'tr', parent: 'master', volume: 0.5, level: 1, duck: null, sends: {}, meter: true, effects: none }]);
    const o6 = c6.createOscillator();
    o6.frequency.value = 480;
    o6.connect(b6.input('tr'));
    o6.start(0);
    o6.stop(0.5);
    const read = [];
    for (const t of [0.4, 0.45, 0.6, 0.65]) c6.suspend(t).then(() => { read.push(b6.levels().tr); c6.resume(); });
    await c6.startRendering();
    // A recording: half a second of a bus at half its volume, and one of
    // master, stopped at 0.6 s (a block or so later).
    const c7 = new OfflineAudioContext(2, rate, rate);
    const b7 = new window.Buses(() => c7, echo);
    b7.define([{ name: 'tr', parent: 'master', volume: 0.5, level: 1, duck: null, sends: {}, effects: none }]);
    const cs7 = c7.createConstantSource();
    cs7.offset.value = 0.5;
    cs7.connect(b7.input('tr'));
    cs7.start(0.1);
    const noTap = await b7.record('tr', 0.5).then(() => null, (e) => e.message);
    const one = await b7.record('tr', 0.5), two = await b7.record('master', 10);
    c7.suspend(0.6).then(async () => { two.stop(); await new Promise((ok) => setTimeout(ok, 50)); c7.resume(); });
    await c7.startRendering();
    const [t1, t2] = [await one.ended, await two.ended];
    return {
      noTap,
      taped: [t1.length, t1[2 * 4000], t1[2 * 4800], t1[2 * 4800 + 1], t1.at(-1), t2.length, t2[2 * 4800]],
      meter: read,
      sentDry: h[0.1 * rate + 10], sent: h[0.35 * rate + 10],
      soft: Math.sqrt(q4 / (0.4 * rate)),
      squashed: Math.sqrt(q / (0.4 * rate)),
      roomDry: f[1.2 * rate + 10], roomWet: f[1.25 * rate + 10],
      full: rms(0.3, 0.9), ducked: rms(1.2, 1.9), back: rms(2.4, 2.9),
      muffled: Math.sqrt(s / (0.5 * rate)),
      dry: e[1.2 * rate + 10], echo: e[1.45 * rate + 10], again: peak(1.7, 1.71),
    };
  });
  const sine = 0.5 / Math.SQRT2;
  const check = (what, ok) => { if (!ok) { failed++; console.log(`FAIL ${what}: ${JSON.stringify(r)}`); } };
  check('music at full before the line', Math.abs(r.full - sine) < 0.01);
  check('music ducked to a quarter while the line plays', Math.abs(r.ducked - sine * 0.25) < 0.01);
  check('music back after the release', Math.abs(r.back - sine) < 0.01);
  check('a 6 kHz tone through a 600 Hz lowpass is all but gone', r.muffled < 0.02 * Math.SQRT1_2);
  check('the click dry, at the bus level', Math.abs(r.dry - 0.25) < 1e-3);
  check('its echo a quarter second later', Math.abs(r.echo - 0.25) < 1e-3);
  check('fed back once', Math.abs(r.again - 0.125) < 1e-3);
  // The desktop's test (crates/gay-desktop/src/audio_bus.rs) has this tone at -5.7 dB.
  const want = sine * 10 ** (-5.7 / 20);
  console.log(`compressor: ${(20 * Math.log10(r.squashed / sine)).toFixed(2)} dB (the desktop: -5.7)`);
  check('the compressor turns the loud tone down as the desktop does', Math.abs(r.squashed / want - 1) < 0.15);
  // And crates/gay-desktop/src/audio_bus.rs's soft-knee test: +0.76 dB.
  console.log(`soft knee: ${(20 * Math.log10(r.soft / sine)).toFixed(2)} dB (the desktop: +0.76)`);
  check('a soft-knee compressor as the desktop\'s', Math.abs(20 * Math.log10(r.soft / sine) - 0.76) < 1);
  check('a reverb at mix 0.5: the dry half', Math.abs(r.roomDry - 0.5) < 1e-3);
  check('and its impulse, not normalised', Math.abs(r.roomWet - 0.25) < 1e-3);
  check('a send leaves the bus itself as it was', Math.abs(r.sentDry - 0.5) < 1e-3);
  check('and reaches the bus it goes to, after the volume', Math.abs(r.sent - 0.2) < 1e-3);
  check('a meter reads the bus after its volume', Math.abs(r.meter[1].peak - 0.5) < 5e-3 && Math.abs(r.meter[1].rms - 0.5 * Math.SQRT1_2) < 5e-3);
  check('and is silent once it is', r.meter[3].peak === 0 && r.meter[3].rms === 0);
  const quarter = Math.round(0.25 * 32767);
  check('a recorder that fails to load says so, and loads the next time', /audio-tap/.test(r.noTap));
  check('a recording is as long as asked, to the sample', JSON.stringify(r.taped.slice(0, 5)) === JSON.stringify([48000, 0, quarter, quarter, quarter]));
  check('and ends when it is stopped', r.taped[5] >= 2 * 0.6 * 48000 && r.taped[5] < 2 * 0.65 * 48000 && r.taped[6] === quarter);
  console.log(failed ? `${failed} failed` : 'audio buses in Chromium: all passed');
} finally {
  await browser.close();
  server.close();
}
if (failed) process.exit(1);
