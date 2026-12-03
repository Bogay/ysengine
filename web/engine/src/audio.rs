//! The rules of the `sound`, `sound-stop`, `music` and `volume` effects for
//! the page: src/audio_rules.rs's `Mixer`, the same one the desktop plays
//! from. It decides; web/audio.js only carries out its commands with Web
//! Audio (fetching and decoding the files, the nodes, the ramps) and tells it
//! what happened (a voice ended, a sound loaded while audio couldn't play).
//!
//! Every call that can change what plays returns the commands as JSON text:
//! a list of `{"op" ...}` maps (`Cmd::to_json`).

use crate::audio_rules::{Cmd, Mixer, is_one_shot, is_volume_effect};
use serde_json::Value;
use wasm_bindgen::prelude::*;

/// How rollback treats an audio effect (src/net.rs fx_class): "one-shot"
/// (a sound with no voice: played on a tick's first run only), "voice"
/// (named or looping sounds, sound-stop, music, volume: they follow every
/// run, and the mixer steers a voice already playing rather than restarting
/// it), or "" for anything else.
#[wasm_bindgen(js_name = audioFxKind)]
pub fn audio_fx_kind(fx: &str) -> String {
    let e: Value = serde_json::from_str(fx).unwrap_or(Value::Null);
    if is_one_shot(&e) {
        "one-shot"
    } else if e.get("sound").is_some_and(Value::is_string)
        || e.get("sound-stop").is_some()
        || e.get("music").is_some()
        || is_volume_effect(&e)
    {
        "voice"
    } else {
        ""
    }
    .into()
}

#[wasm_bindgen]
pub struct AudioRules {
    mixer: Mixer,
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
        AudioRules { mixer }
    }

    /// One effect (JSON text): a `sound`, `sound-stop`, `music` or `volume`
    /// effect; any other is ignored. `quiet`: the game is catching up on past
    /// ticks, so one-shots are skipped (voices still follow). `muted`: a
    /// hosted game its host has muted, whose sounds and music are dropped.
    pub fn effect(&mut self, fx: &str, quiet: bool, muted: bool) -> String {
        let e: Value = serde_json::from_str(fx).unwrap_or(Value::Null);
        let mut out = Vec::new();
        if e.get("sound").is_some() && !(quiet && is_one_shot(&e)) && !muted {
            out.extend(self.mixer.sound(&e));
        }
        if e.get("sound-stop").is_some() {
            out.extend(self.mixer.stop(&e).0);
        }
        if e.get("music").is_some() && !muted {
            out.extend(self.mixer.music(&e));
        }
        if is_volume_effect(&e) {
            out.extend(self.mixer.volume(&e).0);
        }
        json(out)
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

    /// The volume levels now, as JSON text `{"master" "music" "sound"}`.
    pub fn levels(&self) -> String {
        let l = self.mixer.levels();
        serde_json::json!({"master": l.master, "music": l.music, "sound": l.sound}).to_string()
    }
}
