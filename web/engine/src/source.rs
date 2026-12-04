//! `source` effects in the browser (#490): src/plugin_sources.rs, compiled
//! unchanged, for web/engine.js. A compiled-in plugin's source runs here, on
//! the engine's worker, between ticks: its calls answer in the next input.
//! Online and hosted games drop the effects in engine.js, as the desktop does.
//!
//! Everything goes in and out as JSON text.

use crate::engine_sources::{Mode, Sources, required};
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

/// One game's sources.
#[wasm_bindgen]
pub struct SourceSet(Sources);

#[wasm_bindgen]
impl SourceSet {
    /// Sources that are called (an interactive page).
    #[wasm_bindgen(constructor)]
    pub fn new() -> SourceSet {
        SourceSet(Sources::new(Mode::Live))
    }

    /// Run one `source` effect (JSON text), for a game whose config (JSON
    /// text) names the sources it may use in `requires:`.
    pub fn take(&mut self, effect: &str, config: &str) {
        let e: Value = serde_json::from_str(effect).unwrap_or(Value::Null);
        let config: Value = serde_json::from_str(config).unwrap_or(Value::Null);
        self.0.allowed = required(&config);
        self.0.take(vec![e]);
    }

    /// Is an answer or an event waiting for the next input?
    pub fn waiting(&mut self) -> bool {
        self.0.waiting()
    }

    /// The next input's `sources` as JSON text, or undefined when there is
    /// nothing for it.
    pub fn answer(&mut self) -> Option<String> {
        let mut input = json!({});
        self.0.answer(&mut input);
        input.get("sources").map(Value::to_string)
    }

    /// A restart: forget calls out, close the streams.
    pub fn reset(&mut self) {
        self.0.reset();
    }
}

impl Default for SourceSet {
    fn default() -> Self {
        SourceSet::new()
    }
}
