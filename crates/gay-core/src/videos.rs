//! The `video` effect (#908): videos played on the game's tick clock.
//!
//! ```yaml
//! - {video: intro, file: videos/intro.webm}   # play assets/videos/intro.webm as "intro"
//! - {video: intro, pause: true}               # pause; pause: false plays on
//! - {video: intro, seek: 4.5}                 # jump to 4.5 s
//! - {video: intro, stop: true}                # stop and forget it
//! #   input.videos.intro = {time, length, playing, paused, ended, loop, size}
//! ```
//!
//! - `pause` or `seek` with no video of that id playing starts one there
//!   (paused, or at that time).
//! - The id names the picture too: `sprite: intro` (or a texture, a canvas
//!   image, anything drawn by name) draws the video's current frame.
//! - `file` is under `assets/` (default: the id and `.webm`). `loop: true`
//!   starts over at the end. Its sound, the file beside it
//!   (`videos/intro.ogg`, `.wav` or `.mp3`) or else the WebM's own Opus
//!   track, plays with the video as the voice `video:ID`, at its `volume`,
//!   on the audio bus `bus` names (the `sound` bus by default); `sound:
//!   false` leaves it out.
//! - The time moves by each update's `dt`, so a replay, `shot`, `movie` and
//!   rollback see the same frames, a paused game pauses its videos and a slow
//!   machine drops frames instead of falling behind. A turn-based game
//!   (tick rate 0) has no dt, so its videos stand still.
//! - The pictures come from a native plugin that draws
//!   ([`gay_ys_host::plugins::picture`]): on the desktop, the `video` plugin
//!   (crates/gay-video, `--features video`), which the game names in
//!   `requires:`. Without one the play state still runs, with no length and
//!   no picture.
//! - The sound follows the video: it starts with it, stops on a pause, and
//!   starts again at the video's time (the sound's `from`) on a resume, a
//!   seek and each loop. Time travel and rollback bring back the play state
//!   and pictures, not the sound.

use gay_ys_host::plugins::picture::{Picture, PictureBackend};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// Is `e` a `video` effect?
pub fn is_effect(e: &Value) -> bool {
    e.get("video").is_some()
}

/// The sound files that play with a video, beside it, in the order tried.
const SOUND_ENDINGS: &[&str] = &["ogg", "wav", "mp3"];

/// One playing (or paused, or ended) video.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    /// Its file, under assets/.
    pub file: String,
    /// Seconds into it.
    pub time: f64,
    pub paused: bool,
    pub looping: bool,
    /// From the plugin, once it opened the file.
    pub length: Option<f64>,
    pub size: Option<(u32, u32)>,
    /// It reached its end (and doesn't loop).
    pub ended: bool,
    /// Its sound (its name, as a `sound` effect names it): the file beside
    /// it, else the video itself when it has an Opus track; None for none.
    pub sound: Option<String>,
    pub volume: f64,
    /// The audio bus its sound plays on (`bus`; None: the sound bus).
    pub bus: Option<String>,
}

impl Clip {
    fn playing(&self) -> bool {
        !self.paused && !self.ended
    }

    fn to_json(&self) -> Value {
        json!({
            "time": self.time,
            "length": self.length,
            "playing": self.playing(),
            "paused": self.paused,
            "ended": self.ended,
            "loop": self.looping,
            "size": self.size.map(|(w, h)| json!([w, h])),
        })
    }
}

/// The game's videos, by id.
#[derive(Default)]
pub struct Videos {
    pub clips: BTreeMap<String, Clip>,
    /// The plugin that makes their pictures, if the game requires one.
    pub backend: Option<Box<dyn PictureBackend>>,
    /// Effects they make for the renderer and the mixer (the sound, image
    /// drops), handed out with the next update's.
    out: Vec<Value>,
    /// Said that there is no plugin to draw them.
    warned: bool,
    /// The page draws them (the browser, web/video.js): no plugin is
    /// needed, and each video's size and length come later ([`Videos::opened`]).
    pub page: bool,
    /// Videos a restored state has that the plugin doesn't have open (they
    /// stopped, or another file took the id, after it was kept).
    reopen: std::collections::BTreeSet<String>,
    /// Pictures of videos that stopped, for the renderer to forget at once
    /// (no effect: time travel has no update to carry one, and online one
    /// would wait for its tick to settle).
    dropped: Vec<String>,
}

/// What [`Videos::take`] reads files with: the bytes of a file under the
/// game's assets/, and whether one is there.
pub trait Assets {
    fn read(&self, name: &str) -> std::io::Result<Vec<u8>>;
    fn has(&self, name: &str) -> bool;
}

/// A name under assets/ that stays there: relative, without `..`.
fn asset_name(name: &str) -> Result<String, String> {
    let n = name.replace('\\', "/");
    if n.is_empty() || n.starts_with('/') || n.contains(':') || n.split('/').any(|p| p == ".." || p.is_empty()) {
        return Err(format!("video file {name:?}: want a file under assets/, like videos/intro.webm"));
    }
    Ok(n)
}

impl Videos {
    /// A restart: every video stops (their pictures go too).
    pub fn reset(&mut self) {
        for id in std::mem::take(&mut self.clips).into_keys() {
            self.forget(&id);
        }
    }

    /// The state to keep for time travel and rollback.
    pub fn snapshot(&self) -> BTreeMap<String, Clip> {
        self.clips.clone()
    }

    /// Back to a kept state: videos that weren't playing then stop, and the
    /// rest show their frame at the kept time on the next draw.
    pub fn restore(&mut self, clips: BTreeMap<String, Clip>) {
        for (id, c) in &clips {
            if self.clips.get(id).map(|now| &now.file) != Some(&c.file) {
                self.reopen.insert(id.clone());
            }
        }
        let gone: Vec<String> = self.clips.keys().filter(|id| !clips.contains_key(*id)).cloned().collect();
        for id in gone {
            self.forget(&id);
        }
        self.clips = clips;
    }

    fn forget(&mut self, id: &str) {
        if let Some(b) = &mut self.backend {
            b.close(id);
        }
        // The renderer forgets its picture at once (Game::video_drops), not
        // through an effect, which online would wait for its tick to settle
        // and could then remove the picture of a video started again since.
        self.dropped.push(id.to_string());
        self.out.push(json!({"sound-stop": format!("video:{id}")}));
    }

    /// (Re)start a clip's sound at the clip's time (`from`), on its bus.
    fn sound_now(&mut self, id: &str) {
        let Some(c) = self.clips.get(id) else { return };
        if let Some(name) = &c.sound {
            let voice = format!("video:{id}");
            self.out.push(json!({"sound-stop": voice}));
            let mut e = json!({"sound": name, "id": voice, "volume": c.volume});
            if c.time > 0.0 {
                e["from"] = json!(c.time);
            }
            if let Some(bus) = &c.bus {
                e["bus"] = json!(bus);
            }
            self.out.push(e);
        }
    }

    /// Stop a clip's sound (a pause, a seek while paused).
    fn sound_off(&mut self, id: &str) {
        if self.clips.get(id).is_some_and(|c| c.sound.is_some()) {
            self.out.push(json!({"sound-stop": format!("video:{id}")}));
        }
    }

    /// Take the `video` effects among fx and carry them out; returns the rest.
    pub fn take(&mut self, fx: Vec<Value>, assets: &dyn Assets) -> Vec<Value> {
        let (ours, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(is_effect);
        for e in &ours {
            if let Err(m) = self.apply(e, assets) {
                crate::note!("[video] {m}");
            }
        }
        rest
    }

    fn apply(&mut self, e: &Value, assets: &dyn Assets) -> Result<(), String> {
        let id = match e.get("video") {
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            other => return Err(format!("a video effect names its video: {{\"video\" \"intro\" ...}}, not {}", other.unwrap_or(&Value::Null))),
        };
        if let Some(stop) = e.get("stop") {
            if stop.as_bool() != Some(false) && self.clips.remove(&id).is_some() {
                self.forget(&id);
            }
            return Ok(());
        }
        // pause or seek without a file steers the video playing under the id;
        // with a file, or when none plays, it starts one.
        let control = e.get("pause").is_some() || e.get("seek").is_some();
        if control && e.get("file").is_none() && self.clips.contains_key(&id) {
            // Both read first, so a mistake in one changes nothing.
            let pause = match e.get("pause") {
                Some(p) => Some(p.as_bool().ok_or_else(|| format!("{id}: pause wants true or false, not {p}"))?),
                None => None,
            };
            let seek = match e.get("seek") {
                Some(s) => Some(s.as_f64().filter(|t| t.is_finite() && *t >= 0.0).ok_or_else(|| format!("{id}: seek wants seconds (0 or more), not {s}"))?),
                None => None,
            };
            let Some(clip) = self.clips.get_mut(&id) else { return Ok(()) };
            let was = clip.playing();
            if let Some(p) = pause {
                clip.paused = p;
            }
            // A seek moves the sound with it, so it starts again there.
            let moved = seek.is_some();
            if let Some(t) = seek {
                clip.time = clip.length.map_or(t, |l| t.min(l));
                clip.ended = clip.length.is_some_and(|l| !clip.looping && clip.time >= l);
            }
            match (was, self.clips[&id].playing()) {
                (_, true) if moved || !was => self.sound_now(&id),
                (true, false) => self.sound_off(&id),
                _ => {}
            }
            return Ok(());
        }
        // Play: a new video under this id, from its start.
        let file = match e.get("file") {
            None | Some(Value::Null) => format!("{id}.webm"),
            Some(Value::String(f)) => f.clone(),
            Some(other) => return Err(format!("{id}: file wants a name under assets/, not {other}")),
        };
        let file = asset_name(&file)?;
        if self.clips.remove(&id).is_some() {
            self.forget(&id);
        }
        let stem = file.rsplit_once('.').map_or(file.as_str(), |(s, _)| s).to_string();
        let wants_sound = e.get("sound") != Some(&Value::Bool(false));
        // A file beside it, else its own sound track where the plugin finds
        // one (below). The page reads no files, so it tries the file beside
        // it and then the video's own track (web/audio.js).
        let beside = wants_sound && SOUND_ENDINGS.iter().any(|x| assets.has(&format!("{stem}.{x}")));
        let sound = beside.then_some(stem);
        let mut clip = Clip {
            file: file.clone(),
            time: 0.0,
            paused: e.get("pause").and_then(Value::as_bool).unwrap_or(false),
            looping: e.get("loop").and_then(Value::as_bool).unwrap_or(false),
            length: None,
            size: None,
            ended: false,
            sound,
            bus: e.get("bus").and_then(Value::as_str).map(str::to_string),
            volume: e.get("volume").and_then(Value::as_f64).filter(|v| v.is_finite()).unwrap_or(1.0).clamp(0.0, 4.0),
        };
        let mut problem = None;
        match &mut self.backend {
            Some(b) => match assets.read(&file).map_err(|err| format!("{id}: assets/{file}: {err}")).and_then(|bytes| b.open(&id, bytes).map_err(|err| format!("{id}: assets/{file}: {err}"))) {
                Ok(o) => {
                    clip.length = Some(o.length);
                    clip.size = Some((o.width, o.height));
                    // Only a `.webm` name is played as a video's track
                    // (audio_rules::file_names).
                    if wants_sound && clip.sound.is_none() && o.sound && file.ends_with(".webm") {
                        clip.sound = Some(file.clone());
                    }
                }
                Err(m) => problem = Some(m),
            },
            None if self.page => {}
            None if !self.warned => {
                self.warned = true;
                problem = Some("no plugin draws videos in this build: add video to config requires: (the desktop engine needs --features video)".into());
            }
            None => {}
        }
        if let Some(t) = e.get("seek").and_then(Value::as_f64).filter(|t| t.is_finite() && *t > 0.0) {
            clip.time = clip.length.map_or(t, |l| t.min(l));
        }
        let quiet = clip.paused;
        self.clips.insert(id.clone(), clip);
        if !quiet {
            self.sound_now(&id);
        }
        problem.map_or(Ok(()), Err)
    }

    /// Move the playing videos on by an update's `dt`. A video that loops
    /// starts over (and its sound with it); one that doesn't stops at its end.
    pub fn tick(&mut self, dt: f64) {
        if !(dt.is_finite() && dt > 0.0) {
            return;
        }
        let mut looped = Vec::new();
        for (id, c) in &mut self.clips {
            if !c.playing() {
                continue;
            }
            c.time += dt;
            match c.length {
                Some(l) if c.time >= l && c.looping && l > 0.0 => {
                    c.time %= l;
                    looped.push(id.clone());
                }
                Some(l) if c.time >= l => {
                    c.time = l;
                    c.ended = true;
                }
                _ => {}
            }
        }
        for id in looped {
            self.sound_now(&id);
        }
    }

    /// input.videos: each video's state, or None without any.
    pub fn input(&self) -> Option<Value> {
        (!self.clips.is_empty()).then(|| Value::Object(self.clips.iter().map(|(id, c)| (id.clone(), c.to_json())).collect::<Map<String, Value>>()))
    }

    /// What the page found a video's file to be, once it read it (the
    /// browser): its size and length from now on. Ignored for a clip that
    /// plays another file now (an element read late).
    pub fn opened(&mut self, id: &str, file: &str, o: gay_ys_host::plugins::picture::Opened) {
        let Some(c) = self.clips.get_mut(id).filter(|c| c.file == file) else { return };
        if !(o.length.is_finite() && o.length >= 0.0) {
            return;
        }
        c.length = Some(o.length);
        c.size = Some((o.width, o.height));
        c.ended = false;
        if c.time >= o.length {
            if c.looping && o.length > 0.0 {
                c.time %= o.length;
            } else {
                c.time = o.length;
                c.ended = true;
            }
        }
    }

    /// The effects the videos made since the last call (sounds, image drops).
    pub fn take_out(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.out)
    }

    /// Open again the videos a restored state brought back.
    pub fn reopen(&mut self, assets: &dyn Assets) {
        let Some(b) = &mut self.backend else { return };
        for id in std::mem::take(&mut self.reopen) {
            let Some(c) = self.clips.get(&id) else { continue };
            if let Err(m) = assets.read(&c.file).map_err(|e| e.to_string()).and_then(|bytes| b.open(&id, bytes)) {
                crate::note!("[video] {id}: assets/{}: {m}", c.file);
            }
        }
    }

    /// The pictures of videos that stopped since the last call.
    pub fn take_dropped(&mut self) -> Vec<String> {
        std::mem::take(&mut self.dropped)
    }

    /// The pictures to draw now, by video id: each video's frame at its
    /// time, when it changed. `exact`: wait for each (shot, movie).
    pub fn pictures(&mut self, exact: bool) -> Vec<(String, Picture)> {
        let Some(b) = &mut self.backend else { return Vec::new() };
        self.clips.iter().filter_map(|(id, c)| b.picture(id, c.time, exact).map(|p| (id.clone(), p))).collect()
    }
}

#[cfg(test)]
mod tests;
