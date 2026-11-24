//! The particle evaluator (crates/gay-particles) for the page's Canvas 2D
//! renderer: the same crate the desktop and the wgpu renderer draw with, so
//! every renderer works out the same particles. The page hands it the game's
//! systems (`particle-registry`) and asks it to expand each
//! `{particles ...}` command into ordinary draw commands, as JSON text.

use serde_json::Value;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct Particles {
    lib: gay_particles::Library,
}

impl Default for Particles {
    fn default() -> Self {
        Self::new()
    }
}

#[wasm_bindgen]
impl Particles {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Particles {
        Particles { lib: gay_particles::Library::new() }
    }

    /// Take the game's systems (JSON of `{name system}`). False when they
    /// did not change.
    #[wasm_bindgen(js_name = setSystems)]
    pub fn set_systems(&mut self, json: &str) -> bool {
        let v: Value = serde_json::from_str(json).unwrap_or(Value::Null);
        self.lib.set(&v)
    }

    /// The draw commands (JSON text of a list) for one `{particles ...}`
    /// command (JSON text) at `quality` (0..1).
    pub fn expand(&self, cmd: &str, quality: f64) -> Result<String, JsError> {
        let v: Value = serde_json::from_str(cmd).map_err(|e| JsError::new(&e.to_string()))?;
        let out = self.lib.expand(&v, quality).map_err(|e| JsError::new(&e))?;
        Ok(Value::Array(out).to_string())
    }
}
