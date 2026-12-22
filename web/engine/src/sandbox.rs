//! What a sandboxed game is allowed (crates/gay-core/src/sandbox.rs, the
//! policy `gay run --sandboxed --allow LIST` reads), for the page that runs
//! a game inside a sandboxed frame (web/frame.js, web/sandbox.js). The
//! desktop and the browser so read an `"allow"` list with the same code.
//!
//! Everything goes in and out as JSON text.

use gay_core::sandbox::Allow;
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

/// An `"allow"` (JSON text: a list of `--allow` words, `"all"` or null)
/// with the game's http hosts (JSON text of a list: its config `http` and
/// its servers' hosts): `{"all" bool "hosts" [..] "public-only" bool
/// "capture" bool "open" bool "notify" bool "secrets" bool "net" bool "arg" text}`, or `{"error"
/// ..}` for a list that names something else. `hosts` are the ones the
/// list names too; with `public-only`, none of this machine or its network
/// (web/engine/src/http.rs `http_check`).
#[wasm_bindgen(js_name = sandboxAllow)]
pub fn sandbox_allow(allow: &str, hosts: &str) -> String {
    let parsed: Value = match serde_json::from_str(allow) {
        Ok(v) => v,
        Err(e) => return json!({"error": format!("allow: {e}")}).to_string(),
    };
    let a = match Allow::from_effect(Some(&parsed)) {
        Ok(a) => a,
        Err(e) => return json!({"error": e}).to_string(),
    };
    let config: Vec<String> = serde_json::from_str(hosts).unwrap_or_default();
    let may = |on: bool| a.all || on;
    json!({
        "all": a.all,
        "hosts": a.http_hosts(&config),
        "public-only": a.public_only(),
        "capture": may(a.capture),
        "open": may(a.open),
        "notify": may(a.notify),
        "secrets": may(a.secrets),
        "net": may(a.net),
        "arg": a.to_arg(),
    })
    .to_string()
}
