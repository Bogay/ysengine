// node web/video.test.mjs: the page's videos (web/video.js) on the engine's
// play state (crates/gay-core/src/videos.rs in web/engine): the tick clock,
// input.videos, elements kept at the video's time, frames copied into the
// renderer, stops and rollback frames. Fake <video> elements and renderer.
// Skipped when web/engine/pkg is not built (scripts/build-web.sh).
import { readFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { PageVideos, sync, DRIFT, STILL_MS, gameVideoEffect, gameVideoTick } from './video.js';
import { loadEngine } from './wasm.js';
import { skip } from './test-skip.mjs';

if (!existsSync(new URL('engine/pkg/gay_engine_web_bg.wasm', import.meta.url))) {
  skip('web-pkg', 'web/engine/pkg is not built (scripts/build-web.sh)');
  process.exit(0);
}
globalThis.fetch = async (url) => {
  const bytes = await readFile(new URL(url));
  return { ok: true, arrayBuffer: async () => bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) };
};
const module = await loadEngine();

let failed = 0, cases = 0;
// Key order aside: the module's maps aren't ordered as written.
const sorted = (x) => JSON.stringify(x, (_, v) => (v && typeof v === 'object' && !Array.isArray(v) ? Object.fromEntries(Object.entries(v).sort()) : v));
const eq = (label, got, want) => {
  cases++;
  if (sorted(got) === sorted(want)) return;
  failed++;
  console.log(`FAIL ${label}: ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
};

/** A <video> element enough for video.js. */
class FakeVideo {
  constructor() {
    Object.assign(this, { paused: true, loop: false, seeking: false, currentTime: 0, readyState: 0, videoWidth: 0, videoHeight: 0, duration: NaN, src: '', on: {}, plays: 0 });
  }
  addEventListener(name, f) { this.on[name] = f; }
  play() { this.paused = false; this.plays++; return Promise.resolve(); }
  pause() { this.paused = true; }
  removeAttribute(a) { if (a === 'src') this.src = ''; }
  load() {}
  /** The file arrived: its size and length are known, and a frame shows. */
  arrive(w, h, secs) {
    Object.assign(this, { videoWidth: w, videoHeight: h, duration: secs, readyState: 4 });
    this.on.loadedmetadata?.();
    this.on.durationchange?.();
  }
}

const els = [];
const logs = [];
let ms = 0;
const clock = () => ms;
const v = new PageVideos({
  module,
  clock,
  assetUrl: (file) => new URL(`assets/${file}`, 'https://game.example/'),
  log: (m) => logs.push(m),
  element: () => { const e = new FakeVideo(); els.push(e); return e; },
});
const copied = [], dropped = [];
const renderer = {
  live: new Set(),
  videoFrame(id, el) { copied.push([id, el.currentTime]); this.live.add(id); return true; },
  hasLiveImage(id) { return this.live.has(id); },
  dropImage(id) { dropped.push(id); this.live.delete(id); },
};

// Playing starts its sound (the page's mixer tries the file beside it).
eq('play', v.effect({ video: 'intro', file: 'clips/intro.webm' }), [{ 'sound-stop': 'video:intro' }, { sound: 'clips/intro', id: 'video:intro', volume: 1 }]);
eq('tick', v.tick(0.5), []);
eq('input before the file came', v.input(), { intro: { time: 0.5, length: null, playing: true, paused: false, ended: false, loop: false, size: null } });
v.draw(renderer);
const el = els[0];
eq('one element, at its file', [els.length, el.src], [1, 'https://game.example/assets/clips/intro.webm']);
eq('it plays, moved to the time', [el.paused, el.currentTime], [false, 0.5]);
eq('no frame before the file came', copied, []);
el.arrive(64, 48, 2);
eq('read, but not in the state between ticks', v.input().intro.length, null);
v.tick(0);
eq('its size and length from the next tick', v.input().intro.length === 2 && JSON.stringify(v.input().intro.size), '[64,48]');
v.draw(renderer);
eq('the frame is copied', copied, [['intro', 0.5]]);
v.draw(renderer);
eq('not again while it shows the same time', copied.length, 1);
// A playing element drifts a little before it is moved.
v.tick(0.1);
v.draw(renderer);
eq('small drift: left to play', el.currentTime, 0.5);
v.tick(1.0);
v.draw(renderer);
eq('large drift: moved', el.currentTime, 1.6);
// It ends at its length; a paused one follows the time exactly.
v.tick(1.0);
eq('ended', [v.input().intro.time, v.input().intro.ended, v.input().intro.playing], [2, true, false]);
v.draw(renderer);
eq('ended: paused at the end', [el.paused, el.currentTime], [true, 2]);
// A rollback frame brings back the time, and the element follows.
v.effect({ video: 'intro', seek: 0.25 });
const frame = v.snapshot();
v.tick(0.5);
v.restore(frame);
eq('restored', v.input().intro.time, 0.25);
frame.free();
// Stop: the picture and the element go.
v.effect({ video: 'intro', stop: true });
eq('stopped', v.input(), undefined);
v.draw(renderer);
eq('dropped', [dropped, el.src], [['intro'], '']);
eq('no problems said', logs, []);

// Rollback across a video's start, and a frame from before its length was read.
const els2 = els.length;
v.effect({ video: 'r', file: 'r.webm', loop: true });
const early = v.snapshot();          // before the length: none
v.draw(renderer);
const rel = els[els.length - 1];
rel.arrive(64, 48, 2);
v.tick(1.5);
eq('loop length in', v.input().r.length, 2);
const before = v.snapshot();
v.restore(early);
v.tick(0);
eq('the length comes back after a restore', v.input().r.length, 2);
v.tick(2.75);
eq('and it loops again', v.input().r.time, 0.75);
// Back to before it started, and the same tick starts it again.
const none = new module.VideoSet().snapshot();
v.restore(none);
v.effect({ video: 'r', file: 'r.webm', loop: true });
dropped.length = 0;
v.draw(renderer);
eq('same file again: element and picture kept', [els.length - els2, dropped], [1, []]);
eq('the element loops as the video does', rel.loop, true);
for (const f of [early, before, none]) f.free();
// Another file under the same id: the old element's late size is ignored.
v.effect({ video: 'r', file: 'other.webm' });
rel.on.loadedmetadata();
v.tick(0);
eq('a late read of the old file: ignored', v.input().r.length, null);
v.effect({ video: 'r', stop: true });
v.draw(renderer);

// A length the browser learns later (durationchange).
v.effect({ video: 'live', file: 'live.webm' });
v.draw(renderer);
const lel = els[els.length - 1];
lel.arrive(64, 48, Infinity);
v.tick(0);
eq('no length yet', v.input().live.length, null);
lel.duration = 3;
lel.on.durationchange();
v.tick(0);
eq('then its length', v.input().live.length, 3);

// The element plays only while the tick clock moves.
ms = 1000;
v.tick(0.1);
v.draw(renderer);
eq('moving: plays', lel.paused, false);
ms = 1000 + STILL_MS + 1;
v.draw(renderer);
eq('still (no tick since): paused', lel.paused, true);
v.tick(0.1);
v.draw(renderer);
eq('moving again: plays', lel.paused, false);
v.pause();
eq('pause(): every element stops', lel.paused, true);
// Ticks further apart than STILL_MS (a slow hosted game): the element stops
// where it got to, not back at the tick's time.
ms = 5000;
v.tick(0.1);
v.draw(renderer);
lel.currentTime += 0.2;              // it played on
ms = 5000 + STILL_MS + 1;
v.draw(renderer);
eq('still: stopped where it got to', [lel.paused, Math.round((lel.currentTime - v.input().live.time) * 10) / 10], [true, 0.2]);

// A hosted game's pictures go under its scope.
copied.length = 0;
renderer.live.clear();
v.draw(renderer, '\u0001h\u0001');
eq('scoped name', copied.map((c) => c[0]), ['\u0001h\u0001live']);
v.effect({ video: 'live', stop: true });
dropped.length = 0;
v.draw(renderer, '\u0001h\u0001');
eq('dropped under its scope', dropped, ['\u0001h\u0001live']);
eq('still no problems said', logs, []);

// Close: elements and pictures go, and later calls do nothing.
const c = new PageVideos({ module, assetUrl: (f) => f, log: () => {}, element: () => new FakeVideo(), clock });
c.effect({ video: 'x', file: 'x.webm' });
c.draw(renderer, 'p/');
dropped.length = 0;
c.close(renderer, 'p/');
c.close(renderer, 'p/');
eq('closed: its picture dropped once', dropped, ['p/x']);
eq('closed: calls do nothing', [c.effect({ video: 'y', file: 'y.webm' }), c.tick(1), c.input(), c.snapshot()], [[], [], undefined, null]);
c.draw(renderer);
c.restore(null);
c.reset();

// What web/engine.js's Game calls.
const game = { logs: [], fx: [], log(m) { this.logs.push(m); }, config: {}, audio: { effect: (f) => game.fx.push(f) }, assetUrl: (f) => f };
gameVideoEffect(game, { video: 'intro', play: 'a.webm' }, () => null);
eq('no module: dropped and said', [game.videos, game.logs.length], [undefined, 1]);
const quiet = { dt: 1 };
gameVideoTick(game, quiet, 1);
eq('no videos: input as it was', quiet, { dt: 1 });
game.videos = new PageVideos({ module, assetUrl: (f) => f, log: () => {}, element: () => new FakeVideo() });
gameVideoEffect(game, { video: 'intro', play: 'a.webm' }, () => module);
const ticked = { dt: 0.5 };
gameVideoTick(game, ticked, 0.5);
eq('a tick puts the video in input', ticked.videos?.intro?.time, 0.5);

// sync on its own.
const e = new FakeVideo();
sync(e, 3, true);
eq('sync plays and moves', [e.paused, e.currentTime], [false, 3]);
e.currentTime = 3 + DRIFT / 2;
sync(e, 3, true);
eq('sync lets a little drift be', e.currentTime, 3 + DRIFT / 2);
sync(e, 1, false);
eq('sync pauses at the time', [e.paused, e.currentTime], [true, 1]);
// Round a loop: 0.05 is near 1.95 in a 2 s loop, so it isn't moved.
e.duration = 2;
e.currentTime = 0.05;
sync(e, 1.95, true, true);
eq('loop distance goes round', [e.currentTime, e.loop], [0.05, true]);

console.log(failed ? `${failed} of ${cases} failed` : `all ${cases} passed`);
process.exit(failed ? 1 : 0);
