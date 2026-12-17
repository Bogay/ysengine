//! The website's docs search in the browser (website/public/search.js loads
//! it): a YS runtime with nothing else, which runs website/public/search.ys.
//! The matching is all in that YS file; this module only loads it and calls
//! its functions with JSON.

use wasm_bindgen::prelude::*;

#[wasm_bindgen]
pub struct Ys {
    inner: gay_ys_host::Instance,
}

impl Default for Ys {
    fn default() -> Self {
        Self::new()
    }
}

#[wasm_bindgen]
impl Ys {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Ys {
        Ys { inner: gay_ys_host::Instance::new() }
    }

    /// Compile and run the YS file `file` (its definitions stay).
    pub fn load(&mut self, file: &str, src: &str) -> Result<(), JsError> {
        self.inner.eval_file(file, src).map(|_| ()).map_err(|e| JsError::new(&e.to_string()))
    }

    /// Call the YS function `name` with `args`, a JSON array; its value as JSON.
    pub fn call(&mut self, name: &str, args: &str) -> Result<String, JsError> {
        let args: Vec<serde_json::Value> = serde_json::from_str(args).map_err(|e| JsError::new(&e.to_string()))?;
        let out = self.inner.call(name, &args).map_err(|e| JsError::new(&e.to_string()))?;
        Ok(out.to_string())
    }
}
