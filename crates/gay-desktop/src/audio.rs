//! The `sound` and `music` effects.
//!
//!   {"sound" "hit" "volume" 0.8 "pitch" 1.2 "pan" -0.5}   one-shot, from assets/hit.(wav|ogg|mp3)
//!   {"sound" "engine" "id" "car" "loop" true}               a voice: the same id again changes its
//!                                                           volume, pitch and pan live
//!   {"sound" "kick" "at" 0.0042}                           start 4.2 ms after this tick's nominal time
//!   {"sound-make" "blip" "rate" 22050 "samples" [0 0.4 ...]} a sound from samples, which `sound` then plays
//!   {"sound-stop" "car" "fade" 0.3}                         stop a voice (nil: every voice); "at" too
//!   {"music" "theme" "volume" 0.5}                         loop a track (same track: only the volume changes)
//!   {"music" "boss" "fade" 1.5}                            crossfade to another track
//!   {"music" nil}                                          stop the music
//!   {"volume" {"master" 0.8 "music" 0.5 "sound" 1}}         the player's volume settings (the buses' levels)
//!   {"sound" "line" "bus" "voice"}                         play on a bus from config()'s `buses:`
//!   {"bus" "world" "lowpass" 600 "fade" 0.4}               change a bus live (crate::audio_bus)
//!   {"sound" "fire" "id" "f" "loop" true "pos" [3 0 -2]}    a sound in the world: quieter far away, panned to its side
//!   {"listener" [0 1.7 4] "target" [0 1 0]}                 who hears it, as a camera3d (the camera, usually)
//!
//! A voice is a sound with an `id`, or a looping one (its id is then its
//! name). It plays until it ends, a `sound-stop` stops it or the game
//! restarts (init runs again). A voice that has ended is forgotten, so its id
//! plays again. `fade` (seconds) fades a voice in when it starts, ramps a
//! live volume change, fades it out on `sound-stop` and crossfades music.
//!
//! `at` (seconds, 0 to 10) times a one-shot or a new voice within its tick:
//! the sound starts that long after the time the tick stands for (ticks
//! times dt since the game started), not when the frame happened to run
//! it. On a steer, or a `sound-stop`, it times the change (and the start of
//! its fade) the same way; another sound under a playing voice's id stops
//! the old one when the new one starts. Such sounds play a fixed latency late ([`AT_LATENCY`], 50 ms) so a
//! tick that runs late, or in a burst with others, still sounds on time;
//! sounds without `at` start at once. A turn-based game (`tick-rate` 0) has no
//! nominal time, so there `at` counts from the effect. See
//! [`crate::audio_rules::Timeline`].
//!
//! `sound-make` keeps a sound made from samples (-1 to 1, mono or
//! interleaved stereo with `"channels" 2`, at `"rate"`, 44100 by default)
//! under its name: a `sound` of that name plays it, as a one-shot or a voice,
//! in place of any file of that name. Making it again replaces it for later
//! plays; a hot reload keeps it.
//!
//! The `volume` levels (0 to 1, each 1 at start) scale every later sound,
//! the voices and the music, which change at once: a game's options menu sets them and
//! need not touch each `sound` effect. A level left out keeps its value.
//!
//! The rules (parsing, voices, music, levels) are crates/gay-formats/src/audio_rules.rs's
//! `Mixer`, which the browser runs too; this file plays what it decides with
//! rodio.
//!
//! The music's position reaches the game as `input.music` ([`Audio::music_state`]),
//! which the host records with the rest of the input, so replays and `shot`
//! use the recorded value and stay deterministic. With a device it is read
//! from the playing track; without one (`--mute`, `replay`, `shot`, no
//! sound card) it is the update time since the music was set: the sum of
//! the updates' `dt`, which a track's loop does not wrap (its length is not
//! read).
//!
//! Apart from that, audio is output only: nothing here feeds back into
//! `update`, so record, replay and `shot` stay deterministic. `shot`, `replay` and `run --mute`
//! use `Audio::silent()`, which only logs. When there is no output device, or
//! the engine was built without the `audio` feature, `Audio::open` logs once
//! and falls back to the same silent mode.
//!
//! `movie` uses [`Audio::offline`]: the same mixing with no device, pulled
//! by the caller ([`Audio::pull`]) as game time passes, so the soundtrack is
//! made frame-exact however fast the frames render. There `at` places a
//! sound exactly at its tick's nominal time plus `at`, without the latency a
//! device needs.

pub use crate::audio_rules::{is_bus_effect, is_listener_effect, is_one_shot, is_volume_effect};
use crate::audio_rules::{BusSteer, Cmd, Mixer, Music, SoundStop, Timeline, file_names, missing_note};
#[cfg(doc)]
use crate::audio_rules::AT_LATENCY;
use crate::audio_record::Recording;
use crate::game::record_sound::{Recorded, Recorder};
use crate::input::{Levels, MusicState};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// The file for a sound name: `assets/<name>.wav`, `.ogg` or `.mp3`, or the
/// name itself when it already has one of those extensions. A
/// `pack://<pack>/<path>` name looks in that package's assets/
/// (crates/gay-core/src/packs.rs). Err says why there is none.
pub fn find_file(assets: &Path, name: &str, what: &str) -> Result<PathBuf, String> {
    let files = file_names(name).ok_or_else(|| missing_note(what, name))?;
    let mut paths = Vec::new();
    for f in files {
        paths.push(crate::packs::asset_path(assets, &f).map_err(|e| format!("{what} {name:?}: {e}"))?);
    }
    paths.into_iter().find(|p| p.is_file()).ok_or_else(|| missing_note(what, name))
}

/// ` from=SECONDS` for the log, unless it starts at the start.
fn from_note(from: f32) -> String {
    if from > 0.0 { format!(" from={from}") } else { String::new() }
}

/// ` bus=NAME` for the log, unless it is the default.
fn on_bus(bus: &str, default: &str) -> String {
    if bus == default { String::new() } else { format!(" bus={bus}") }
}

pub struct Audio {
    out: Option<backend::Out>,
    assets: PathBuf,
    /// The rules: what plays, steered how.
    mixer: Mixer,
    /// The voices and the music playing, by the mixer's keys.
    handles: HashMap<u32, backend::Handle>,
    /// Names already reported as missing or undecodable, so a sound played
    /// every frame warns once.
    warned: HashSet<String>,
    /// The silent mode logs nothing either: a wallpaper plays for days.
    pub quiet: bool,
    /// What the silent mode last logged for music, to log changes only.
    silent_music: Option<String>,
    /// The sounds the silent mode logged as made, to log each name once.
    silent_made: HashMap<String, f64>,
    /// Without a device: seconds of update time since the music was set.
    silent_pos: f64,
    /// The buses being recorded, by request id.
    recordings: HashMap<String, Recording>,
    /// The game's start count when the voices began (see `game_started`).
    starts: u64,
    /// Where sounds with `at` go on the audio clock.
    timeline: Timeline,
    /// The nominal time of the tick whose effects come next (None: turn-based).
    tick: Option<f64>,
    /// Offline (`movie`): `at` counts from the tick's nominal time on the
    /// audio clock itself, which the caller keeps in step with game time.
    exact: bool,
}

impl Audio {
    /// No output: sound and music effects are only logged.
    pub fn silent() -> Audio {
        Audio {
            out: None,
            assets: PathBuf::new(),
            mixer: Mixer::new(),
            handles: HashMap::new(),
            warned: HashSet::new(),
            quiet: false,
            silent_music: None,
            silent_made: HashMap::new(),
            silent_pos: 0.0,
            recordings: HashMap::new(),
            starts: 0,
            timeline: Timeline::default(),
            tick: None,
            exact: false,
        }
    }

    /// Mix with no device, for `movie`: sounds and music go into a mixer the
    /// caller drains with [`Audio::pull`], whose clock starts at game time 0.
    /// Falls back to `silent()` with a note when built without `audio`.
    pub fn offline(assets: PathBuf) -> Audio {
        let mut a = Audio::silent();
        match backend::Out::offline() {
            Ok(out) => {
                a.out = Some(out);
                a.exact = true;
            }
            Err(e) => eprintln!("[audio] {e:#}; the movie has no sound"),
        }
        a.assets = assets;
        a
    }

    /// The offline mixer's sample rate and channels (None: no mixer).
    pub fn format(&self) -> Option<(u32, u16)> {
        self.out.as_ref().map(backend::Out::rate_channels)
    }

    /// The offline mixer's next `frames` frames (interleaved), appended to
    /// `buf`; nothing without an offline mixer.
    pub fn pull(&mut self, frames: usize, buf: &mut Vec<f32>) {
        if let Some(o) = &mut self.out {
            o.pull(frames, buf);
        }
    }

    /// Where a sound with `at` starts on the audio clock.
    fn when(&mut self, at: f32, now: f64) -> f64 {
        if self.exact {
            return self.tick.unwrap_or(now).max(now) + f64::from(at);
        }
        self.timeline.when(self.tick, at, now)
    }

    /// Where a steer or stop with `at` happens on the audio clock (None
    /// without `at`, or without a device: at once).
    fn when_steered(&mut self, at: Option<f32>) -> Option<f64> {
        let now = self.out.as_ref()?.now();
        Some(self.when(at?, now))
    }

    /// Open the default output device. Falls back to `silent()` with a note.
    pub fn open(assets: PathBuf) -> Audio {
        let mut a = Audio::silent();
        match backend::Out::open() {
            Ok(out) => a.out = Some(out),
            Err(e) => gay_formats::note!("[audio] {e:#}; sounds are only logged"),
        }
        a.assets = assets;
        a
    }

    /// Forget decoded sounds, so edited files are picked up (hot reload).
    pub fn reload(&mut self) {
        self.warned.clear();
        self.mixer.forget_notes();
        if let Some(o) = &mut self.out {
            o.clear_cache();
        }
    }

    /// The game has run init `starts` times: a restart since the last call
    /// stops every voice (the music plays on, as before voices). `buses` is
    /// config()'s, built (or changed, after a hot reload) first.
    pub fn game_started(&mut self, starts: u64, buses: &Value) {
        self.buses(buses);
        if starts != self.starts {
            self.starts = starts;
            self.recordings.clear();
            let cmds = self.mixer.stop_voices();
            self.run(cmds);
        }
    }

    /// The nominal time (seconds) of the tick whose effects come next, for
    /// sounds with `at`; None in a turn-based game.
    pub fn set_tick(&mut self, tick: Option<f64>) {
        self.tick = tick;
    }

    /// What the silent mode would play.
    fn log(&self, what: std::fmt::Arguments) {
        if !self.quiet {
            println!("{what}");
        }
    }

    fn warn(&mut self, name: &str, msg: String) {
        if self.warned.insert(name.to_string()) {
            gay_formats::note!("[audio] {msg}");
        }
    }

    /// Tell the mixer about the voices that have ended since the last effect.
    fn forget_ended(&mut self) {
        let ended: Vec<u32> = self.handles.iter().filter(|(_, h)| h.ended()).map(|(k, _)| *k).collect();
        for key in ended {
            self.handles.remove(&key);
            self.mixer.ended(key);
        }
    }

    /// Carry out the mixer's commands.
    fn run(&mut self, cmds: Vec<Cmd>) {
        for c in cmds {
            match c {
                Cmd::Play { name, bus, gain, pitch, pan, at, from } => {
                    let Some(out) = &mut self.out else {
                        self.log(format_args!("[sound] {name}{}{}", from_note(from), on_bus(&bus, crate::audio_rules::SOUND)));
                        continue;
                    };
                    let what = if out.has_made(&name) {
                        backend::What::Made(&name)
                    } else {
                        match find_file(&self.assets, &name, "sound") {
                            Ok(p) => backend::What::File(p),
                            Err(e) => {
                                self.warn(&name, e);
                                continue;
                            }
                        }
                    };
                    let now = out.now();
                    let when = at.map(|at| self.when(at, now));
                    let Some(out) = &mut self.out else { continue };
                    if let Err(err) = out.play(what, &bus, gain, pitch, pan, when, from) {
                        self.warn(&name, format!("sound {name:?}: {err}"));
                    }
                }
                Cmd::Start { key, id, name, bus, looping, music, gain, pitch, pan, fade, at, from } => {
                    let Some(out) = &mut self.out else {
                        if !music {
                            self.log(format_args!("[sound] {name} id={id}{}{}{}", if looping { " loop" } else { "" }, from_note(from), on_bus(&bus, crate::audio_rules::SOUND)));
                        }
                        continue;
                    };
                    let what = if music { "music" } else { "sound" };
                    let src = if out.has_made(&name) {
                        backend::What::Made(&name)
                    } else {
                        match find_file(&self.assets, &name, what) {
                            Ok(p) => backend::What::File(p),
                            Err(e) => {
                                self.mixer.ended(key);
                                self.warn(&name, e);
                                continue;
                            }
                        }
                    };
                    let started = match src {
                        backend::What::File(path) if music => out.start_music(&path, &bus, gain, fade),
                        backend::What::Made(made) if music => out.start_made_music(made, &bus, gain, fade),
                        src => {
                            let now = out.now();
                            let when = at.map(|at| self.when(at, now));
                            let out = self.out.as_mut().expect("checked above");
                            out.start(src, &bus, looping, gain, pitch, pan, fade, when, from)
                        }
                    };
                    match started {
                        Ok(h) => {
                            self.handles.insert(key, h);
                        }
                        Err(err) => {
                            self.mixer.ended(key);
                            self.warn(&name, format!("{what} {name:?}: {err}"));
                        }
                    }
                }
                Cmd::Set { key, gain, pitch, pan, fade, at } => {
                    let when = self.when_steered(at);
                    if let Some(h) = self.handles.get(&key) {
                        h.set(gain, pitch, pan, fade, when);
                    }
                }
                Cmd::Stop { key, fade, at } => {
                    let when = self.when_steered(at);
                    if let Some(h) = self.handles.remove(&key) {
                        h.stop(fade, when);
                    }
                }
                Cmd::Make(m) => match &mut self.out {
                    Some(out) => out.make(&m),
                    None => {
                        let secs = m.samples.len() as f64 / (f64::from(m.channels) * f64::from(m.rate));
                        if self.silent_made.insert(m.name.clone(), secs).is_none() {
                            self.log(format_args!("[sound-make] {} ({} samples at {} Hz)", m.name, m.samples.len(), m.rate));
                        }
                    }
                },
                Cmd::Buses(defs) => {
                    if let Some(out) = &mut self.out {
                        out.define_buses(&defs);
                    }
                }
                Cmd::Bus { name, volume, level, effects, sends, fade, at } => {
                    let when = self.when_steered(at);
                    if let Some(out) = &mut self.out {
                        out.steer_bus(&name, BusSteer { volume, level, effects, sends }, fade, when);
                    }
                }
                Cmd::Note(n) => self.warn(&n.clone(), n),
            }
        }
    }

    /// Play a `sound` effect: a one-shot, or a voice (an id, or a loop).
    pub fn sound(&mut self, e: &Value) {
        self.forget_ended();
        let cmds = self.mixer.sound(e);
        self.run(cmds);
    }

    /// A `sound-make` effect: keep a sound made from samples under its name.
    pub fn make(&mut self, e: &Value) {
        let cmds = self.mixer.make(e);
        self.run(cmds);
    }

    /// A `sound-stop` effect: stop a voice, or every voice, fading out over `fade`.
    pub fn stop(&mut self, e: &Value) {
        self.forget_ended();
        let (cmds, stopped) = self.mixer.stop(e);
        if self.out.is_none() && stopped > 0 {
            let id = SoundStop::parse(e).and_then(|s| s.id);
            self.log(format_args!("[sound-stop] {}", id.as_deref().unwrap_or("all")));
        }
        self.run(cmds);
    }

    /// Start, change or stop the music.
    pub fn music(&mut self, e: &Value) {
        if self.out.is_none()
            && let Some(m) = Music::parse(e)
            && m.track != self.silent_music
        {
            self.log(format_args!("[music] {}", m.track.as_deref().unwrap_or("stop")));
            self.silent_music = m.track;
        }
        let before = self.mixer.track().map(str::to_string);
        let cmds = self.mixer.music(e);
        if self.mixer.track() != before.as_deref() {
            self.silent_pos = 0.0;
        }
        self.run(cmds);
    }

    /// The music for the next update's `input.music`: None without music.
    /// `dt` is that update's, which moves the position of music that plays
    /// without a device. With a device the position is read from the track.
    pub fn music_state(&mut self, dt: f64) -> Option<MusicState> {
        let name = self.mixer.track()?.to_string();
        if self.out.is_none() {
            self.silent_pos += dt.max(0.0);
            // A made sound's length is known: the position wraps like a looped track's.
            match self.silent_made.get(&name) {
                Some(&len) if len > 0.0 => self.silent_pos %= len,
                _ => {}
            }
            return Some(MusicState { name, pos: self.silent_pos, playing: true });
        }
        let (pos, playing) = self
            .mixer
            .track_key()
            .and_then(|k| self.handles.get(&k))
            .and_then(|h| h.position())
            .unwrap_or((0.0, false));
        Some(MusicState { name, pos, playing })
    }

    /// How loud the metered buses were since the last update, for `input.audio`:
    /// None without any. Silent when nothing plays them (no device).
    pub fn levels_state(&mut self) -> Option<Levels> {
        let of = |name: &str| self.out.as_ref().map(|o| o.level(name)).unwrap_or_default();
        let levels: Levels = self.mixer.buses().metered().map(|n| (n.to_string(), of(n))).collect();
        (!levels.is_empty()).then_some(levels)
    }

    /// A `volume` effect: change the levels; the music and voices follow at once.
    pub fn volume(&mut self, e: &Value) {
        self.forget_ended();
        let (cmds, changed) = self.mixer.volume(e);
        if changed && self.out.is_none() {
            self.log(format_args!("[volume] {}", self.mixer.buses().show_levels()));
        }
        self.run(cmds);
    }

    /// config()'s `buses:` (null when it has none): build them, or change
    /// them after a hot reload; the same again does nothing.
    pub fn buses(&mut self, v: &Value) {
        let cmds = self.mixer.configure_buses(v);
        self.run(cmds);
    }

    /// A `bus` effect: change a bus's volume and effects live.
    pub fn bus(&mut self, e: &Value) {
        let (cmds, log) = self.mixer.bus(e);
        if let Some(l) = log.filter(|_| self.out.is_none()) {
            self.log(format_args!("[bus] {l}"));
        }
        self.run(cmds);
    }

    /// A `listener` effect: who hears positioned sounds moved; the
    /// positioned voices follow.
    pub fn listener(&mut self, e: &Value) {
        self.forget_ended();
        let (cmds, _) = self.mixer.listener(e);
        self.run(cmds);
    }

    /// The volume levels now (for tests).
    #[cfg(test)]
    pub fn levels(&self) -> String {
        self.mixer.buses().show_levels()
    }

    /// A bus's control on the audio thread (for tests).
    #[cfg(all(test, feature = "audio"))]
    pub fn bus_ctl(&self, name: &str) -> Option<std::sync::Arc<crate::audio_bus::BusCtl>> {
        self.out.as_ref()?.graph.ctl(name)
    }

    /// The voices playing now, as (id, name), sorted (for tests).
    #[cfg(test)]
    pub fn voice_names(&self) -> Vec<(String, String)> {
        self.mixer.voice_names()
    }
}

impl Recorder for Audio {
    fn record(&mut self, id: &str, bus: &str, secs: f64) -> Result<(), String> {
        if !self.mixer.buses().has(bus) {
            return Err(format!("{bus:?} is no bus (use master, music, sound or one of config's buses)"));
        }
        let started = self.out.as_ref().and_then(|o| o.record(bus, secs));
        self.recordings.insert(id.into(), started.ok_or("no sound here to record (no output device, or --mute)")?);
        Ok(())
    }

    fn stop_recording(&mut self, id: &str) {
        if let Some(r) = self.recordings.get(id) {
            r.stop();
        }
    }

    fn recorded(&mut self) -> Vec<(String, Recorded)> {
        let ended: Vec<(String, Recorded)> = self.recordings.iter().filter_map(|(id, r)| Some((id.clone(), r.recorded()?))).collect();
        for (id, _) in &ended {
            self.recordings.remove(id);
        }
        ended
    }
}

#[cfg(feature = "audio")]
mod backend {
    use crate::audio_rules::pan_gains;
    use gay_formats::audio_buses::Level;
    use anyhow::{Context, Result};
    use rodio::source::{ChannelVolume, Source, Speed, UniformSourceIterator};
    use crate::audio_rules::SoundMake;
    use rodio::buffer::SamplesBuffer;
    use rodio::mixer::{Mixer, MixerSource};
    use rodio::{ChannelCount, DeviceSinkBuilder, MixerDeviceSink, Sample, SampleRate};
    use std::collections::HashMap;
    use std::io::Cursor;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    type Bytes = Cursor<Arc<[u8]>>;
    use crate::audio_source::{Kept, PcmSource, round, skip};
    use crate::load_media::{SoundAt, Spans};

    /// What a sound plays: a file, or a sound made from samples (`sound-make`).
    pub enum What<'a> {
        File(PathBuf),
        Made(&'a str),
    }

    /// The offline mixer's format: 48 kHz stereo, what video wants.
    const OFFLINE_RATE: u32 = 48_000;

    pub struct Out {
        /// The device playing the mix (None offline, where `offline` is pulled instead).
        _device: Option<MixerDeviceSink>,
        /// The buses, into the device's (or the offline) mixer (crate::audio_bus).
        pub graph: crate::audio_bus::Graph,
        /// The mix itself when there is no device (`movie`).
        offline: Option<MixerSource>,
        rate: SampleRate,
        channels: ChannelCount,
        /// Sound files read on first play and kept for the later ones: a
        /// short one decoded whole, a long one's bytes (each play decodes
        /// its own copy as it plays), so a play can start anywhere at once.
        clips: HashMap<PathBuf, Kept>,
        /// The frame the mixer is making, from its [`Clock`].
        clock: Arc<AtomicU64>,
        /// Sounds made from samples, by name.
        made: HashMap<String, SamplesBuffer>,
    }

    fn read(path: &Path) -> Result<Bytes> {
        let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        Ok(Cursor::new(Arc::from(bytes)))
    }

    impl Out {
        pub fn open() -> Result<Out> {
            let mut sink = DeviceSinkBuilder::open_default_sink().context("no audio output device")?;
            sink.log_on_drop(false);
            let c = sink.config();
            let (channels, rate) = (c.channel_count(), c.sample_rate());
            let mixer = sink.mixer().clone();
            Ok(Out::with(Some(sink), mixer, None, rate, channels))
        }

        /// A mixer with no device: [`Out::pull`] makes the sound.
        pub fn offline() -> Result<Out> {
            let rate = SampleRate::new(OFFLINE_RATE).expect("not 0");
            let channels = ChannelCount::new(2).expect("not 0");
            let (mixer, src) = rodio::mixer::mixer(channels, rate);
            Ok(Out::with(None, mixer, Some(src), rate, channels))
        }

        fn with(device: Option<MixerDeviceSink>, mixer: Mixer, offline: Option<MixerSource>, rate: SampleRate, channels: ChannelCount) -> Out {
            let clock = Arc::new(AtomicU64::new(0));
            // The clock keeps the mixer going (and pulled) when nothing plays.
            mixer.add(Clock { frames: clock.clone(), made: 0, ch: 0, channels, rate });
            let graph = crate::audio_bus::Graph::new(mixer, channels, rate, clock.clone());
            Out { _device: device, graph, offline, rate, channels, clips: HashMap::new(), clock, made: HashMap::new() }
        }

        pub fn rate_channels(&self) -> (u32, u16) {
            (self.rate.get(), self.channels.get())
        }

        /// Offline: the next `frames` frames of the mix, appended to `buf`.
        pub fn pull(&mut self, frames: usize, buf: &mut Vec<f32>) {
            if let Some(src) = &mut self.offline {
                let n = frames * usize::from(self.channels.get());
                buf.extend(src.by_ref().take(n).map(|s| s.clamp(-1.0, 1.0)));
            }
        }

        pub fn clear_cache(&mut self) {
            self.clips.clear();
        }

        /// Record what a bus plays, from now, up to `secs` seconds.
        pub fn record(&self, bus: &str, secs: f64) -> Option<crate::audio_record::Recording> {
            self.graph.record(bus, secs)
        }

        /// How loud a bus was since the last call.
        pub fn level(&self, bus: &str) -> Level {
            self.graph.level(bus)
        }

        pub fn define_buses(&mut self, defs: &[crate::audio_rules::BusDef]) {
            self.graph.define(defs);
        }

        pub fn steer_bus(&mut self, name: &str, to: crate::audio_rules::BusSteer, fade: f32, at: Option<f64>) {
            self.graph.steer(name, to, fade, at);
        }

        /// Keep a sound made from samples, replacing one of that name.
        pub fn make(&mut self, m: &SoundMake) {
            let channels = ChannelCount::new(m.channels).expect("1 or 2");
            let rate = SampleRate::new(m.rate).expect("at least 1000");
            self.made.insert(m.name.clone(), SamplesBuffer::new(channels, rate, m.samples.clone()));
        }

        pub fn has_made(&self, name: &str) -> bool {
            self.made.contains_key(name)
        }

        /// A sound to play once, or to loop: a file, or a made sound, `from`
        /// seconds in (a loop then plays on from its start).
        fn source(&mut self, what: What, looping: bool, from: f32) -> Result<Box<dyn Source + Send>> {
            let at = Duration::from_secs_f32(from);
            match what {
                What::File(path) => match self.clip(&path)? {
                    Kept::Whole(pcm) => Ok(Box::new(PcmSource::new(pcm, looping, at))),
                    // Past its end it has nothing left to play.
                    Kept::Long(_, Some(len)) if !looping && at >= len => Ok(Box::new(rodio::source::Empty::new())),
                    Kept::Long(bytes, len) => {
                        let at = if looping { round(at, len) } else { at };
                        Ok(crate::load::load::<SoundAt>((bytes, at, looping))?.0)
                    }
                    #[cfg(feature = "video-sound")]
                    Kept::Webm(s) => Ok(Box::new(crate::load_media::OpusSource::new(s, looping, at))),
                },
                What::Made(name) => {
                    let buf = self.made.get(name).context("no such made sound")?.clone();
                    let at = if looping { round(at, buf.total_duration()) } else { at };
                    Ok(if looping { skip(buf.repeat_infinite(), at) } else { skip(buf, at) })
                }
            }
        }

        fn clip(&mut self, path: &Path) -> Result<Kept> {
            Ok(match self.clips.get(path) {
                Some(c) => c.clone(),
                None => {
                    let c = Kept::open(path, read(path)?.into_inner())?;
                    self.clips.insert(path.to_path_buf(), c.clone());
                    c
                }
            })
        }

        /// The mixer's rate and channels.
        fn format(&self) -> (SampleRate, ChannelCount) {
            (self.rate, self.channels)
        }

        /// The audio clock now, in seconds: the frames the mixer has made.
        pub fn now(&self) -> f64 {
            self.clock.load(Ordering::Relaxed) as f64 / f64::from(self.format().0.get())
        }

        /// Mix `src` in on `bus`, now or (`when`, on the audio clock) later.
        /// It counts itself on the bus and those above while it plays.
        fn mix(&mut self, src: impl Source + Send + 'static, bus: &str, when: Option<f64>) {
            let (mixer, ctls) = self.graph.target(bus);
            let (rate, channels) = self.format();
            // Counted outside the converter, which reads a little ahead when it is made.
            let src = crate::audio_bus::Counted::new(UniformSourceIterator::new(src, channels, rate), ctls);
            match when {
                None => mixer.add(src),
                Some(when) => {
                    let clock = self.clock.clone();
                    let start = (when.max(0.0) * f64::from(rate.get())).round() as u64;
                    mixer.add(Delayed { inner: src, clock, start, pad: None, channels, rate });
                }
            }
        }

        /// A one-shot sound: nothing steers it once it plays. `when`: start
        /// then, on the audio clock (`now`), rather than at once.
        /// `from`: seconds into the sound to start from.
        #[allow(clippy::too_many_arguments, reason = "the settings of one sound effect, each read by the caller")]
        pub fn play(&mut self, what: What, bus: &str, gain: f32, pitch: f32, pan: f32, when: Option<f64>, from: f32) -> Result<()> {
            let src = self.source(what, false, from)?.speed(pitch).amplify(gain);
            if pan == 0.0 {
                self.mix(src, bus, when);
            } else {
                self.mix(ChannelVolume::new(src, pan_gains(pan).to_vec()), bus, when);
            }
            Ok(())
        }

        /// A voice at `gain` (the sound's volume times the levels), fading in
        /// over `fade`, starting at `when` and `from` as for `play`.
        #[allow(clippy::too_many_arguments, reason = "the settings of one sound effect, each read by the caller")]
        pub fn start(
            &mut self,
            what: What,
            bus: &str,
            looping: bool,
            gain: f32,
            pitch: f32,
            pan: f32,
            fade: f32,
            when: Option<f64>,
            from: f32,
        ) -> Result<Handle> {
            let src = self.source(what, looping, from)?;
            Ok(self.add(src, bus, gain, pitch, pan, fade, when))
        }

        /// A music track: looped and streamed, not decoded whole (a long
        /// track would take a lot of memory decoded), fading in over `fade`.
        pub fn start_music(&mut self, path: &Path, bus: &str, gain: f32, fade: f32) -> Result<Handle> {
            let bytes = read(path)?;
            let src = Spans(crate::load::load::<crate::load_media::LoopedSound<Bytes>>(bytes.clone())?.0);
            let h = self.add(Box::new(src), bus, gain, 1.0, 0.0, fade, None);
            // The length, for the position after the loop: read off the
            // audio thread, since some formats only tell it by decoding.
            let ctl = h.0.clone();
            let measure = move || {
                if let Ok(s) = crate::load::load::<crate::load_media::Sound<Bytes>>(bytes) {
                    let d = s.0;
                    let secs = match d.total_duration() {
                        Some(t) => t.as_secs_f64(),
                        None => {
                            let per_sec = f64::from(d.channels().get()) * f64::from(d.sample_rate().get());
                            d.count() as f64 / per_sec
                        }
                    };
                    put(&ctl.length, secs as f32);
                }
            };
            // Offline there is time to wait, and the position the game reads
            // must not depend on a thread's luck.
            if self.offline.is_some() {
                measure();
            } else {
                std::thread::spawn(measure);
            }
            Ok(h)
        }

        /// A made sound as music: looped, its length known at once from the
        /// samples. The track keeps the samples it started with, so a later
        /// `sound-make` of the same name is used the next time the music starts.
        pub fn start_made_music(&mut self, name: &str, bus: &str, gain: f32, fade: f32) -> Result<Handle> {
            let buf = self.made.get(name).context("no such made sound")?.clone();
            let secs = buf.total_duration().map_or(0.0, |t| t.as_secs_f64());
            let h = self.add(Box::new(buf.repeat_infinite()), bus, gain, 1.0, 0.0, fade, None);
            put(&h.0.length, secs as f32);
            Ok(h)
        }

        #[allow(clippy::too_many_arguments, reason = "play and start's settings, passed on")]
        fn add(
            &mut self,
            src: Box<dyn Source + Send>,
            bus: &str,
            gain: f32,
            pitch: f32,
            pan: f32,
            fade: f32,
            when: Option<f64>,
        ) -> Handle {
            let ctl = Arc::new(Ctl::default());
            let h = Handle(ctl.clone());
            h.set(gain, pitch, pan, fade, None);
            let clock = Now { frames: self.clock.clone(), rate: self.rate.get() };
            self.mix(Steered::new(src, ctl, clock, if fade > 0.0 { 0.0 } else { gain }), bus, when);
            h
        }
    }

    /// A silent source that counts the frames the mixer makes: the audio
    /// clock that sounds with `at` start by. `frames` is the frame being
    /// made now.
    struct Clock {
        frames: Arc<AtomicU64>,
        made: u64,
        ch: u16,
        channels: ChannelCount,
        rate: SampleRate,
    }

    impl Iterator for Clock {
        type Item = Sample;

        fn next(&mut self) -> Option<Sample> {
            if self.ch == 0 {
                self.frames.store(self.made, Ordering::Relaxed);
                self.made += 1;
            }
            self.ch = (self.ch + 1) % self.channels.get();
            Some(0.0)
        }
    }

    impl Source for Clock {
        fn current_span_len(&self) -> Option<usize> {
            None
        }
        fn channels(&self) -> ChannelCount {
            self.channels
        }
        fn sample_rate(&self) -> SampleRate {
            self.rate
        }
        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    /// A source in the mixer's format that stays silent until the clock
    /// reaches frame `start`. The mixer starts a source on its next frame,
    /// which may be a whole device buffer before that frame is heard; the
    /// silence counted from the clock makes the start exact to the frame.
    struct Delayed<S> {
        inner: S,
        clock: Arc<AtomicU64>,
        start: u64,
        /// Silent samples still to give, once known (on the first one asked for).
        pad: Option<u64>,
        channels: ChannelCount,
        rate: SampleRate,
    }

    impl<S: Iterator<Item = Sample>> Iterator for Delayed<S> {
        type Item = Sample;

        fn next(&mut self) -> Option<Sample> {
            let pad = self.pad.get_or_insert_with(|| {
                self.start.saturating_sub(self.clock.load(Ordering::Relaxed)) * u64::from(self.channels.get())
            });
            if *pad > 0 {
                *pad -= 1;
                return Some(0.0);
            }
            self.inner.next()
        }
    }

    impl<S: Iterator<Item = Sample>> Source for Delayed<S> {
        fn current_span_len(&self) -> Option<usize> {
            None // the format never changes: the inner source is already the mixer's
        }
        fn channels(&self) -> ChannelCount {
            self.channels
        }
        fn sample_rate(&self) -> SampleRate {
            self.rate
        }
        fn total_duration(&self) -> Option<Duration> {
            None
        }
    }

    /// What the engine wants of a voice, read by the audio thread. `seq`
    /// counts the changes queued in `changes`, so the source only looks at
    /// the queue after one.
    #[derive(Default)]
    struct Ctl {
        seq: AtomicU32,
        changes: Mutex<Vec<Change>>,
        ended: AtomicBool,
        /// Frames the source has been asked for, and their rate: the time played.
        frames: AtomicU64,
        rate: AtomicU32,
        /// A track's length in seconds (0 until known), to wrap its position.
        length: AtomicU32,
    }

    /// A change to a voice, at once (`at` None) or when the audio clock
    /// reaches `at` (seconds, see [`Out::now`]).
    #[derive(Debug, Clone, Copy)]
    struct Change {
        at: Option<f64>,
        what: Steer,
    }

    #[derive(Debug, Clone, Copy)]
    enum Steer {
        /// Ramp to `volume` over `ramp` seconds; pitch and pan at once.
        Set { volume: f32, pitch: f32, pan: f32, ramp: f32 },
        /// Ramp to silence over `fade` seconds, then end.
        Stop { fade: f32 },
    }

    /// The audio clock as a voice reads it: the frame the mixer is making, at its rate.
    #[derive(Clone)]
    struct Now {
        frames: Arc<AtomicU64>,
        rate: u32,
    }

    impl Now {
        fn secs(&self) -> f64 {
            self.frames.load(Ordering::Relaxed) as f64 / f64::from(self.rate)
        }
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
        fn queue(&self, at: Option<f64>, what: Steer) {
            let c = &self.0;
            c.changes.lock().unwrap_or_else(|e| e.into_inner()).push(Change { at, what });
            c.seq.fetch_add(1, Ordering::Release);
        }

        /// Ramp to `volume` over `ramp` seconds, with pitch and pan at once:
        /// now, or at `at` on the audio clock ([`Out::now`]).
        pub fn set(&self, volume: f32, pitch: f32, pan: f32, ramp: f32, at: Option<f64>) {
            self.queue(at, Steer::Set { volume, pitch, pan, ramp });
        }

        /// Fade out over `fade` seconds, starting now or at `at`, then end.
        pub fn stop(&self, fade: f32, at: Option<f64>) {
            self.queue(at, Steer::Stop { fade });
        }

        pub fn ended(&self) -> bool {
            self.0.ended.load(Ordering::Relaxed)
        }

        /// Seconds into the track (after its loops, once its length is
        /// known) and whether it has begun to play. None if it has ended.
        pub fn position(&self) -> Option<(f64, bool)> {
            let c = &self.0;
            if self.ended() {
                return None;
            }
            let (frames, rate) = (c.frames.load(Ordering::Relaxed), c.rate.load(Ordering::Relaxed));
            let mut pos = if rate == 0 { 0.0 } else { frames as f64 / f64::from(rate) };
            let len = f64::from(get(&c.length));
            if len > 0.0 {
                pos %= len;
            }
            Some((pos, frames > 0))
        }
    }

    /// The shortest ramp: a live change this fast doesn't click.
    const MIN_RAMP: f32 = 0.01;

    /// A source the engine steers through a `Ctl`: gain ramps, pitch and
    /// pan, each at once or at a time on the audio clock. A mono source
    /// comes out as stereo so it can pan; stereo pans by balance; more
    /// channels don't pan.
    struct Steered {
        input: Speed<Box<dyn Source + Send>>,
        ctl: Arc<Ctl>,
        seq: u32,
        clock: Now,
        /// Changes taken from the queue, by time, not yet due.
        pending: Vec<Change>,
        gain: f32,
        target: f32,
        step: f32,
        gains: [f32; 2],
        stopping: bool,
        /// Frames asked of the input so far (for `Ctl::frames`).
        frames: u64,
        /// The channel the next sample is for, and the mono sample being upmixed.
        ch: u16,
        mono: Sample,
        done: bool,
    }

    impl Steered {
        fn new(input: Box<dyn Source + Send>, ctl: Arc<Ctl>, clock: Now, gain: f32) -> Steered {
            ctl.rate.store(input.sample_rate().get(), Ordering::Relaxed);
            Steered {
                input: input.speed(1.0),
                ctl,
                seq: 0,
                clock,
                pending: Vec::new(),
                gain,
                target: gain,
                step: 0.0,
                gains: [1.0, 1.0],
                stopping: false,
                frames: 0,
                ch: 0,
                mono: 0.0,
                done: false,
            }
        }

        fn in_channels(&self) -> u16 {
            self.input.channels().get()
        }

        /// Take new changes from the queue (unless the engine holds it just
        /// now: then next frame), and carry out those that are due, in order.
        fn read_ctl(&mut self) {
            let seq = self.ctl.seq.load(Ordering::Acquire);
            if seq != self.seq
                && let Ok(mut q) = self.ctl.changes.try_lock()
            {
                self.seq = seq;
                self.pending.append(&mut q);
                // Stable: changes for the same time keep the order they were sent in.
                self.pending.sort_by(|a, b| a.at.unwrap_or(0.0).total_cmp(&b.at.unwrap_or(0.0)));
            }
            if self.pending.is_empty() {
                return;
            }
            let now = self.clock.secs();
            let due = self.pending.iter().take_while(|c| c.at.is_none_or(|t| t <= now)).count();
            for i in 0..due {
                let what = self.pending[i].what;
                self.apply(what);
            }
            self.pending.drain(..due);
        }

        fn apply(&mut self, what: Steer) {
            let ramp = match what {
                Steer::Set { volume, pitch, pan, ramp } => {
                    self.input.set_factor(pitch);
                    self.gains = pan_gains(pan);
                    if self.stopping {
                        return; // the stop's fade goes on
                    }
                    self.target = volume;
                    ramp
                }
                Steer::Stop { fade } => {
                    self.stopping = true;
                    self.target = 0.0;
                    if self.frames <= 1 {
                        self.gain = 0.0; // stopped before it was heard: it never plays
                    }
                    fade
                }
            };
            let frames = ramp.max(MIN_RAMP) * self.input.sample_rate().get() as f32;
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
                self.frames += 1;
                self.ctl.frames.store(self.frames, Ordering::Relaxed);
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

    /// Dropped before it ended (its bus was built again, say): it has ended,
    /// so the rules hear of it.
    impl Drop for Steered {
        fn drop(&mut self) {
            self.ctl.ended.store(true, Ordering::Relaxed);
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

        /// A voice over `frames` frames of 1.0 at 1000 Hz, steered by a
        /// fresh handle, starting at `gain`.
        fn voice(channels: u16, frames: usize, gain: f32) -> (Steered, Handle) {
            let data = vec![1.0; frames * channels as usize];
            let src = SamplesBuffer::new(ChannelCount::new(channels).unwrap(), SampleRate::new(1000).unwrap(), data);
            let ctl = Arc::new(Ctl::default());
            (Steered::new(Box::new(src), ctl.clone(), still(), gain), Handle(ctl))
        }

        /// An audio clock at 1000 Hz stopped at 0 (tests move it by hand).
        fn still() -> Now {
            Now { frames: Arc::new(AtomicU64::new(0)), rate: 1000 }
        }

        fn frames(v: &mut Steered, n: usize) -> Vec<[f32; 2]> {
            (0..n).map_while(|_| Some([v.next()?, v.next()?])).collect()
        }

        #[test]
        fn fades_in_and_out() {
            let (mut v, h) = voice(1, 1000, 0.0);
            h.set(1.0, 1.0, 0.0, 0.1, None); // 0.1 s: 100 frames at 1000 Hz
            assert_eq!(v.channels().get(), 2, "mono comes out as stereo");
            let f = frames(&mut v, 100);
            assert!((f[49][0] - 0.5).abs() < 0.02, "{:?}", f[49]);
            assert!((f[99][0] - 1.0).abs() < 1e-4, "{:?}", f[99]);
            h.stop(0.05, None);
            let f = frames(&mut v, 100);
            assert!(f.len() < 55 && f.len() >= 49, "stops after the fade: {} frames", f.len());
            assert!(h.ended());
            assert_eq!(v.next(), None);
        }

        #[test]
        fn live_volume_pan_and_pitch() {
            let (mut v, h) = voice(1, 1000, 1.0);
            h.set(0.5, 2.0, -1.0, 0.0, None);
            // The 10 ms ramp is 20 frames at the doubled rate.
            let f = frames(&mut v, 40);
            assert_eq!(f[39], [0.5, 0.0], "hard left, at the new volume after a short ramp");
            assert_eq!(v.sample_rate().get(), 2000, "pitch 2 plays twice as fast");
            // A stereo sound pans by balance.
            let (mut v, h) = voice(2, 100, 1.0);
            h.set(1.0, 1.0, 0.5, 0.0, None);
            assert_eq!(v.channels().get(), 2);
            assert_eq!(frames(&mut v, 20)[19], [0.5, 1.0]);
        }

        #[test]
        fn steers_and_stops_wait_for_their_time() {
            let (mut v, h) = voice(1, 1000, 1.0);
            let clock = still();
            v.clock = clock.clone();
            // Due at 0.05 s on the audio clock, which stands at 0: nothing yet.
            h.set(0.5, 2.0, -1.0, 0.0, Some(0.05));
            h.stop(0.02, Some(0.08));
            assert_eq!(frames(&mut v, 30)[29], [1.0, 1.0]);
            clock.frames.store(50, Ordering::Relaxed);
            assert_eq!(frames(&mut v, 30)[29], [0.5, 0.0], "the steer, once its time comes");
            assert_eq!(v.sample_rate().get(), 2000);
            assert!(!h.ended());
            // A steer at once goes ahead of the stop, which is still to come.
            h.set(0.8, 1.0, 0.0, 0.0, None);
            assert_eq!(frames(&mut v, 30)[29], [0.8, 0.8]);
            clock.frames.store(80, Ordering::Relaxed);
            let f = frames(&mut v, 100);
            assert!(f.len() >= 19 && f.len() < 25, "stops after its 20 ms fade: {} frames", f.len());
            assert!(h.ended());
        }

        #[test]
        fn a_steer_after_a_stop_keeps_the_fade() {
            let (mut v, h) = voice(1, 1000, 1.0);
            frames(&mut v, 5);
            h.stop(0.1, None);
            assert_eq!(frames(&mut v, 10).len(), 10);
            h.set(1.0, 1.0, 0.0, 0.0, None);
            let n = frames(&mut v, 200).len();
            assert!((85..95).contains(&n), "the rest of the 100-frame fade: {n}");
        }

        #[test]
        fn stopped_before_it_is_heard_never_plays() {
            let (mut v, h) = voice(1, 1000, 1.0);
            h.stop(0.5, None);
            assert_eq!(v.next(), None);
            assert!(h.ended());
        }

        #[test]
        fn delayed_waits_for_its_frame() {
            let clock = Arc::new(AtomicU64::new(100));
            let src = SamplesBuffer::new(ChannelCount::new(2).unwrap(), SampleRate::new(1000).unwrap(), vec![1.0; 4]);
            let (channels, rate) = (src.channels(), src.sample_rate());
            let mut d = Delayed { inner: src, clock: clock.clone(), start: 103, pad: None, channels, rate };
            let got: Vec<f32> = d.by_ref().collect();
            assert_eq!(got, [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], "3 frames of silence first");
            // Asked for after its frame: it starts at once.
            let src = SamplesBuffer::new(channels, rate, vec![1.0; 2]);
            let mut d = Delayed { inner: src, clock, start: 50, pad: None, channels, rate };
            assert_eq!(d.next(), Some(1.0));
        }

        #[test]
        fn clock_counts_frames() {
            let frames = Arc::new(AtomicU64::new(0));
            let mut c = Clock { frames: frames.clone(), made: 0, ch: 0, channels: ChannelCount::new(2).unwrap(), rate: SampleRate::new(1000).unwrap() };
            for _ in 0..7 {
                c.next();
            }
            assert_eq!(frames.load(Ordering::Relaxed), 3, "the 4th frame (index 3) is being made");
        }

        #[test]
        fn a_sound_that_ends_is_ended() {
            let (mut v, h) = voice(1, 10, 1.0);
            h.set(1.0, 1.0, 0.0, 0.0, None);
            assert_eq!(frames(&mut v, 100).len(), 10);
            assert!(h.ended());
            // A loop keeps going.
            let data = vec![1.0; 10];
            let src = SamplesBuffer::new(ChannelCount::new(1).unwrap(), SampleRate::new(1000).unwrap(), data);
            let ctl = Arc::new(Ctl::default());
            let mut v = Steered::new(Box::new(src.buffered().repeat_infinite()), ctl.clone(), still(), 1.0);
            Handle(ctl.clone()).set(1.0, 1.0, 0.0, 0.0, None);
            assert_eq!(frames(&mut v, 100).len(), 100);
            assert!(!Handle(ctl).ended());
        }
    }
}

#[cfg(not(feature = "audio"))]
#[path = "audio_off.rs"]
mod backend;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// The first frame of `buf` (interleaved stereo) that is not silent.
    #[cfg(feature = "audio")]
    fn first_heard(buf: &[f32]) -> Option<usize> {
        buf.iter().position(|s| *s != 0.0).map(|i| i / 2)
    }

    #[cfg(feature = "audio")]
    #[test]
    fn offline_mix_places_sounds_on_the_frame() {
        let mut a = Audio::offline(PathBuf::from("/nonexistent"));
        assert_eq!(a.format(), Some((48_000, 2)));
        a.make(&json!({"sound-make": "blip", "rate": 48000, "samples": vec![0.5; 100]}));
        let mut buf = Vec::new();
        // Half a second of silence, then a sound with no `at` starts on the next frame...
        a.pull(24_000, &mut buf);
        assert_eq!(buf.len(), 48_000);
        assert_eq!(first_heard(&buf), None);
        a.set_tick(Some(0.5));
        a.sound(&json!({"sound": "blip"}));
        buf.clear();
        a.pull(4_800, &mut buf);
        assert_eq!(first_heard(&buf), Some(0));
        // ...and one with `at` exactly that long after its tick, with no device latency.
        a.set_tick(Some(0.6));
        a.sound(&json!({"sound": "blip", "at": 0.01}));
        buf.clear();
        a.pull(4_800, &mut buf);
        assert_eq!(first_heard(&buf), Some(480));
    }

    #[cfg(feature = "audio")]
    #[test]
    fn offline_mix_times_steers_and_stops() {
        let mut a = Audio::offline(PathBuf::from("/nonexistent"));
        a.make(&json!({"sound-make": "pad", "rate": 48000, "samples": vec![0.5; 48_000]}));
        let mut buf = Vec::new();
        a.set_tick(Some(0.0));
        a.sound(&json!({"sound": "pad", "id": "p"}));
        a.pull(4_800, &mut buf);
        assert_eq!(buf[2 * 4_799], 0.5);
        // A steer 10 ms into the next tick (0.1 s) leaves the first 480 frames alone...
        a.set_tick(Some(0.1));
        a.sound(&json!({"sound": "pad", "id": "p", "volume": 0.5, "at": 0.01}));
        buf.clear();
        a.pull(4_800, &mut buf);
        assert_eq!(buf[2 * 470], 0.5, "before its time");
        assert!((buf[2 * 1_000] - 0.25).abs() < 1e-6, "after it and its 10 ms ramp: {}", buf[2 * 1_000]);
        // ...and a stop 20 ms in ends it then.
        a.set_tick(Some(0.2));
        a.stop(&json!({"sound-stop": "p", "at": 0.02}));
        buf.clear();
        a.pull(4_800, &mut buf);
        assert!((buf[2 * 900] - 0.25).abs() < 1e-6, "still playing before the stop");
        let last = buf.iter().rposition(|s| *s != 0.0).map(|i| i / 2).unwrap();
        assert!((960..960 + 480 + 5).contains(&last), "ends 10 ms after 20 ms in: frame {last}");
    }

    #[cfg(feature = "audio")]
    #[test]
    fn made_sound_plays_as_music_with_a_known_length() {
        let mut a = Audio::offline(PathBuf::from("/nonexistent"));
        // 1.5 s at 22050 Hz, mono.
        a.make(&json!({"sound-make": "song", "rate": 22050, "samples": vec![0.5; 33_075]}));
        a.music(&json!({"music": "song"}));
        let state = |a: &mut Audio| a.music_state(0.0).map(|m| (m.name, m.pos, m.playing));
        let (name, pos, _) = state(&mut a).unwrap();
        assert_eq!(name, "song");
        assert!(pos < 0.01, "pos {pos}"); // the length is known before a frame plays
        let mut buf = Vec::new();
        a.pull(48_000, &mut buf); // 1 s
        let (name, pos, playing) = state(&mut a).unwrap();
        assert_eq!((name.as_str(), playing), ("song", true));
        assert!((pos - 1.0).abs() < 0.01, "pos {pos}");
        a.pull(36_000, &mut buf); // 1.75 s in: 0.25 s into the second loop
        let (_, pos, _) = state(&mut a).unwrap();
        assert!((pos - 0.25).abs() < 0.01, "pos {pos}");
        assert_eq!(buf[2 * 80_000], 0.5, "still looping at 1.67 s");
        // Making the sound again leaves the playing track alone.
        a.make(&json!({"sound-make": "song", "rate": 22050, "samples": vec![0.25; 11_025]}));
        a.pull(12_000, &mut buf);
        assert_eq!(buf[2 * 90_000], 0.5);
        assert!(state(&mut a).is_some());
        a.music(&json!({"music": null}));
        assert_eq!(state(&mut a), None);
    }

    #[cfg(feature = "audio")]
    #[test]
    fn music_with_neither_file_nor_made_sound_warns() {
        let mut a = Audio::offline(PathBuf::from("/nonexistent"));
        a.music(&json!({"music": "nothing"}));
        assert!(a.warned.contains("nothing"));
        assert!(a.music_state(0.0).is_none(), "the missing track ends");
    }

    #[test]
    fn silent_music_of_a_made_sound_wraps_at_its_length() {
        let mut a = Audio::silent();
        a.make(&json!({"sound-make": "song", "rate": 1000, "samples": vec![0.0; 1500]}));
        a.music(&json!({"music": "song"}));
        let pos = |a: &mut Audio| a.music_state(1.0).map(|m| m.pos);
        assert_eq!(pos(&mut a), Some(1.0));
        assert_eq!(pos(&mut a), Some(0.5));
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
        a.game_started(1, &Value::Null);
        a.sound(&json!({"sound": "engine", "id": "car", "loop": true}));
        a.game_started(1, &Value::Null);
        assert_eq!(names(&a).len(), 1);
        a.game_started(2, &Value::Null);
        assert!(names(&a).is_empty());
    }

    #[test]
    fn volume_effect_keeps_levels() {
        let mut a = Audio::silent();
        a.volume(&json!({"volume": {"music": 0.5}}));
        a.volume(&json!({"volume": {"master": 0.8}}));
        assert_eq!(a.levels(), "master 0.8 music 0.5 sound 1");
        a.music(&json!({"music": "theme", "volume": 0.5}));
        a.sound(&json!({"sound": "hit"}));
        assert_eq!(a.levels(), "master 0.8 music 0.5 sound 1");
    }

    #[test]
    fn finds_files() {
        let dir = gay_test_tmp::dir().join(format!("gay-audio-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.ogg"), b"").unwrap();
        std::fs::write(dir.join("a.mp3"), b"").unwrap();
        std::fs::write(dir.join("b.wav"), b"").unwrap();
        assert_eq!(find_file(&dir, "a", "sound"), Ok(dir.join("a.ogg")));
        assert_eq!(find_file(&dir, "a.mp3", "sound"), Ok(dir.join("a.mp3")));
        assert_eq!(find_file(&dir, "b", "sound"), Ok(dir.join("b.wav")));
        assert!(find_file(&dir, "c", "sound").is_err());
        assert!(find_file(&dir, "../a", "sound").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn music_position_without_a_device_follows_update_time() {
        let mut a = Audio::silent();
        assert_eq!(a.music_state(0.5), None);
        a.music(&json!({"music": "theme"}));
        let at = |a: &mut Audio, dt| a.music_state(dt).map(|m| (m.name, m.pos, m.playing));
        assert_eq!(at(&mut a, 0.25), Some(("theme".into(), 0.25, true)));
        assert_eq!(at(&mut a, 0.25), Some(("theme".into(), 0.5, true)));
        a.music(&json!({"music": "theme", "volume": 0.5})); // the same track plays on
        assert_eq!(at(&mut a, 0.5), Some(("theme".into(), 1.0, true)));
        a.music(&json!({"music": "boss", "fade": 1}));
        assert_eq!(at(&mut a, 0.25), Some(("boss".into(), 0.25, true)));
        a.music(&json!({"music": null}));
        assert_eq!(a.music_state(0.25), None);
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

/// The game's side of `input.music` (crates/gay-core/src/input.rs `MusicState`, filled
/// from [`Audio::music_state`]).
#[cfg(test)]
#[path = "audio_game_tests.rs"]
mod game_tests;

#[cfg(all(test, feature = "audio"))]
#[path = "audio_from_tests.rs"]
mod from_tests;
