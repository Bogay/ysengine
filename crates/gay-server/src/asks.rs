//! Doing what an app asks, natively: gay-server-core's asks module sorts an
//! ask, and this does the ones that need I/O on tokio (fetch through
//! crates/gay-http/src/lib.rs, sleep, the database through [`crate::storage`], random
//! through the OS, channels through [`crate::channels`]).

use crate::blobs::Uploads;
use crate::channels::Me;
use crate::config::AppConfig;
use crate::storage::Slot;
use crate::{crypto, http, plugin_file};
use gay_server_core::isolate::App;
use gay_server_core::jobs::Taken;
use gay_server_core::password::{self, Own};
use gay_server_core::plugins::Plugin;
use gay_server_core::secrets::Secrets;
use serde_json::Value;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
pub use gay_server_core::asks::{failed, reword, sent_file, sort, Sorted, KINDS};

/// What asks need from the server: the app's settings and database (and
/// the server's metrics, which count them).
pub struct Ctx {
    pub config: AppConfig,
    pub db: Arc<Slot>,
    /// Where the app's secrets are (read again as their files change).
    pub env: Arc<crate::sources::Env>,
    pub metrics: Arc<crate::metrics::Metrics>,
    /// The server's channels (shared by every reload).
    pub hub: Arc<crate::channels::Hub>,
    /// Set when a reload replaces this generation of the app: its channel
    /// receives end, so streams move to the new one.
    pub retired: tokio::sync::watch::Sender<bool>,
    /// Password hashes running at once (app.yaml limits.hashes): each holds
    /// 19 MiB, so memory stays near that times this.
    pub hashes: Arc<tokio::sync::Semaphore>,
    /// Told when an ask may have added a job, so it runs at once.
    pub added: Arc<tokio::sync::Notify>,
    /// The app's own WebAssembly plugins, for `plugin-file`.
    pub plugins: Vec<Plugin>,
    /// `plugin-file` calls and checks of uploads running at once: one for each core.
    pub files: Arc<tokio::sync::Semaphore>,
}

/// Places for fetches running at once. Fewer than tokio's 512 blocking threads: each fetch holds one
/// while the other server answers, and the database asks need the rest. One for the whole process, as
/// a reload makes a new [`Ctx`] while the old one's fetches still run on the same threads.
static FETCHES: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(256);

impl Ctx {
    pub fn new(config: AppConfig, plugins: Vec<Plugin>, db: Slot, env: Arc<crate::sources::Env>, metrics: Arc<crate::metrics::Metrics>, hub: Arc<crate::channels::Hub>) -> Ctx {
        let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
        let hashes = Arc::new(tokio::sync::Semaphore::new(if config.hashes > 0 { config.hashes } else { cores }));
        Ctx { config, db: Arc::new(db), added: Default::default(), env, metrics, hub, retired: tokio::sync::watch::Sender::new(false), hashes, plugins, files: Arc::new(tokio::sync::Semaphore::new(cores)) }
    }
}

pub(crate) fn fill(b: &mut [u8]) -> Result<(), String> {
    getrandom::fill(b).map_err(|e| e.to_string())
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn random(body: &Value) -> Value {
    crypto::random(body, fill)
}

/// The asks done on this machine with no waiting on the world: storage,
/// blobs and crypto. None for fetch, sleep or an unknown kind. `gay-server
/// test --db` does these for real.
/// `secrets`: the test's, filled and scrubbed as the server does.
pub fn local(effect: &Value, secrets: &Secrets, app: &App, db: &Slot, up: Option<&Uploads>, now_ms: u64) -> Option<Value> {
    let filled = match secrets.fill(effect) {
        Ok(f) => f,
        Err(answer) => return Some(answer),
    };
    local_filled(filled.as_ref().unwrap_or(effect), app, db, up, now_ms).map(|a| secrets.scrub(a))
}

fn local_filled(effect: &Value, app: &App, db: &Slot, up: Option<&Uploads>, now_ms: u64) -> Option<Value> {
    if let Some(body) = effect.get("random") {
        return Some(random(body));
    }
    if let Some(body) = effect.get("blob") {
        return Some(match gay_server_core::blobs::parse(body) {
            Ok(a) => db.blob(a, up, app.config.body_kb << 10, now_ms),
            Err(e) => failed(e),
        });
    }
    if let Some(body) = effect.get("plugin-file") {
        let deadline = Instant::now() + Duration::from_millis(app.config.deadline_ms);
        return Some(match gay_server_core::plugin_file::parse(body) {
            Ok(a) => plugin_file::perform(a, &app.plugins, db, deadline, now_ms),
            Err(e) => failed(e),
        });
    }
    // Tests hash cheaply: never for real passwords.
    let pw = || password::perform(effect, Own::Argon2id, password::TEST_COST, fill);
    crypto::perform(effect, now_ms).or_else(|| gay_server_core::extend::perform(effect, now_ms)).or_else(pw).or_else(|| db.perform(effect, now_ms, None))
}

/// Do one ask; the answer comes back by `deadline` at the latest. `me`:
/// the request's channel subscription, when it makes channel asks; `up`:
/// its uploads, for blob asks; `scope`: what the handles it holds were made
/// for (the request's id: [`Secrets::scoped`]); `job`: the background job whose
/// function asks.
pub async fn perform(effect: Value, ctx: Arc<Ctx>, deadline: Instant, me: Option<Me>, up: Option<Arc<Uploads>>, scope: Arc<str>, job: Option<Arc<Taken>>) -> Value {
    let secrets = ctx.env.secrets().scoped(&scope);
    let answer = perform_with(effect, &secrets, ctx, deadline, me, up, job).await;
    // Whatever came back (an error quoting a key, an echo): never a secret's value.
    secrets.scrub(answer)
}

async fn perform_with(effect: Value, secrets: &Secrets, ctx: Arc<Ctx>, deadline: Instant, me: Option<Me>, up: Option<Arc<Uploads>>, job: Option<Arc<Taken>>) -> Value {
    let left = deadline.saturating_duration_since(Instant::now());
    match sort(&effect, &ctx.config, secrets, left.as_secs_f64() * 1000.0, now_ms()) {
        Sorted::Done(a) => a,
        Sorted::Random(body) => random(&body),
        Sorted::Fetch(mut req, files) => {
            let Ok(Ok(permit)) = tokio::time::timeout(left, FETCHES.acquire()).await else {
                return failed("fetch: too many others are running; no answer before the request's deadline");
            };
            // What the wait took is gone from the deadline, so also from the fetch.
            req.timeout = req.timeout.min(deadline.saturating_duration_since(Instant::now()));
            let c = ctx.clone();
            let send = move || http::send_reading(&req, &http::HttpHooks::default(), &|h| c.db.stored(sent_file(&files, h).unwrap_or_default()));
            let work = tokio::task::spawn_blocking(move || {
                let _permit = permit;
                send()
            });
            match work.await {
                Ok(a) => reword(a.value),
                Err(e) => failed(format!("fetch: {e}")),
            }
        }
        Sorted::Channel(ask) => crate::channels::perform(ask, me.as_ref(), deadline).await,
        Sorted::Password(effect) => {
            let work = async {
                let Ok(permit) = ctx.hashes.clone().acquire_owned().await else { return failed("the server is stopping") };
                // The permit goes with the hash, so one still running after
                // its request timed out still counts against limits.hashes.
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    password::perform(&effect, Own::Argon2id, password::COST, fill).unwrap_or_else(|| failed("not a password ask"))
                })
                    .await
                    .unwrap_or_else(failed)
            };
            match tokio::time::timeout(left, work).await {
                Ok(a) => a,
                Err(_) => failed("password: no answer before the request's deadline"),
            }
        }
        Sorted::Blob(ask) => {
            let c = ctx.clone();
            let cap = ctx.config.body_kb << 10;
            let work = async {
                // A check unpacks the upload into memory; the rest only copies.
                let checks = matches!(ask, gay_server_core::blobs::Ask::Package { .. } | gay_server_core::blobs::Ask::Creation(_));
                let permit = if checks { ctx.files.clone().acquire_owned().await.ok() } else { None };
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    c.db.blob(ask, up.as_deref(), cap, now_ms())
                })
                .await
                .unwrap_or_else(failed)
            };
            match tokio::time::timeout(left, work).await {
                Ok(a) => a,
                Err(_) => failed("blob: no answer before the request's deadline"),
            }
        }
        Sorted::File(ask) => {
            let work = async {
                let Ok(permit) = ctx.files.clone().acquire_owned().await else { return failed("the server is stopping") };
                let c = ctx.clone();
                tokio::task::spawn_blocking(move || {
                    let _permit = permit;
                    plugin_file::perform(ask, &c.plugins, &c.db, deadline, now_ms())
                })
                .await
                .unwrap_or_else(failed)
            };
            match tokio::time::timeout(left, work).await {
                Ok(a) => a,
                Err(_) => failed("plugin-file: no answer before the request's deadline"),
            }
        }
        Sorted::Mail(_) => failed(gay_server_core::mail::NOT_HERE),
        Sorted::Sleep(ms) => {
            tokio::time::sleep(Duration::from_secs_f64(ms / 1000.0)).await;
            Value::Null
        }
        Sorted::Store(effect) => {
            let kind = effect.as_object().and_then(|m| m.keys().next().cloned()).unwrap_or_default();
            let adds = gay_server_core::jobs::adds(&effect);
            let c = ctx.clone();
            let work = tokio::task::spawn_blocking(move || c.db.perform(&effect, now_ms(), job.as_deref()).unwrap_or_else(|| failed("not a storage ask")));
            let answer = tokio::time::timeout(left, work).await;
            if adds {
                ctx.added.notify_one();
            }
            match answer {
                Ok(Ok(a)) => a,
                Ok(Err(e)) => failed(e),
                Err(_) => failed(format!("{kind}: no answer before the request's deadline")),
            }
        }
    }
}

/// Do every ask at once; their answers in order.
pub async fn perform_all(effects: Value, ctx: Arc<Ctx>, deadline: Instant, me: Option<Me>, up: Option<Arc<Uploads>>, scope: Arc<str>, job: Option<Arc<Taken>>) -> Value {
    let Value::Array(list) = effects else { return failed("ask-all wants a list of asks") };
    let tasks: Vec<_> = list.into_iter().map(|e| tokio::spawn(perform(e, ctx.clone(), deadline, me.clone(), up.clone(), scope.clone(), job.clone()))).collect();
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
