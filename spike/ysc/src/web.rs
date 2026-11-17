//! Browser entry points (wasm-bindgen). The same compiler and runtime as
//! the desktop CLI, driven from JavaScript.

use crate::{sha, Runtime};
use std::cell::RefCell;
use wasm_bindgen::prelude::*;

thread_local! {
    static RT: RefCell<Option<Runtime>> = const { RefCell::new(None) };
}

fn with<T>(f: impl FnOnce(&mut Runtime) -> Result<T, String>) -> Result<T, JsValue> {
    RT.with(|r| {
        let mut r = r.borrow_mut();
        let rt = r.get_or_insert_with(Runtime::new);
        f(rt).map_err(|e| JsValue::from_str(&e))
    })
}

/// Compile and run a Clojure program (the prelude, then the game).
#[wasm_bindgen]
pub fn load(clj: &str) -> Result<usize, JsValue> {
    with(|rt| {
        rt.load(clj)?;
        Ok(rt.forms)
    })
}

#[wasm_bindgen]
pub fn start(env_json: &str) -> Result<String, JsValue> {
    with(|rt| {
        let env: serde_json::Value = serde_json::from_str(env_json).map_err(|e| e.to_string())?;
        Ok(rt.start(&env)?.to_string())
    })
}

/// One engine tick: returns {"fx" ... "view" ...} as JSON.
#[wasm_bindgen]
pub fn tick(input_json: &str) -> Result<String, JsValue> {
    with(|rt| {
        let input: serde_json::Value = serde_json::from_str(input_json).map_err(|e| e.to_string())?;
        Ok(rt.tick(&input)?.to_string())
    })
}

/// One tick, returning "STATE-HASH OUT-HASH" (the same text the CLI and
/// the libys harness write).
#[wasm_bindgen]
pub fn tick_hashed(input_json: &str) -> Result<String, JsValue> {
    with(|rt| {
        let input: serde_json::Value = serde_json::from_str(input_json).map_err(|e| e.to_string())?;
        let (_, out) = rt.tick_canon(&input)?;
        Ok(format!("{} {}", sha(&rt.state_canon()?), sha(&out)))
    })
}

#[wasm_bindgen]
pub fn state_hash() -> Result<String, JsValue> {
    with(|rt| Ok(sha(&rt.state_canon()?)))
}
