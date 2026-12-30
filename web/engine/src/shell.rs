//! What crates/gay-shell decides, for the page: when a game updates and what its
//! effects ask, by the same rules as in a window. The page's loop
//! (web/engine.js, web/pace.js) waits; [`WebClock`] and [`WebRefresh`] say for
//! what, with times in milliseconds (`performance.now()`). web/effects.js
//! carries the effects out; [`page_effects`] says which function does it.

use gay_shell::clock::Clock;
use gay_shell::effects::{Effect, read};
use gay_shell::refresh::Refresh;
use serde_json::Value;
use std::time::Duration;
use wasm_bindgen::prelude::*;

fn at(ms: f64) -> Duration {
    Duration::try_from_secs_f64(ms / 1000.0).unwrap_or_default()
}

fn ms(t: Duration) -> f64 {
    t.as_secs_f64() * 1000.0
}

#[wasm_bindgen]
#[derive(Default)]
pub struct WebClock {
    clock: Clock,
}

#[wasm_bindgen]
impl WebClock {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    /// The loop looks at `now`; the time since it last did is for updates
    /// when `ticking`, and else nobody's (a paused or turn-based game).
    pub fn look(&mut self, now: f64, ticking: bool) {
        let elapsed = self.clock.look(at(now));
        self.clock.behind = if ticking { self.clock.behind + elapsed } else { 0.0 };
    }

    /// The next update of a game that ticks every `dt` seconds, while one is
    /// due: when the time it stands for began.
    pub fn tick(&mut self, dt: f64) -> Option<f64> {
        self.clock.tick(dt).map(ms)
    }

    /// Whether `tick` has another update now.
    pub fn more(&self, dt: f64) -> bool {
        self.clock.more(dt)
    }

    /// An update of a game that ticks took `time` ms.
    pub fn took(&mut self, time: f64) {
        self.clock.took(at(time));
    }

    /// When a game that ticks every `dt` seconds is due again.
    pub fn due(&self, dt: f64) -> f64 {
        ms(self.clock.due(dt))
    }

    /// How long until it is, at `now`.
    pub fn wait(&self, dt: f64, now: f64) -> f64 {
        ms(self.clock.wait(dt, at(now)))
    }

    /// Whether a turn-based game updates now, because something happened
    /// (`event`) or it asked: its `input.woke`, empty for an event.
    pub fn turn(&mut self, event: bool) -> Option<String> {
        self.clock.turn(event).map(|w| w.name().unwrap_or_default().into())
    }

    /// How long until the loop of a turn-based game looks again, at `now`.
    #[wasm_bindgen(js_name = waitTurn)]
    pub fn wait_turn(&self, now: f64) -> f64 {
        ms(self.clock.wait_turn(at(now)))
    }

    /// What a turn-based game's effect `update-again` or `wake-in` (as JSON)
    /// asks, at `now`: what is wrong with it, if anything.
    pub fn schedule(&mut self, effect: &str, now: f64) -> Option<String> {
        // The runtime wrote it (core-game.js carry).
        let effect = gay_formats::load::trusted_json(effect).unwrap_or_default();
        self.clock.schedule(&effect, at(now)).err()
    }

    /// `update-again` was asked for, and that update has not run.
    #[wasm_bindgen(getter)]
    pub fn again(&self) -> bool {
        self.clock.again()
    }

    #[wasm_bindgen(js_name = clearAgain)]
    pub fn clear_again(&mut self) {
        self.clock.clear_again();
    }

    /// The seconds left of a `wake-in`, at `now`.
    #[wasm_bindgen(js_name = wakeLeft)]
    pub fn wake_left(&self, now: f64) -> Option<f64> {
        self.clock.wake_left(at(now))
    }

    #[wasm_bindgen(js_name = clearWake)]
    pub fn clear_wake(&mut self) {
        self.clock.clear_wake();
    }
}

#[wasm_bindgen]
#[derive(Default)]
pub struct WebRefresh {
    refresh: Refresh,
}

#[wasm_bindgen]
impl WebRefresh {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    /// The screen refreshed at `now`.
    pub fn came(&mut self, now: f64) {
        self.refresh.came(at(now));
    }

    /// Nobody watches the refreshes any more.
    pub fn stop(&mut self) {
        self.refresh.stop();
    }

    /// When the refresh comes that the update due at `due` waits for, if it
    /// waits for one.
    pub fn near(&mut self, due: f64, dt: f64) -> Option<f64> {
        self.refresh.near(at(due), dt).map(ms)
    }
}

/// The function of web/effects.js that carries an effect out, or None for one
/// that asks the page for nothing. A `hosted` game can't retitle, quit or
/// fullscreen its host's page, or change its clipboard or cursor.
fn page(effect: Effect, hosted: bool) -> Option<&'static str> {
    let (name, hosted_too) = match effect {
        Effect::Sound | Effect::SoundMake | Effect::SoundStop | Effect::Music | Effect::Bus | Effect::Volume | Effect::Listener => ("audio", true),
        Effect::Log => ("log", true),
        Effect::CmdReply => ("cmdReply", true),
        Effect::UpdateAgain | Effect::WakeIn => ("schedule", true),
        // Its host's renderer makes a hosted game's meshes, and no pictures (web/host-meshes.js).
        Effect::MeshMake | Effect::MeshFree | Effect::ImageMake => ("mesh", true),
        Effect::Source => ("source", true),
        Effect::Video => ("video", true),
        Effect::Notify => ("notify", true),
        Effect::ToHost => ("toHost", true),
        Effect::Game => ("game", false),
        Effect::PackForget => ("packForget", false),
        Effect::ImageDrop => ("imageDrop", false),
        Effect::FontFallback => ("fontFallback", false),
        Effect::Title => ("title", false),
        Effect::Window | Effect::WindowClose => ("windows", false),
        Effect::WindowDrag => ("windowDrag", false),
        Effect::Fullscreen => ("fullscreen", false),
        Effect::Copy => ("copy", false),
        Effect::Open => ("open", false),
        Effect::Cursor => ("cursor", false),
        Effect::Rumble => ("rumble", false),
        Effect::Lobby => ("lobby", false),
        Effect::AskClose => ("askClose", false),
        Effect::Ime => ("ime", false),
        Effect::ContentScale => ("contentScale", false),
        Effect::Quit => ("quit", false),
        // Only a live run in a window has them.
        Effect::Take | Effect::ScreenKeyboard | Effect::CmdListen => return None,
        // The core has carried these out.
        Effect::Pick | Effect::Fs | Effect::Load | Effect::Http | Effect::Secret | Effect::Save | Effect::KeptSave | Effect::TickRate | Effect::Locale | Effect::Physics => return None,
    };
    (hosted_too || !hosted).then_some(name)
}

/// What the page does for `fx`, in order: `[function, effect]` each. What is
/// wrong with one goes to the console.
pub fn page_effects(fx: Vec<Value>, hosted: bool) -> Value {
    fx.into_iter()
        .filter_map(|e| {
            let (effect, wrong) = read(&e);
            if let Some(m) = wrong {
                gay_formats::note!("{m}");
            }
            Some(Value::from(vec![page(effect?, hosted)?.into(), e]))
        })
        .collect()
}

/// The functions web/effects.js needs (web/effects.test.mjs compares them).
#[wasm_bindgen(js_name = pageEffectNames)]
pub fn page_effect_names() -> Vec<String> {
    let mut names: Vec<String> = Effect::ALL.iter().filter_map(|e| page(*e, false)).map(String::from).collect();
    names.sort();
    names.dedup();
    names
}
