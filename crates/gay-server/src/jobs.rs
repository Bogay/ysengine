//! Background jobs on this server: the `job` ask done in the app's database,
//! and the runner that takes jobs from it and has the isolates run them.
//! What each step writes is gay-server-core's jobs module's.
//!
//! The runner is one task. It takes a job when one is due and fewer than
//! app.yaml limits.jobs-at-once run, and each job then has a task of its own
//! that waits for its function, says the job is alive, and writes how it
//! ended. A job's lease outlives a crash by a minute; whoever finds it run
//! out (this server or another one on the same file) counts a failed try.

use crate::config::{AppConfig, JobConfig};
use crate::metrics::Metrics;
use crate::storage::{Slot, Store};
use gay_server_core::jobs::{self, Ask, Taken, Verdict};
use serde_json::{json, Value};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{watch, Notify};

/// How long the runner sleeps at most: a job another process put in the
/// table (a second server, `gay-server jobs retry`) starts within this.
const POLL: Duration = Duration::from_secs(1);
/// How often it looks for lost jobs, and counts them for the metrics.
const LOOK: Duration = Duration::from_secs(10);
/// How often it deletes old ones.
const SWEEP: Duration = Duration::from_secs(600);

fn failed(msg: impl std::fmt::Display) -> Value {
    json!({"ok": false, "error": msg.to_string()})
}

fn random_id() -> Result<String, String> {
    let mut b = [0u8; 16];
    crate::asks::fill(&mut b)?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}

/// 0 to 1.
fn chance() -> f64 {
    let mut b = [0u8; 4];
    let _ = crate::asks::fill(&mut b);
    f64::from(u32::from_le_bytes(b)) / f64::from(u32::MAX)
}

/// One statement's rows.
fn rows(store: &Store, statement: Value) -> Result<Vec<Value>, String> {
    let mut a = store.perform(&json!({"sql": statement}), 0).unwrap_or_default();
    match (a["ok"].as_bool(), a["rows"].take()) {
        (Some(true), Value::Array(r)) => Ok(r),
        _ => Err(a["error"].as_str().unwrap_or("no answer").to_string()),
    }
}

/// How many rows one statement changed.
fn changes(store: &Store, statement: Value) -> Result<u64, String> {
    let a = store.perform(&json!({"sql": statement}), 0).unwrap_or_default();
    a["changes"].as_u64().ok_or_else(|| a["error"].as_str().unwrap_or("no answer").to_string())
}

/// An `Add`'s statement, and the id it would give the job.
fn add(ask: Ask, now: u64) -> Result<(Value, String), String> {
    let Ask::Add { name, args, key, in_ms } = ask else { return Err("in a sql-batch or a job-done, a job ask is job(..)".into()) };
    let id = random_id()?;
    Ok((jobs::add(&name, &args, key.as_deref(), in_ms, &id, now), id))
}

/// What `job(..)` answers, from its statement's row.
fn added(row: Option<&Value>, id: &str) -> Value {
    match row.and_then(|r| r["id"].as_str()) {
        Some(got) => json!({"ok": true, "id": got, "new": got == id}),
        None => failed("the job wasn't stored"),
    }
}

/// The `job` ask. `running`: the job whose function asks, for `job-progress`.
pub fn perform(body: &Value, store: &Store, config: &[(String, JobConfig)], running: Option<&Taken>, now: u64) -> Value {
    let work = || -> Result<Value, String> {
        Ok(match jobs::parse(body, config)? {
            ask @ Ask::Add { .. } => {
                let (st, id) = add(ask, now)?;
                added(rows(store, st)?.first(), &id)
            }
            Ask::Get(id) => match rows(store, jobs::get(&id))?.pop() {
                None => json!({"ok": false, "missing": true, "error": format!("no job {id:?}")}),
                Some(mut r) => {
                    if let Some(t) = r["result"].as_str() {
                        r["result"] = crate::load::load::<crate::load::Json>(t.as_bytes()).map(|j| j.0).unwrap_or(Value::Null);
                    }
                    r["ok"] = json!(true);
                    r
                }
            },
            Ask::Cancel(id) => json!({"ok": true, "cancelled": !rows(store, jobs::cancel(&id, config, now))?.is_empty()}),
            Ask::Progress { progress, note } => {
                let job = running.ok_or("job-progress is for a job's own function")?;
                match changes(store, jobs::progress(job, progress, note.as_deref(), now))? {
                    0 => return Err("the job was cancelled, or is another run's now".into()),
                    _ => json!({"ok": true}),
                }
            }
        })
    };
    work().unwrap_or_else(failed)
}

/// Statements, and beside each the id it would give a job, if it adds one.
type Statements = (Vec<Value>, Vec<Option<String>>);

/// A `sql-batch`'s statements with each `job(..)` among them turned into its
/// own, and the ids those would give their jobs.
fn statements(list: &[Value], config: &[(String, JobConfig)], now: u64) -> Result<Statements, (usize, String)> {
    let one = |s: &Value| match s.get("job") {
        None => Ok((s.clone(), None)),
        Some(body) => jobs::parse(body, config).and_then(|a| add(a, now)).map(|(st, id)| (st, Some(id))),
    };
    let done: Result<Vec<_>, _> = list.iter().enumerate().map(|(i, s)| one(s).map_err(|e| (i, e))).collect();
    Ok(done?.into_iter().unzip())
}

/// A `sql-batch` that puts jobs in the table too.
pub fn batch(body: &Value, store: &Store, config: &[(String, JobConfig)], now: u64) -> Value {
    let (list, ids) = match statements(body.as_array().map(Vec::as_slice).unwrap_or_default(), config, now) {
        Ok(x) => x,
        Err((at, e)) => return json!({"ok": false, "error": e, "at": at}),
    };
    let mut a = store.perform(&json!({"sql-batch": list}), now).unwrap_or_default();
    for (r, id) in a["results"].as_array_mut().into_iter().flatten().zip(&ids) {
        if let Some(id) = id {
            *r = added(r["rows"].get(0), id);
        }
    }
    a
}

/// Write how a run ended. None: the job was no longer that run's.
fn settle(store: &Store, config: &AppConfig, job: &Taken, mut verdict: Verdict, now: u64) -> Result<Option<jobs::Next>, String> {
    // A job no longer in app.yaml can't get here, except on a reload that
    // took it out while it ran.
    let gone = JobConfig::default();
    let c = jobs::config(&config.jobs, &job.name).unwrap_or(&gone);
    if let Verdict::Done { sql, .. } = &mut verdict {
        match statements(sql, &config.jobs, now) {
            Ok((list, _)) => *sql = list,
            Err((i, e)) => verdict = Verdict::Broke(format!("job-done's statement {}: {e}", i + 1)),
        }
    }
    let next = jobs::settle(job, verdict, c, now, chance());
    let a = store.perform(&json!({"sql-batch": next.statements}), now).unwrap_or_default();
    match (a["ok"].as_bool(), a["at"].as_u64()) {
        (Some(true), _) => Ok(Some(next)),
        (_, Some(0)) if a["error"].as_str().is_some_and(|e| e.contains("_jobs_guard")) => Ok(None),
        // One of the app's own statements, and so nothing went in: a failed try.
        (_, Some(i)) if i as usize + 1 < next.statements.len() => {
            let why = format!("job-done's statement {i}: {}", a["error"].as_str().unwrap_or("failed"));
            settle(store, config, job, Verdict::Broke(why), now)
        }
        _ => Err(a["error"].as_str().unwrap_or("no answer").to_string()),
    }
}

/// What a run gave back: how it ended, how many asks it made, what it logged.
pub struct Ran {
    pub verdict: Verdict,
    pub asks: usize,
    pub log: Vec<String>,
}

/// What the runner needs of the server.
pub trait Host: Send + Sync + 'static {
    /// The app now, with its database and what wakes the runner when a job
    /// was added. None while it doesn't load.
    fn app(&self) -> Option<Now>;
    /// Run the job's function (or its `done:` one) on an isolate. Dropping
    /// the future stops it at its next ask.
    fn run(&self, job: Arc<Taken>, run: &str, deadline: Duration) -> impl Future<Output = Ran> + Send;
    fn metrics(&self) -> &Arc<Metrics>;
    fn quiet(&self) -> bool;
}

pub struct Now {
    pub config: AppConfig,
    /// Jobs at once.
    pub places: usize,
    pub db: Arc<Slot>,
    pub added: Arc<Notify>,
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Do `f` on the database, off the runtime's threads.
async fn on_db<T: Send + 'static>(db: &Arc<Slot>, f: impl FnOnce(&Store) -> Result<T, String> + Send + 'static) -> Result<T, String> {
    let db = db.clone();
    tokio::task::spawn_blocking(move || f(db.get()?)).await.unwrap_or_else(|e| Err(e.to_string()))
}

/// Run jobs until `stopping`; then wait for the ones running, until
/// `give_up`, and put the rest back in the queue.
pub async fn runner<H: Host>(host: Arc<H>, mut stopping: watch::Receiver<bool>, give_up: watch::Receiver<bool>) {
    let worker = format!("{}-{}", std::process::id(), random_id().unwrap_or_default().get(..8).unwrap_or_default());
    let mut tasks = tokio::task::JoinSet::new();
    let (mut looked, mut swept): (Option<Instant>, Option<Instant>) = (None, None);
    let mut said: Option<String> = None;
    while !*stopping.borrow() {
        while tasks.try_join_next().is_some() {}
        let mut wait = POLL;
        let app = host.app().filter(|a| !a.config.jobs.is_empty());
        if let Some(app) = &app {
            let due = |last: Option<Instant>, every: Duration| last.is_none_or(|t| t.elapsed() >= every);
            let (look, sweep) = (due(looked, LOOK), due(swept, SWEEP));
            let r = turn(&host, app, &worker, tasks.len(), look, sweep).await;
            if look {
                looked = Some(Instant::now());
            }
            if sweep {
                swept = Some(Instant::now());
            }
            match r {
                Ok(Turn::Took(job)) => {
                    let (host, app, give_up) = (host.clone(), Now { config: app.config.clone(), db: app.db.clone(), added: app.added.clone(), places: 0 }, give_up.clone());
                    tasks.spawn(async move { one(host, app, job, give_up).await });
                    said = None;
                    continue;
                }
                Ok(Turn::Wait(d)) => {
                    wait = wait.min(d);
                    said = None;
                }
                // Once, not each second.
                Err(e) => {
                    if said.as_deref() != Some(&e) {
                        crate::log::server(&format!("jobs: {e}"));
                    }
                    said = Some(e);
                }
            }
        }
        let added = async {
            match &app {
                Some(a) => a.added.notified().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            _ = tokio::time::sleep(wait) => {}
            _ = added => {}
            // One ended: there is a place for the next.
            Some(_) = tasks.join_next(), if !tasks.is_empty() => {}
            _ = stopping.changed() => {}
        }
    }
    while tasks.join_next().await.is_some() {}
}

enum Turn {
    Took(Taken),
    Wait(Duration),
}

/// Look after the table, and take a job if one is due and there is a place.
async fn turn<H: Host>(host: &Arc<H>, app: &Now, worker: &str, running: usize, look: bool, sweep: bool) -> Result<Turn, String> {
    let now = now_ms();
    if look {
        let config = app.config.clone();
        let (lost, counts) = on_db(&app.db, move |s| {
            let mut ends = Vec::new();
            for job in rows(s, jobs::lost(now))?.iter().filter_map(Taken::from_row) {
                if let Some(next) = settle(s, &config, &job, Verdict::Broke("what ran it stopped, or lost touch for a minute".into()), now)? {
                    ends.push((job, next));
                }
            }
            Ok((ends, rows(s, jobs::counts())?))
        })
        .await?;
        for (job, next) in lost {
            host.metrics().ran_job(next.state, Duration::ZERO);
            crate::log::job(&job, next.state, next.error.as_deref(), 0.0, 0, Vec::new(), false);
        }
        host.metrics().jobs_now(&counts, now);
    }
    if sweep {
        on_db(&app.db, move |s| changes(s, jobs::sweep(now))).await?;
    }
    if running >= app.places {
        return Ok(Turn::Wait(POLL));
    }
    let (config, worker) = (app.config.jobs.clone(), worker.to_string());
    on_db(&app.db, move |s| {
        // Looking first costs no write, and most looks find nothing.
        match rows(s, jobs::next_due(&config))?.first().and_then(|r| r["at"].as_u64()) {
            None => Ok(Turn::Wait(POLL)),
            Some(at) if at > now => Ok(Turn::Wait(Duration::from_millis(at - now))),
            Some(_) => Ok(match rows(s, jobs::take(&config, &worker, now))?.first().and_then(Taken::from_row) {
                Some(job) => Turn::Took(job),
                // Another server on this file was faster.
                None => Turn::Wait(Duration::ZERO),
            }),
        }
    })
    .await
}

/// One run of a job, from the isolate to its end in the table.
async fn one<H: Host>(host: Arc<H>, app: Now, job: Taken, mut give_up: watch::Receiver<bool>) {
    let t0 = Instant::now();
    let job = Arc::new(job);
    let deadline_ms = jobs::config(&app.config.jobs, &job.name).map_or(JobConfig::default().deadline_ms, |c| c.deadline_ms);
    let deadline = Duration::from_millis(deadline_ms);
    let run = format!("{}-{}", job.id, job.attempt);
    let mut beat = tokio::time::interval_at(tokio::time::Instant::now() + Duration::from_millis(jobs::BEAT_MS), Duration::from_millis(jobs::BEAT_MS));
    let work = tokio::time::timeout(deadline, host.run(job.clone(), &run, deadline));
    let ran = {
        tokio::pin!(work);
        loop {
            tokio::select! {
                r = &mut work => break r.unwrap_or_else(|_| Ran { verdict: Verdict::Broke(format!("no end in {deadline_ms} ms (app.yaml jobs.{}.deadline-ms)", job.name)), asks: 0, log: Vec::new() }),
                _ = beat.tick() => {
                    let j = job.clone();
                    // A database that is busy for a moment is no reason to stop.
                    if on_db(&app.db, move |s| changes(s, jobs::beat(&j, now_ms()))).await == Ok(0) {
                        crate::log::job(&job, "stopped", Some("cancelled, or another run has it"), ms(t0), 0, Vec::new(), host.quiet());
                        return;
                    }
                }
                // (The answer borrows a lock, which can't be held on.)
                () = async { let _ = give_up.wait_for(|g| *g).await; } => {
                    let j = job.clone();
                    let _ = on_db(&app.db, move |s| changes(s, jobs::release(&j, now_ms()))).await;
                    crate::log::job(&job, "put back", None, ms(t0), 0, Vec::new(), host.quiet());
                    return;
                }
            }
        }
    };
    let (config, j, verdict) = (app.config, job.clone(), ran.verdict);
    let end = on_db(&app.db, move |s| settle(s, &config, &j, verdict, now_ms())).await;
    match end {
        Ok(Some(next)) => {
            host.metrics().ran_job(next.state, t0.elapsed());
            let quiet = host.quiet() && next.error.is_none();
            crate::log::job(&job, next.state, next.error.as_deref(), ms(t0), ran.asks, ran.log, quiet);
        }
        Ok(None) => crate::log::job(&job, "stopped", Some("cancelled, or another run has it"), ms(t0), ran.asks, ran.log, host.quiet()),
        // Its lease runs out, and the job is tried again.
        Err(e) => crate::log::job(&job, "lost", Some(&e), ms(t0), ran.asks, ran.log, false),
    }
    // It may have another part to run, or have added a job.
    app.added.notify_one();
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// `gay-server jobs <app> [retry ID | cancel ID]`: what it prints.
pub fn command(store: &Store, config: &AppConfig, args: &[String]) -> Result<String, String> {
    let now = now_ms();
    let ids = |st: Value| rows(store, st).map(|r| !r.is_empty());
    match args {
        [] => {
            let mut out = String::new();
            for r in rows(store, jobs::list(200))? {
                let s = |k: &str| r[k].as_str().unwrap_or("").to_string();
                let age = now.saturating_sub(r["created"].as_u64().unwrap_or(now)) / 1000;
                let error = if r["error"].is_string() { format!("  {}", s("error").replace('\n', " ")) } else { String::new() };
                out += &format!("{}  {:<9} {:<20} tries {}  added {} ago{error}\n", s("id"), s("state"), s("name"), r["tries"], took(age));
            }
            Ok(if out.is_empty() { "no jobs waiting, running or failed\n".into() } else { out })
        }
        // The table lets one job of a name and key wait or run.
        [what, id] if what == "retry" => match ids(jobs::retry(id, &config.jobs, now)).map_err(|e| if e.contains("UNIQUE") { format!("another job with {id}'s name and key waits or runs already") } else { e })? {
            true => Ok(format!("{id} runs again\n")),
            false => Err(format!("no failed or cancelled job {id}")),
        },
        [what, id] if what == "cancel" => match ids(jobs::cancel(id, &config.jobs, now))? {
            true => Ok(format!("{id} is cancelled\n")),
            false => Err(format!("no job {id} waits or runs")),
        },
        _ => Err("gay-server jobs <app> [retry ID | cancel ID] [--db FILE]".into()),
    }
}

/// Seconds, shortly.
fn took(s: u64) -> String {
    match s {
        0..=119 => format!("{s} s"),
        120..=7199 => format!("{} min", s / 60),
        7200..=172_799 => format!("{} h", s / 3600),
        _ => format!("{} days", s / 86_400),
    }
}
