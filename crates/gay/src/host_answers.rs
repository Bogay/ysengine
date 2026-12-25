//! Answers to a hosted game's requests (docs/prelude/host.md, "What a
//! hosted game may do"): its `http` requests, `source` calls, `notify`
//! asks, and its `fs` and `load` requests.
//!
//! A hosted game's process sends them itself when the hosting game runs
//! live (`run`; never a replay, `shot` or `test`), within its sandbox. Their
//! answers don't go straight into its next update: each reply hands them
//! to the hosting game's process, which puts them in the hosting game's
//! input (`input.games.<id>.answers`) and from there into the hosted game's
//! next update. The hosting game's input is what a recording keeps, so a
//! replay gives the hosted game the same answers at the same update, with
//! nothing sent.

use gay_core::game::Game;
use serde_json::{json, Value};

/// The input keys the answers come in.
const KEYS: [&str; 5] = ["http", "sources", "notify", "fs", "load"];

/// Make a hosted game's requests go out (`live`), or not.
pub fn set_live(g: &mut Game, live: bool) {
    g.http.live = live;
    g.sources.mode = if live { gay_core::plugin_sources::Mode::Live } else { gay_core::plugin_sources::Mode::Quiet };
    if live && !gay_core::sandbox::denies("notify") {
        g.notify.mode = gay_core::notify::Mode::Live;
    }
}

/// The answers that came since the last reply (None when none did).
pub fn take(g: &mut Game) -> Option<Value> {
    let mut a = json!({});
    g.answer_http(&mut a);
    g.answer_sources(&mut a);
    g.answer_notify(&mut a);
    // Its files and saves are read and written here, in its own process and
    // by its own rules, only live: a replay brings the recorded answers.
    if g.http.live {
        g.answer_fs(&mut a);
        g.answer_load(&mut a);
    }
    a.as_object().is_some_and(|m| !m.is_empty()).then_some(a)
}

/// Add answers to the ones waiting: `http`, `sources`, `fs` and `load` are
/// maps by request id or slot (a later one wins), `notify` the latest.
pub fn merge(into: &mut Value, a: &Value) {
    if !into.is_object() {
        *into = json!({});
    }
    for k in KEYS {
        let Some(v) = a.get(k) else { continue };
        match (into.get_mut(k), v) {
            (Some(Value::Object(old)), Value::Object(new)) if k != "notify" => {
                old.extend(new.iter().map(|(k, v)| (k.clone(), v.clone())));
            }
            _ => into[k] = v.clone(),
        }
    }
}

/// Nothing waiting?
pub fn none(a: &Value) -> bool {
    a.as_object().is_none_or(|m| m.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_gather_by_request_id() {
        let mut w = Value::Null;
        assert!(none(&w));
        merge(&mut w, &json!({"http": {"a": {"ok": true}}, "notify": {"allowed": false}}));
        merge(&mut w, &json!({"http": {"b": {"ok": false}}, "sources": {"cpu": 1}, "notify": {"allowed": true}, "other": 1}));
        assert_eq!(w, json!({"http": {"a": {"ok": true}, "b": {"ok": false}}, "sources": {"cpu": 1}, "notify": {"allowed": true}}));
        assert!(!none(&w));
    }
}
