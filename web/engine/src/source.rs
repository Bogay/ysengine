//! `source` effects in the browser (#490): crates/gay/src/packages/plugin_sources.rs, compiled
//! unchanged, for web/engine.js. A compiled-in plugin's source runs here, on
//! the engine's worker, between ticks: its calls answer in the next input.
//! Online and hosted games drop the effects in engine.js, as the desktop does.
//! A process source (a plugin of `kind: source`, a program) is desktop only:
//! its effects answer so.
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
        let e: Value = crate::load::trusted_json(effect).unwrap_or(Value::Null);
        let config: Value = crate::load::trusted_json(config).unwrap_or(Value::Null);
        self.0.allowed = required(&config);
        self.0.take(vec![e]);
    }

    /// The game's plugin manifests (JSON text of `[{name, text}]`, by plugin
    /// name): those of `kind: source` are programs, which the page can't run.
    #[wasm_bindgen(js_name = setManifests)]
    pub fn set_manifests(&mut self, manifests: &str) {
        let list: Value = crate::load::trusted_json(manifests).unwrap_or(Value::Null);
        self.0.desktop_only = list
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let name = m.get("name")?.as_str()?;
                let v = crate::plugin_manifest::parse(name, m.get("text")?.as_str()?).ok()?;
                (v.get("kind").and_then(Value::as_str) == Some(crate::plugin_manifest::SOURCE)).then(|| name.to_string())
            })
            .collect();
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
