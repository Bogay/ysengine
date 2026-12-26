//! The engine's rules the page asks about while a game loads and runs,
//! from src/ unchanged: the engine version and file formats
//! (crates/gay-formats/src/version.rs), config `requires:` (crates/gay-core/src/capabilities.rs), joining the
//! game's files and naming the file and line of an error (crates/gay-formats/src/sources.rs),
//! which slot a `save` effect writes (crates/gay-formats/src/save_slot.rs), and the game's
//! plugin manifests and config `plugins:` (crates/gay-formats/src/plugin_manifest.rs). The page keeps
//! only the IO: fetching files, localStorage, probing what the browser has.
//!
//! Values cross as JSON text, as the runtime's do.

use crate::{capabilities, config_keys, pack_override, plugin_manifest, save_slot, sources, version};
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

fn parse(what: &str, text: &str) -> Result<Value, JsError> {
    serde_json::from_str(text).map_err(|e| JsError::new(&format!("{what}: {e}")))
}

/// This engine's version, `env.engine` ("0.1.0").
#[wasm_bindgen(js_name = engineVersion)]
pub fn engine_version() -> String {
    version::VERSION.to_string()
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

/// Config `engine:` (as JSON) against this engine: nothing when it fits, a
/// warning for an older release line, an error for a newer engine or a bad
/// value.
#[wasm_bindgen(js_name = checkEngine)]
pub fn check_engine(need_json: &str) -> Result<Option<String>, JsError> {
    let need = parse("config engine", need_json)?;
    version::check_engine(Some(&need)).map_err(|e| JsError::new(&e.to_string()))
}

/// Config `requires:` (as JSON) against this page: nothing when the game
/// can run, else the error. `missing_json` says why the page lacks each
/// capability it lacks, `{name: why}`. `packages_json` lists the plugins
/// the page loaded for the game: built-in plugins (sources.json's
/// `plugins/<name>/`) and its own `plugins/<name>/`.
///
/// `needs_json` are the capabilities the loaded plugins' manifests require,
/// `[[capability, plugin]]` ([`plugin_capabilities`]), checked the same way.
#[wasm_bindgen(js_name = checkRequires)]
pub fn check_requires(need_json: &str, missing_json: &str, packages_json: &str, needs_json: &str) -> Result<Option<String>, JsError> {
    let need = parse("config requires", need_json)?;
    let missing = parse("missing", missing_json)?;
    let packages: Vec<String> = parse("packages", packages_json)?
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let why = |name: &str| missing.get(name).and_then(Value::as_str).map(str::to_string);
    let native = gay_ys_host::plugins::names();
    if let Err(e) = capabilities::check_requires_with(Some(&need), why, "browser", &packages, &[], &native) {
        return Ok(Some(e.to_string()));
    }
    let needs: Vec<(String, String)> = serde_json::from_value(parse("needs", needs_json)?).map_err(|e| JsError::new(&format!("needs: {e}")))?;
    Ok(capabilities::check_plugin_needs_with(&needs, why, "browser").err().map(|e| e.to_string()))
}

/// The capabilities the manifests (`[{name, text}]`, as JSON) of the
/// loaded plugins (`loaded_json`) require: `[[capability, plugin]]` as JSON
/// (crates/gay-formats/src/plugin_manifest.rs `capabilities_of`).
#[wasm_bindgen(js_name = pluginCapabilities)]
pub fn plugin_capabilities(manifests_json: &str, loaded_json: &str) -> Result<String, JsError> {
    let ms = manifest_pairs(&parse("plugin manifests", manifests_json)?);
    let loaded: Vec<String> = serde_json::from_value(parse("loaded", loaded_json)?).map_err(|e| JsError::new(&format!("loaded: {e}")))?;
    Ok(serde_json::to_string(&plugin_manifest::capabilities_of(&ms, &loaded, capabilities::ALL)).unwrap_or_default())
}

/// The slot a `save` or `_save` effect (as JSON) writes, `{"key", "slot"}`
/// as JSON, or the error that says why it writes none.
#[wasm_bindgen(js_name = saveTarget)]
pub fn save_target(effect_json: &str) -> Result<String, JsError> {
    let fx = parse("save", effect_json)?;
    let s = save_slot::parse(&fx).map_err(|e| JsError::new(&e.to_string()))?;
    Ok(json!({ "key": s.key, "slot": s.slot }).to_string())
}

/// The game's plugins: `files_json` names its source files (`["plugins/
/// trail/05-trail.ys", ...]`), `manifests_json` gives each plugin's
/// manifest, `[{"name": folder, "text"}]`. Gives `{"line", "names",
/// "warnings"}` as JSON, or the error a bad manifest stops the game with
/// (crates/gay-formats/src/plugin_manifest.rs `setup`).
/// The game's `kind: wasm` plugins (#489) from its manifests
/// (`[{"name": folder, "text"}]`): `[{"name", "module", "functions":
/// [{"export", "name", "args", "doc"}]}]`, for web/engine.js to fetch each
/// module and load it (YsInstance `load_wasm`).
#[wasm_bindgen(js_name = wasmPlugins)]
pub fn wasm_plugins(manifests_json: &str) -> Result<String, JsError> {
    let manifests = manifest_pairs(&parse("plugin manifests", manifests_json)?);
    let out: Vec<Value> = plugin_manifest::wasm_plugins(&manifests)
        .into_iter()
        .map(|(name, spec)| {
            let fns: Vec<Value> =
                spec.functions.iter().map(|f| json!({"export": f.export, "name": f.name, "args": f.args, "doc": f.doc})).collect();
            json!({"name": name, "module": spec.module, "functions": fns})
        })
        .collect();
    Ok(Value::Array(out).to_string())
}

/// `[{"name", "text"}]` as (name, text) pairs.
fn manifest_pairs(manifests: &Value) -> Vec<(String, String)> {
    manifests
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| {
            let s = |k: &str| f.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
            (s("name"), s("text"))
        })
        .collect()
}

#[wasm_bindgen(js_name = pluginSetup)]
pub fn plugin_setup(files_json: &str, manifests_json: &str) -> Result<String, JsError> {
    let files: Vec<String> = serde_json::from_value(parse("sources", files_json)?).map_err(|e| JsError::new(&format!("sources: {e}")))?;
    let manifests = manifest_pairs(&parse("plugin manifests", manifests_json)?);
    let natives = gay_ys_host::plugins::names();
    let others: Vec<&str> = capabilities::ALL.iter().copied().chain(natives.iter().copied()).collect();
    let s = plugin_manifest::setup(&files, &manifests, &others).map_err(|e| JsError::new(&e))?;
    Ok(json!({ "line": s.line, "names": s.names, "warnings": s.warnings }).to_string())
}

/// The game's source files (`files_json`, a JSON list of paths relative to
/// the game folder) in load order (crates/gay-formats/src/plugin_manifest.rs `in_load_order`),
/// given its plugins' manifests ([{name, text}]) and its main.ys text.
#[wasm_bindgen(js_name = sourceOrder)]
pub fn source_order(files_json: &str, manifests_json: &str, main: &str) -> Result<String, JsError> {
    let files: Vec<String> = serde_json::from_value(parse("sources", files_json)?).map_err(|e| JsError::new(&format!("sources: {e}")))?;
    let manifests = manifest_pairs(&parse("plugin manifests", manifests_json)?);
    Ok(json!(plugin_manifest::in_load_order(&files, &manifests, main)).to_string())
}

/// A game's `config()` as written (as JSON) with the keys of its groups in
/// one flat map (crates/gay-formats/src/config_keys.rs `flat`). A key at its
/// place from before the groups is an error that says where it went.
#[wasm_bindgen(js_name = flatConfig)]
pub fn flat_config(config_json: &str) -> Result<String, JsError> {
    let config = parse("config", config_json)?;
    match config_keys::moved(&config) {
        Some(e) => Err(JsError::new(&e)),
        None => Ok(config_keys::flat(&config).to_string()),
    }
}

/// The warnings for config `plugins:` (the config as JSON) when the game
/// has the plugins `names_json`, as a JSON list.
#[wasm_bindgen(js_name = pluginConfigWarnings)]
pub fn plugin_config_warnings(config_json: &str, names_json: &str) -> Result<String, JsError> {
    let config = parse("config", config_json)?;
    let names: Vec<String> = serde_json::from_value(parse("plugins", names_json)?).map_err(|e| JsError::new(&format!("plugins: {e}")))?;
    Ok(json!(plugin_manifest::config_warnings(&config, &names)).to_string())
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

/// The game's files joined into one program, and where each one landed:
/// errors from it name the game file and its own line.
#[wasm_bindgen]
pub struct Sources {
    body: String,
    map: sources::SourceMap,
}

#[wasm_bindgen]
impl Sources {
    /// Join `files_json` (`[{"name", "text"}]`, in load order) without their
    /// `!ys` headers, the first body line at joined line `first + 1`.
    pub fn join(first: f64, files_json: &str) -> Result<Sources, JsError> {
        let files = parse("sources", files_json)?;
        let files: Vec<(String, String)> = files
            .as_array()
            .into_iter()
            .flatten()
            .map(|f| {
                let s = |k: &str| f.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
                (s("name"), s("text"))
            })
            .collect();
        let (body, map) = sources::join_sources(first as i64, &files);
        Ok(Sources { body, map })
    }

    /// The joined program.
    #[wasm_bindgen(getter)]
    pub fn body(&self) -> String {
        self.body.clone()
    }

    /// A load error with the file and line it is at (SourceMap::fix).
    #[wasm_bindgen(js_name = fixLines)]
    pub fn fix_lines(&self, msg: &str) -> String {
        self.map.fix(msg)
    }

    /// A runtime error with each call site in the game's files named, and
    /// those outside them (prelude, driver) dropped (SourceMap::fix_sites).
    #[wasm_bindgen(js_name = fixSites)]
    pub fn fix_sites(&self, msg: &str) -> String {
        self.map.fix_sites(msg)
    }

    /// Line `n` of the joined program as `{"name", "line"}` JSON, or
    /// nothing when it is outside the game's files.
    #[wasm_bindgen(js_name = mapLine)]
    pub fn map_line(&self, n: f64) -> Option<String> {
        self.map.map_line(n as i64).map(|(name, line)| json!({ "name": name, "line": line }).to_string())
    }

    /// The debugger's places for the game's files, `[["ys", name, start,
    /// len, header]]` as JSON (Game::debug in crates/gay-core/src/game/).
    pub fn places(&self) -> String {
        Value::from_iter(self.map.0.iter().map(|(name, start, len, header)| json!(["ys", name, start, len, header]))).to_string()
    }
}
