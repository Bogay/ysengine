//! The rules of the `sound`, `sound-make`, `sound-stop`, `music`, `volume`, `bus` and `listener` effects for
//! the page: crates/gay-formats/src/audio_rules.rs's `Mixer`, the same one the desktop plays
//! from. It decides; web/audio.js only carries out its commands with Web
//! Audio (fetching and decoding the files, the nodes, the ramps) and tells it
//! what happened (a voice ended, a sound loaded while audio couldn't play).
//!
//! Every call that can change what plays returns the commands as JSON text:
//! a list of `{"op" ...}` maps (`Cmd::to_json`).

use crate::audio_rules::{Cmd, Mixer, Timeline, is_bus_effect, is_listener_effect, is_one_shot, is_volume_effect};
use serde_json::Value;
use wasm_bindgen::prelude::*;

/// How rollback treats an audio effect (crates/gay/src/network/net.rs fx_class): "one-shot"
/// (a sound with no voice: played on a tick's first run only), "voice"
/// (named or looping sounds, sound-stop, sound-make, music, volume, listener: they follow every
/// run, and the mixer steers a voice already playing rather than restarting
/// it), or "" for anything else.
#[wasm_bindgen(js_name = audioFxKind)]
pub fn audio_fx_kind(fx: &str) -> String {
    let e: Value = serde_json::from_str(fx).unwrap_or(Value::Null);
    if is_one_shot(&e) {
        "one-shot"
    } else if e.get("sound").is_some_and(Value::is_string)
        || e.get("sound-stop").is_some()
        || e.get("sound-make").is_some()
        || e.get("music").is_some()
        || is_volume_effect(&e)
        || is_bus_effect(&e)
        || is_listener_effect(&e)
    {
        "voice"
    } else {
        ""
    }
    .into()
}

/// A bus's reverb (#910) for a `ConvolverNode`: crates/gay-dsp's whole wet
/// sound for one sample of 1, on `channel` (0 left, 1 right), at `rate`,
/// so the browser's reverb is the desktop's.
#[wasm_bindgen(js_name = reverbImpulse)]
pub fn reverb_impulse(room: f64, damp: f64, rate: f64, channel: usize) -> Vec<f32> {
    gay_dsp::reverb_impulse(gay_dsp::Room { room, damp }, rate, channel)
}

/// The start of a 16-bit WAV file, before its samples (crates/gay-formats/src/wav.rs):
/// the page's recordings of a bus are the desktop's files.
#[wasm_bindgen(js_name = wavHeader)]
pub fn wav_header(rate: u32, channels: u16, frames: u32) -> Vec<u8> {
    gay_formats::wav::header(rate, channels, u64::from(frames))
}

#[wasm_bindgen]
pub struct AudioRules {
    mixer: Mixer,
    /// Where sounds with `at` go on the AudioContext's clock.
    timeline: Timeline,
}

impl Default for AudioRules {
    fn default() -> Self {
        Self::new()
    }
}

fn json(cmds: Vec<Cmd>) -> String {
    Value::Array(cmds.iter().map(Cmd::to_json).collect()).to_string()
}

#[wasm_bindgen]
impl AudioRules {
    /// A game's audio, before the page has allowed audio to play.
    #[wasm_bindgen(constructor)]
    pub fn new() -> AudioRules {
        let mut mixer = Mixer::new();
        mixer.set_running(false);
        AudioRules { mixer, timeline: Timeline::default() }
    }

    /// One effect (JSON text): a `sound`, `sound-make`, `sound-stop`, `music`,
    /// `volume` or `listener` effect; any other is ignored. `quiet`: the game is catching up on past
    /// ticks, so one-shots are skipped (voices still follow). `muted`: a
    /// hosted game its host has muted, whose sounds and music are dropped.
    /// `tick`: the nominal time (seconds) of the tick that made the effect
    /// (none in a turn-based game) and `now` the AudioContext's
    /// `currentTime`, for an effect with `at`: its command (a start, a steer
    /// or a stop) then has `when`, the time on that clock to carry it out
    /// (crates/gay-formats/src/audio_rules.rs `Timeline`).
    pub fn effect(&mut self, fx: &str, quiet: bool, muted: bool, tick: Option<f64>, now: Option<f64>) -> String {
        let e: Value = serde_json::from_str(fx).unwrap_or(Value::Null);
        let mut out = Vec::new();
        if e.get("sound").is_some() && !(quiet && is_one_shot(&e)) && !muted {
            out.extend(self.mixer.sound(&e));
        }
        if e.get("sound-stop").is_some() {
            out.extend(self.mixer.stop(&e).0);
        }
        // Made even when muted, so it is there once sound plays.
        if e.get("sound-make").is_some() {
            out.extend(self.mixer.make(&e));
        }
        if e.get("music").is_some() && !muted {
            out.extend(self.mixer.music(&e));
        }
        if is_volume_effect(&e) {
            out.extend(self.mixer.volume(&e).0);
        }
        if is_bus_effect(&e) {
            out.extend(self.mixer.bus(&e).0);
        }
        if is_listener_effect(&e) {
            out.extend(self.mixer.listener(&e).0);
        }
        let mut cmds: Vec<Value> = Vec::with_capacity(out.len());
        for c in &out {
            let mut j = c.to_json();
            if let (
                Cmd::Play { at: Some(at), .. }
                | Cmd::Start { at: Some(at), .. }
                | Cmd::Set { at: Some(at), .. }
                | Cmd::Stop { at: Some(at), .. }
                | Cmd::Bus { at: Some(at), .. },
                Some(now),
            ) = (c, now)
            {
                j["when"] = self.timeline.when(tick, *at, now).into();
            }
            cmds.push(j);
        }
        Value::Array(cmds).to_string()
    }

    /// Whether the page's AudioContext runs. Once it does, the music and
    /// the loops waiting for it start.
    #[wasm_bindgen(js_name = setRunning)]
    pub fn set_running(&mut self, running: bool) -> String {
        json(self.mixer.set_running(running))
    }

    /// The music track now (its name), if there is one, even while it waits
    /// for the page to allow audio: for `input.music`.
    pub fn track(&self) -> Option<String> {
        self.mixer.track().map(str::to_string)
    }

    /// Mute or unmute (the REPL's `:mute`).
    #[wasm_bindgen(js_name = setMuted)]
    pub fn set_muted(&mut self, muted: bool) -> String {
        json(self.mixer.set_muted(muted))
    }

    /// Stop every voice (the game restarts). The music plays on.
    #[wasm_bindgen(js_name = stopVoices)]
    pub fn stop_voices(&mut self) -> String {
        json(self.mixer.stop_voices())
    }

    /// The game is going away: stop everything for good.
    pub fn close(&mut self) -> String {
        json(self.mixer.close())
    }

    /// Can a sound that has just loaded play? (Audio runs, not muted, not closed.)
    pub fn audible(&self) -> bool {
        self.mixer.audible()
    }

    /// The voice or track under `key` ended, or its file could not be loaded.
    pub fn ended(&mut self, key: u32) {
        self.mixer.ended(key);
    }

    /// The sound under `key` loaded while audio could not play.
    pub fn unstarted(&mut self, key: u32) {
        self.mixer.unstarted(key);
    }

    /// The volume levels now, as JSON text `{"master" "music" "sound" ...}`:
    /// the built-in buses' and any other the player set.
    pub fn levels(&self) -> String {
        let b = self.mixer.buses();
        let mut m = serde_json::Map::new();
        for n in ["master", "music", "sound"] {
            m.insert(n.into(), b.level(n).into());
        }
        for (k, v) in b.levels() {
            m.insert(k.clone(), (*v).into());
        }
        serde_json::Value::Object(m).to_string()
    }

    /// config()'s `buses:` (JSON text; null when it has none): build the
    /// buses, or change them after a hot reload. The same again does nothing.
    pub fn buses(&mut self, buses: &str) -> String {
        let v: Value = serde_json::from_str(buses).unwrap_or(Value::Null);
        json(self.mixer.configure_buses(&v))
    }
}
