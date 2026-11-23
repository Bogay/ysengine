// The "sound" and "music" effects in the browser, with WebAudio. Same
// behaviour as src/audio.rs: assets/<name>.(wav|ogg|mp3), volume, pitch and
// pan for sounds; a looping music track that a nil track stops; the
// "volume" effect's master, music and sound levels.
//
// Browsers only start audio after a user gesture, so the AudioContext is
// created and resumed from unlock(), which the engine calls on key and mouse
// presses. Effects that arrive before that are dropped, except music, which
// starts once audio is unlocked.

const EXTENSIONS = ['wav', 'ogg', 'mp3'];
let ctx = null; // one AudioContext for every game on the page

const num = (v, def, lo, hi) => (Number.isFinite(v) ? Math.min(hi, Math.max(lo, v)) : def);

const GROUPS = ['master', 'music', 'sound'];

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
    this.track = null;        // { name, volume, source?, gain? }
    this.muted = false;
    this.closed = false;
    this.levels = { master: 1, music: 1, sound: 1 }; // the volume effect's
    this.warned = new Set(); // volume notes already logged
  }

  musicGain(volume) { return volume * this.levels.music * this.levels.master; }

  /** The `volume` effect: change the levels; the music follows at once. */
  volume(fx) {
    const { levels, note } = withLevels(this.levels, fx.volume);
    if (note && !this.warned.has(note)) { this.warned.add(note); this.log(note); }
    this.levels = levels;
    if (this.track?.gain) this.track.gain.gain.value = this.musicGain(this.track.volume);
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
    if (typeof fx.sound !== 'string' || !this.ready()) return;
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

  music(fx) {
    if (fx.music != null && typeof fx.music !== 'string') {
      this.log(`bad music effect ${JSON.stringify(fx)} (use a track name, or nil to stop)`);
      return;
    }
    const volume = num(fx.volume, 1, 0, 4);
    if (fx.music != null && this.track?.name === fx.music) {
      this.track.volume = volume;
      if (this.track.gain) this.track.gain.gain.value = this.musicGain(volume);
      return;
    }
    this.stopMusic();
    if (fx.music != null) {
      this.track = { name: fx.music, volume };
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
    m.gain.gain.value = this.musicGain(m.volume);
    m.source.connect(m.gain).connect(ctx.destination);
    m.source.start();
  }

  stopMusic() {
    const s = this.track?.source;
    if (s && s !== 'loading') { try { s.stop(); } catch {} }
    this.track = null;
  }

  setMuted(muted) {
    this.muted = muted;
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
  close() { this.stopMusic(); this.closed = true; }
}
