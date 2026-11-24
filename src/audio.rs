//! The `sound` and `music` effects.
//!
//!   {"sound" "hit" "volume" 0.8 "pitch" 1.2 "pan" -0.5}   one-shot, from assets/hit.(wav|ogg|mp3)
//!   {"sound" "engine" "id" "car" "loop" true}               a voice: the same id again changes its
//!                                                           volume, pitch and pan live
//!   {"sound-stop" "car" "fade" 0.3}                         stop a voice (nil: every voice)
//!   {"music" "theme" "volume" 0.5}                         loop a track (same track: only the volume changes)
//!   {"music" "boss" "fade" 1.5}                            crossfade to another track
//!   {"music" nil}                                          stop the music
//!   {"volume" {"master" 0.8 "music" 0.5 "sound" 1}}         the player's volume settings
//!
//! A voice is a sound with an `id`, or a looping one (its id is then its
//! name). It plays until it ends, a `sound-stop` stops it or the game
//! restarts (init runs again). A voice that has ended is forgotten, so its id
//! plays again. `fade` (seconds) fades a voice in when it starts, ramps a
//! live volume change, fades it out on `sound-stop` and crossfades music.
//!
//! The `volume` levels (0 to 1, each 1 at start) scale every later sound,
//! the voices and the music, which change at once: a game's options menu sets them and
//! need not touch each `sound` effect. A level left out keeps its value.
//!
//! Audio is output only: nothing here feeds back into `update`, so record,
//! replay and `shot` stay deterministic. `shot`, `replay` and `run --mute`
//! use `Audio::silent()`, which only logs. When there is no output device, or
//! the engine was built without the `audio` feature, `Audio::open` logs once
//! and falls back to the same silent mode.

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// File types tried, in order, for a sound name without an extension.
pub const EXTENSIONS: [&str; 3] = ["wav", "ogg", "mp3"];

/// A parsed `sound` effect.
#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    pub name: String,
    pub volume: f32,
    pub pitch: f32,
    pub pan: f32,
    /// The voice's id, when it has one.
    pub id: Option<String>,
    /// Loop until stopped.
    pub looping: bool,
    /// Seconds to fade in (a new voice) or to ramp to the new volume.
    pub fade: f32,
}

/// A parsed `music` effect: `None` stops the music.
#[derive(Debug, Clone, PartialEq)]
pub struct Music {
    pub track: Option<String>,
    pub volume: f32,
    /// Seconds to crossfade from the old track (or to fade out, or to ramp the volume).
    pub fade: f32,
}

/// A parsed `sound-stop` effect: `id` None stops every voice.
#[derive(Debug, Clone, PartialEq)]
pub struct SoundStop {
    pub id: Option<String>,
    pub fade: f32,
}

/// The longest fade, in seconds.
const MAX_FADE: f32 = 600.0;

/// An id from a string or a number (a game may number its voices).
fn id_of(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn num(e: &Value, key: &str, default: f32, lo: f32, hi: f32) -> f32 {
    let v = e.get(key).and_then(Value::as_f64).map(|v| v as f32).unwrap_or(default);
    if v.is_finite() { v.clamp(lo, hi) } else { default }
}

impl Sound {
    pub fn parse(e: &Value) -> Option<Sound> {
        Some(Sound {
            name: e.get("sound")?.as_str()?.to_string(),
            volume: num(e, "volume", 1.0, 0.0, 4.0),
            pitch: num(e, "pitch", 1.0, 0.05, 8.0),
            pan: num(e, "pan", 0.0, -1.0, 1.0),
            id: id_of(e.get("id")),
            looping: e.get("loop").and_then(Value::as_bool).unwrap_or(false),
            fade: num(e, "fade", 0.0, 0.0, MAX_FADE),
        })
    }

    /// The voice this sound is: its id, or its name when it loops without
    /// one. None for a plain one-shot.
    pub fn voice(&self) -> Option<&str> {
        self.id.as_deref().or(self.looping.then_some(self.name.as_str()))
    }

    #[cfg_attr(not(feature = "audio"), allow(dead_code))]
    /// Left and right gains for `pan`: centre is full volume on both sides,
    /// hard left (-1) silences the right channel.
    pub fn gains(&self) -> [f32; 2] {
        [(1.0 - self.pan).min(1.0), (1.0 + self.pan).min(1.0)]
    }
}

impl Music {
    pub fn parse(e: &Value) -> Option<Music> {
        let m = e.get("music")?;
        let track = match m {
            Value::Null => None,
            Value::String(s) => Some(s.clone()),
            _ => return None,
        };
        Some(Music { track, volume: num(e, "volume", 1.0, 0.0, 4.0), fade: num(e, "fade", 0.0, 0.0, MAX_FADE) })
    }
}

impl SoundStop {
    pub fn parse(e: &Value) -> Option<SoundStop> {
        let v = e.get("sound-stop")?;
        let id = match v {
            Value::Null => None,
            _ => Some(id_of(Some(v))?),
        };
        Some(SoundStop { id, fade: num(e, "fade", 0.0, 0.0, MAX_FADE) })
    }
}

/// Is this a one-shot `sound` effect (not a voice)? A game catching up on
/// past ticks skips these.
pub fn is_one_shot(e: &Value) -> bool {
    Sound::parse(e).is_some_and(|s| s.voice().is_none())
}

/// Is this a `volume` effect (and not a sound or music with a volume)?
pub fn is_volume_effect(e: &Value) -> bool {
    e.get("volume").is_some() && e.get("sound").is_none() && e.get("music").is_none()
}

/// The player's volume settings, from `volume` effects: each from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Levels {
    pub master: f32,
    pub music: f32,
    pub sound: f32,
}

impl Default for Levels {
    fn default() -> Levels {
        Levels { master: 1.0, music: 1.0, sound: 1.0 }
    }
}

impl Levels {
    /// The levels after a `volume` effect's map: the groups it names change,
    /// the rest stay. Returns the new levels and a note for anything it
    /// could not use (an unknown group, a level that is not a number).
    pub fn with(self, m: &Value) -> (Levels, Option<String>) {
        let Some(m) = m.as_object() else {
            return (self, Some(format!("volume wants a map of levels, like {{\"music\" 0.5}}: {m}")));
        };
        let mut l = self;
        let mut bad = Vec::new();
        for (k, v) in m {
            let slot = match k.as_str() {
                "master" => &mut l.master,
                "music" => &mut l.music,
                "sound" => &mut l.sound,
                _ => {
                    bad.push(format!("{k:?} (use master, music or sound)"));
                    continue;
                }
            };
            match v.as_f64().filter(|v| v.is_finite()) {
                Some(v) => *slot = (v as f32).clamp(0.0, 1.0),
                None => bad.push(format!("{k:?} wants a number from 0 to 1, not {v}")),
            }
        }
        (l, (!bad.is_empty()).then(|| format!("volume: {}", bad.join("; "))))
    }

    /// How loud a sound plays: its own volume times the sound and master levels.
    pub fn sound(&self, volume: f32) -> f32 {
        volume * self.sound * self.master
    }

    /// How loud the music plays: its own volume times the music and master levels.
    pub fn music(&self, volume: f32) -> f32 {
        volume * self.music * self.master
    }

    fn show(&self) -> String {
        format!("master {} music {} sound {}", self.master, self.music, self.sound)
    }
}

/// The file for a sound name: `assets/<name>.wav`, `.ogg` or `.mp3`, or the
/// name itself when it already has one of those extensions.
pub fn find_file(assets: &Path, name: &str) -> Option<PathBuf> {
    if name.is_empty() || name.contains("..") {
        return None;
    }
    let direct = assets.join(name);
    let has_ext = direct.extension().and_then(|x| x.to_str()).is_some_and(|x| EXTENSIONS.contains(&x));
    if has_ext {
        return direct.is_file().then_some(direct);
    }
    EXTENSIONS.iter().map(|x| assets.join(format!("{name}.{x}"))).find(|p| p.is_file())
}

/// A playing voice: its sound, its own volume (before the levels) and, with
/// an output device, the handle that steers it.
struct Voice {
    name: String,
    volume: f32,
    looping: bool,
    handle: Option<backend::Handle>,
}

impl Voice {
    fn ended(&self) -> bool {
        self.handle.as_ref().is_some_and(backend::Handle::ended)
    }
}

pub struct Audio {
    out: Option<backend::Out>,
    assets: PathBuf,
    /// Names already reported as missing or undecodable, so a sound played
    /// every frame warns once.
    warned: HashSet<String>,
    /// What the silent mode last logged for music, to log changes only.
    silent_music: Option<String>,
    /// The `volume` effect's levels.
    levels: Levels,
    /// The music's own volume (its effect's `volume`), before the levels.
    music_volume: f32,
    /// The voices by id.
    voices: HashMap<String, Voice>,
    /// The game's start count when the voices began (see `game_started`).
    starts: u64,
}

impl Audio {
    /// No output: sound and music effects are only logged.
    pub fn silent() -> Audio {
        Audio {
            out: None,
            assets: PathBuf::new(),
            warned: HashSet::new(),
            silent_music: None,
            levels: Levels::default(),
            music_volume: 1.0,
            voices: HashMap::new(),
            starts: 0,
        }
    }

    /// Open the default output device. Falls back to `silent()` with a note.
    pub fn open(assets: PathBuf) -> Audio {
        let mut a = Audio::silent();
        match backend::Out::open() {
            Ok(out) => a.out = Some(out),
            Err(e) => eprintln!("[audio] {e:#}; sounds are only logged"),
        }
        a.assets = assets;
        a
    }

    /// Forget decoded sounds, so edited files are picked up (hot reload).
    pub fn reload(&mut self) {
        self.warned.clear();
        if let Some(o) = &mut self.out {
            o.clear_cache();
        }
    }

    /// The game has run init `starts` times: a restart since the last call
    /// stops every voice (the music plays on, as before voices).
    pub fn game_started(&mut self, starts: u64) {
        if starts != self.starts {
            self.starts = starts;
            for (_, v) in self.voices.drain() {
                if let Some(h) = v.handle {
                    h.stop(0.0);
                }
            }
        }
    }

    fn warn(&mut self, name: &str, msg: String) {
        if self.warned.insert(name.to_string()) {
            eprintln!("[audio] {msg}");
        }
    }

    /// Play a `sound` effect: a one-shot, or a voice (an id, or a loop).
    pub fn sound(&mut self, e: &Value) {
        let Some(s) = Sound::parse(e) else { return };
        if let Some(id) = s.voice() {
            let id = id.to_string();
            return self.voice(id, s);
        }
        let mut s = s;
        s.volume = self.levels.sound(s.volume);
        let Some(out) = &mut self.out else {
            println!("[sound] {}", s.name);
            return;
        };
        let Some(path) = find_file(&self.assets, &s.name) else {
            let msg = format!("sound {:?}: no assets/{}.(wav|ogg|mp3)", s.name, s.name);
            return self.warn(&s.name, msg);
        };
        if let Err(err) = out.play(&path, &s) {
            self.warn(&s.name, format!("sound {:?}: {err}", s.name));
        }
    }

    /// Start a voice, or change the one playing under this id.
    fn voice(&mut self, id: String, s: Sound) {
        self.voices.retain(|_, v| !v.ended());
        let gain = self.levels.sound(s.volume);
        if let Some(v) = self.voices.get_mut(&id)
            && v.name == s.name
            && v.looping == s.looping
        {
            v.volume = s.volume;
            if let Some(h) = &v.handle {
                h.set(gain, s.pitch, s.pan, s.fade);
            }
            return;
        }
        // Another sound under this id: it stops, the new one starts.
        if let Some(h) = self.voices.remove(&id).and_then(|v| v.handle) {
            h.stop(0.0);
        }
        let voice = |handle| Voice { name: s.name.clone(), volume: s.volume, looping: s.looping, handle };
        let Some(out) = &mut self.out else {
            println!("[sound] {} id={id}{}", s.name, if s.looping { " loop" } else { "" });
            self.voices.insert(id, voice(None));
            return;
        };
        let Some(path) = find_file(&self.assets, &s.name) else {
            let msg = format!("sound {:?}: no assets/{}.(wav|ogg|mp3)", s.name, s.name);
            return self.warn(&s.name, msg);
        };
        match out.start(&path, &s, gain) {
            Ok(h) => {
                self.voices.insert(id, voice(Some(h)));
            }
            Err(err) => self.warn(&s.name, format!("sound {:?}: {err}", s.name)),
        }
    }

    /// A `sound-stop` effect: stop a voice, or every voice, fading out over `fade`.
    pub fn stop(&mut self, e: &Value) {
        let Some(st) = SoundStop::parse(e) else {
            let msg = format!("bad sound-stop effect: {e} (use a voice id, or nil for every voice)");
            return self.warn(&msg.clone(), msg);
        };
        let stopped: Vec<(String, Voice)> = match &st.id {
            Some(id) => self.voices.remove_entry(id).into_iter().collect(),
            None => self.voices.drain().collect(),
        };
        if self.out.is_none() && !stopped.is_empty() {
            println!("[sound-stop] {}", st.id.as_deref().unwrap_or("all"));
        }
        for (_, v) in stopped {
            if let Some(h) = v.handle {
                h.stop(st.fade);
            }
        }
    }

    /// Start, change or stop the music.
    pub fn music(&mut self, e: &Value) {
        let Some(m) = Music::parse(e) else {
            eprintln!("[audio] bad music effect: {e} (use a track name, or nil to stop)");
            return;
        };
        if m.track.is_some() {
            self.music_volume = m.volume;
        }
        let Some(out) = &mut self.out else {
            if m.track != self.silent_music {
                println!("[music] {}", m.track.as_deref().unwrap_or("stop"));
                self.silent_music = m.track;
            }
            return;
        };
        let Some(name) = &m.track else { return out.stop_music(m.fade) };
        let volume = self.levels.music(m.volume);
        if out.music_track() == Some(name.as_str()) {
            return out.set_music_volume(volume, m.fade);
        }
        let Some(path) = find_file(&self.assets, name) else {
            out.stop_music(m.fade);
            let msg = format!("music {name:?}: no assets/{name}.(wav|ogg|mp3)");
            return self.warn(name, msg);
        };
        if let Err(err) = out.play_music(&path, name, volume, m.fade) {
            self.warn(name, format!("music {name:?}: {err}"));
        }
    }

    /// A `volume` effect: change the levels; the music and voices follow at once.
    pub fn volume(&mut self, e: &Value) {
        let (levels, note) = self.levels.with(e.get("volume").unwrap_or(&Value::Null));
        if let Some(n) = note {
            self.warn(&n.clone(), n);
        }
        if levels == self.levels {
            return;
        }
        self.levels = levels;
        for v in self.voices.values() {
            if let Some(h) = &v.handle {
                h.set_volume(levels.sound(v.volume));
            }
        }
        match &mut self.out {
            Some(out) => out.set_music_volume(levels.music(self.music_volume), 0.0),
            None => println!("[volume] {}", levels.show()),
        }
    }

    /// The volume levels now (for tests).
    #[cfg(test)]
    pub fn levels(&self) -> Levels {
        self.levels
    }

    /// The voices playing now, as (id, name), sorted (for tests).
    #[cfg(test)]
    pub fn voice_names(&self) -> Vec<(String, String)> {
        let mut v: Vec<_> = self.voices.iter().map(|(k, v)| (k.clone(), v.name.clone())).collect();
        v.sort();
        v
    }
}

#[cfg(feature = "audio")]
mod backend {
    use super::Sound;
    use anyhow::{Context, Result};
    use rodio::source::{Buffered, ChannelVolume, Source, Speed};
    use rodio::{ChannelCount, Decoder, DeviceSinkBuilder, MixerDeviceSink, Sample, SampleRate};
    use std::collections::HashMap;
    use std::io::Cursor;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::time::Duration;

    type Bytes = Cursor<Arc<[u8]>>;
    type Clip = Buffered<Decoder<Bytes>>;

    pub struct Out {
        sink: MixerDeviceSink,
        /// Decoded once on first play, then shared by every later play.
        clips: HashMap<PathBuf, Clip>,
        music: Option<(String, Handle)>,
    }

    fn read(path: &Path) -> Result<Bytes> {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        Ok(Cursor::new(Arc::from(bytes)))
    }

    impl Out {
        pub fn open() -> Result<Out> {
            let mut sink = DeviceSinkBuilder::open_default_sink().context("no audio output device")?;
            sink.log_on_drop(false);
            Ok(Out { sink, clips: HashMap::new(), music: None })
        }

        pub fn clear_cache(&mut self) {
            self.clips.clear();
        }

        fn clip(&mut self, path: &Path) -> Result<Clip> {
            Ok(match self.clips.get(path) {
                Some(c) => c.clone(),
                None => {
                    let c = crate::load::load::<crate::load_media::Sound<Bytes>>(read(path)?)?.0.buffered();
                    self.clips.insert(path.to_path_buf(), c.clone());
                    c
                }
            })
        }

        /// A one-shot sound: nothing steers it once it plays.
        pub fn play(&mut self, path: &Path, s: &Sound) -> Result<()> {
            let src = self.clip(path)?.speed(s.pitch).amplify(s.volume);
            let mixer = self.sink.mixer();
            if s.pan == 0.0 {
                mixer.add(src);
            } else {
                mixer.add(ChannelVolume::new(src, s.gains().to_vec()));
            }
            Ok(())
        }

        /// A voice at `gain` (the sound's volume times the levels).
        pub fn start(&mut self, path: &Path, s: &Sound, gain: f32) -> Result<Handle> {
            let clip = self.clip(path)?;
            let src: Box<dyn Source + Send> =
                if s.looping { Box::new(clip.repeat_infinite()) } else { Box::new(clip) };
            Ok(self.add(src, gain, s.pitch, s.pan, s.fade))
        }

        fn add(&mut self, src: Box<dyn Source + Send>, gain: f32, pitch: f32, pan: f32, fade: f32) -> Handle {
            let ctl = Arc::new(Ctl::default());
            let h = Handle(ctl.clone());
            h.set(gain, pitch, pan, fade);
            self.sink.mixer().add(Steered::new(src, ctl, if fade > 0.0 { 0.0 } else { gain }));
            h
        }

        pub fn music_track(&self) -> Option<&str> {
            self.music.as_ref().map(|(n, _)| n.as_str())
        }

        pub fn set_music_volume(&mut self, v: f32, fade: f32) {
            if let Some((_, h)) = &self.music {
                h.set(v, 1.0, 0.0, fade);
            }
        }

        pub fn stop_music(&mut self, fade: f32) {
            if let Some((_, h)) = self.music.take() {
                h.stop(fade);
            }
        }

        /// Start a track, fading the old one out and this one in over `fade`.
        pub fn play_music(&mut self, path: &Path, name: &str, volume: f32, fade: f32) -> Result<()> {
            // Streamed, not buffered: a long track would take a lot of memory decoded.
            let src = crate::load::load::<crate::load_media::LoopedSound<Bytes>>(read(path)?)?.0;
            self.stop_music(fade);
            let h = self.add(Box::new(src), volume, 1.0, 0.0, fade);
            self.music = Some((name.to_string(), h));
            Ok(())
        }
    }

    /// What the engine wants of a voice, read by the audio thread. `seq`
    /// counts the changes, so the source only rereads after one.
    #[derive(Default)]
    struct Ctl {
        seq: AtomicU32,
        volume: AtomicU32,
        pitch: AtomicU32,
        pan: AtomicU32,
        /// Seconds to ramp to the new volume (or to silence when stopping).
        ramp: AtomicU32,
        stop: AtomicBool,
        ended: AtomicBool,
    }

    fn put(a: &AtomicU32, v: f32) {
        a.store(v.to_bits(), Ordering::Relaxed);
    }

    fn get(a: &AtomicU32) -> f32 {
        f32::from_bits(a.load(Ordering::Relaxed))
    }

    /// Steers a playing voice (or the music).
    pub struct Handle(Arc<Ctl>);

    impl Handle {
        pub fn set(&self, volume: f32, pitch: f32, pan: f32, ramp: f32) {
            let c = &self.0;
            put(&c.volume, volume);
            put(&c.pitch, pitch);
            put(&c.pan, pan);
            put(&c.ramp, ramp);
            c.seq.fetch_add(1, Ordering::Release);
        }

        pub fn set_volume(&self, volume: f32) {
            put(&self.0.volume, volume);
            put(&self.0.ramp, 0.0);
            self.0.seq.fetch_add(1, Ordering::Release);
        }

        pub fn stop(&self, fade: f32) {
            put(&self.0.ramp, fade);
            self.0.stop.store(true, Ordering::Relaxed);
            self.0.seq.fetch_add(1, Ordering::Release);
        }

        pub fn ended(&self) -> bool {
            self.0.ended.load(Ordering::Relaxed)
        }
    }

    /// The shortest ramp: a live change this fast doesn't click.
    const MIN_RAMP: f32 = 0.01;

    /// A source the engine steers through a `Ctl`: gain ramps, pitch and
    /// pan. A mono source comes out as stereo so it can pan; stereo pans by
    /// balance; more channels don't pan.
    struct Steered {
        input: Speed<Box<dyn Source + Send>>,
        ctl: Arc<Ctl>,
        seq: u32,
        gain: f32,
        target: f32,
        step: f32,
        gains: [f32; 2],
        stopping: bool,
        /// The channel the next sample is for, and the mono sample being upmixed.
        ch: u16,
        mono: Sample,
        done: bool,
    }

    impl Steered {
        fn new(input: Box<dyn Source + Send>, ctl: Arc<Ctl>, gain: f32) -> Steered {
            Steered {
                input: input.speed(1.0),
                ctl,
                seq: 0,
                gain,
                target: gain,
                step: 0.0,
                gains: [1.0, 1.0],
                stopping: false,
                ch: 0,
                mono: 0.0,
                done: false,
            }
        }

        fn in_channels(&self) -> u16 {
            self.input.channels().get()
        }

        fn read_ctl(&mut self) {
            let c = &self.ctl;
            let seq = c.seq.load(Ordering::Acquire);
            if seq == self.seq {
                return;
            }
            self.seq = seq;
            self.stopping = c.stop.load(Ordering::Relaxed);
            self.target = if self.stopping { 0.0 } else { get(&c.volume) };
            self.input.set_factor(get(&c.pitch));
            let pan = get(&c.pan);
            self.gains = [(1.0 - pan).min(1.0), (1.0 + pan).min(1.0)];
            let frames = get(&c.ramp).max(MIN_RAMP) * self.input.sample_rate().get() as f32;
            self.step = (self.target - self.gain).abs() / frames.max(1.0);
        }

        fn end(&mut self) -> Option<Sample> {
            self.done = true;
            self.ctl.ended.store(true, Ordering::Relaxed);
            None
        }
    }

    impl Iterator for Steered {
        type Item = Sample;

        fn next(&mut self) -> Option<Sample> {
            if self.done {
                return None;
            }
            let inc = self.in_channels();
            if self.ch == 0 {
                self.read_ctl();
                if self.gain < self.target {
                    self.gain = (self.gain + self.step).min(self.target);
                } else if self.gain > self.target {
                    self.gain = (self.gain - self.step).max(self.target);
                }
                if self.stopping && self.gain <= 0.0 {
                    return self.end();
                }
                if inc == 1 {
                    let Some(s) = self.input.next() else { return self.end() };
                    self.mono = s;
                }
            }
            let ch = self.ch as usize;
            let out = if inc == 1 {
                self.mono * self.gains[ch]
            } else {
                let Some(s) = self.input.next() else { return self.end() };
                if inc == 2 { s * self.gains[ch] } else { s }
            };
            self.ch = (self.ch + 1) % inc.max(2);
            Some(out * self.gain)
        }
    }

    impl Source for Steered {
        fn current_span_len(&self) -> Option<usize> {
            let inc = self.in_channels() as usize;
            self.input.current_span_len().map(|n| n / inc * inc.max(2))
        }

        fn channels(&self) -> ChannelCount {
            ChannelCount::new(self.in_channels().max(2)).expect("at least 2")
        }

        fn sample_rate(&self) -> SampleRate {
            self.input.sample_rate()
        }

        fn total_duration(&self) -> Option<Duration> {
            None // a stop can end it early, a loop never
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use rodio::buffer::SamplesBuffer;

        /// A voice over `frames` frames of 1.0 at 1000 Hz, steered by a
        /// fresh handle, starting at `gain`.
        fn voice(channels: u16, frames: usize, gain: f32) -> (Steered, Handle) {
            let data = vec![1.0; frames * channels as usize];
            let src = SamplesBuffer::new(ChannelCount::new(channels).unwrap(), SampleRate::new(1000).unwrap(), data);
            let ctl = Arc::new(Ctl::default());
            (Steered::new(Box::new(src), ctl.clone(), gain), Handle(ctl))
        }

        fn frames(v: &mut Steered, n: usize) -> Vec<[f32; 2]> {
            (0..n).map_while(|_| Some([v.next()?, v.next()?])).collect()
        }

        #[test]
        fn fades_in_and_out() {
            let (mut v, h) = voice(1, 1000, 0.0);
            h.set(1.0, 1.0, 0.0, 0.1); // 0.1 s: 100 frames at 1000 Hz
            assert_eq!(v.channels().get(), 2, "mono comes out as stereo");
            let f = frames(&mut v, 100);
            assert!((f[49][0] - 0.5).abs() < 0.02, "{:?}", f[49]);
            assert!((f[99][0] - 1.0).abs() < 1e-4, "{:?}", f[99]);
            h.stop(0.05);
            let f = frames(&mut v, 100);
            assert!(f.len() < 55 && f.len() >= 49, "stops after the fade: {} frames", f.len());
            assert!(h.ended());
            assert_eq!(v.next(), None);
        }

        #[test]
        fn live_volume_pan_and_pitch() {
            let (mut v, h) = voice(1, 1000, 1.0);
            h.set(0.5, 2.0, -1.0, 0.0);
            // The 10 ms ramp is 20 frames at the doubled rate.
            let f = frames(&mut v, 40);
            assert_eq!(f[39], [0.5, 0.0], "hard left, at the new volume after a short ramp");
            assert_eq!(v.sample_rate().get(), 2000, "pitch 2 plays twice as fast");
            // A stereo sound pans by balance.
            let (mut v, h) = voice(2, 100, 1.0);
            h.set(1.0, 1.0, 0.5, 0.0);
            assert_eq!(v.channels().get(), 2);
            assert_eq!(frames(&mut v, 20)[19], [0.5, 1.0]);
        }

        #[test]
        fn a_sound_that_ends_is_ended() {
            let (mut v, h) = voice(1, 10, 1.0);
            h.set(1.0, 1.0, 0.0, 0.0);
            assert_eq!(frames(&mut v, 100).len(), 10);
            assert!(h.ended());
            // A loop keeps going.
            let data = vec![1.0; 10];
            let src = SamplesBuffer::new(ChannelCount::new(1).unwrap(), SampleRate::new(1000).unwrap(), data);
            let ctl = Arc::new(Ctl::default());
            let mut v = Steered::new(Box::new(src.buffered().repeat_infinite()), ctl.clone(), 1.0);
            Handle(ctl.clone()).set(1.0, 1.0, 0.0, 0.0);
            assert_eq!(frames(&mut v, 100).len(), 100);
            assert!(!Handle(ctl).ended());
        }
    }
}

#[cfg(not(feature = "audio"))]
mod backend {
    use super::Sound;
    use anyhow::{bail, Result};
    use std::path::Path;

    pub enum Out {}
    pub enum Handle {}

    impl Out {
        pub fn open() -> Result<Out> {
            bail!("built without the `audio` feature")
        }
        pub fn clear_cache(&mut self) {}
        pub fn play(&mut self, _: &Path, _: &Sound) -> Result<()> {
            match *self {}
        }
        pub fn start(&mut self, _: &Path, _: &Sound, _: f32) -> Result<Handle> {
            match *self {}
        }
        pub fn music_track(&self) -> Option<&str> {
            match *self {}
        }
        pub fn set_music_volume(&mut self, _: f32, _: f32) {}
        pub fn stop_music(&mut self, _: f32) {}
        pub fn play_music(&mut self, _: &Path, _: &str, _: f32, _: f32) -> Result<()> {
            match *self {}
        }
    }

    impl Handle {
        pub fn set(&self, _: f32, _: f32, _: f32, _: f32) {
            match *self {}
        }
        pub fn set_volume(&self, _: f32) {
            match *self {}
        }
        pub fn stop(&self, _: f32) {
            match *self {}
        }
        pub fn ended(&self) -> bool {
            match *self {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parse_sound() {
        let s = Sound::parse(&json!({"sound": "hit"})).unwrap();
        assert_eq!(s, Sound { name: "hit".into(), volume: 1.0, pitch: 1.0, pan: 0.0, id: None, looping: false, fade: 0.0 });
        assert_eq!(s.voice(), None);
        let s = Sound::parse(&json!({"sound": "hit", "volume": 9, "pitch": 0, "pan": -3})).unwrap();
        assert_eq!((s.volume, s.pitch, s.pan), (4.0, 0.05, -1.0));
        assert_eq!(s.gains(), [1.0, 0.0]);
        assert!(Sound::parse(&json!({"sound": 3})).is_none());
    }

    #[test]
    fn pan_gains() {
        let g = |pan| Sound { name: String::new(), volume: 1.0, pitch: 1.0, pan, id: None, looping: false, fade: 0.0 }.gains();
        assert_eq!(g(0.0), [1.0, 1.0]);
        assert_eq!(g(0.5), [0.5, 1.0]);
        assert_eq!(g(-1.0), [1.0, 0.0]);
    }

    #[test]
    fn parse_music() {
        assert_eq!(Music::parse(&json!({"music": "theme", "volume": 0.5})).unwrap(),
            Music { track: Some("theme".into()), volume: 0.5, fade: 0.0 });
        assert_eq!(Music::parse(&json!({"music": "boss", "fade": 1.5})).unwrap().fade, 1.5);
        assert_eq!(Music::parse(&json!({"music": "boss", "fade": -1})).unwrap().fade, 0.0);
        assert_eq!(Music::parse(&json!({"music": null})).unwrap().track, None);
        assert!(Music::parse(&json!({"music": 1})).is_none());
    }

    #[test]
    fn parse_voices() {
        let s = Sound::parse(&json!({"sound": "engine", "id": "car", "loop": true, "fade": 0.5})).unwrap();
        assert_eq!((s.id.as_deref(), s.looping, s.fade, s.voice()), (Some("car"), true, 0.5, Some("car")));
        // A loop without an id is its own voice; a number is an id too.
        assert_eq!(Sound::parse(&json!({"sound": "rain", "loop": true})).unwrap().voice(), Some("rain"));
        assert_eq!(Sound::parse(&json!({"sound": "hit", "id": 3})).unwrap().voice(), Some("3"));
        assert_eq!(Sound::parse(&json!({"sound": "hit", "loop": "yes"})).unwrap().voice(), None);
        assert_eq!(SoundStop::parse(&json!({"sound-stop": "car", "fade": 0.3})).unwrap(),
            SoundStop { id: Some("car".into()), fade: 0.3 });
        assert_eq!(SoundStop::parse(&json!({"sound-stop": null})).unwrap().id, None);
        assert!(SoundStop::parse(&json!({"sound-stop": [1]})).is_none());
    }

    #[test]
    fn voices_by_id() {
        let mut a = Audio::silent();
        let names = |a: &Audio| a.voice_names();
        let pair = |id: &str, n: &str| (id.to_string(), n.to_string());
        a.sound(&json!({"sound": "engine", "id": "car", "loop": true}));
        a.sound(&json!({"sound": "engine", "id": "car", "loop": true, "pitch": 1.5}));
        a.sound(&json!({"sound": "rain", "loop": true}));
        a.sound(&json!({"sound": "hit"})); // a one-shot is no voice
        assert_eq!(names(&a), vec![pair("car", "engine"), pair("rain", "rain")]);
        // Another sound under the same id replaces it.
        a.sound(&json!({"sound": "horn", "id": "car"}));
        assert_eq!(names(&a), vec![pair("car", "horn"), pair("rain", "rain")]);
        a.stop(&json!({"sound-stop": "car", "fade": 0.3}));
        assert_eq!(names(&a), vec![pair("rain", "rain")]);
        a.stop(&json!({"sound-stop": "nothing"}));
        a.sound(&json!({"sound": "engine", "id": "car", "loop": true}));
        a.stop(&json!({"sound-stop": null}));
        assert!(names(&a).is_empty());
        // A restart (init again) stops every voice.
        a.game_started(1);
        a.sound(&json!({"sound": "engine", "id": "car", "loop": true}));
        a.game_started(1);
        assert_eq!(names(&a).len(), 1);
        a.game_started(2);
        assert!(names(&a).is_empty());
    }

    #[test]
    fn volume_levels() {
        let l = Levels::default();
        let (l, note) = l.with(&json!({"master": 0.5, "music": 0.25}));
        assert_eq!(l, Levels { master: 0.5, music: 0.25, sound: 1.0 });
        assert_eq!(note, None);
        assert_eq!(l.sound(0.8), 0.4);
        assert_eq!(l.music(0.5), 0.0625);
        // Left-out groups keep their level; out-of-range levels clamp.
        let (l, _) = l.with(&json!({"sound": 7, "master": -1}));
        assert_eq!(l, Levels { master: 0.0, music: 0.25, sound: 1.0 });
        // Unknown groups and non-numbers are reported, the rest still apply.
        let (l2, note) = l.with(&json!({"sfx": 0.5, "music": "loud", "sound": 0.5}));
        assert_eq!(l2, Levels { sound: 0.5, ..l });
        let note = note.unwrap();
        assert!(note.contains("\"sfx\"") && note.contains("\"music\""), "{note}");
        let (l3, note) = l.with(&json!(0.5));
        assert_eq!(l3, l);
        assert!(note.is_some());
    }

    #[test]
    fn volume_effect_keeps_levels() {
        let mut a = Audio::silent();
        a.volume(&json!({"volume": {"music": 0.5}}));
        a.volume(&json!({"volume": {"master": 0.8}}));
        assert_eq!(a.levels(), Levels { master: 0.8, music: 0.5, sound: 1.0 });
        a.music(&json!({"music": "theme", "volume": 0.5}));
        a.sound(&json!({"sound": "hit"}));
        assert_eq!(a.levels(), Levels { master: 0.8, music: 0.5, sound: 1.0 });
    }

    #[test]
    fn finds_files() {
        let dir = std::env::temp_dir().join(format!("gay-audio-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.ogg"), b"").unwrap();
        std::fs::write(dir.join("a.mp3"), b"").unwrap();
        std::fs::write(dir.join("b.wav"), b"").unwrap();
        assert_eq!(find_file(&dir, "a"), Some(dir.join("a.ogg")));
        assert_eq!(find_file(&dir, "a.mp3"), Some(dir.join("a.mp3")));
        assert_eq!(find_file(&dir, "b"), Some(dir.join("b.wav")));
        assert_eq!(find_file(&dir, "c"), None);
        assert_eq!(find_file(&dir, "../a"), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn silent_mode_logs_only() {
        let mut a = Audio::open(PathBuf::from("/nonexistent"));
        if a.out.is_some() {
            return; // a real device: covered by hand
        }
        a.sound(&json!({"sound": "hit"}));
        a.music(&json!({"music": "theme"}));
        a.music(&json!({"music": null}));
        assert_eq!(a.silent_music, None);
    }
}
