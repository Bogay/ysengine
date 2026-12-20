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

import { loadedEngine } from './wasm.js';

/** How far (seconds) a playing element may drift from the video's time
 *  before it is moved there; a paused one is moved for any change. */
export const DRIFT = 0.25;

/** The `video` effect for a web/engine.js Game: played on the tick clock in
 *  a hidden <video> element, drawn by its id. The game's PageVideos are
 *  made the first time one plays, once the engine's module is loaded. */
export function gameVideoEffect(game, fx, loaded = loadedEngine) {
  const m = loaded();
  if (!m) { game.log('[video] the engine\'s module is not loaded: 1 dropped'); return; }
  game.videos ??= new PageVideos({ module: m, assetUrl: (file) => game.assetUrl(file), log: (msg) => game.log(msg) });
  for (const e of game.videos.effect(fx)) game.effect(e);
}

/** Before a Game's update: its videos move on by dt into input.videos (a
 *  loop starts its sound again), as on the desktop. */
export function gameVideoTick(game, input, dt) {
  if (!game.videos) return;
  for (const e of game.videos.tick(dt)) game.effect(e);
  const v = game.videos.input();
  if (v !== undefined) input.videos = v;
}

export class PageVideos {
  /** `module`: the engine's wasm module; `assetUrl(file)`: the URL of
   *  assets/<file>; `log(msg)`: the console; `element()`: a new <video>
   *  element (tests give their own). */
  constructor({ module, assetUrl, log, element = () => document.createElement('video') }) {
    this.set = new module.VideoSet();
    this.assetUrl = assetUrl;
    this.log = log;
    this.element = element;
    this.els = new Map();   // id -> {el, file, fresh, shown}
  }

  /** One `video` effect; returns the effects it made (sounds). */
  effect(fx) {
    this.set.take(JSON.stringify(fx));
    return this.takeOut();
  }

  /** Before an update: move the videos on by dt; returns the effects that
   *  made (a loop starts its sound again). */
  tick(dt) {
    this.set.tick(dt);
    return this.takeOut();
  }

  /** input.videos, or undefined with none. */
  input() {
    const v = this.set.input();
    return v === undefined ? undefined : JSON.parse(v);
  }

  takeOut() { return JSON.parse(this.set.takeOut()); }

  /** A restart: every video stops. */
  reset() { this.set.reset(); }

  /** The videos now, for a rollback frame (free() it when dropped). */
  snapshot() { return this.set.snapshot(); }

  restore(frame) { this.set.restore(frame); }

  /** Before a frame is drawn: forget stopped videos, keep each element at
   *  its video's time, and copy new frames into `renderer` (null: a page
   *  that doesn't draw, which still keeps the elements in step). */
  draw(renderer) {
    for (const id of JSON.parse(this.set.takeDropped())) {
      renderer?.dropImage(id);
      this.forget(id);
    }
    for (const { id, file, time, playing } of JSON.parse(this.set.clips())) {
      let v = this.els.get(id);
      if (v && v.file !== file) {
        this.forget(id);
        v = undefined;
      }
      v ??= this.open(id, file);
      if (!v) continue;
      sync(v.el, time, playing);
      if (renderer && v.el.readyState >= 2 && (v.fresh || v.shown !== v.el.currentTime || !renderer.hasLiveImage(id))) {
        if (renderer.videoFrame(id, v.el)) {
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
    const v = { el, file, fresh: true, shown: -1 };
    el.addEventListener('loadedmetadata', () => {
      if (this.els.get(id) === v) this.set.opened(id, el.videoWidth, el.videoHeight, el.duration);
    });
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

  /** The game is gone: stop every element. */
  close() {
    for (const id of [...this.els.keys()]) this.forget(id);
    this.set.free?.();
  }
}

/** Keep element `el` at `time` seconds, playing or not. */
export function sync(el, time, playing) {
  if (playing) {
    if (el.paused) el.play()?.catch?.(() => {});
    if (Math.abs(el.currentTime - time) > DRIFT) el.currentTime = time;
  } else {
    if (!el.paused) el.pause();
    if (Math.abs(el.currentTime - time) > 1e-3) el.currentTime = time;
  }
}
