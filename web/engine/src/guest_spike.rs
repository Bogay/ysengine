//! SPIKE (2026-12-05): run-time plugins in the browser module, only so the
//! size of each runtime can be measured (script-languages/spike-results.md).

use wasm_bindgen::prelude::*;

/// Load a Lua plugin into a fresh runtime and call `<name>-<f>` with x y o.
#[cfg(feature = "spike-lua")]
#[wasm_bindgen(js_name = spikeLua)]
pub fn spike_lua(src: &str, f: &str, x: f64, y: f64, o: f64) -> Result<String, String> {
    let mut rt = ysc::Runtime::new();
    gay_lua::install(&mut rt, "p", src, &[f], None)?;
    rt.load(&format!("(p-{f} {x} {y} {o})")).map(|v| ysc::value::pr_str(&v)).map_err(|e| e.to_string())
}

/// Load a WebAssembly plugin into a fresh runtime and call `<name>-<f>` with x y o.
#[cfg(feature = "spike-wasm")]
#[wasm_bindgen(js_name = spikeWasm)]
pub fn spike_wasm(wasm: &[u8], f: &str, x: f64, y: f64, o: f64) -> Result<String, String> {
    let mut rt = ysc::Runtime::new();
    gay_wasm::install(&mut rt, &gay_wasm::engine(), "p", wasm, &[f], None)?;
    rt.load(&format!("(p-{f} {x} {y} {o})")).map(|v| ysc::value::pr_str(&v)).map_err(|e| e.to_string())
}
