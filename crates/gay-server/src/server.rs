//! The server: worker threads with one isolate each, hyper in front, asks
//! on tokio.
//!
//! ```text
//!   tokio: accept, read the body, build the request, do asks
//!        │ job queue per worker                    ▲ ask
//!        ▼                                         │
//!   worker 1 [isolate] ... worker N [isolate]   (shared nothing)
//! ```
//!
//! A request goes to the worker with the fewest requests in flight. When
//! its handler asks for something, the worker hands the ask to tokio, keeps
//! the continuation, and goes on with other jobs; the answer comes back to
//! the same worker as a job of its own. A reload starts a new set of
//! workers (a *generation*); new requests go to it, and the old workers
//! stop once their requests are done.

use crate::actors::{Host, Registry};
use crate::asks::{has_channel, perform, perform_all, Ctx};
use crate::blobs::Uploads;
use crate::channels::{Hub, Me, Subscription};
use crate::metrics::{Connection, Metrics};
use crate::storage::Slot;
use crate::config::AppConfig;
use crate::download::{self, blob_reply};
use crate::first_bytes::FirstBytes;
use crate::jobs::Ran;
use gay_server_core::jobs::{Taken, Verdict};
use crate::isolate::{scheduled_event, App, Isolate, Reply, Step};
use crate::request::{body_limit, build, too_big, Incoming};
use crate::router::{upload_rule, Route, UploadRule};
use crate::sources::Env;
use crate::write_stall::WriteStall;
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming as Incoming_;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::{TokioExecutor, TokioIo, TokioTimer};
use serde_json::{json, Map, Value as Json};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{oneshot, watch};

/// How `gay-server dev` / `run` starts.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Watch the folder and reload on a change; errors in the reply body.
    pub dev: bool,
    pub port: Option<u16>,
    pub host: Option<String>,
    pub isolates: Option<usize>,
    /// No line per request (lines with the app's log or a 5xx stay, in JSON).
    pub quiet: bool,
    /// Log one JSON object per line (`--log json`), not plain text.
    pub log_json: bool,
    /// The database file, instead of app.yaml `db`.
    pub db: Option<PathBuf>,
    /// HTTPS with this certificate chain and key, instead of app.yaml `tls`.
    pub tls: Option<(PathBuf, PathBuf)>,
    /// Serve metrics here, instead of app.yaml `metrics`.
    pub metrics: Option<String>,
    /// Run main.ys's `scheduled(event)` on `GET /__scheduled?cron=..` (as
    /// `wrangler dev --test-scheduled`); always on in dev.
    pub test_scheduled: bool,
    /// More hosts the app may fetch, besides app.yaml `fetch:` (for a fake
    /// OAuth provider on localhost in dev and tests).
    pub fetch_also: Vec<String>,
    /// The folder with a file per `env:` name (`--secrets-dir DIR`,
    /// crates/gay-server/src/sources.rs).
    pub secrets_dir: Option<PathBuf>,
    /// Test lag on what actors' sockets are sent (`--lag MS --jitter MS
    /// --lag-seed N`); off by default.
    pub lag: gay_server_core::lag::Lag,
}

/// How long a client may take to send a request's headers (slowloris).
pub(crate) const HEADER_TIMEOUT: Duration = Duration::from_secs(10);

/// Connections over `limits.connections` being told so (a 503) at once, and
/// how long each may take to hear it.
const TURNING_AWAY: usize = 64;
const TURN_AWAY_TIMEOUT: Duration = Duration::from_secs(2);

/// Reply headers hyper sets from the body itself: an app that set them
/// could send a length the body doesn't have and break the connection.
const FRAMING: &[&str] = &["content-length", "transfer-encoding", "connection", "keep-alive", "upgrade", "te", "trailer"];

/// A worker thread's stack: ysc recurses deeply (the engine gives it 32 MB).
const STACK: usize = 64 << 20;

/// Requests that wait for one isolate before the next one gets a 503.
const WAITING: usize = 1000;

enum Job {
    /// A request, with its uploads (bytes kept for its blob asks).
    Request { req: Map<String, Json>, up: Option<Arc<Uploads>>, deadline: Instant, reply: oneshot::Sender<Answer> },
    /// A scheduled run (app.yaml cron): main.ys's `scheduled(event)`.
    Scheduled { event: Map<String, Json>, reply: oneshot::Sender<Answer> },
    /// A run of a background job ([`crate::jobs`]).
    Work { job: Arc<Taken>, event: Map<String, Json>, deadline: Instant, reply: oneshot::Sender<Answer> },
    Answer { id: u64, answer: Json },
    /// One event of an actor (app.yaml `actors`): `actor(state event now)`.
    Actor { kind: String, state: Json, event: Json, now: u64, reply: oneshot::Sender<Result<Json, String>> },
    Stop,
}

/// A part of a streamed reply's body, or why it broke off.
pub type Part = Result<Bytes, std::io::Error>;

/// What a worker hands back for a request: the reply, and for a streamed
/// one or a file the body's parts as they come.
pub struct Answer {
    pub reply: Reply,
    pub parts: Option<tokio::sync::mpsc::Receiver<Part>>,
    /// How many bytes the parts have together, when that is known.
    pub len: Option<u64>,
    /// Its place among the connection's downloads, held as long as the parts.
    pub place: Option<tokio::sync::OwnedSemaphorePermit>,
    /// The lines the app logged while answering (JSON log only: in text
    /// they are printed as they come).
    pub log: Vec<String>,
    /// How many asks it made.
    pub asks: usize,
}

impl From<Reply> for Answer {
    fn from(reply: Reply) -> Answer {
        Answer { reply, parts: None, len: None, place: None, log: Vec::new(), asks: 0 }
    }
}

/// Where a request's result goes: its reply, or (once a streamed reply's
/// head is sent) its parts.
enum Out {
    Reply(oneshot::Sender<Answer>),
    Stream(tokio::sync::mpsc::Sender<Part>),
}

impl Out {
    fn closed(&self) -> bool {
        match self {
            Out::Reply(r) => r.is_closed(),
            Out::Stream(s) => s.is_closed(),
        }
    }

    /// Send the reply, with what the request logged and how many asks it
    /// made.
    fn reply(self, a: Answer, log: Vec<String>, asks: usize, app: &str, id: &str) {
        match self {
            Out::Reply(r) => {
                let _ = r.send(Answer { log, asks, ..a });
            }
            Out::Stream(_) => crate::log::lines(app, id, log),
        }
    }

    /// The request failed: a 500, or a streamed body broken off. `log` is
    /// what it logged (JSON log), with the error.
    #[allow(clippy::too_many_arguments, reason = "what the worker knows of a request when it fails")]
    fn fail(self, dev: bool, id: &str, e: &str, rt: &tokio::runtime::Handle, log: Vec<String>, asks: usize, app: &str) {
        match self {
            Out::Reply(r) => {
                let _ = r.send(Answer { log, asks, ..fail(dev, id, e).into() });
            }
            Out::Stream(s) => {
                crate::log::lines(app, id, log);
                // Waits behind parts not yet sent: dropping the sender
                // without the error would end the body as if complete.
                let e = std::io::Error::other(e.to_string());
                rt.spawn(async move {
                    let _ = s.send(Err(e)).await;
                });
            }
        }
    }
}

/// Parts of a streamed reply that may wait to be sent, per request.
const STREAM_BUFFER: usize = 8;

struct Worker {
    tx: mpsc::Sender<Job>,
    /// Requests in flight.
    load: Arc<AtomicUsize>,
    /// Those of them that no isolate has begun.
    waiting: Arc<AtomicUsize>,
}

/// One generation of workers, all with the same app loaded.
pub struct Pool {
    workers: Vec<Worker>,
    pub app: Arc<App>,
    ctx: Arc<Ctx>,
    /// The app's route table, to see if a request's route takes uploads
    /// before its body is read.
    routes: Vec<Route>,
}

impl Drop for Pool {
    fn drop(&mut self) {
        self.ctx.retired.send_replace(true);
        for w in &self.workers {
            let _ = w.tx.send(Job::Stop);
        }
    }
}

impl Pool {
    /// Start `n` workers and wait until each has loaded the app.
    #[allow(clippy::too_many_arguments, reason = "one call at the server's start, with all it shares with the workers")]
    pub fn start(app: App, n: usize, rt: tokio::runtime::Handle, dev: bool, db: Option<&Path>, env: Arc<Env>, metrics: Arc<Metrics>, hub: Arc<Hub>) -> Result<Pool, String> {
        let ctx = Arc::new(Ctx::new(app.config.clone(), app.plugins.clone(), Slot::for_app(&app.dir, &app.config, db)?, env, metrics, hub));
        let app = Arc::new(app);
        let (ready_tx, ready_rx) = mpsc::channel();
        let mut workers = Vec::new();
        for i in 0..n.max(1) {
            let (tx, rx) = mpsc::channel();
            let load = Arc::new(AtomicUsize::new(0));
            let waiting = Arc::new(AtomicUsize::new(0));
            let (app2, tx2, load2, rt2, ready, ctx2) = (app.clone(), tx.clone(), load.clone(), rt.clone(), ready_tx.clone(), ctx.clone());
            let waiting2 = waiting.clone();
            std::thread::Builder::new()
                .name(format!("isolate-{i}"))
                .stack_size(STACK)
                .spawn(move || worker(app2, ctx2, rx, tx2, load2, waiting2, rt2, ready, dev))
                .map_err(|e| format!("starting a worker: {e}"))?;
            workers.push(Worker { tx, load, waiting });
        }
        drop(ready_tx);
        let mut pool = Pool { workers, app, ctx, routes: Vec::new() };
        for _ in 0..pool.workers.len() {
            match ready_rx.recv() {
                Ok(Ok(routes)) => pool.routes = routes,
                Ok(Err(e)) => return Err(e),
                Err(_) => return Err("a worker stopped while loading".into()),
            }
        }
        Ok(pool)
    }

    /// Hand a request to the least busy worker, to be answered before `deadline`.
    fn dispatch(&self, req: Map<String, Json>, up: Option<Arc<Uploads>>, deadline: Instant) -> oneshot::Receiver<Answer> {
        let w = self.least_busy();
        if w.waiting.fetch_add(1, Ordering::Relaxed) >= WAITING {
            w.waiting.fetch_sub(1, Ordering::Relaxed);
            let (tx, rx) = oneshot::channel();
            let _ = tx.send(Reply::error(503, json!({"error": "the server is too busy; try again soon"})).into());
            return rx;
        }
        self.send_to(w, |reply| Job::Request { req, up, deadline, reply })
    }

    fn least_busy(&self) -> &Worker {
        self.workers.iter().min_by_key(|w| w.load.load(Ordering::Relaxed)).expect("a pool has workers")
    }

    /// Hand a scheduled run to the least busy worker.
    fn dispatch_scheduled(&self, event: Map<String, Json>) -> oneshot::Receiver<Answer> {
        self.send(|reply| Job::Scheduled { event, reply })
    }

    /// Hand a job's run to the least busy worker.
    fn dispatch_job(&self, job: Arc<Taken>, event: Map<String, Json>, deadline: Instant) -> oneshot::Receiver<Answer> {
        self.send(|reply| Job::Work { job, event, deadline, reply })
    }

    /// Hand an actor's event to the least busy worker.
    fn dispatch_actor(&self, kind: &str, state: Json, event: Json, now: u64) -> oneshot::Receiver<Result<Json, String>> {
        let (tx, rx) = oneshot::channel();
        let w = self.least_busy();
        w.load.fetch_add(1, Ordering::Relaxed);
        if let Err(mpsc::SendError(Job::Actor { reply, .. })) = w.tx.send(Job::Actor { kind: kind.to_string(), state, event, now, reply: tx }) {
            w.load.fetch_sub(1, Ordering::Relaxed);
            let _ = reply.send(Err("the server is restarting".into()));
        }
        rx
    }

    fn send(&self, job: impl FnOnce(oneshot::Sender<Answer>) -> Job) -> oneshot::Receiver<Answer> {
        self.send_to(self.least_busy(), job)
    }

    fn send_to(&self, w: &Worker, job: impl FnOnce(oneshot::Sender<Answer>) -> Job) -> oneshot::Receiver<Answer> {
        let (tx, rx) = oneshot::channel();
        w.load.fetch_add(1, Ordering::Relaxed);
        if let Err(mpsc::SendError(Job::Request { reply, .. } | Job::Scheduled { reply, .. } | Job::Work { reply, .. })) = w.tx.send(job(tx)) {
            w.load.fetch_sub(1, Ordering::Relaxed);
            let _ = reply.send(Reply::error(503, json!({"error": "the server is restarting"})).into());
        }
        rx
    }
}

/// A request waiting for an ask's answer (or, streaming, for its next part
/// to be pulled).
struct Pending {
    k: gay_ys::value::Value,
    out: Out,
    asks: usize,
    deadline: Instant,
    id: String,
    /// Its channel subscription, once it makes a channel ask; dropped
    /// (leaving the channels) when the request ends.
    sub: Option<Arc<Subscription>>,
    /// Its uploads, for blob asks; dropped when the request ends.
    up: Option<Arc<Uploads>>,
    /// The background job it is a run of.
    job: Option<Arc<Taken>>,
}

#[allow(clippy::too_many_arguments, reason = "what a worker's thread takes over when it starts")]
fn worker(
    app: Arc<App>,
    ctx: Arc<Ctx>,
    rx: mpsc::Receiver<Job>,
    self_tx: mpsc::Sender<Job>,
    load: Arc<AtomicUsize>,
    waiting: Arc<AtomicUsize>,
    rt: tokio::runtime::Handle,
    ready: mpsc::Sender<Result<Vec<Route>, String>>,
    dev: bool,
) {
    let mut iso = match catch_unwind(AssertUnwindSafe(|| Isolate::load(&app))).unwrap_or_else(|_| Err("loading the app panicked".into())) {
        Ok(i) => i,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let _ = ready.send(Ok(iso.routes().to_vec()));
    drop(ready);
    let config = &ctx.config;
    let mut pending: HashMap<u64, Pending> = HashMap::new();
    // JSON log: each request's lines until its reply (or streamed head) goes.
    let json = crate::log::json();
    let mut logs: HashMap<String, Vec<String>> = HashMap::new();
    let name = app.main_name.clone();
    // A request's lines so far, and the error it ended with: in text the
    // error is printed now (the app's lines already were).
    let ended = |logs: &mut HashMap<String, Vec<String>>, id: &str, e: Option<&str>| -> Vec<String> {
        let mut l = logs.remove(id).unwrap_or_default();
        if let Some(e) = e {
            if json {
                l.push(format!("error: {e}"));
            } else {
                eprintln!("[{name}] request {id}: {e}");
            }
        }
        l
    };
    let mut next = 0u64;
    let mut stopping = false;
    let done = |load: &AtomicUsize| {
        load.fetch_sub(1, Ordering::Relaxed);
    };
    loop {
        if stopping && pending.is_empty() {
            return;
        }
        let Ok(job) = rx.recv() else { return };
        let (step, out, asks, deadline, id, sub, up, work) = match job {
            Job::Stop => {
                stopping = true;
                continue;
            }
            Job::Actor { kind, state, event, now, reply } => {
                let r = catch_unwind(AssertUnwindSafe(|| iso.actor(&kind, &state, &event, now, &ctx.env.secrets().scoped(&actor_scope(&kind, now)), &mut crate::asks::fill)));
                for line in iso.take_log() {
                    eprintln!("[{}] {line}", app.main_name);
                }
                let panicked = r.is_err();
                let _ = reply.send(r.unwrap_or_else(|_| Err("the runtime panicked".into())));
                done(&load);
                if panicked {
                    ctx.metrics.isolate_restarted();
                    match catch_unwind(AssertUnwindSafe(|| Isolate::load(&app))) {
                        Ok(Ok(i)) => iso = i,
                        _ => {
                            crate::log::server(&format!("{}: reloading the isolate failed; this worker stops", app.main_name));
                            return;
                        }
                    }
                }
                continue;
            }
            Job::Request { req, up, deadline, reply } => {
                waiting.fetch_sub(1, Ordering::Relaxed);
                // Nobody waits for it any more: its client left, or was told it took too long.
                if reply.is_closed() || Instant::now() >= deadline {
                    let _ = reply.send(Reply::error(504, json!({"error": "the server was too busy to answer in time (app.yaml limits.deadline-ms)"})).into());
                    done(&load);
                    continue;
                }
                let id = req.get("id").and_then(Json::as_str).unwrap_or("").to_string();
                (catch_unwind(AssertUnwindSafe(|| iso.begin(req))), Out::Reply(reply), 0, deadline, id, None, up, None)
            }
            Job::Scheduled { event, reply } => {
                let id = event.get("id").and_then(Json::as_str).unwrap_or("").to_string();
                let deadline = Instant::now() + Duration::from_millis(config.deadline_ms);
                (catch_unwind(AssertUnwindSafe(|| iso.scheduled(event))), Out::Reply(reply), 0, deadline, id, None, None, None)
            }
            Job::Work { job, event, deadline, reply } => {
                let id = format!("{}-{}", job.id, job.attempt);
                (catch_unwind(AssertUnwindSafe(|| iso.job(&job.name, job.finishing, event))), Out::Reply(reply), 0, deadline, id, None, None, Some(job))
            }
            Job::Answer { id, answer } => {
                let Some(p) = pending.remove(&id) else { continue };
                if p.out.closed() {
                    done(&load);
                    continue;
                }
                // Past its deadline a run is over, and what waits for it says
                // so in a moment. Until it has, its sender stays: a dropped
                // one is a worker that stopped. (A streamed reply goes on: its
                // asks end at the deadline, and its next part has its own.)
                let p = match p {
                    Pending { out: Out::Reply(mut tx), deadline, id, .. } if Instant::now() >= deadline => {
                        logs.remove(&id);
                        rt.spawn(async move { tx.closed().await });
                        done(&load);
                        continue;
                    }
                    p => p,
                };
                let step = match p.out {
                    Out::Reply(_) => catch_unwind(AssertUnwindSafe(|| iso.resume(p.k, &answer))),
                    Out::Stream(_) => catch_unwind(AssertUnwindSafe(|| iso.part(p.k, &answer))),
                };
                (step, p.out, p.asks, p.deadline, p.id, p.sub, p.up, p.job)
            }
        };
        // A job's error is for the table and the log: whole, as in dev.
        let dev = dev || work.is_some();
        let lines = iso.take_log();
        if json {
            // A streamed reply's head went with its line: later parts' lines
            // go on their own.
            if matches!(out, Out::Stream(_)) {
                crate::log::lines(&app.main_name, &id, lines);
            } else if !lines.is_empty() {
                logs.entry(id.clone()).or_default().extend(lines);
            }
        } else {
            for line in lines {
                eprintln!("[{}] {line}", app.main_name);
            }
        }
        // Wait for `k` again: as the answer to an ask, or to pull a part.
        let mut wait = |k, out, asks, deadline, id, sub, up| {
            let n = next;
            next += 1;
            pending.insert(n, Pending { k, out, asks, deadline, id, sub, up, job: work.clone() });
            n
        };
        match step {
            Ok(Ok(Step::Reply(r))) => {
                later(&r, &ctx, &rt, &app.main_name, &id);
                match out {
                    out @ Out::Reply(_) => out.reply(r.into(), ended(&mut logs, &id, None), asks, &app.main_name, &id),
                    out @ Out::Stream(_) => out.fail(dev, &id, "a reply in the middle of a streamed one", &rt, ended(&mut logs, &id, None), asks, &app.main_name),
                }
                done(&load);
            }
            Ok(Ok(Step::Stream { reply, k })) => {
                let Out::Reply(tx) = out else {
                    out.fail(dev, &id, "a streamed reply in the middle of a streamed one", &rt, Vec::new(), asks, &app.main_name);
                    done(&load);
                    continue;
                };
                later(&reply, &ctx, &rt, &app.main_name, &id);
                let (ptx, prx) = tokio::sync::mpsc::channel(STREAM_BUFFER);
                let _ = tx.send(Answer { reply, parts: Some(prx), len: None, place: None, log: ended(&mut logs, &id, None), asks });
                let deadline = Instant::now() + Duration::from_millis(config.deadline_ms);
                let n = wait(k, Out::Stream(ptx), 0, deadline, id, sub, up);
                let _ = self_tx.send(Job::Answer { id: n, answer: Json::Null });
            }
            Ok(Ok(Step::Chunk { text, k })) => {
                let Out::Stream(ptx) = out else {
                    let log = ended(&mut logs, &id, Some("a chunk without a streamed reply"));
                    out.fail(dev, &id, "a chunk without a streamed reply", &rt, log, asks, &app.main_name);
                    done(&load);
                    continue;
                };
                // The next part is pulled once this one is on its way, so a
                // slow client holds the stream back, not the isolate.
                let n = match k {
                    Some(k) => Some(wait(k, Out::Stream(ptx.clone()), 0, Instant::now() + Duration::from_millis(config.deadline_ms), id, sub, up)),
                    None => {
                        done(&load);
                        None
                    }
                };
                let me = self_tx.clone();
                rt.spawn(async move {
                    let _ = ptx.send(Ok(Bytes::from(text))).await;
                    if let Some(n) = n {
                        let _ = me.send(Job::Answer { id: n, answer: Json::Null });
                    }
                });
            }
            Ok(Ok(Step::End)) => {
                // Dropping `out` ends the body.
                drop(out);
                done(&load);
            }
            Ok(Ok(Step::Ask { effect, all, k })) => {
                ctx.metrics.asked(&effect, all);
                let (most, of) = if work.is_some() { (config.job_asks, "one run of a job (app.yaml limits.job-asks)") } else { (config.asks, "one request (app.yaml limits.asks)") };
                if asks >= most {
                    let e = format!("more than {most} asks in {of}");
                    let log = ended(&mut logs, &id, Some(&e));
                    out.fail(dev, &id, &e, &rt, log, asks, &app.main_name);
                    done(&load);
                    continue;
                }
                // A channel ask: the request's subscription (made on the
                // first), and for a streamed reply its body, to notice the
                // client leave while it waits.
                let sub = match sub {
                    None if has_channel(&effect, all) => Some(ctx.hub.subscriber()),
                    s => s,
                };
                let chan = sub.as_ref().map(|s| Me {
                    sub: s.clone(),
                    stream: match &out {
                        Out::Stream(tx) => Some(tx.clone()),
                        Out::Reply(_) => None,
                    },
                    retired: Some(ctx.retired.subscribe()),
                });
                let scope: Arc<str> = id.as_str().into();
                let n = wait(k, out, asks + 1, deadline, id, sub, up.clone());
                let (me, ctx, job) = (self_tx.clone(), ctx.clone(), work.clone());
                rt.spawn(async move {
                    let answer = if all { perform_all(effect, ctx, deadline, chan, up, scope, job).await } else { perform(effect, ctx, deadline, chan, up, scope, job).await };
                    let _ = me.send(Job::Answer { id: n, answer });
                });
            }
            Ok(Err(e)) => {
                let log = ended(&mut logs, &id, Some(&e));
                out.fail(dev, &id, &e, &rt, log, asks, &app.main_name);
                done(&load);
            }
            Err(_) => {
                // A panic inside ysc: its runtime may be in any state, so
                // the requests waiting on it fail and a fresh one loads.
                let log = ended(&mut logs, &id, Some("the runtime panicked; reloading this isolate"));
                ctx.metrics.isolate_restarted();
                out.fail(dev, &id, "the runtime panicked", &rt, log, asks, &app.main_name);
                done(&load);
                for (_, p) in pending.drain() {
                    let log = ended(&mut logs, &p.id, Some("the runtime panicked"));
                    p.out.fail(dev || p.job.is_some(), &p.id, "the runtime panicked", &rt, log, p.asks, &app.main_name);
                    done(&load);
                }
                match catch_unwind(AssertUnwindSafe(|| Isolate::load(&app))) {
                    Ok(Ok(i)) => iso = i,
                    _ => {
                        crate::log::server(&format!("{}: reloading the isolate failed; this worker stops", app.main_name));
                        return;
                    }
                }
            }
        }
    }
}

/// Start the effects a reply asked for with `later`: all at once, once the
/// reply is on its way, with a request's deadline. Nothing waits for their
/// answers; a failed one is logged. A graceful stop waits for them.
fn later(reply: &Reply, ctx: &Arc<Ctx>, rt: &tokio::runtime::Handle, app: &str, id: &str) {
    let list = reply.later();
    if list.is_empty() {
        return;
    }
    if list.len() > ctx.config.asks {
        crate::log::error(app, id, &format!("later: more than {} effects (app.yaml limits.asks); none done", ctx.config.asks));
        return;
    }
    ctx.metrics.asked(&Json::Array(list.clone()), true);
    let guard = ctx.metrics.later_started();
    let (ctx, app, id) = (ctx.clone(), app.to_string(), id.to_string());
    rt.spawn(async move {
        let _running = guard;
        let deadline = Instant::now() + Duration::from_millis(ctx.config.deadline_ms);
        let answers = perform_all(Json::Array(list.clone()), ctx.clone(), deadline, None, None, id.as_str().into(), None).await;
        for (e, a) in list.iter().zip(answers.as_array().into_iter().flatten()) {
            if a.get("ok") == Some(&Json::Bool(false)) {
                ctx.metrics.later_failed();
                let kind = e.as_object().and_then(|m| m.keys().next().cloned()).unwrap_or_default();
                crate::log::error(&app, &id, &format!("later {kind}: {}", a.get("error").and_then(Json::as_str).unwrap_or("failed")));
            }
        }
    });
}

/// The 500 for an error in the app: the whole error in dev, an id to find
/// it in the log otherwise.
fn fail(dev: bool, id: &str, e: &str) -> Reply {
    if dev {
        Reply::error(500, json!({"error": e, "id": id}))
    } else {
        Reply::error(500, json!({"error": "internal error", "id": id}))
    }
}

/// What every connection shares.
struct State {
    pool: RwLock<Option<Arc<Pool>>>,
    /// In dev, why the app doesn't load (while it doesn't).
    broken: RwLock<Option<String>>,
    config: RwLock<AppConfig>,
    env: RwLock<Arc<Env>>,
    opts: Options,
    next_id: AtomicU64,
    started: u64,
    metrics: Arc<Metrics>,
    /// Pub/sub channels, kept across reloads.
    hub: Arc<Hub>,
    /// Live actors (app.yaml `actors`), kept across reloads.
    actors: Arc<Registry>,
}

impl State {
    /// The app's `env:` values now (a file's is read again when it is old).
    fn env_now(&self) -> Map<String, Json> {
        let env = self.env.read().unwrap().clone();
        env.values()
    }

    /// The handles of the app's `secrets:` (`req.secrets`), good for `scope`
    /// (the request's id) alone.
    fn handles_now(&self, scope: &str) -> Map<String, Json> {
        let env = self.env.read().unwrap().clone();
        env.secrets().scoped(scope).handles()
    }
}

impl Host for State {
    fn config(&self, kind: &str) -> Option<gay_server_core::config::ActorConfig> {
        self.config.read().unwrap().actors.iter().find(|(k, _)| k == kind).map(|(_, a)| a.clone())
    }

    fn run(&self, kind: &str, state: Json, mut event: Json, now: u64) -> oneshot::Receiver<Result<Json, String>> {
        // The app's env (app.yaml `env`), as a request's req.env.
        if let Json::Object(m) = &mut event {
            m.insert("env".into(), Json::Object(self.env_now()));
            m.insert("secrets".into(), Json::Object(self.handles_now(&actor_scope(kind, now))));
        }
        match self.pool.read().unwrap().clone() {
            Some(pool) => pool.dispatch_actor(kind, state, event, now),
            None => {
                let (tx, rx) = oneshot::channel();
                let _ = tx.send(Err("the app doesn't load".into()));
                rx
            }
        }
    }

    fn app(&self) -> String {
        self.pool.read().unwrap().as_ref().map(|p| p.app.main_name.clone()).unwrap_or_else(|| "app".into())
    }
}

impl crate::jobs::Host for State {
    fn app(&self) -> Option<crate::jobs::Now> {
        let pool = self.pool.read().unwrap().clone()?;
        let config = pool.ctx.config.clone();
        let places = if config.jobs_at_once > 0 { config.jobs_at_once } else { pool.workers.len() };
        Some(crate::jobs::Now { places, config, db: pool.ctx.db.clone(), added: pool.ctx.added.clone() })
    }

    async fn run(&self, job: Arc<Taken>, run: &str, deadline: Duration) -> Ran {
        let broke = |why: String| Ran { verdict: Verdict::Broke(why), asks: 0, log: Vec::new() };
        let Some(pool) = self.pool.read().unwrap().clone() else { return broke("the app doesn't load".into()) };
        let Json::Object(mut event) = job.event(crate::jobs::now_ms()) else { return broke("no event".into()) };
        event.insert("env".into(), Json::Object(self.env_now()));
        event.insert("secrets".into(), Json::Object(self.handles_now(run)));
        let rx = pool.dispatch_job(job, event, Instant::now() + deadline);
        drop(pool);
        let Ok(a) = rx.await else { return broke("the worker stopped".into()) };
        let verdict = match a.reply.data.get("json").and_then(|j| j.get("error")).and_then(Json::as_str) {
            Some(e) if a.reply.own_error => Verdict::Broke(e.to_string()),
            _ => gay_server_core::jobs::verdict(&a.reply.data),
        };
        Ran { verdict, asks: a.asks, log: a.log }
    }

    fn metrics(&self) -> &Arc<Metrics> {
        &self.metrics
    }

    fn quiet(&self) -> bool {
        self.opts.quiet
    }
}

/// A running server; dropping it stops it at once.
pub struct Running {
    pub addr: SocketAddr,
    /// Where metrics are served, when they are.
    pub metrics_addr: Option<SocketAddr>,
    /// The UDP port WebTransport sessions come in on, when a kind of actor wants them.
    pub webtransport: Option<u16>,
    /// Serving HTTPS (`--tls`).
    pub https: bool,
    rt: Option<tokio::runtime::Runtime>,
    stop: watch::Sender<bool>,
    drained: Option<oneshot::Receiver<bool>>,
}

impl Running {
    /// Serve until Ctrl-C or SIGTERM, then drain ([`Running::shutdown`]).
    pub fn wait(self) {
        let rt = self.rt.as_ref().expect("running");
        rt.block_on(async {
            #[cfg(unix)]
            {
                use tokio::signal::unix::{signal, SignalKind};
                let mut term = signal(SignalKind::terminate()).expect("SIGTERM handler");
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = term.recv() => {}
                }
            }
            #[cfg(not(unix))]
            let _ = tokio::signal::ctrl_c().await;
        });
        crate::log::server("stopping: no new connections; waiting for requests in flight");
        if !self.shutdown() {
            crate::log::server("some requests didn't finish within limits.drain-ms");
        }
    }

    /// Stop taking connections, let requests in flight finish (up to app.yaml
    /// `limits.drain-ms`), then stop. False when some didn't finish in time.
    pub fn shutdown(mut self) -> bool {
        let _ = self.stop.send(true);
        let rt = self.rt.take().expect("running");
        let drained = self.drained.take().expect("running");
        let all = rt.block_on(async { drained.await.unwrap_or(false) });
        rt.shutdown_timeout(Duration::from_secs(1));
        all
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(rt) = self.rt.take() {
            rt.shutdown_background();
        }
    }
}

/// What an actor event's handles are made for: one event of one kind.
fn actor_scope(kind: &str, now: u64) -> String {
    format!("actor {kind} {now}")
}

fn isolates(config: &AppConfig, opts: &Options) -> usize {
    let n = opts.isolates.unwrap_or(config.isolates);
    if n > 0 { n } else { std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) }
}

/// The app's settings and secrets from where they are kept; in `dev`, the
/// app's `.dev.vars` too (docs/server.md, "Secrets").
fn open_env(dir: &Path, opts: &Options, config: &AppConfig) -> Result<Env, String> {
    let env = match opts.dev {
        true => Env::open_dev(&config.env, &config.secrets, opts.secrets_dir.as_deref(), &dir.join(".dev.vars"))?,
        false => Env::open(&config.env, &config.secrets, opts.secrets_dir.as_deref())?,
    };
    Ok(env.opaque(&config.secret_opaque))
}

/// Load the app in `dir` and serve it.
pub fn start(dir: &Path, opts: Options) -> Result<Running, String> {
    if opts.log_json {
        crate::log::set_json(true);
    }
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|e| e.to_string())?;
    let metrics = Arc::new(Metrics::default());
    let hub = Hub::new();
    let actors = Registry::new();
    actors.set_lag(opts.lag);
    let (pool, broken, config, env) = match crate::wasm::read_app(dir) {
        Ok(mut app) => {
            app.config.fetch.extend(opts.fetch_also.iter().cloned());
            let config = app.config.clone();
            let n = isolates(&config, &opts);
            let env = Arc::new(open_env(dir, &opts, &config)?);
            match Pool::start(app, n, rt.handle().clone(), opts.dev, opts.db.as_deref(), env.clone(), metrics.clone(), hub.clone()) {
                Ok(p) => (Some(Arc::new(p)), None, config, env),
                Err(e) if opts.dev => (None, Some(e), config, env),
                Err(e) => return Err(e),
            }
        }
        Err(e) if opts.dev => (None, Some(e), AppConfig::default(), Arc::new(Env::open(&[], &[], opts.secrets_dir.as_deref())?)),
        Err(e) => return Err(e),
    };
    if let Some(e) = &broken {
        crate::log::server(&format!("the app doesn't load yet (fix it and save):\n{e}"));
    }
    let host = opts.host.clone().unwrap_or(config.host.clone());
    let port = opts.port.unwrap_or(config.port);
    let tls_files = opts.tls.clone().or_else(|| config.tls.as_ref().map(|(c, k)| (dir.join(c), dir.join(k))));
    let tls = match &tls_files {
        Some((cert, key)) => Some(crate::tls::acceptor(cert, key)?),
        None => None,
    };
    let listener = rt
        .block_on(tokio::net::TcpListener::bind((host.as_str(), port)))
        .map_err(|e| format!("listening on {host}:{port}: {e}"))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let metrics_addr = match opts.metrics.clone().or(config.metrics.clone()) {
        Some(a) => Some(rt.block_on(serve_metrics(&a, metrics.clone(), hub.clone(), actors.clone()))?),
        None => None,
    };
    let state = Arc::new(State {
        pool: RwLock::new(pool),
        broken: RwLock::new(broken),
        env: RwLock::new(env),
        config: RwLock::new(config),
        opts: opts.clone(),
        next_id: AtomicU64::new(0),
        started: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
        metrics,
        hub,
        actors: actors.clone(),
    });
    let webtransport = start_webtransport(&rt, &state, &host, addr.port(), tls_files.clone())?;
    let (stop, mut stopping) = watch::channel(false);
    let (drained_tx, drained) = oneshot::channel();
    let (give_up, given_up) = watch::channel(false);
    let jobs = rt.spawn(crate::jobs::runner(state.clone(), stop.subscribe(), given_up));
    let st = state.clone();
    rt.spawn(async move {
        let graceful = hyper_util::server::graceful::GracefulShutdown::new();
        let turning_away = Arc::new(tokio::sync::Semaphore::new(TURNING_AWAY));
        let mut said_full: Option<Instant> = None;
        loop {
            let (stream, peer) = tokio::select! {
                r = listener.accept() => match r {
                    Ok(c) => c,
                    Err(e) => {
                        // Out of file descriptors, say: wait rather than spin.
                        crate::log::server(&format!("accept: {e}"));
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        continue;
                    }
                },
                _ = stopping.changed() => break,
            };
            let limit = st.config.read().unwrap().connections;
            let Some(conn) = st.metrics.connected(limit) else {
                if said_full.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
                    crate::log::server(&format!("{limit} connections are open (app.yaml limits.connections): new ones get a 503"));
                    said_full = Some(Instant::now());
                }
                // Past that many being told, the rest are closed unanswered.
                if let Ok(permit) = turning_away.clone().try_acquire_owned() {
                    let tls = tls.clone();
                    let error_headers = st.config.read().unwrap().error_headers.clone();
                    tokio::spawn(async move {
                        let _ = tokio::time::timeout(TURN_AWAY_TIMEOUT, turn_away(stream, tls, &error_headers)).await;
                        drop(permit);
                    });
                }
                continue;
            };
            let conn = Arc::new(conn);
            let (st, tls, watcher) = (st.clone(), tls.clone(), graceful.watcher());
            tokio::spawn(async move {
                let svc = service_fn(move |req| handle(req, st.clone(), peer, conn.clone()));
                let mut b = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new());
                b.http1().timer(TokioTimer::new()).header_read_timeout(HEADER_TIMEOUT);
                b.http2().timer(TokioTimer::new()).keep_alive_interval(Duration::from_secs(30));
                match tls {
                    None => {
                        let _ = watcher.watch(b.serve_connection_with_upgrades(guarded(stream), svc).into_owned()).await;
                    }
                    Some(acceptor) => {
                        let Ok(Ok(stream)) = tokio::time::timeout(HEADER_TIMEOUT, acceptor.accept(stream)).await else { return };
                        let _ = watcher.watch(b.serve_connection_with_upgrades(guarded(stream), svc).into_owned()).await;
                    }
                }
            });
        }
        drop(listener);
        // Streams waiting on a channel get `"closing" true` and can end;
        // actors close their sockets (1001).
        st.hub.close();
        st.actors.close();
        let drain = Duration::from_millis(st.config.read().unwrap().drain_ms);
        // Requests in flight, then the work they left with `later`.
        // Jobs get the same time, then go back in the queue.
        tokio::pin!(jobs);
        let (all, jobs_over) = tokio::join!(
            tokio::time::timeout(drain, async {
                graceful.shutdown().await;
                st.metrics.later_done().await;
            }),
            tokio::time::timeout(drain, &mut jobs)
        );
        if jobs_over.is_err() {
            let _ = give_up.send(true);
            let _ = tokio::time::timeout(Duration::from_secs(5), jobs).await;
        }
        let all = all.is_ok();
        let _ = drained_tx.send(all);
    });
    {
        let (st, stopping) = (state.clone(), stop.subscribe());
        rt.spawn(async move { cron(st, stopping).await });
    }
    let handle = rt.handle().clone();
    if opts.dev {
        let (st, dir) = (state.clone(), dir.to_path_buf());
        rt.spawn(async move { watch(st, dir, handle).await });
    } else {
        #[cfg(unix)]
        {
            let (st, dir) = (state.clone(), dir.to_path_buf());
            rt.spawn(async move {
                use tokio::signal::unix::{signal, SignalKind};
                let Ok(mut hup) = signal(SignalKind::hangup()) else { return };
                while hup.recv().await.is_some() {
                    crate::log::server("SIGHUP: reloading");
                    reload(&st, &dir, handle.clone()).await;
                }
            });
        }
    }
    if let Some(m) = metrics_addr {
        crate::log::server(&format!("metrics on http://{m}/metrics"));
    }
    if let Some(p) = webtransport {
        crate::log::server(&format!("webtransport on UDP port {p}"));
    }
    let https = tls_files.is_some();
    Ok(Running { addr, metrics_addr, webtransport, https, rt: Some(rt), stop, drained: Some(drained) })
}

/// Run app.yaml's cron schedules: wake at each minute, and start a
/// scheduled run for each schedule due then. The schedules are read each
/// minute, so a reload changes them.
async fn cron(st: Arc<State>, mut stopping: watch::Receiver<bool>) {
    // The minute last run: the timer sleeps on the monotonic clock, so a wall
    // clock a little behind it (NTP) could otherwise wake before the minute
    // and pick it again.
    let mut last = 0;
    loop {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
        let minute = (now.as_secs() / 60 * 60 + 60).max(last + 60);
        last = minute;
        let wait = Duration::from_secs(minute).saturating_sub(now);
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = stopping.changed() => return,
        }
        let due: Vec<String> = st.config.read().unwrap().cron.iter().filter(|c| c.matches(minute)).map(|c| c.expr.clone()).collect();
        for expr in due {
            let st = st.clone();
            tokio::spawn(async move {
                run_scheduled(&st, &expr, minute * 1000).await;
            });
        }
    }
}

/// One scheduled run of `cron`, due at `time` (ms): its reply, logged.
async fn run_scheduled(st: &Arc<State>, cron: &str, time: u64) -> Reply {
    let t0 = Instant::now();
    let n = st.next_id.fetch_add(1, Ordering::Relaxed);
    let id = format!("{:x}-{n:x}", st.started);
    let pool = st.pool.read().unwrap().clone();
    let deadline_ms = st.config.read().unwrap().deadline_ms;
    let a: Answer = match pool {
        None => Reply::error(500, json!({"error": "the app doesn't load", "id": id})).into(),
        Some(pool) => {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
            let (env, handles) = (st.env_now(), st.handles_now(&id));
            let rx = pool.dispatch_scheduled(scheduled_event(cron, time, now, &env, &handles, &id));
            drop(pool);
            match tokio::time::timeout(Duration::from_millis(deadline_ms), rx).await {
                // A streamed reply's parts are never pulled: dropping them ends it.
                Ok(Ok(a)) => a,
                Ok(Err(_)) => Reply::error(500, json!({"error": "the worker stopped", "id": id})).into(),
                Err(_) => Reply::error(504, json!({"error": format!("no answer in {deadline_ms} ms (app.yaml limits.deadline-ms)"), "id": id})).into(),
            }
        }
    };
    st.metrics.ran_scheduled(a.reply.status);
    crate::log::scheduled(&id, cron, a.reply.status, t0.elapsed().as_secs_f64() * 1000.0, a.asks, a.log, st.opts.quiet);
    a.reply
}

/// `GET /__scheduled?cron=..` (dev, or --test-scheduled): a scheduled run
/// now, as wrangler dev's; `cron` defaults to app.yaml's first.
async fn test_scheduled(st: &Arc<State>, req: &Map<String, Json>) -> Reply {
    let given = req.get("query").and_then(|q| q.get("cron")).and_then(Json::as_str).map(str::to_string);
    let first = st.config.read().unwrap().cron.first().map(|c| c.expr.clone());
    let cron = match given.or(first) {
        Some(e) => match crate::config::Cron::parse(&e) {
            Ok(c) => c.expr,
            Err(why) => return Reply::error(400, json!({"error": format!("cron {e:?}: {why}")})),
        },
        None => "* * * * *".into(),
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let r = run_scheduled(st, &cron, now).await;
    // What the run ended with, as a reply's data (status, json/text, ..).
    Reply::error(if r.status >= 500 { r.status } else { 200 }, json!({"cron": cron, "ran": r.data}))
}

/// Load the app again into a new generation of workers; on an error keep
/// the old one.
async fn reload(st: &Arc<State>, dir: &Path, rt: tokio::runtime::Handle) {
    let (dir2, opts, dev, metrics, hub) = (dir.to_path_buf(), st.opts.clone(), st.opts.dev, st.metrics.clone(), st.hub.clone());
    let started = Instant::now();
    let r = tokio::task::spawn_blocking(move || {
        let mut app = crate::wasm::read_app(&dir2)?;
        app.config.fetch.extend(opts.fetch_also.iter().cloned());
        let config = app.config.clone();
        let n = isolates(&config, &opts);
        // Before the workers start: a name set in two places keeps the old generation.
        let env = Arc::new(open_env(&dir2, &opts, &config)?);
        Pool::start(app, n, rt, dev, opts.db.as_deref(), env.clone(), metrics, hub).map(|p| (p, config, env))
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    match r {
        Ok((pool, config, env)) => {
            *st.env.write().unwrap() = env;
            *st.config.write().unwrap() = config;
            *st.pool.write().unwrap() = Some(Arc::new(pool));
            *st.broken.write().unwrap() = None;
            st.metrics.reloaded(true);
            crate::log::server(&format!("reloaded in {} ms", started.elapsed().as_millis()));
        }
        Err(e) => {
            crate::log::server(&format!("reload failed, still serving the last version:\n{e}"));
            st.metrics.reloaded(false);
            if st.pool.read().unwrap().is_none() {
                *st.broken.write().unwrap() = Some(e);
            }
        }
    }
}

/// Every file of the app folder (not test/, dist/, hidden ones or databases),
/// with size and time.
pub fn app_files(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            let db_file = [".sqlite", ".sqlite-wal", ".sqlite-shm", ".sqlite-journal", ".db"].iter().any(|x| name.ends_with(x));
            if name.starts_with('.') || db_file || (d == dir && (name == "test" || name == "dist")) {
                continue;
            }
            let Ok(md) = e.metadata() else { continue };
            if md.is_dir() {
                stack.push(p);
            } else {
                out.push((p, md.len(), md.modified().unwrap_or(UNIX_EPOCH)));
            }
        }
    }
    out.sort();
    out
}

async fn watch(st: Arc<State>, dir: PathBuf, rt: tokio::runtime::Handle) {
    let mut last = app_files(&dir);
    loop {
        tokio::time::sleep(Duration::from_millis(300)).await;
        if app_files(&dir) != last {
            // Let an editor finish writing.
            tokio::time::sleep(Duration::from_millis(50)).await;
            last = app_files(&dir);
            reload(&st, &dir, rt.clone()).await;
        }
    }
}

/// A response body: the whole reply, or a streamed one's parts.
pub(crate) type Body = http_body_util::combinators::BoxBody<Bytes, std::io::Error>;

fn whole(b: Bytes) -> Body {
    Full::new(b).map_err(|never| match never {}).boxed()
}

/// A streamed reply's body: each part as the worker sends it, and its [`Answer::place`].
struct Parts(tokio::sync::mpsc::Receiver<Part>, #[expect(dead_code, reason = "held until the body is dropped")] Option<tokio::sync::OwnedSemaphorePermit>);

impl hyper::body::Body for Parts {
    type Data = Bytes;
    type Error = std::io::Error;
    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<hyper::body::Frame<Bytes>, std::io::Error>>> {
        self.0.poll_recv(cx).map(|p| p.map(|r| r.map(hyper::body::Frame::data)))
    }
}

/// `error_headers`: app.yaml's, for an error of the server's own.
pub(crate) fn respond(a: Answer, head: bool, error_headers: &[(String, String)]) -> Response<Body> {
    let r = a.reply.with_error_headers(error_headers);
    let mut b = Response::builder().status(r.status);
    for (k, v) in r.headers.iter().filter(|(k, _)| !FRAMING.contains(&k.as_str())) {
        b = b.header(k.as_str(), v.as_str());
    }
    if let Some(n) = a.len {
        b = b.header("content-length", n);
    }
    let body = match a.parts {
        // What a GET would send, without the bytes.
        Some(_) if head => whole(Bytes::new()),
        None if head => {
            b = b.header("content-length", r.body.len());
            whole(Bytes::new())
        }
        Some(parts) => Parts(parts, a.place).boxed(),
        None => whole(Bytes::from(r.body)),
    };
    b.body(body).unwrap_or_else(|e| {
        // The app's headers are what can't be sent: config.rs checked error-headers.
        let r = Reply::error(500, json!({"error": format!("the reply can't be sent: {e}")})).with_error_headers(error_headers);
        r.headers.iter().fold(Response::builder().status(500), |b, (k, v)| b.header(k, v)).body(whole(Bytes::from(r.body))).expect("headers checked at load")
    })
}

/// Serve `/metrics` on `addr`; the address it got.
async fn serve_metrics(addr: &str, metrics: Arc<Metrics>, hub: Arc<Hub>, actors: Arc<Registry>) -> Result<SocketAddr, String> {
    let listener = tokio::net::TcpListener::bind(addr).await.map_err(|e| format!("metrics on {addr}: {e}"))?;
    let at = listener.local_addr().map_err(|e| e.to_string())?;
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                // Out of file descriptors, say: wait rather than spin.
                tokio::time::sleep(Duration::from_millis(50)).await;
                continue;
            };
            let (m, h, a) = (metrics.clone(), hub.clone(), actors.clone());
            tokio::spawn(async move {
                let svc = service_fn(move |req: Request<Incoming_>| {
                    let (m, h, a) = (m.clone(), h.clone(), a.clone());
                    async move {
                        let r = if req.uri().path() == "/metrics" {
                            Response::builder().header("content-type", "text/plain; version=0.0.4").body(Full::new(Bytes::from(m.render(h.counts(), a.counts()))))
                        } else {
                            Response::builder().status(404).body(Full::new(Bytes::from_static(b"metrics are at /metrics\n")))
                        };
                        Ok::<_, std::convert::Infallible>(r.expect("a plain response"))
                    }
                });
                let _ = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new()).serve_connection(TokioIo::new(stream), svc).await;
            });
        }
    });
    Ok(at)
}

/// WebTransport for kinds with `webtransport: true` (src/wt.rs), on UDP
/// app.yaml `webtransport.port` or the HTTP port's number: the port, or
/// None when no kind wants it (a reload that adds one needs a restart).
#[cfg(feature = "webtransport")]
fn start_webtransport(rt: &tokio::runtime::Runtime, st: &Arc<State>, host: &str, http_port: u16, cert: Option<(PathBuf, PathBuf)>) -> Result<Option<u16>, String> {
    let port = {
        let c = st.config.read().unwrap();
        if !c.actors.iter().any(|(_, a)| a.webtransport) {
            return Ok(None);
        }
        c.webtransport_port.unwrap_or(http_port)
    };
    let s = st.clone();
    let join: crate::wt::Join = Arc::new(move |path: &str, ip: std::net::IpAddr| {
        let actors = s.config.read().unwrap().actors.clone();
        let (kind, cfg, key) = gay_server_core::actors::route(&actors, path).filter(|(_, a, _)| a.webtransport).map(|(k, a, key)| (k.clone(), a.clone(), key))?;
        let host: Arc<dyn Host> = s.clone();
        Some(s.actors.join(&host, &kind, &key, ip, &cfg).map(|j| (j, cfg)))
    });
    let _guard = rt.enter();
    rt.block_on(crate::wt::start(host, port, cert, st.actors.clone(), join)).map(Some)
}

#[cfg(not(feature = "webtransport"))]
fn start_webtransport(_: &tokio::runtime::Runtime, st: &Arc<State>, _: &str, _: u16, _: Option<(PathBuf, PathBuf)>) -> Result<Option<u16>, String> {
    if st.config.read().unwrap().actors.iter().any(|(_, a)| a.webtransport) {
        crate::log::server("webtransport: this gay-server was built without it; WebSockets only");
    }
    Ok(None)
}

/// A WebSocket to an actor's path (app.yaml `actors`): let it in, within
/// its kind's limits, and answer 101; None: not an actor's path.
fn upgrade(req: &mut Request<Incoming_>, st: &Arc<State>, peer: SocketAddr, key: &str, conn: Arc<Connection>) -> Option<Reply> {
    let (actors, trust_proxy, error_headers) = {
        let c = st.config.read().unwrap();
        (c.actors.clone(), c.trust_proxy, c.error_headers.clone())
    };
    let path = req.uri().path().to_string();
    let (kind, cfg, akey) = gay_server_core::actors::route(&actors, &path).map(|(k, a, key)| (k.clone(), a.clone(), key))?;
    let forwarded = req.headers().get_all("x-forwarded-for").iter().next_back().and_then(|v| v.to_str().ok()).map(|v| v.rsplit(',').next().unwrap_or("").trim().to_string());
    let ip = match forwarded {
        Some(f) if trust_proxy => f.parse().unwrap_or(peer.ip()),
        _ => peer.ip(),
    };
    let host: Arc<dyn Host> = st.clone();
    let joined = match st.actors.join(&host, &kind, &akey, ip, &cfg) {
        Ok(j) => j,
        Err((status, e)) => return Some(Reply::error(status, json!({"error": e})).with_error_headers(&error_headers)),
    };
    let query = gay_server_core::actors::query_map(req.uri().query().unwrap_or(""));
    let on = hyper::upgrade::on(req);
    tokio::spawn(async move {
        match on.await {
            Ok(io) => crate::actors::serve(io, joined, query, cfg).await,
            Err(_) => joined.abandon(),
        }
        // The socket's connection counts as open until here.
        drop(conn);
    });
    Some(Reply {
        status: 101,
        headers: vec![("upgrade".into(), "websocket".into()), ("connection".into(), "Upgrade".into()), ("sec-websocket-accept".into(), crate::actors::accept(key))],
        body: Vec::new(),
        data: Json::Null,
        own_error: false,
    })
}

/// A connection's stream, which ends when its client sends no request or stops reading a reply.
pub(crate) fn guarded<S: AsyncRead + AsyncWrite + Unpin>(stream: S) -> TokioIo<FirstBytes<WriteStall<S>>> {
    TokioIo::new(FirstBytes::new(WriteStall::new(stream, download::STALL), HEADER_TIMEOUT))
}

/// Answer a connection over app.yaml `limits.connections` with a 503.
async fn turn_away(stream: tokio::net::TcpStream, tls: Option<tokio_rustls::TlsAcceptor>, error_headers: &[(String, String)]) {
    let svc = service_fn(|_: Request<Incoming_>| {
        let body = Full::new(Bytes::from_static(br#"{"error":"the server has too many connections open; try again soon"}"#));
        let b = Response::builder().status(503).header("content-type", "application/json").header("retry-after", "1").header("connection", "close");
        std::future::ready(error_headers.iter().fold(b, |b, (k, v)| b.header(k, v)).body(body))
    });
    let b = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new());
    match tls {
        None => {
            let _ = b.serve_connection(TokioIo::new(stream), svc).await;
        }
        Some(acceptor) => {
            let Ok(stream) = acceptor.accept(stream).await else { return };
            let _ = b.serve_connection(TokioIo::new(stream), svc).await;
        }
    }
}

async fn handle(mut req: Request<Incoming_>, st: Arc<State>, peer: SocketAddr, conn: Arc<Connection>) -> Result<Response<Body>, std::convert::Infallible> {
    if let Some(key) = crate::actors::handshake_key(&req)
        && let Some(r) = upgrade(&mut req, &st, peer, &key, conn.clone())
    {
        let t0 = Instant::now();
        let id = format!("{:x}-{:x}", st.started, st.next_id.fetch_add(1, Ordering::Relaxed));
        let target = req.uri().path_and_query().map(|p| p.as_str().to_string()).unwrap_or_default();
        let done = crate::log::Done { id: &id, method: "GET", target: &target, status: r.status, ms: t0.elapsed().as_secs_f64() * 1000.0, asks: 0, bytes: Some(r.body.len()), log: Vec::new() };
        crate::log::request(done, st.opts.quiet);
        let mut b = Response::builder().status(r.status);
        for (k, v) in &r.headers {
            b = b.header(k.as_str(), v.as_str());
        }
        return Ok(b.body(whole(Bytes::from(r.body))).expect("a plain response"));
    }
    let t0 = Instant::now();
    let method = req.method().as_str().to_string();
    let target = req.uri().path_and_query().map(|p| p.as_str().to_string()).unwrap_or_else(|| "/".into());
    let in_flight = st.metrics.started();
    let n = st.next_id.fetch_add(1, Ordering::Relaxed);
    let id = format!("{:x}-{n:x}", st.started);
    let mut a = answer(req, &st, peer, &id, &conn).await;
    st.metrics.finished(a.reply.status, t0.elapsed());
    drop(in_flight);
    let head = method == "HEAD";
    let bytes = match a.parts {
        _ if head => Some(0),
        Some(_) => a.len.map(|n| n as usize),
        None => Some(a.reply.body.len()),
    };
    let done = crate::log::Done { id: &id, method: &method, target: &target, status: a.reply.status, ms: t0.elapsed().as_secs_f64() * 1000.0, asks: a.asks, bytes, log: std::mem::take(&mut a.log) };
    crate::log::request(done, st.opts.quiet);
    let error_headers = st.config.read().unwrap().error_headers.clone();
    Ok(respond(a, head, &error_headers))
}

async fn answer(req: Request<Incoming_>, st: &Arc<State>, peer: SocketAddr, id: &str, conn: &Connection) -> Answer {
    let (deadline_ms, trust_proxy) = {
        let c = st.config.read().unwrap();
        (c.deadline_ms, c.trust_proxy)
    };
    let pool = st.pool.read().unwrap().clone();
    let Some(pool) = pool else {
        let why = st.broken.read().unwrap().clone().unwrap_or_default();
        return Reply::error(500, json!({"error": "the app doesn't load", "why": why})).into();
    };
    let (parts, body) = req.into_parts();
    let headers: Vec<(String, String)> = parts
        .headers
        .iter()
        .map(|(k, v)| (k.as_str().to_ascii_lowercase(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
        .collect();
    // The static: folder comes before the routes.
    let target = parts.uri.path_and_query().map(|p| p.as_str()).unwrap_or("/");
    if let Some((r, file)) = pool.app.statics.find(parts.method.as_str(), target, &headers) {
        return match file {
            Some(f) => download::static_file(r, f),
            None => r.into(),
        };
    }
    // An upload (a body that isn't text, or any body on an `upload: true`
    // route) may be up to limits.upload-mb; other bodies, limits.body-kb.
    let content_type = headers.iter().find(|(k, _)| k == "content-type").map(|(_, v)| v.as_str());
    let path = target.split('?').next().unwrap_or("/");
    let upload = upload_rule(&pool.routes, parts.method.as_str(), path);
    let limit = body_limit(&pool.app.config, content_type, upload);
    // The deadline covers reading the body too, so a slow sender can't hold
    // a connection open for ever.
    let deadline = Instant::now() + Duration::from_millis(deadline_ms);
    let body = match tokio::time::timeout_at(deadline.into(), Limited::new(body, limit).collect()).await {
        Ok(Ok(b)) => b.to_bytes(),
        Ok(Err(e)) if e.downcast_ref::<http_body_util::LengthLimitError>().is_some() => {
            return Reply::error(413, json!({"error": too_big(&pool.app.config, content_type, upload)})).into();
        }
        Ok(Err(e)) => return Reply::error(400, json!({"error": format!("reading the body: {e}")})).into(),
        Err(_) => return Reply::error(408, json!({"error": format!("the body didn't arrive in {deadline_ms} ms (app.yaml limits.deadline-ms)")})).into(),
    };
    // The last address is the one the proxy added; the ones before it are
    // whatever the client sent.
    let ip = match headers.iter().rfind(|(k, _)| k == "x-forwarded-for") {
        Some((_, v)) if trust_proxy => v.rsplit(',').next().unwrap_or("").trim().to_string(),
        _ => peer.ip().to_string(),
    };
    let id = id.to_string();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let target = parts.uri.path_and_query().map(|p| p.as_str()).unwrap_or("/");
    let (env, handles) = (st.env_now(), st.handles_now(&id));
    let incoming = Incoming { method: parts.method.as_str(), target, headers: &headers, body: &body, ip, id: id.clone(), now, env: &env, secrets: &handles, upload, config: &pool.app.config };
    let (req, up) = match build(&incoming) {
        // The uploads' bytes stay in `body` while the request lasts.
        Ok(b) if b.uploads.is_empty() => (b.req, None),
        Ok(b) => (b.req, Some(Arc::new(Uploads { body: body.clone(), list: b.uploads }))),
        Err((status, e)) => return Reply::error(status, json!({"error": e})).into(),
    };
    if (st.opts.dev || st.opts.test_scheduled) && req.get("path").and_then(Json::as_str) == Some("/__scheduled") {
        drop(pool);
        return test_scheduled(st, &req).await.into();
    }
    let rx = pool.dispatch(req, up, deadline);
    let ctx = pool.ctx.clone();
    drop(pool);
    match tokio::time::timeout_at(deadline.into(), rx).await {
        Ok(Ok(a)) if a.reply.blob().is_some() && a.parts.is_none() && parts.method == "HEAD" => blob_reply(a, &ctx, &headers, true, None).await,
        Ok(Ok(a)) if a.reply.blob().is_some() && a.parts.is_none() => match tokio::time::timeout_at(deadline.into(), conn.download()).await {
            Ok(place) => blob_reply(a, &ctx, &headers, false, place).await,
            Err(_) => Reply::error(503, json!({"error": "too many downloads on this connection at once; try again soon", "id": id})).into(),
        },
        Ok(Ok(a)) => a,
        Ok(Err(_)) => Reply::error(500, json!({"error": "the worker stopped", "id": id})).into(),
        Err(_) => Reply::error(504, json!({"error": format!("no answer in {deadline_ms} ms (app.yaml limits.deadline-ms)"), "id": id})).into(),
    }
}

/// The app served in this process with no listener, for `gay-server
/// export`: GETs go to its isolates (asks and all) as requests from
/// 127.0.0.1, and come back with their whole bodies.
pub struct Local {
    rt: tokio::runtime::Runtime,
    pool: Pool,
    env: Arc<Env>,
    next: AtomicU64,
}

impl Local {
    pub fn start(app: App, db: Option<&Path>) -> Result<Local, String> {
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|e| e.to_string())?;
        let env = Arc::new(Env::open(&app.config.env, &app.config.secrets, None)?.opaque(&app.config.secret_opaque));
        let n = isolates(&app.config, &Options::default());
        let pool = Pool::start(app, n, rt.handle().clone(), false, db, env.clone(), Arc::new(Metrics::default()), Hub::new())?;
        Ok(Local { rt, pool, env, next: AtomicU64::new(0) })
    }

    /// The reply to `GET target`, its body whole (a streamed one, collected).
    pub fn get(&self, target: &str) -> Reply {
        let headers: Vec<(String, String)> = vec![("host".into(), "localhost".into()), ("user-agent".into(), "gay-server export".into())];
        if let Some(r) = self.pool.app.statics.serve("GET", target, &headers) {
            return r;
        }
        let n = self.next.fetch_add(1, Ordering::Relaxed);
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let config = &self.pool.app.config;
        let id = format!("export-{n:x}");
        let (env, handles) = (self.env.values(), self.env.secrets().scoped(&id).handles());
        let incoming = Incoming { method: "GET", target, headers: &headers, body: &[], ip: "127.0.0.1".into(), id, now, env: &env, secrets: &handles, upload: UploadRule::default(), config };
        let req = match build(&incoming) {
            Ok(b) => b.req,
            Err((status, e)) => return Reply::error(status, json!({"error": e})),
        };
        let deadline = Duration::from_millis(self.pool.ctx.config.deadline_ms);
        let rx = self.pool.dispatch(req, None, Instant::now() + deadline);
        let ctx = self.pool.ctx.clone();
        self.rt.block_on(async move {
            let a = match tokio::time::timeout(deadline, rx).await {
                Ok(Ok(a)) if a.reply.blob().is_some() && a.parts.is_none() => blob_reply(a, &ctx, &headers, false, None).await,
                Ok(Ok(a)) => a,
                Ok(Err(_)) => return Reply::error(500, json!({"error": "the worker stopped"})),
                Err(_) => return Reply::error(504, json!({"error": "no answer in time (app.yaml limits.deadline-ms)"})),
            };
            let mut reply = a.reply;
            if let Some(mut parts) = a.parts {
                while let Some(p) = parts.recv().await {
                    match p {
                        Ok(b) => reply.body.extend_from_slice(&b),
                        Err(e) => return Reply::error(500, json!({"error": format!("the streamed reply broke off: {e}")})),
                    }
                }
            }
            reply
        })
    }

    /// main.ys's `export-paths()`, from an isolate of its own.
    pub fn export_paths(&self) -> Result<Option<Vec<String>>, String> {
        Isolate::load(&self.pool.app)?.export_paths()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_whose_time_is_up_does_not_run() {
        let dir = gay_test_tmp::dir().join(format!("gay-server-late-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.ys"), "!ys-0\nroutes =::\n- [GET, /n, n]\ndefn n(req): ask(kv-add('n' 1) \\(json(_.value)))\n").unwrap();
        std::fs::write(dir.join("app.yaml"), "db: ':memory:'\n").unwrap();
        let local = Local::start(crate::wasm::read_app(&dir).unwrap(), None).unwrap();
        let req = || json!({"method": "GET", "path": "/n", "headers": {}, "query": {}, "id": "t"}).as_object().unwrap().clone();
        let late = local.pool.dispatch(req(), None, Instant::now());
        assert_eq!(local.rt.block_on(late).unwrap().reply.status, 504);
        drop(local.pool.dispatch(req(), None, Instant::now()));
        let r = local.get("/n");
        assert_eq!((r.status, r.body.as_slice()), (200, &b"1"[..]), "only this one ran");
        assert!(local.pool.workers.iter().all(|w| w.waiting.load(Ordering::Relaxed) == 0));
    }
}
