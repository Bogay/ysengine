//! The engine's rules the page itself asks about while a game loads: its start
//! parameters (crates/gay-core/src/game/params.rs), the format of a data file
//! (crates/gay-formats/src/version.rs) and the assets a config overrides
//! (crates/gay-core/src/pack_override.rs). The game core has the rest (game.rs).
//!
//! Values cross as JSON text, as the runtime's do.

use crate::{pack_override, plugin_manifest, version};
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

fn parse(what: &str, text: &str) -> Result<Value, JsError> {
    serde_json::from_str(text).map_err(|e| JsError::new(&format!("{what}: {e}")))
}

/// The page's `?param.NAME=VALUE` (JSON text of `[[name value] ..]`) as `env.params`:
/// `{"params" {..} "warnings" [..]}`.
#[wasm_bindgen(js_name = startParams)]
pub fn start_params(list: &str) -> Result<String, JsError> {
    let list: Vec<(String, String)> = serde_json::from_value(parse("start params", list)?).map_err(|e| JsError::new(&format!("start params: {e}")))?;
    let mut warnings = Vec::new();
    let params = gay_core::game::params::read(&list, &mut |w| warnings.push(w));
    Ok(json!({ "params": params, "warnings": warnings }).to_string())
}

/// The `format` of a data file named `what`, given its `format` value as
/// JSON (null when it has none): 1 when missing, else an error when it is
/// newer than this engine reads or not a whole number.
#[wasm_bindgen(js_name = checkFormat)]
pub fn check_format(what: &str, format_json: &str) -> Result<u32, JsError> {
    let f = parse(what, format_json)?;
    let v = json!({ "format": f });
    version::check_format(what, &v, version::FILE_FORMAT).map(|n| n as u32).map_err(|e| JsError::new(&e.to_string()))
}

/// Config `assets: {override: ...}` (the config as JSON) for a game with
/// the packages `packs_json` and their manifests `manifests_json`
/// ([{name, text}], for `renamed:`) (crates/gay-core/src/pack_override.rs): `{"map":
/// [[address, replacement]...], "renamed": [[old, new]...], "warnings":
/// [...]}`, the longest address first in each.
#[wasm_bindgen(js_name = packOverrides)]
pub fn pack_overrides(config_json: &str, packs_json: &str, manifests_json: &str) -> Result<String, JsError> {
    let config = parse("config", config_json)?;
    let packs: Vec<String> = serde_json::from_value(parse("packages", packs_json)?).map_err(|e| JsError::new(&format!("packages: {e}")))?;
    let manifests: Vec<(String, String)> = parse("manifests", manifests_json)?
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| {
            let s = |k: &str| f.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            (s("name"), s("text"))
        })
        .collect();
    let (o, warnings) = pack_override::Overrides::read(&config, &packs);
    let o = o.with_renames(&plugin_manifest::renames(&manifests));
    Ok(json!({"map": o.0, "renamed": o.1, "warnings": warnings}).to_string())
}
