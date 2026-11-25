//! Browser entry points (wasm-bindgen): the same compiler and runtime as
//! the desktop, driven from JavaScript. Each `YsRuntime` is its own
//! instance (the editor and the games it hosts get one each).

use crate::{Runtime, sha};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct YsRuntime {
    rt: Runtime,
}

fn js(e: crate::Error) -> JsValue {
    JsValue::from_str(&e.to_string())
}

// JSON from the engine's own page (web/engine.js), not outside input.
#[allow(clippy::disallowed_methods)]
fn parse(s: &str) -> Result<serde_json::Value, JsValue> {
    serde_json::from_str(s).map_err(|e| JsValue::from_str(&e.to_string()))
}

#[wasm_bindgen]
impl YsRuntime {
    #[wasm_bindgen(constructor)]
    pub fn new() -> YsRuntime {
        YsRuntime { rt: Runtime::new() }
    }

    /// Compile and run a Clojure program (the prelude, then the game);
    /// returns the number of top-level forms loaded so far.
    pub fn load(&mut self, name: &str, clj: &str) -> Result<usize, JsValue> {
        self.rt.load_named(name, clj).map_err(js)?;
        Ok(self.rt.forms)
    }

    pub fn start(&mut self, env_json: &str) -> Result<String, JsValue> {
        Ok(self.rt.start(&parse(env_json)?).map_err(js)?.to_string())
    }

    /// One engine tick: returns {"fx" ... "view" ...} as JSON.
    pub fn tick(&mut self, input_json: &str) -> Result<String, JsValue> {
        Ok(self.rt.tick(&parse(input_json)?).map_err(js)?.to_string())
    }

    /// One tick, returning "STATE-HASH OUT-HASH" (the text the desktop
    /// parity run writes).
    pub fn tick_hashed(&mut self, input_json: &str) -> Result<String, JsValue> {
        let (_, out) = self.rt.tick_canon(&parse(input_json)?).map_err(js)?;
        Ok(format!(
            "{} {}",
            sha(&self.rt.state_canon().map_err(js)?),
            sha(&out)
        ))
    }

    pub fn state_hash(&mut self) -> Result<String, JsValue> {
        Ok(sha(&self.rt.state_canon().map_err(js)?))
    }

    /// What say/out/println wrote since the last call, one line each.
    pub fn take_log(&mut self) -> Vec<String> {
        self.rt.take_log()
    }
}

impl Default for YsRuntime {
    fn default() -> Self {
        Self::new()
    }
}
