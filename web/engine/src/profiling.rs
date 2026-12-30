//! The profiler's numbers for the page, from the desktop's code
//! (crates/gay-ys-host): each tick's times ([`FrameHistory`],
//! gay_ys_host::frames) with the F1 overlay's averages. The memory profiler and
//! the profile files are the game core's (game.rs).

use gay_ys_host::overlay::{Meter, Shown};
use gay_ys_host::record::{record, About};
use serde_json::Value;
use wasm_bindgen::prelude::*;

/// Each kept tick's times (`game.stats.frames`), as the desktop keeps them,
/// and what the F1 overlay shows (web/perf.js; `Renderer.showOverlay` draws it).
#[wasm_bindgen]
#[derive(Default)]
pub struct FrameHistory(Meter);

#[wasm_bindgen]
impl FrameHistory {
    #[wasm_bindgen(constructor)]
    pub fn new() -> FrameHistory {
        FrameHistory::default()
    }

    /// The game's tick-rate (0: turn-based, counted as 60).
    #[wasm_bindgen(js_name = setRate)]
    pub fn set_rate(&mut self, rate: u32) {
        self.0.frames.set_rate(rate);
    }

    /// Tick `tick` took `tick_ms`, `ys_ms` of it in YS; a tick that runs
    /// again (a rollback) replaces it and the ticks after it.
    pub fn tick(&mut self, tick: f64, tick_ms: f64, ys_ms: f64) {
        self.0.tick(tick.max(0.0) as u64, tick_ms, ys_ms);
    }

    /// A frame interval of `ms`, while the newest tick was on screen.
    pub fn frame(&mut self, ms: f64) {
        self.0.frame(ms);
        self.0.frames.frame(ms);
    }

    /// The GPU's frame time, read while the newest tick was on screen.
    pub fn gpu(&mut self, ms: f64) {
        self.0.gpu(true, Some(ms));
        self.0.frames.gpu(ms);
    }

    pub fn clear(&mut self) {
        self.0.frames.clear();
    }

    /// The report's `frames` section, as JSON text.
    pub fn report(&self) -> String {
        self.0.frames.report().to_string()
    }

    /// The performance record as JSON text (gay_ys_host::record), for
    /// `engine://performance.json`; `timing`: whether the GPU can time frames
    /// (undefined: the game has no renderer of its own).
    #[allow(clippy::too_many_arguments, reason = "web/ calls it with plain values")]
    pub fn record(&self, title: &str, version: Option<String>, tick_rate: u32, timing: Option<bool>, state_bytes: f64, heap_bytes: f64) -> String {
        let about = About {
            engine: gay_formats::version::VERSION,
            title,
            version: version.as_deref(),
            platform: "web",
            tick_rate,
            gpu_ms: timing.and_then(|on| if on { self.0.gpu_ms() } else { Some(None) }),
            state_bytes: state_bytes.max(0.0) as usize,
            heap_bytes: heap_bytes.max(0.0) as usize,
        };
        record(&about, &self.0.frames).to_string()
    }

    /// Whether the overlay's state is older than `tick`'s and it is time to
    /// fetch it (at most 4 times a second); `now` in milliseconds.
    #[wasm_bindgen(js_name = wantsState)]
    pub fn wants_state(&self, tick: f64, now: f64) -> bool {
        self.0.wants_state((tick.max(0.0) as u64, 0), now, false)
    }

    /// The overlay shows `state` (JSON text), the game's at `tick`.
    #[wasm_bindgen(js_name = setState)]
    pub fn set_state(&mut self, state: &str, tick: f64, now: f64) {
        let state: Value = serde_json::from_str(state).unwrap_or(Value::Null);
        self.0.set_state(&state, (tick.max(0.0) as u64, 0), now);
    }

    /// Scroll the overlay's state by `lines` (up when negative).
    pub fn scroll(&mut self, lines: i32) {
        self.0.scroll(lines as i64);
    }
}

impl FrameHistory {
    /// The overlay's draw commands at `now`; `timing`: the GPU can time frames.
    pub(crate) fn overlay(&mut self, now: f64, timing: bool, shown: &Shown) -> Vec<Value> {
        self.0.clock(now);
        if !timing {
            self.0.gpu(false, None);
        }
        self.0.draw(shown)
    }
}
