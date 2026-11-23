//! The `sound` and `music` effects.
//!
//!   {"sound" "hit" "volume" 0.8 "pitch" 1.2 "pan" -0.5}   one-shot, from assets/hit.(wav|ogg|mp3)
//!   {"music" "theme" "volume" 0.5}                         loop a track (same track: only the volume changes)
//!   {"music" nil}                                          stop the music
//!   {"volume" {"master" 0.8 "music" 0.5 "sound" 1}}         the player's volume settings
//!
//! The `volume` levels (0 to 1, each 1 at start) scale every later sound and
//! the music, which changes at once: a game's options menu sets them and
//! need not touch each `sound` effect. A level left out keeps its value.
//!
//! Audio is output only: nothing here feeds back into `update`, so record,
//! replay and `shot` stay deterministic. `shot`, `replay` and `run --mute`
//! use `Audio::silent()`, which only logs. When there is no output device, or
//! the engine was built without the `audio` feature, `Audio::open` logs once
//! and falls back to the same silent mode.

use serde_json::Value;
use std::collections::HashSet;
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
}

/// A parsed `music` effect: `None` stops the music.
#[derive(Debug, Clone, PartialEq)]
pub struct Music {
    pub track: Option<String>,
    pub volume: f32,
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
        })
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
        Some(Music { track, volume: num(e, "volume", 1.0, 0.0, 4.0) })
    }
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

    fn warn(&mut self, name: &str, msg: String) {
        if self.warned.insert(name.to_string()) {
            eprintln!("[audio] {msg}");
        }
    }

    /// Play a `sound` effect.
    pub fn sound(&mut self, e: &Value) {
        let Some(mut s) = Sound::parse(e) else { return };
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
        let Some(name) = &m.track else { return out.stop_music() };
        let volume = self.levels.music(m.volume);
        if out.music_track() == Some(name.as_str()) {
            return out.set_music_volume(volume);
        }
        let Some(path) = find_file(&self.assets, name) else {
            out.stop_music();
            let msg = format!("music {name:?}: no assets/{name}.(wav|ogg|mp3)");
            return self.warn(name, msg);
        };
        if let Err(err) = out.play_music(&path, name, volume) {
            self.warn(name, format!("music {name:?}: {err}"));
        }
    }

    /// A `volume` effect: change the levels; the music follows at once.
    pub fn volume(&mut self, e: &Value) {
        let (levels, note) = self.levels.with(e.get("volume").unwrap_or(&Value::Null));
        if let Some(n) = note {
            self.warn(&n.clone(), n);
        }
        if levels == self.levels {
            return;
        }
        self.levels = levels;
        match &mut self.out {
            Some(out) => out.set_music_volume(levels.music(self.music_volume)),
            None => println!("[volume] {}", levels.show()),
        }
    }

    /// The volume levels now (for tests).
    #[cfg(test)]
    pub fn levels(&self) -> Levels {
        self.levels
    }
}

#[cfg(feature = "audio")]
mod backend {
    use super::Sound;
    use anyhow::{Context, Result};
    use rodio::source::{Buffered, ChannelVolume, Source};
    use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player};
    use std::collections::HashMap;
    use std::io::Cursor;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    type Bytes = Cursor<Arc<[u8]>>;
    type Clip = Buffered<Decoder<Bytes>>;

    pub struct Out {
        sink: MixerDeviceSink,
        /// Decoded once on first play, then shared by every later play.
        clips: HashMap<PathBuf, Clip>,
        music: Option<(String, Player)>,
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

        pub fn play(&mut self, path: &Path, s: &Sound) -> Result<()> {
            let clip = match self.clips.get(path) {
                Some(c) => c.clone(),
                None => {
                    let c = Decoder::try_from(read(path)?)?.buffered();
                    self.clips.insert(path.to_path_buf(), c.clone());
                    c
                }
            };
            let src = clip.speed(s.pitch).amplify(s.volume);
            let mixer = self.sink.mixer();
            if s.pan == 0.0 {
                mixer.add(src);
            } else {
                mixer.add(ChannelVolume::new(src, s.gains().to_vec()));
            }
            Ok(())
        }

        pub fn music_track(&self) -> Option<&str> {
            self.music.as_ref().map(|(n, _)| n.as_str())
        }

        pub fn set_music_volume(&mut self, v: f32) {
            if let Some((_, p)) = &self.music {
                p.set_volume(v);
            }
        }

        pub fn stop_music(&mut self) {
            if let Some((_, p)) = self.music.take() {
                p.stop();
            }
        }

        pub fn play_music(&mut self, path: &Path, name: &str, volume: f32) -> Result<()> {
            self.stop_music();
            // Streamed, not buffered: a long track would take a lot of memory decoded.
            let src = Decoder::new_looped(read(path)?)?;
            let player = Player::connect_new(self.sink.mixer());
            player.set_volume(volume);
            player.append(src);
            self.music = Some((name.to_string(), player));
            Ok(())
        }
    }
}

#[cfg(not(feature = "audio"))]
mod backend {
    use super::Sound;
    use anyhow::{bail, Result};
    use std::path::Path;

    pub enum Out {}

    impl Out {
        pub fn open() -> Result<Out> {
            bail!("built without the `audio` feature")
        }
        pub fn clear_cache(&mut self) {}
        pub fn play(&mut self, _: &Path, _: &Sound) -> Result<()> {
            match *self {}
        }
        pub fn music_track(&self) -> Option<&str> {
            match *self {}
        }
        pub fn set_music_volume(&mut self, _: f32) {}
        pub fn stop_music(&mut self) {}
        pub fn play_music(&mut self, _: &Path, _: &str, _: f32) -> Result<()> {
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
        assert_eq!(s, Sound { name: "hit".into(), volume: 1.0, pitch: 1.0, pan: 0.0 });
        let s = Sound::parse(&json!({"sound": "hit", "volume": 9, "pitch": 0, "pan": -3})).unwrap();
        assert_eq!((s.volume, s.pitch, s.pan), (4.0, 0.05, -1.0));
        assert_eq!(s.gains(), [1.0, 0.0]);
        assert!(Sound::parse(&json!({"sound": 3})).is_none());
    }

    #[test]
    fn pan_gains() {
        let g = |pan| Sound { name: String::new(), volume: 1.0, pitch: 1.0, pan }.gains();
        assert_eq!(g(0.0), [1.0, 1.0]);
        assert_eq!(g(0.5), [0.5, 1.0]);
        assert_eq!(g(-1.0), [1.0, 0.0]);
    }

    #[test]
    fn parse_music() {
        assert_eq!(Music::parse(&json!({"music": "theme", "volume": 0.5})).unwrap(),
            Music { track: Some("theme".into()), volume: 0.5 });
        assert_eq!(Music::parse(&json!({"music": null})).unwrap().track, None);
        assert!(Music::parse(&json!({"music": 1})).is_none());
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
