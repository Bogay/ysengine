//! Doing what an app asks: `{"fetch" {..}}` and `{"sleep" ms}`. An ask
//! always gets an answer, never an error: a failed one is
//! `{"ok" false "error" ..}`.

use crate::config::AppConfig;
use crate::http;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

fn failed(msg: impl std::fmt::Display) -> Value {
    json!({"ok": false, "status": 0, "error": msg.to_string()})
}

/// The engine's http messages name config(); an app's list is app.yaml `fetch:`.
fn reword(mut a: Value) -> Value {
    if let Some(Value::String(e)) = a.get_mut("error") {
        *e = e
            .replace("http: ", "fetch: ")
            .replace("list the hosts the game may use in config(), http: [\"api.example.com\"]", "list the hosts the app may fetch in app.yaml, fetch: [api.example.com]")
            .replace("is not in config() http", "is not in app.yaml fetch");
    }
    a
}

/// Do one ask; the answer comes back by `deadline` at the latest.
pub async fn perform(effect: Value, config: &AppConfig, deadline: Instant) -> Value {
    let left = deadline.saturating_duration_since(Instant::now());
    let Value::Object(m) = &effect else { return failed(format!("an ask is a map like {{\"fetch\" {{..}}}}, not {effect}")) };
    if let Some(f) = m.get("fetch") {
        let mut e = f.clone();
        if !e.is_object() {
            return failed("fetch wants {\"url\" ..}");
        }
        e["id"] = json!("fetch");
        // The request's own timeout, but never past the deadline.
        let timeout = e.get("timeout").and_then(Value::as_f64).unwrap_or(http::DEFAULT_TIMEOUT).min(left.as_secs_f64().max(0.001));
        e["timeout"] = json!(timeout);
        let req = match http::check(&e, &config.fetch) {
            Ok(r) => r,
            Err(a) => return reword(a),
        };
        return match tokio::task::spawn_blocking(move || http::send(&req)).await {
            Ok(a) => reword(a),
            Err(e) => failed(format!("fetch: {e}")),
        };
    }
    if let Some(ms) = m.get("sleep") {
        let Some(ms) = ms.as_f64().filter(|n| *n >= 0.0 && n.is_finite()) else {
            return failed("sleep wants milliseconds");
        };
        tokio::time::sleep(Duration::from_secs_f64(ms / 1000.0).min(left)).await;
        return Value::Null;
    }
    let kind = m.keys().next().cloned().unwrap_or_default();
    failed(format!("unknown ask {kind:?} (asks: fetch, sleep)"))
}

/// Do every ask at once; their answers in order.
pub async fn perform_all(effects: Value, config: std::sync::Arc<AppConfig>, deadline: Instant) -> Value {
    let Value::Array(list) = effects else { return failed("ask-all wants a list of asks") };
    let tasks: Vec<_> = list
        .into_iter()
        .map(|e| {
            let c = config.clone();
            tokio::spawn(async move { perform(e, &c, deadline).await })
        })
        .collect();
    let mut out = Vec::new();
    for t in tasks {
        out.push(t.await.unwrap_or_else(failed));
    }
    Value::Array(out)
}
