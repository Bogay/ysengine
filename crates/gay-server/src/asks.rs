//! Doing what an app asks, natively: ys-server-core's asks module sorts an
//! ask, and this does the ones that need I/O on tokio (fetch through
//! src/http.rs, sleep, the database through [`crate::storage`], random
//! through the OS, channels through [`crate::channels`]).

use crate::channels::Me;
use crate::config::AppConfig;
use crate::storage::Slot;
use crate::{crypto, http};
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
pub use ys_server_core::asks::{failed, reword, sort, Sorted, KINDS};

/// What asks need from the server: the app's settings and database (and
/// the server's metrics, which count them).
pub struct Ctx {
    pub config: AppConfig,
    pub db: Slot,
    pub metrics: Arc<crate::metrics::Metrics>,
    /// The server's channels (shared by every reload).
    pub hub: Arc<crate::channels::Hub>,
    /// Set when a reload replaces this generation of the app: its channel
    /// receives end, so streams move to the new one.
    pub retired: tokio::sync::watch::Sender<bool>,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn random(body: &Value) -> Value {
    crypto::random(body, |b| getrandom::fill(b).map_err(|e| e.to_string()))
}

/// The asks done on this machine with no waiting on the world: storage and
/// crypto. None for fetch, sleep or an unknown kind. `gay-server test --db`
/// does these for real.
pub fn local(effect: &Value, db: &Slot, now_ms: u64) -> Option<Value> {
    if let Some(body) = effect.get("random") {
        return Some(random(body));
    }
    crypto::perform(effect, now_ms).or_else(|| db.perform(effect, now_ms))
}

/// Do one ask; the answer comes back by `deadline` at the latest. `me`:
/// the request's channel subscription, when it makes channel asks.
pub async fn perform(effect: Value, ctx: Arc<Ctx>, deadline: Instant, me: Option<Me>) -> Value {
    let left = deadline.saturating_duration_since(Instant::now());
    match sort(&effect, &ctx.config, left.as_secs_f64() * 1000.0, now_ms()) {
        Sorted::Done(a) => a,
        Sorted::Random(body) => random(&body),
        Sorted::Fetch(req) => match tokio::task::spawn_blocking(move || http::send(&req)).await {
            Ok(a) => reword(a.value),
            Err(e) => failed(format!("fetch: {e}")),
        },
        Sorted::Channel(ask) => crate::channels::perform(ask, me.as_ref(), deadline).await,
        Sorted::Sleep(ms) => {
            tokio::time::sleep(Duration::from_secs_f64(ms / 1000.0)).await;
            Value::Null
        }
        Sorted::Store(effect) => {
            let kind = effect.as_object().and_then(|m| m.keys().next().cloned()).unwrap_or_default();
            let c = ctx.clone();
            let work = tokio::task::spawn_blocking(move || c.db.perform(&effect, now_ms()).unwrap_or_else(|| failed("not a storage ask")));
            match tokio::time::timeout(left, work).await {
                Ok(Ok(a)) => a,
                Ok(Err(e)) => failed(e),
                Err(_) => failed(format!("{kind}: no answer before the request's deadline")),
            }
        }
    }
}

/// Do every ask at once; their answers in order.
pub async fn perform_all(effects: Value, ctx: Arc<Ctx>, deadline: Instant, me: Option<Me>) -> Value {
    let Value::Array(list) = effects else { return failed("ask-all wants a list of asks") };
    let tasks: Vec<_> = list.into_iter().map(|e| tokio::spawn(perform(e, ctx.clone(), deadline, me.clone()))).collect();
    let mut out = Vec::new();
    for t in tasks {
        out.push(t.await.unwrap_or_else(failed));
    }
    Value::Array(out)
}

/// Does `effect` (one ask, or a list of them for ask-all) hold a channel ask?
pub fn has_channel(effect: &Value, all: bool) -> bool {
    let one = |e: &Value| e.get("channel").is_some();
    match (all, effect) {
        (true, Value::Array(l)) => l.iter().any(one),
        _ => one(effect),
    }
}
