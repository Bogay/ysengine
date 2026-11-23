// The "sound", "sound-stop" and "music" effects in the browser, with
// WebAudio. Same behaviour as src/audio.rs: assets/<name>.(wav|ogg|mp3),
// volume, pitch and pan for sounds; voices (a sound with an id, or a loop)
// that the same id steers live and sound-stop stops; a looping music track
// that a nil track stops; fades; the "volume" effect's master, music and
// sound levels.
//
// Browsers only start audio after a user gesture, so the AudioContext is
// created and resumed from unlock(), which the engine calls on key and mouse
// presses. Effects that arrive before that are dropped, except music, which
// starts once audio is unlocked, and looping voices, which do too.

const EXTENSIONS = ['wav', 'ogg', 'mp3'];
let ctx = null; // one AudioContext for every game on the page

const num = (v, def, lo, hi) => (Number.isFinite(v) ? Math.min(hi, Math.max(lo, v)) : def);

const GROUPS = ['master', 'music', 'sound'];
const MAX_FADE = 600;
const MIN_RAMP = 0.01; // seconds: a live change this fast doesn't click

/** An id from a string or a number, as src/audio.rs id_of. */
const idOf = (v) => (typeof v === 'string' ? v : Number.isFinite(v) ? String(v) : null);

/** The voice a sound effect is: its id, or its name when it loops without one. */
export const voiceId = (fx) => idOf(fx.id) ?? (fx.loop === true ? fx.sound : null);

/** Is this a one-shot sound effect (not a voice)? A game catching up skips these. */
export const isOneShot = (fx) => typeof fx.sound === 'string' && voiceId(fx) == null;

/** Ramp an AudioParam from where it is now to value over secs. */
function ramp(param, value, secs) {
  const t = ctx.currentTime;
  param.cancelScheduledValues(t);
  param.setValueAtTime(param.value, t);
  param.linearRampToValueAtTime(value, t + Math.max(secs, MIN_RAMP));
}

/** Is this a `volume` effect (and not a sound or music with a volume)? */
export const isVolumeEffect = (fx) => 'volume' in fx && !('sound' in fx) && !('music' in fx);

/**
 * The levels after a `volume` effect's map (src/audio.rs Levels::with): the
 * groups it names change, clamped to 0..1, the rest stay. Returns
 * { levels, note }, with a note for anything it could not use.
 */
export function withLevels(levels, m) {
  if (m == null || typeof m !== 'object' || Array.isArray(m)) {
    return { levels, note: `volume wants a map of levels, like {"music" 0.5}: ${JSON.stringify(m)}` };
  }
  const out = { ...levels };
  const bad = [];
  for (const [k, v] of Object.entries(m)) {
    if (!GROUPS.includes(k)) bad.push(`"${k}" (use master, music or sound)`);
    else if (!Number.isFinite(v)) bad.push(`"${k}" wants a number from 0 to 1, not ${JSON.stringify(v)}`);
    else out[k] = Math.min(1, Math.max(0, v));
  }
  return { levels: out, note: bad.length ? `volume: ${bad.join('; ')}` : null };
}

export class GameAudio {
  constructor({ gameUrl, log }) {
    Object.assign(this, { gameUrl, log });
    this.buffers = new Map(); // name -> Promise<AudioBuffer|null>
    this.track = null;        // { name, volume, fade, source?, gain? }
    this.voices = new Map();  // id -> { name, loop, volume, pitch, pan, src?, gain?, panner?, ended }
    this.muted = false;
    this.closed = false;
    this.levels = { master: 1, music: 1, sound: 1 }; // the volume effect's
    this.warned = new Set(); // volume notes already logged
  }

  musicGain(volume) { return volume * this.levels.music * this.levels.master; }

  soundGain(volume) { return volume * this.levels.sound * this.levels.master; }

  /** The `volume` effect: change the levels; the music follows at once. */
  volume(fx) {
    const { levels, note } = withLevels(this.levels, fx.volume);
    if (note && !this.warned.has(note)) { this.warned.add(note); this.log(note); }
    this.levels = levels;
    if (this.track?.gain) this.track.gain.gain.value = this.musicGain(this.track.volume);
    for (const v of this.voices.values()) if (v.gain) ramp(v.gain.gain, this.soundGain(v.volume), 0);
  }

  /** Call from a user gesture (key or mouse press). */
  unlock() {
    if (this.closed) return;
    if (!ctx) {
      const AC = globalThis.AudioContext ?? globalThis.webkitAudioContext;
      if (!AC) return;
      try { ctx = new AC(); } catch { return; }
    }
    if (ctx.state === 'suspended') ctx.resume().catch(() => {});
    if (this.track && !this.track.source) this.startMusic();
    this.startLoops();
  }

  ready() { return ctx && ctx.state === 'running' && !this.muted && !this.closed; }

  /** Fetch and decode a sound once; null when it is missing or can't be decoded. */
  buffer(name) {
    let p = this.buffers.get(name);
    if (!p) {
      const ext = name.split('.').pop();
      const names = EXTENSIONS.includes(ext) ? [name] : EXTENSIONS.map((x) => `${name}.${x}`);
      p = (async () => {
        for (const file of names) {
          try {
            const r = await fetch(new URL(`assets/${file}`, this.gameUrl));
            if (!r.ok) continue;
            return await ctx.decodeAudioData(await r.arrayBuffer());
          } catch (e) {
            this.log(`sound ${name}: ${e.message ?? e}`);
            return null;
          }
        }
        this.log(`sound ${name}: no assets/${name}.(wav|ogg|mp3)`);
        return null;
      })();
      this.buffers.set(name, p);
    }
    return p;
  }

  async sound(fx) {
    if (typeof fx.sound !== 'string') return;
    const id = voiceId(fx);
    if (id != null) return this.voice(id, fx);
    if (!this.ready()) return;
    const buf = await this.buffer(fx.sound);
    if (!buf || !this.ready()) return;
    const src = ctx.createBufferSource();
    src.buffer = buf;
    src.playbackRate.value = num(fx.pitch, 1, 0.05, 8);
    const gain = ctx.createGain();
    gain.gain.value = num(fx.volume, 1, 0, 4) * this.levels.sound * this.levels.master;
    const pan = num(fx.pan, 0, -1, 1);
    let node = src.connect(gain);
    if (pan !== 0 && ctx.createStereoPanner) {
      const p = ctx.createStereoPanner();
      p.pan.value = pan;
      node = node.connect(p);
    }
    node.connect(ctx.destination);
    src.start();
  }

  /** Start a voice, or steer the one playing under this id. */
  voice(id, fx) {
    for (const [k, v] of this.voices) if (v.ended) this.voices.delete(k);
    const want = {
      name: fx.sound,
      loop: fx.loop === true,
      volume: num(fx.volume, 1, 0, 4),
      pitch: num(fx.pitch, 1, 0.05, 8),
      pan: num(fx.pan, 0, -1, 1),
    };
    const fade = num(fx.fade, 0, 0, MAX_FADE);
    const v = this.voices.get(id);
    if (v && v.name === want.name && v.loop === want.loop) {
      Object.assign(v, want);
      if (v.gain) {
        ramp(v.gain.gain, this.soundGain(v.volume), fade);
        v.src.playbackRate.value = v.pitch;
        if (v.panner) v.panner.pan.value = v.pan;
      }
      return;
    }
    if (v) this.stopVoice(v, 0); // another sound under this id replaces it
    const nv = { ...want, fade, ended: false, src: null, gain: null, panner: null };
    this.voices.set(id, nv);
    this.startVoice(nv);
  }

  async startVoice(v) {
    if (v.src || v.ended) return;
    // Not ready yet: a loop starts on unlock (or unmute), a one-shot is dropped.
    if (!this.ready()) { if (!v.loop) v.ended = true; return; }
    v.src = 'loading';
    const buf = await this.buffer(v.name);
    if (v.ended) return; // stopped while loading
    if (!buf || !this.ready()) { v.src = null; if (!buf || !v.loop) v.ended = true; return; }
    const src = ctx.createBufferSource();
    src.buffer = buf;
    src.loop = v.loop;
    src.playbackRate.value = v.pitch;
    const gain = ctx.createGain();
    const target = this.soundGain(v.volume);
    if (v.fade > 0) {
      gain.gain.setValueAtTime(0, ctx.currentTime);
      gain.gain.linearRampToValueAtTime(target, ctx.currentTime + v.fade);
    } else {
      gain.gain.value = target;
    }
    let node = src.connect(gain);
    if (ctx.createStereoPanner) {
      v.panner = ctx.createStereoPanner();
      v.panner.pan.value = v.pan;
      node = node.connect(v.panner);
    }
    node.connect(ctx.destination);
    src.onended = () => { if (v.src === src) v.ended = true; };
    Object.assign(v, { src, gain });
    src.start();
  }

  /** Looping voices waiting for audio (locked or muted) start now. */
  startLoops() {
    for (const v of this.voices.values()) if (v.loop && !v.src) this.startVoice(v);
  }

  stopVoice(v, fade) {
    v.ended = true;
    const src = v.src;
    if (!src || src === 'loading') return;
    ramp(v.gain.gain, 0, fade);
    try { src.stop(ctx.currentTime + Math.max(fade, MIN_RAMP)); } catch {}
  }

  /** The `sound-stop` effect: stop a voice, or every voice for nil. */
  stop(fx) {
    const which = fx['sound-stop'];
    const id = which == null ? null : idOf(which);
    if (which != null && id == null) {
      this.log(`bad sound-stop effect ${JSON.stringify(fx)} (use a voice id, or nil for every voice)`);
      return;
    }
    const fade = num(fx.fade, 0, 0, MAX_FADE);
    for (const [k, v] of this.voices) {
      if (id == null || k === id) { this.stopVoice(v, fade); this.voices.delete(k); }
    }
  }

  /** Stop every voice at once (the game restarts or goes away). */
  stopVoices() {
    for (const v of this.voices.values()) this.stopVoice(v, 0);
    this.voices.clear();
  }

  music(fx) {
    if (fx.music != null && typeof fx.music !== 'string') {
      this.log(`bad music effect ${JSON.stringify(fx)} (use a track name, or nil to stop)`);
      return;
    }
    const volume = num(fx.volume, 1, 0, 4);
    const fade = num(fx.fade, 0, 0, MAX_FADE);
    if (fx.music != null && this.track?.name === fx.music) {
      this.track.volume = volume;
      if (this.track.gain) ramp(this.track.gain.gain, this.musicGain(volume), fade);
      return;
    }
    // A fade crossfades: the old track fades out while the new one fades in.
    this.stopMusic(fade);
    if (fx.music != null) {
      this.track = { name: fx.music, volume, fade };
      this.startMusic();
    }
  }

  async startMusic() {
    const m = this.track;
    if (!m || m.source || !this.ready()) return;
    m.source = 'loading';
    const buf = await this.buffer(m.name);
    if (this.track !== m) return; // changed while loading
    if (!buf || !this.ready()) { m.source = null; return; }
    m.source = ctx.createBufferSource();
    m.source.buffer = buf;
    m.source.loop = true;
    m.gain = ctx.createGain();
    if (m.fade > 0) {
      m.gain.gain.setValueAtTime(0, ctx.currentTime);
      m.gain.gain.linearRampToValueAtTime(this.musicGain(m.volume), ctx.currentTime + m.fade);
    } else {
      m.gain.gain.value = this.musicGain(m.volume);
    }
    m.source.connect(m.gain).connect(ctx.destination);
    m.source.start();
  }

  stopMusic(fade = 0) {
    const s = this.track?.source;
    if (s && s !== 'loading') {
      if (fade > 0 && this.track.gain) {
        ramp(this.track.gain.gain, 0, fade);
        try { s.stop(ctx.currentTime + fade); } catch {}
      } else {
        try { s.stop(); } catch {}
      }
    }
    this.track = null;
  }

  setMuted(muted) {
    this.muted = muted;
    for (const v of this.voices.values()) {
      if (!muted || !v.src || v.src === 'loading') continue;
      if (v.loop) { try { v.src.stop(); } catch {} v.src = v.gain = v.panner = null; }
      else this.stopVoice(v, 0);
    }
    if (!muted) this.startLoops();
    if (!this.track) return;
    if (muted) {
      const s = this.track.source;
      if (s && s !== 'loading') { try { s.stop(); } catch {} }
      this.track.source = null;
    } else {
      this.startMusic();
    }
  }

  /** The game is going away: stop its music for good. */
  close() { this.stopMusic(); this.stopVoices(); this.closed = true; }
}
