//! The browser's YS runtime: one [`YsInstance`] per game (the editor and
//! every game it hosts get their own). It answers in the shape web/ys.js's
//! worker protocol used, `{"ok": value}` or `{"err": message}`, as JSON
//! text, so web/ysc.js can stand in for the ys.wasm worker.

use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = Date, js_name = now)]
    fn date_now() -> f64;
}

/// The clock of the runtime's time limit (ysc_host::EVAL_LIMIT_MS and
/// CALL_LIMIT_MS): an endless loop stops with an error instead of freezing
/// the tab.
fn clock() -> f64 {
    date_now()
}

#[wasm_bindgen]
pub struct YsInstance {
    inner: ysc_host::Instance,
}

fn answer(r: Result<Value, String>) -> String {
    match r {
        Ok(v) => json!({ "ok": v }).to_string(),
        Err(e) => json!({ "err": e }).to_string(),
    }
}

#[wasm_bindgen]
impl YsInstance {
    #[wasm_bindgen(constructor)]
    pub fn new() -> YsInstance {
        ysc::eval::set_clock(clock);
        YsInstance {
            inner: ysc_host::Instance::new(),
        }
    }

    /// Compile and run YS source.
    pub fn eval(&mut self, src: &str) -> String {
        answer(self.inner.eval(src))
    }

    /// Call a global function; `args` is a JSON array.
    pub fn call(&mut self, name: &str, args: &str) -> String {
        answer(match serde_json::from_str::<Vec<Value>>(args) {
            Ok(a) => self.inner.call(name, &a),
            Err(e) => Err(format!("bad arguments: {e}")),
        })
    }

    /// What say/out/println wrote since the last call, one line each.
    pub fn take_log(&mut self) -> Vec<String> {
        self.inner.take_log()
    }
}

impl Default for YsInstance {
    fn default() -> Self {
        Self::new()
    }
}

/// `ysc <version>`.
#[wasm_bindgen]
pub fn version() -> String {
    ysc_host::version()
}
