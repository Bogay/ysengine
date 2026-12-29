//! When a game on the page updates (crates/gay-shell), by the same rules as in a
//! window. The page's loop (web/engine.js, web/pace.js) waits; these say for
//! what. Times are in milliseconds (`performance.now()`).

use gay_shell::clock::Clock;
use gay_shell::refresh::Refresh;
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
