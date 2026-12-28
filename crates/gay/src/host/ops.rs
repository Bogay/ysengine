//! The requests about a game that don't move it: its state, the Console,
//! the debugger and the profiler. A hosted game's process answers them
//! (src/host/child.rs) and so does a game linked to an editor on another device
//! (src/remote/), with the same reply fields.

use gay_core::game::Game;
use serde_json::{json, Map, Value};

/// Answer `req` (its `op` is `op`) into `extra` when it is one of these
/// requests; false for any other op. `frames` is the game's per-update times,
/// which a profile take carries.
pub(crate) fn side_op(g: &mut Game, frames: &mut gay_ys_host::frames::FrameHistory, op: &str, req: &Value, extra: &mut Map<String, Value>) -> bool {
    match op {
        "state" => {
            let st = match req.get("paths") {
                Some(p) if p.is_object() => g.state_paths(p),
                _ => g.state().clone(),
            };
            extra.insert("state".into(), st);
        }
        "set-state" => {
            let s = req.get("state").cloned().unwrap_or(Value::Null);
            if let Err(e) = g.set_state(&s) {
                g.error = Some(e.0);
            }
        }
        "eval" => {
            let code = req.get("code").and_then(Value::as_str).unwrap_or("");
            let set = req.get("set").and_then(Value::as_bool) == Some(true);
            let n = req.get("n").cloned().unwrap_or(Value::Null);
            extra.insert("eval".into(), match g.console(code, set) {
                Ok(v) => json!({"n": n, "value": v}),
                Err(e) => json!({"n": n, "error": e}),
            });
        }
        "debug" => {
            // Settings first, then a step, then a value (the reply has
            // the debugger's state: see `debug_reply`).
            let mut cfg = Map::new();
            for k in ["on", "breakpoints", "break-next"] {
                if let Some(v) = req.get(k) {
                    cfg.insert(k.into(), v.clone());
                }
            }
            if !cfg.is_empty() || !g.debug_state()["on"].as_bool().unwrap_or(false) {
                let st = g.debug(&Value::Object(cfg));
                if let Some(p) = st.get("problem") {
                    extra.insert("problem".into(), p.clone());
                }
            }
            if let Some(how) = req.get("step").and_then(Value::as_str) {
                g.debug_step(how);
            }
            if let Some(v) = req.get("value") {
                let name = v.get("name").and_then(Value::as_str).unwrap_or("");
                let path = v.get("path").cloned().unwrap_or(json!([]));
                extra.insert("debug-value".into(), json!({
                    "name": name, "path": path,
                    "value": g.debug_value(name, &path),
                }));
            }
        }
        "profile" => {
            if req.get("take").and_then(Value::as_bool) == Some(true) {
                let p = g.profile_take_all();
                extra.insert("profile".into(), serde_json::json!(p.rows));
                let memory = gay_core::memprof::section(g);
                extra.insert("memory".into(), memory.clone());
                extra.insert("frames".into(), frames.report());
                // The whole report (call tree too) when asked for.
                if req.get("report").and_then(Value::as_bool) == Some(true) {
                    let mut r = gay_core::profiler::report(gay_core::profiler::ReportBase {
                        runtime: g.runtime_version(),
                        profile: &p,
                        gpu: None,
                    });
                    r.insert("frames".into(), frames.report());
                    r.insert("memory".into(), memory);
                    extra.insert("profile-report".into(), Value::Object(r));
                }
            }
            if req.get("on").and_then(Value::as_bool) == Some(true) {
                frames.clear();
            }
            if let Some(on) = req.get("on").and_then(Value::as_bool) {
                g.profile(on);
            }
        }
        _ => return false,
    }
    true
}

/// The debugger's state, for a reply while it is on.
pub(crate) fn debug_reply(g: &Game, extra: &mut Map<String, Value>) {
    let debug = g.debug_state();
    if debug["on"] == true {
        extra.insert("debug".into(), debug);
    }
}

/// The text of a `log` effect's value, as a reply's `logs` carry it.
pub(crate) fn log_text(m: &Value) -> String {
    m.as_str().map(str::to_string).unwrap_or_else(|| m.to_string())
}

/// The scene overrides a request gives (`scenes`, `prefabs`, `animations`, `tilesets`, `particles`, `input`, and `edit`), each kind
/// left as in `old` when the request doesn't name it.
pub(super) fn overrides(req: &Value, old: &Value) -> Value {
    let mut out = json!({"scenes": {}, "prefabs": {}, "animations": {}, "tilesets": {}, "particles": {}, "vfx": {}});
    for kind in gay_core::scenes::KINDS {
        match req.get(kind) {
            Some(v @ Value::Object(_)) => out[kind] = v.clone(),
            Some(Value::Null) | None => {
                if let Some(v) = old.get(kind).filter(|v| v.is_object()) {
                    out[kind] = v.clone();
                }
            }
            Some(_) => {}
        }
    }
    // input.yaml's data, from an editor's unsaved input actions: kept like a kind.
    match req.get(gay_core::scenes::INPUT) {
        Some(v @ Value::Object(_)) => out[gay_core::scenes::INPUT] = v.clone(),
        Some(Value::Null) | None => {
            if let Some(v) = old.get(gay_core::scenes::INPUT).filter(|v| v.is_object()) {
                out[gay_core::scenes::INPUT] = v.clone();
            }
        }
        Some(_) => {}
    }
    // env.edit ({"scene" path}: the scene file an editor has open), kept the same way.
    match req.get("edit") {
        Some(v @ Value::Object(_)) => out["edit"] = v.clone(),
        Some(Value::Null) | None => {
            if let Some(v) = old.get("edit").filter(|v| v.is_object()) {
                out["edit"] = v.clone();
            }
        }
        Some(_) => {}
    }
    out
}

/// The name a keep or recall effect uses (`as`), as a string.
pub(super) fn key(e: &Value) -> String {
    match e.get("as") {
        Some(Value::String(s)) => s.clone(),
        None | Some(Value::Null) => "kept".into(),
        Some(v) => v.to_string(),
    }
}
