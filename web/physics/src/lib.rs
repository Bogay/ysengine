//! The engine's physics in the browser: src/physics compiled unchanged, so
//! a game's world steps exactly as it does on the desktop. web/engine.js
//! loads it when a game first returns a `physics` effect.

#[path = "../../../src/physics/mod.rs"]
#[allow(dead_code)]
mod physics;

use serde_json::Value;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct World(physics::Physics);

#[wasm_bindgen]
impl World {
    #[wasm_bindgen(constructor)]
    pub fn new() -> World {
        World(physics::Physics::default())
    }

    /// Apply the `physics` effects in a JSON list of effects (others are
    /// skipped). Returns a message for each one that failed.
    pub fn apply(&mut self, fx_json: &str) -> Vec<String> {
        match serde_json::from_str::<Vec<Value>>(fx_json) {
            Ok(fx) => self.0.apply(&fx),
            Err(e) => vec![format!("physics: bad effects: {e}")],
        }
    }

    /// Step by dt and return `input.physics` as JSON (undefined: no world yet).
    pub fn tick(&mut self, dt: f64) -> Option<String> {
        self.0.tick(dt)
    }

    /// Drop the world (the game restarted).
    pub fn reset(&mut self) {
        self.0.reset();
    }

    /// A copy of the world, to go back to later (a hosted game's keep and
    /// recall, see src/host.rs).
    pub fn copy(&self) -> World {
        World(self.0.clone())
    }
}
