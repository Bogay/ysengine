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

use crate::asks::{perform, perform_all, Ctx};
use crate::storage::Slot;
use crate::config::AppConfig;
use crate::isolate::{App, Isolate, Reply, Step};
use crate::request::{build, Incoming};
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming as Body;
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
use tokio::sync::oneshot;

/// How `gay-server dev` / `run` starts.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Watch the folder and reload on a change; errors in the reply body.
    pub dev: bool,
    pub port: Option<u16>,
    pub host: Option<String>,
    pub isolates: Option<usize>,
    /// Print one line per request.
    pub quiet: bool,
    /// The database file, instead of app.yaml `db`.
    pub db: Option<PathBuf>,
}

/// How long a client may take to send a request's headers (slowloris).
const HEADER_TIMEOUT: Duration = Duration::from_secs(10);

/// Reply headers hyper sets from the body itself: an app that set them
/// could send a length the body doesn't have and break the connection.
const FRAMING: &[&str] = &["content-length", "transfer-encoding", "connection", "keep-alive", "upgrade", "te", "trailer"];

/// A worker thread's stack: ysc recurses deeply (the engine gives it 32 MB).
const STACK: usize = 64 << 20;

enum Job {
    Request { req: Map<String, Json>, reply: oneshot::Sender<Reply> },
    Answer { id: u64, answer: Json },
    Stop,
}

struct Worker {
    tx: mpsc::Sender<Job>,
    /// Requests in flight.
    load: Arc<AtomicUsize>,
}

/// One generation of workers, all with the same app loaded.
pub struct Pool {
    workers: Vec<Worker>,
    pub app: Arc<App>,
}

impl Drop for Pool {
    fn drop(&mut self) {
        for w in &self.workers {
            let _ = w.tx.send(Job::Stop);
        }
    }
}

impl Pool {
    /// Start `n` workers and wait until each has loaded the app.
    pub fn start(app: App, n: usize, rt: tokio::runtime::Handle, dev: bool, db: Option<&Path>) -> Result<Pool, String> {
        let ctx = Arc::new(Ctx { db: Slot::for_app(&app.dir, &app.config.db, db)?, config: app.config.clone() });
        let app = Arc::new(app);
        let (ready_tx, ready_rx) = mpsc::channel();
        let mut workers = Vec::new();
        for i in 0..n.max(1) {
            let (tx, rx) = mpsc::channel();
            let load = Arc::new(AtomicUsize::new(0));
            let (app2, tx2, load2, rt2, ready, ctx2) = (app.clone(), tx.clone(), load.clone(), rt.clone(), ready_tx.clone(), ctx.clone());
            std::thread::Builder::new()
                .name(format!("isolate-{i}"))
                .stack_size(STACK)
                .spawn(move || worker(app2, ctx2, rx, tx2, load2, rt2, ready, dev))
                .map_err(|e| format!("starting a worker: {e}"))?;
            workers.push(Worker { tx, load });
        }
        drop(ready_tx);
        let pool = Pool { workers, app };
        for _ in 0..pool.workers.len() {
            match ready_rx.recv() {
                Ok(Ok(())) => {}
                Ok(Err(e)) => return Err(e),
                Err(_) => return Err("a worker stopped while loading".into()),
            }
        }
        Ok(pool)
    }

    /// Hand a request to the least busy worker.
    fn dispatch(&self, req: Map<String, Json>) -> oneshot::Receiver<Reply> {
        let (tx, rx) = oneshot::channel();
        let w = self.workers.iter().min_by_key(|w| w.load.load(Ordering::Relaxed)).expect("a pool has workers");
        w.load.fetch_add(1, Ordering::Relaxed);
        if let Err(mpsc::SendError(Job::Request { reply, .. })) = w.tx.send(Job::Request { req, reply: tx }) {
            w.load.fetch_sub(1, Ordering::Relaxed);
            let _ = reply.send(Reply::error(503, json!({"error": "the server is restarting"})));
        }
        rx
    }
}

/// A request waiting for an ask's answer.
struct Pending {
    k: ysc::value::Value,
    reply: oneshot::Sender<Reply>,
    asks: usize,
    deadline: Instant,
    id: String,
}

#[allow(clippy::too_many_arguments)]
fn worker(
    app: Arc<App>,
    ctx: Arc<Ctx>,
    rx: mpsc::Receiver<Job>,
    tx: mpsc::Sender<Job>,
    load: Arc<AtomicUsize>,
    rt: tokio::runtime::Handle,
    ready: mpsc::Sender<Result<(), String>>,
    dev: bool,
) {
    let mut iso = match catch_unwind(|| Isolate::load(&app)).unwrap_or_else(|_| Err("loading the app panicked".into())) {
        Ok(i) => i,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let _ = ready.send(Ok(()));
    drop(ready);
    let config = &ctx.config;
    let mut pending: HashMap<u64, Pending> = HashMap::new();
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
        let (step, reply, asks, deadline, id) = match job {
            Job::Stop => {
                stopping = true;
                continue;
            }
            Job::Request { req, reply } => {
                let id = req.get("id").and_then(Json::as_str).unwrap_or("").to_string();
                let deadline = Instant::now() + Duration::from_millis(config.deadline_ms);
                (catch_unwind(AssertUnwindSafe(|| iso.begin(req))), reply, 0, deadline, id)
            }
            Job::Answer { id, answer } => {
                let Some(p) = pending.remove(&id) else { continue };
                if p.reply.is_closed() {
                    done(&load);
                    continue;
                }
                (catch_unwind(AssertUnwindSafe(|| iso.resume(p.k, &answer))), p.reply, p.asks, p.deadline, p.id)
            }
        };
        for line in iso.take_log() {
            eprintln!("[{}] {line}", app.main_name);
        }
        match step {
            Ok(Ok(Step::Reply(r))) => {
                let _ = reply.send(r);
                done(&load);
            }
            Ok(Ok(Step::Ask { effect, all, k })) => {
                if asks >= config.asks {
                    let _ = reply.send(fail(dev, &id, &format!("more than {} asks in one request (app.yaml limits.asks)", config.asks)));
                    done(&load);
                    continue;
                }
                let n = next;
                next += 1;
                pending.insert(n, Pending { k, reply, asks: asks + 1, deadline, id });
                let (tx, ctx) = (tx.clone(), ctx.clone());
                rt.spawn(async move {
                    let answer = if all { perform_all(effect, ctx, deadline).await } else { perform(effect, ctx, deadline).await };
                    let _ = tx.send(Job::Answer { id: n, answer });
                });
            }
            Ok(Err(e)) => {
                eprintln!("[{}] request {id}: {e}", app.main_name);
                let _ = reply.send(fail(dev, &id, &e));
                done(&load);
            }
            Err(_) => {
                // A panic inside ysc: its runtime may be in any state, so
                // the requests waiting on it fail and a fresh one loads.
                eprintln!("[{}] request {id}: the runtime panicked; reloading this isolate", app.main_name);
                let _ = reply.send(fail(dev, &id, "the runtime panicked"));
                done(&load);
                for (_, p) in pending.drain() {
                    let _ = p.reply.send(fail(dev, &p.id, "the runtime panicked"));
                    done(&load);
                }
                match catch_unwind(|| Isolate::load(&app)) {
                    Ok(Ok(i)) => iso = i,
                    _ => {
                        eprintln!("[{}] reloading the isolate failed; this worker stops", app.main_name);
                        return;
                    }
                }
            }
        }
    }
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
    env: RwLock<Map<String, Json>>,
    opts: Options,
    next_id: AtomicU64,
    started: u64,
}

/// A running server; dropping it stops it.
pub struct Running {
    pub addr: SocketAddr,
    rt: Option<tokio::runtime::Runtime>,
}

impl Running {
    /// Serve until Ctrl-C (or SIGTERM).
    pub fn wait(mut self) {
        let rt = self.rt.take().expect("running");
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
        rt.shutdown_timeout(Duration::from_secs(1));
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(rt) = self.rt.take() {
            rt.shutdown_background();
        }
    }
}

fn env_of(names: &[String]) -> Map<String, Json> {
    names.iter().map(|n| (n.clone(), std::env::var(n).map(Json::String).unwrap_or(Json::Null))).collect()
}

fn isolates(config: &AppConfig, opts: &Options) -> usize {
    let n = opts.isolates.unwrap_or(config.isolates);
    if n > 0 { n } else { std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) }
}

/// Load the app in `dir` and serve it.
pub fn start(dir: &Path, opts: Options) -> Result<Running, String> {
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(|e| e.to_string())?;
    let (pool, broken, config) = match App::read(dir) {
        Ok(app) => {
            let config = app.config.clone();
            let n = isolates(&config, &opts);
            match Pool::start(app, n, rt.handle().clone(), opts.dev, opts.db.as_deref()) {
                Ok(p) => (Some(Arc::new(p)), None, config),
                Err(e) if opts.dev => (None, Some(e), config),
                Err(e) => return Err(e),
            }
        }
        Err(e) if opts.dev => (None, Some(e), AppConfig::default()),
        Err(e) => return Err(e),
    };
    if let Some(e) = &broken {
        eprintln!("[gay-server] the app doesn't load yet (fix it and save):\n{e}");
    }
    let host = opts.host.clone().unwrap_or(config.host.clone());
    let port = opts.port.unwrap_or(config.port);
    let listener = rt
        .block_on(tokio::net::TcpListener::bind((host.as_str(), port)))
        .map_err(|e| format!("listening on {host}:{port}: {e}"))?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let state = Arc::new(State {
        pool: RwLock::new(pool),
        broken: RwLock::new(broken),
        env: RwLock::new(env_of(&config.env)),
        config: RwLock::new(config),
        opts: opts.clone(),
        next_id: AtomicU64::new(0),
        started: SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0),
    });
    let st = state.clone();
    rt.spawn(async move {
        loop {
            let (stream, peer) = match listener.accept().await {
                Ok(c) => c,
                Err(e) => {
                    // Out of file descriptors, say: wait rather than spin.
                    eprintln!("[gay-server] accept: {e}");
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            };
            let st = st.clone();
            tokio::spawn(async move {
                let svc = service_fn(move |req| handle(req, st.clone(), peer));
                let mut b = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new());
                b.http1().timer(TokioTimer::new()).header_read_timeout(HEADER_TIMEOUT);
                b.http2().timer(TokioTimer::new()).keep_alive_interval(Duration::from_secs(30));
                let _ = b.serve_connection(TokioIo::new(stream), svc).await;
            });
        }
    });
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
                    eprintln!("[gay-server] SIGHUP: reloading");
                    reload(&st, &dir, handle.clone()).await;
                }
            });
        }
    }
    Ok(Running { addr, rt: Some(rt) })
}

/// Load the app again into a new generation of workers; on an error keep
/// the old one.
async fn reload(st: &Arc<State>, dir: &Path, rt: tokio::runtime::Handle) {
    let (dir2, opts, dev) = (dir.to_path_buf(), st.opts.clone(), st.opts.dev);
    let started = Instant::now();
    let r = tokio::task::spawn_blocking(move || {
        let app = App::read(&dir2)?;
        let config = app.config.clone();
        let n = isolates(&config, &opts);
        Pool::start(app, n, rt, dev, opts.db.as_deref()).map(|p| (p, config))
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    match r {
        Ok((pool, config)) => {
            *st.env.write().unwrap() = env_of(&config.env);
            *st.config.write().unwrap() = config;
            *st.pool.write().unwrap() = Some(Arc::new(pool));
            *st.broken.write().unwrap() = None;
            eprintln!("[gay-server] reloaded in {} ms", started.elapsed().as_millis());
        }
        Err(e) => {
            eprintln!("[gay-server] reload failed, still serving the last version:\n{e}");
            if st.pool.read().unwrap().is_none() {
                *st.broken.write().unwrap() = Some(e);
            }
        }
    }
}

/// Every file of the app folder (not test/, dist/, hidden ones or databases),
/// with size and time.
fn fingerprint(dir: &Path) -> Vec<(PathBuf, u64, SystemTime)> {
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
    let mut last = fingerprint(&dir);
    loop {
        tokio::time::sleep(Duration::from_millis(300)).await;
        if fingerprint(&dir) != last {
            // Let an editor finish writing.
            tokio::time::sleep(Duration::from_millis(50)).await;
            last = fingerprint(&dir);
            reload(&st, &dir, rt.clone()).await;
        }
    }
}

fn respond(r: Reply, head: bool) -> Response<Full<Bytes>> {
    let mut b = Response::builder().status(r.status);
    for (k, v) in r.headers.iter().filter(|(k, _)| !FRAMING.contains(&k.as_str())) {
        b = b.header(k.as_str(), v.as_str());
    }
    let body = if head {
        // What a GET would send, without the bytes.
        b = b.header("content-length", r.body.len());
        Bytes::new()
    } else {
        Bytes::from(r.body)
    };
    b.body(Full::new(body)).unwrap_or_else(|e| {
        let r = Reply::error(500, json!({"error": format!("the reply can't be sent: {e}")}));
        Response::builder().status(500).header("content-type", "application/json").body(Full::new(Bytes::from(r.body))).expect("plain reply")
    })
}

async fn handle(req: Request<Body>, st: Arc<State>, peer: SocketAddr) -> Result<Response<Full<Bytes>>, std::convert::Infallible> {
    let t0 = Instant::now();
    let method = req.method().as_str().to_string();
    let target = req.uri().path_and_query().map(|p| p.as_str().to_string()).unwrap_or_else(|| "/".into());
    let reply = answer(req, &st, peer).await;
    if !st.opts.quiet {
        eprintln!("{method} {target} {} {:.1} ms", reply.status, t0.elapsed().as_secs_f64() * 1000.0);
    }
    Ok(respond(reply, method == "HEAD"))
}

async fn answer(req: Request<Body>, st: &Arc<State>, peer: SocketAddr) -> Reply {
    let (body_kb, deadline_ms, trust_proxy) = {
        let c = st.config.read().unwrap();
        (c.body_kb, c.deadline_ms, c.trust_proxy)
    };
    let pool = st.pool.read().unwrap().clone();
    let Some(pool) = pool else {
        let why = st.broken.read().unwrap().clone().unwrap_or_default();
        return Reply::error(500, json!({"error": "the app doesn't load", "why": why}));
    };
    let (parts, body) = req.into_parts();
    let headers: Vec<(String, String)> = parts
        .headers
        .iter()
        .map(|(k, v)| (k.as_str().to_ascii_lowercase(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
        .collect();
    // The deadline covers reading the body too, so a slow sender can't hold
    // a connection open for ever.
    let deadline = Instant::now() + Duration::from_millis(deadline_ms);
    let body = match tokio::time::timeout_at(deadline.into(), Limited::new(body, body_kb << 10).collect()).await {
        Ok(Ok(b)) => b.to_bytes(),
        Ok(Err(e)) if e.downcast_ref::<http_body_util::LengthLimitError>().is_some() => {
            return Reply::error(413, json!({"error": format!("the body is more than {body_kb} KB")}));
        }
        Ok(Err(e)) => return Reply::error(400, json!({"error": format!("reading the body: {e}")})),
        Err(_) => return Reply::error(408, json!({"error": format!("the body didn't arrive in {deadline_ms} ms (app.yaml limits.deadline-ms)")})),
    };
    // The last address is the one the proxy added; the ones before it are
    // whatever the client sent.
    let ip = match headers.iter().rfind(|(k, _)| k == "x-forwarded-for") {
        Some((_, v)) if trust_proxy => v.rsplit(',').next().unwrap_or("").trim().to_string(),
        _ => peer.ip().to_string(),
    };
    let n = st.next_id.fetch_add(1, Ordering::Relaxed);
    let id = format!("{:x}-{n:x}", st.started);
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let target = parts.uri.path_and_query().map(|p| p.as_str()).unwrap_or("/");
    let env = st.env.read().unwrap().clone();
    let incoming = Incoming { method: parts.method.as_str(), target, headers: &headers, body: &body, ip, id: id.clone(), now, env: &env };
    let req = match build(&incoming) {
        Ok(r) => r,
        Err(e) => return Reply::error(400, json!({"error": e})),
    };
    let rx = pool.dispatch(req);
    drop(pool);
    match tokio::time::timeout_at(deadline.into(), rx).await {
        Ok(Ok(r)) => r,
        Ok(Err(_)) => Reply::error(500, json!({"error": "the worker stopped", "id": id})),
        Err(_) => Reply::error(504, json!({"error": format!("no answer in {deadline_ms} ms (app.yaml limits.deadline-ms)"), "id": id})),
    }
}
