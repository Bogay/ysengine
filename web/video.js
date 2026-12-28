// @ts-check
// Videos in the browser (#908). The play state is the engine's
// (crates/gay-core/src/videos.rs, through web/engine/src/video.rs's VideoSet): each
// video's time moves with the ticks, as on the desktop, and input.videos
// comes from it. This file plays each video in a hidden <video> element of
// its own, keeps it at that time, and copies its frames into the renderer
// (Renderer.videoFrame), which draws them by the video's id like an image.
//
// The page reads the files, so a video's size and length reach the state
// once its element has read them (VideoSet.opened): until then
// input.videos has no length, and a video can't end.

import { PAGE_EFFECTS } from './effects.js';
import { loadedEngine } from './wasm.js';

/** How far (seconds) a playing element may drift from the video's time
 *  before it is moved there; a paused one is moved for any change. */
export const DRIFT = 0.25;

/** How long (ms) a video's time may stand still before its element stops
 *  playing: longer than a frame drawn between two ticks. */
export const STILL_MS = 250;

/** The `video` effect for a web/engine.js Game: played on the tick clock in
 *  a hidden <video> element, drawn by its id. The game's PageVideos are
 *  made the first time one plays, once the engine's module is loaded. */
export function gameVideoEffect(game, fx, loaded = loadedEngine) {
  const m = loaded();
  if (!m) { game.log('[video] the engine\'s module is not loaded: 1 dropped'); return; }
  game.videos ??= new PageVideos({ module: m, assetUrl: (file) => game.assetUrl(file), log: (msg) => game.log(msg) });
  for (const e of game.videos.effect(fx)) PAGE_EFFECTS.audio(game, e);
}

/** Before a Game's update: its videos move on by dt into input.videos (a
 *  loop starts its sound again), as on the desktop. */
export function gameVideoTick(game, input, dt) {
  if (!game.videos) return;
  for (const e of game.videos.tick(dt)) PAGE_EFFECTS.audio(game, e);
  const v = game.videos.input();
  if (v !== undefined) input.videos = v;
}

export class PageVideos {
  /** `module`: the engine's wasm module; `assetUrl(file)`: the URL of
   *  assets/<file>; `log(msg)`: the console; `element()`: a new <video>
   *  element and `clock()`: milliseconds now (tests give their own). */
  constructor({ module, assetUrl, log, element = () => document.createElement('video'), clock = () => performance.now() }) {
    this.set = new module.VideoSet();
    this.assetUrl = assetUrl;
    this.log = log;
    this.element = element;
    this.clock = clock;
    this.els = new Map();   // id -> {el, file, fresh, shown, time, movedAt}
    this.meta = new Map();  // file -> {w, h, length}: what this page read of it
    this.closed = false;    // close(): the wasm state is freed, and every call does nothing
  }

  /** One `video` effect; returns the effects it made (sounds). */
  effect(fx) {
    if (this.closed) return [];
    this.set.take(JSON.stringify(fx));
    return this.takeOut();
  }

  /** Before an update: the sizes and lengths read since go in (between
   *  ticks, never during one), then the videos move on by dt; returns the
   *  effects that made (a loop starts its sound again). */
  tick(dt) {
    if (this.closed) return [];
    for (const c of JSON.parse(this.set.clips())) {
      const m = !c.known && this.meta.get(c.file);
      if (m) this.set.opened(c.id, c.file, m.w, m.h, m.length);
    }
    this.set.tick(dt);
    return this.takeOut();
  }

  /** input.videos, or undefined with none. */
  input() {
    if (this.closed) return undefined;
    const v = this.set.input();
    return v === undefined ? undefined : JSON.parse(v);
  }

  takeOut() { return JSON.parse(this.set.takeOut()); }

  /** A restart: every video stops. */
  reset() { if (!this.closed) this.set.reset(); }

  /** The videos now, for a rollback frame (free() it when dropped). */
  snapshot() { return this.closed ? null : this.set.snapshot(); }

  /** Back to a rollback frame's videos. A length that frame lacked comes
   *  back at the next tick, from what the page read. */
  restore(frame) { if (!this.closed) this.set.restore(frame); }

  /** Before a frame is drawn: forget stopped videos, keep each element at
   *  its video's time, and copy new frames into `renderer` (null: none),
   *  named `prefix` + the video's id (a hosted game's scope, web/host.js). */
  draw(renderer, prefix = '') {
    if (this.closed) return;
    const clips = JSON.parse(this.set.clips());
    const now = new Map(clips.map((c) => [c.id, c]));
    for (const id of JSON.parse(this.set.takeDropped())) {
      // Stopped and started again with the same file (a rollback across its
      // start): its element and picture stay.
      if (now.has(id) && this.els.get(id)?.file === now.get(id).file) continue;
      renderer?.dropImage(prefix + id);
      this.forget(id);
    }
    const ms = this.clock();
    for (const { id, file, time, playing, loop } of clips) {
      let v = this.els.get(id);
      if (v && v.file !== file) {
        this.forget(id);
        v = undefined;
      }
      v ??= this.open(id, file);
      if (!v) continue;
      // The element plays only while the tick clock moves (not in a
      // turn-based game between updates, nor when updates stop).
      if (v.time !== time) { v.time = time; v.movedAt = ms; }
      const still = ms - v.movedAt >= STILL_MS;
      sync(v.el, time, playing && !still, loop, still);
      const name = prefix + id;
      if (renderer && v.el.readyState >= 2 && !v.el.seeking && (v.fresh || v.shown !== v.el.currentTime || !renderer.hasLiveImage(name))) {
        if (renderer.videoFrame(name, v.el)) {
          v.fresh = false;
          v.shown = v.el.currentTime;
        }
      }
    }
  }

  /** A hidden element for video `id` playing assets/<file>, or null when
   *  the file has no URL. */
  open(id, file) {
    const url = this.assetUrl(file);
    if (!url) { this.log(`[video] ${id}: no file assets/${file}`); return null; }
    const el = this.element();
    // The sound plays through the game's mixer (the file beside it), not the element.
    el.muted = true;
    el.playsInline = true;
    el.preload = 'auto';
    el.crossOrigin = 'anonymous';
    const v = { el, file, fresh: true, shown: -1, time: undefined, movedAt: 0 };
    // Its size and length, kept for the next tick (a file whose length
    // the browser learns later says so with durationchange).
    const read = () => {
      if (this.els.get(id) === v && Number.isFinite(el.duration) && el.duration >= 0) {
        this.meta.set(file, { w: el.videoWidth, h: el.videoHeight, length: el.duration });
      }
    };
    el.addEventListener('loadedmetadata', read);
    el.addEventListener('durationchange', read);
    el.addEventListener('error', () => {
      if (this.els.get(id) === v) this.log(`[video] ${id}: assets/${file}: ${el.error?.message || 'the browser can\'t play it'}`);
    });
    // A new frame to copy (where the browser says so; else each draw compares the time).
    const watch = () => el.requestVideoFrameCallback?.(() => {
      if (this.els.get(id) !== v) return;
      v.fresh = true;
      watch();
    });
    watch();
    el.addEventListener('seeked', () => { if (this.els.get(id) === v) v.fresh = true; });
    el.src = String(url);
    this.els.set(id, v);
    return v;
  }

  forget(id) {
    const v = this.els.get(id);
    if (!v) return;
    this.els.delete(id);
    v.el.pause();
    v.el.removeAttribute('src');
    v.el.load();
  }

  /** The game stopped updating (paused, quit): every element stops where
   *  it is; the next draw plays them again. */
  pause() {
    for (const v of this.els.values()) if (!v.el.paused) v.el.pause();
  }

  /** The game is gone: stop every element, and drop its pictures from
   *  `renderer` (named `prefix` + id, as draw named them). Later calls do
   *  nothing. */
  close(renderer = null, prefix = '') {
    if (this.closed) return;
    this.closed = true;
    for (const id of [...this.els.keys()]) {
      renderer?.dropImage(prefix + id);
      this.forget(id);
    }
    this.set.free?.();
    this.set = null;
  }
}

/** Keep element `el` at `time` seconds, playing or not, looping or not.
 *  `still`: the tick clock stopped, so it stops where it is, moved only
 *  when it is more than DRIFT off (as a playing one). A looping element's
 *  distance counts round the loop. */
export function sync(el, time, playing, loop = false, still = false) {
  if (el.loop !== loop) el.loop = loop;
  const length = Number.isFinite(el.duration) && el.duration > 0 ? el.duration : undefined;
  let off = Math.abs(el.currentTime - time);
  if (loop && length) off = Math.min(off, length - off);
  if (playing) {
    if (el.paused) el.play()?.catch?.(() => {});
    if (off > DRIFT) el.currentTime = time;
  } else {
    if (!el.paused) el.pause();
    if (off > (still ? DRIFT : 1e-3)) el.currentTime = time;
  }
}
