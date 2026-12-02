//! Doing what an app asks. An ask always gets an answer, never an error: a
//! failed one is `{"ok" false "error" ..}`.
//!
//! - `{"fetch" {..}}` (src/http.rs's client and allow-list), `{"sleep" ms}`
//! - `{"sql" ..}`, `{"sql-batch" ..}`, `{"kv" ..}`: src/storage.rs
//! - `{"hash" ..}`, `{"hmac" ..}`, `{"same" ..}`, `{"random" ..}`,
//!   `{"jwt" ..}`, `{"sign-jwt" ..}`: src/crypto.rs

use crate::config::AppConfig;
use crate::storage::Slot;
use crate::{crypto, http};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// What asks need from the server: the app's settings and database.
pub struct Ctx {
    pub config: AppConfig,
    pub db: Slot,
}

/// Every kind of ask, for the error on an unknown one.
pub const KINDS: &[&str] = &["fetch", "sleep", "sql", "sql-batch", "kv", "hash", "hmac", "same", "random", "jwt", "sign-jwt"];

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

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// The asks done on this machine with no waiting on the world: storage and
/// crypto. None for fetch, sleep or an unknown kind. `gay-server test --db`
/// does these for real.
pub fn local(effect: &Value, db: &Slot, now_ms: u64) -> Option<Value> {
    crypto::perform(effect, now_ms).or_else(|| db.perform(effect, now_ms))
}

/// Do one ask; the answer comes back by `deadline` at the latest.
pub async fn perform(effect: Value, ctx: Arc<Ctx>, deadline: Instant) -> Value {
    let left = deadline.saturating_duration_since(Instant::now());
    let Value::Object(m) = &effect else { return failed(format!("an ask is a map like {{\"fetch\" {{..}}}}, not {effect}")) };
    let Some(kind) = m.keys().next().cloned() else { return failed("an empty ask") };
    match kind.as_str() {
        "fetch" => {
            let mut e = m["fetch"].clone();
            if !e.is_object() {
                return failed("fetch wants {\"url\" ..}");
            }
            e["id"] = json!("fetch");
            // The request's own timeout, but never past the deadline.
            let timeout = e.get("timeout").and_then(Value::as_f64).unwrap_or(http::DEFAULT_TIMEOUT).min(left.as_secs_f64().max(0.001));
            e["timeout"] = json!(timeout);
            let req = match http::check(&e, &ctx.config.fetch) {
                Ok(r) => r,
                Err(a) => return reword(a),
            };
            match tokio::task::spawn_blocking(move || http::send(&req)).await {
                Ok(a) => reword(a),
                Err(e) => failed(format!("fetch: {e}")),
            }
        }
        "sleep" => {
            let Some(ms) = m["sleep"].as_f64().filter(|n| *n >= 0.0 && n.is_finite()) else {
                return failed("sleep wants milliseconds");
            };
            tokio::time::sleep(Duration::from_secs_f64(ms / 1000.0).min(left)).await;
            Value::Null
        }
        k if KINDS.contains(&k) => {
            let c = ctx.clone();
            let work = tokio::task::spawn_blocking(move || local(&effect, &c.db, now_ms()).unwrap_or_else(|| failed("not a local ask")));
            match tokio::time::timeout(left, work).await {
                Ok(Ok(a)) => a,
                Ok(Err(e)) => failed(e),
                Err(_) => failed(format!("{kind}: no answer before the request's deadline")),
            }
        }
        _ => failed(format!("unknown ask {kind:?} (asks: {})", KINDS.join(", "))),
    }
}

/// Do every ask at once; their answers in order.
pub async fn perform_all(effects: Value, ctx: Arc<Ctx>, deadline: Instant) -> Value {
    let Value::Array(list) = effects else { return failed("ask-all wants a list of asks") };
    let tasks: Vec<_> = list.into_iter().map(|e| tokio::spawn(perform(e, ctx.clone(), deadline))).collect();
    let mut out = Vec::new();
    for t in tasks {
        out.push(t.await.unwrap_or_else(failed));
    }
    Value::Array(out)
}
