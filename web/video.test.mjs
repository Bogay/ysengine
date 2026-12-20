// node web/video.test.mjs: the page's videos (web/video.js) on the engine's
// play state (crates/gay-core/src/videos.rs in web/engine): the tick clock,
// input.videos, elements kept at the video's time, frames copied into the
// renderer, stops and rollback frames. Fake <video> elements and renderer.
// Skipped when web/engine/pkg is not built (scripts/build-web.sh).
import { readFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { PageVideos, sync, DRIFT, gameVideoEffect, gameVideoTick } from './video.js';
import { loadEngine } from './wasm.js';

if (!existsSync(new URL('engine/pkg/gay_engine_web_bg.wasm', import.meta.url))) {
  console.log('skip: web/engine/pkg is not built');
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
    Object.assign(this, { paused: true, currentTime: 0, readyState: 0, videoWidth: 0, videoHeight: 0, duration: NaN, src: '', on: {}, plays: 0 });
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
  }
}

const els = [];
const logs = [];
const v = new PageVideos({
  module,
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
eq('its size and length', v.input().intro.length === 2 && JSON.stringify(v.input().intro.size), '[64,48]');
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
// Stop: the picture and the element go.
v.effect({ video: 'intro', stop: true });
eq('stopped', v.input(), undefined);
v.draw(renderer);
eq('dropped', [dropped, el.src], [['intro'], '']);
eq('no problems said', logs, []);

// What web/engine.js's Game calls.
const game = { logs: [], fx: [], log(m) { this.logs.push(m); }, effect(f) { this.fx.push(f); }, assetUrl: (f) => f };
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

console.log(failed ? `${failed} of ${cases} failed` : `all ${cases} passed`);
process.exit(failed ? 1 : 0);
