//! Background jobs (app.yaml `jobs:`): the `job` ask, checked, and what each
//! step of a job's life writes to its table, as SQL statements.
//!
//! There is no I/O here: a function gives back the statements of one
//! transaction (`{"query" "args"}` each, as the `sql-batch` ask takes them)
//! and the host runs them. They are the same for any SQLite database, and
//! none of them reads first and writes later: a statement that ends a run
//! starts with [`guard`], which fails the whole transaction when the run is
//! no longer the current one.
//!
//! A job's `state` is `waiting`, `running`, `finishing` (its work is over
//! and its `done:` function has yet to say yes), then `done`, `failed` or
//! `cancelled`. Taking a job raises `attempt`, which never goes down: a run
//! that lost its job (its lease ran out, or the job was cancelled) holds an
//! old number and can write nothing. `tries` counts failures, apart from it.

use crate::config::JobConfig;
use serde_json::{json, Value};

/// How long a run holds its job without saying it is alive, and how often it
/// says so.
pub const LEASE_MS: u64 = 60_000;
pub const BEAT_MS: u64 = 20_000;
/// The longest wait between two tries.
pub const MAX_WAIT_MS: u64 = 3_600_000;
/// A job's arguments, and its result, as JSON text.
pub const MAX_JSON: usize = 64 << 10;
/// How long a finished job stays in the table, and one that failed or was cancelled.
pub const KEEP_DONE_MS: u64 = 7 * 86_400_000;
pub const KEEP_FAILED_MS: u64 = 30 * 86_400_000;

/// The tables. `queue`, `files` and `traceparent` are for what comes later
/// (worker machines, traces) and aren't read yet.
pub const TABLES: &str = "CREATE TABLE IF NOT EXISTS _jobs (n INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, name TEXT NOT NULL, queue TEXT NOT NULL DEFAULT 'main', key TEXT, args TEXT NOT NULL, \
state TEXT NOT NULL, attempt INTEGER NOT NULL DEFAULT 0, tries INTEGER NOT NULL DEFAULT 0, done_tries INTEGER NOT NULL DEFAULT 0, run_at INTEGER NOT NULL, lease_until INTEGER, worker TEXT, \
outcome TEXT, result TEXT, error TEXT, progress REAL, note TEXT, files TEXT, traceparent TEXT, created INTEGER NOT NULL, updated INTEGER NOT NULL);
CREATE UNIQUE INDEX IF NOT EXISTS _jobs_key ON _jobs (name, key) WHERE key IS NOT NULL AND state IN ('waiting', 'running', 'finishing');
CREATE INDEX IF NOT EXISTS _jobs_due ON _jobs (run_at, n) WHERE state IN ('waiting', 'finishing') AND lease_until IS NULL;
CREATE INDEX IF NOT EXISTS _jobs_lease ON _jobs (lease_until) WHERE lease_until IS NOT NULL;
CREATE INDEX IF NOT EXISTS _jobs_state ON _jobs (state, updated);
CREATE TABLE IF NOT EXISTS _jobs_guard (held INTEGER NOT NULL);";

/// A `job` ask, checked ([`parse`]).
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Add { name: String, args: String, key: Option<String>, in_ms: u64 },
    Get(String),
    Cancel(String),
    /// How far the job that asks has come.
    Progress { progress: f64, note: Option<String> },
}

fn statement(query: &str, args: Value) -> Value {
    json!({"query": query, "args": args})
}

/// The body of `{"job" body}`. `jobs`: app.yaml's, by name.
pub fn parse(body: &Value, jobs: &[(String, JobConfig)]) -> Result<Ask, String> {
    let wants = || format!("job wants {{\"add\" name}}, {{\"get\" id}}, {{\"cancel\" id}} or {{\"progress\" n}}, not {body}");
    let m = body.as_object().ok_or_else(wants)?;
    let text = |v: &Value, what: &str| v.as_str().filter(|s| !s.is_empty()).map(str::to_string).ok_or(format!("job {what} wants text, not {v}"));
    if let Some(v) = m.get("add") {
        let name = text(v, "add")?;
        if config(jobs, &name).is_none() {
            return Err(format!("app.yaml jobs has no {name}"));
        }
        let args = m.get("args").unwrap_or(&Value::Null).to_string();
        if args.len() > MAX_JSON {
            return Err(format!("the args of job {name} are {} bytes, more than {MAX_JSON}: keep the data in a blob or a table and pass its key", args.len()));
        }
        let key = m.get("key").filter(|k| !k.is_null()).map(|k| if k.is_number() { Ok(k.to_string()) } else { text(k, "key") }).transpose()?;
        let in_ms = match m.get("in-ms") {
            None | Some(Value::Null) => 0,
            // A year at most.
            Some(n) => n.as_f64().filter(|n| (0.0..=31_536_000_000.0).contains(n)).ok_or(format!("job in-ms wants milliseconds, up to a year, not {n}"))? as u64,
        };
        return Ok(Ask::Add { name, args, key, in_ms });
    }
    if let Some(v) = m.get("get") {
        return text(v, "get").map(Ask::Get);
    }
    if let Some(v) = m.get("cancel") {
        return text(v, "cancel").map(Ask::Cancel);
    }
    if let Some(v) = m.get("progress") {
        let progress = v.as_f64().ok_or(format!("job-progress wants a number from 0 to 1, not {v}"))?.clamp(0.0, 1.0);
        let note = m.get("note").and_then(Value::as_str).map(|t| t.chars().take(200).collect());
        return Ok(Ask::Progress { progress, note });
    }
    Err(wants())
}

/// A checked ask as one statement for the database, and what its answer
/// becomes. `running`: the job whose function asks, for `job-progress`;
/// `id`: a new random one.
pub fn plan(ask: Ask, jobs: &[(String, JobConfig)], running: Option<&Taken>, id: &mut dyn FnMut() -> Result<String, String>, now: u64) -> Result<(Value, Then), String> {
    Ok(match ask {
        Ask::Add { name, args, key, in_ms } => {
            let id = id()?;
            (add(&name, &args, key.as_deref(), in_ms, &id, now), Then::Added { id, in_ms })
        }
        Ask::Get(id) => (get(&id), Then::Got(id)),
        Ask::Cancel(id) => (cancel(&id, jobs, now), Then::Cancelled),
        Ask::Progress { progress: p, note } => {
            let job = running.ok_or("job-progress is for a job's own function")?;
            (progress(job, p, note.as_deref(), now), Then::Progressed)
        }
    })
}

/// What a [`plan`]ned statement's answer (a `sql` ask's) becomes.
#[derive(Debug, Clone, PartialEq)]
pub enum Then {
    /// `job(..)`, with the id it would give the job, due in so many ms.
    Added { id: String, in_ms: u64 },
    Got(String),
    Cancelled,
    Progressed,
}

impl Then {
    pub fn answer(&self, sql: &Value) -> Value {
        if sql.get("ok") != Some(&Value::Bool(true)) {
            return failed(sql.get("error").and_then(Value::as_str).unwrap_or("no answer"));
        }
        let row = sql.get("rows").and_then(|r| r.get(0));
        match self {
            Then::Added { id, .. } => match row.and_then(|r| r.get("id")).and_then(Value::as_str) {
                Some(got) => json!({"ok": true, "id": got, "new": got == id}),
                None => failed("the job wasn't stored"),
            },
            Then::Got(id) => match row.and_then(Value::as_object) {
                None => json!({"ok": false, "missing": true, "error": format!("no job {id:?}")}),
                Some(r) => {
                    let mut r = r.clone();
                    if let Some(t) = r.get("result").and_then(Value::as_str) {
                        let result = data(t);
                        r.insert("result".into(), result);
                    }
                    r.insert("ok".into(), json!(true));
                    Value::Object(r)
                }
            },
            Then::Cancelled => json!({"ok": true, "cancelled": row.is_some()}),
            Then::Progressed if sql.get("changes").and_then(Value::as_u64) == Some(0) => failed("the job was cancelled, or is another run's now"),
            Then::Progressed => json!({"ok": true}),
        }
    }
}

/// Statements, and beside each what its result becomes, if it is a job's.
pub type Batch = (Vec<Value>, Vec<Option<Then>>);

/// A `sql-batch`'s statements with each `job(..)` among them turned into its
/// own, and beside each what its result becomes, if it was one. The error
/// has the place of the statement it is about.
pub fn batch(list: &[Value], jobs: &[(String, JobConfig)], id: &mut dyn FnMut() -> Result<String, String>, now: u64) -> Result<Batch, (usize, String)> {
    let mut one = |s: &Value| match s.get("job") {
        None => Ok((s.clone(), None)),
        Some(body) => match parse(body, jobs)? {
            ask @ Ask::Add { .. } => plan(ask, jobs, None, id, now).map(|(st, then)| (st, Some(then))),
            _ => Err("in a sql-batch or a job-done, a job ask is job(..)".to_string()),
        },
    };
    let done: Result<Vec<_>, _> = list.iter().enumerate().map(|(i, s)| one(s).map_err(|e| (i, e))).collect();
    Ok(done?.into_iter().unzip())
}

/// The answer to a [`batch`], with what each `job(..)` in it answers.
pub fn batch_answer(mut a: Value, then: &[Option<Then>]) -> Value {
    for (r, t) in a.get_mut("results").and_then(Value::as_array_mut).into_iter().flatten().zip(then) {
        if let Some(t) = t {
            *r = t.answer(r);
        }
    }
    a
}

fn failed(msg: &str) -> Value {
    json!({"ok": false, "error": msg})
}

/// JSON text from the table.
fn data(t: &str) -> Value {
    crate::load::load::<crate::load::Json>(t.as_bytes()).map(|j| j.0).unwrap_or(Value::Null)
}

/// Is there a `job` ask in this effect, or in this `sql-batch`?
pub fn adds(effect: &Value) -> bool {
    effect.get("job").is_some() || effect.get("sql-batch").and_then(Value::as_array).is_some_and(|l| l.iter().any(|s| s.get("job").is_some()))
}

pub fn config<'a>(jobs: &'a [(String, JobConfig)], name: &str) -> Option<&'a JobConfig> {
    jobs.iter().find(|(n, _)| n == name).map(|(_, c)| c)
}

/// The jobs' names, as JSON text for `json_each`: all of them, or with
/// `done` the ones with a `done:` function.
fn names(jobs: &[(String, JobConfig)], done: bool) -> String {
    json!(jobs.iter().filter(|(_, c)| !done || c.done.is_some()).map(|(n, _)| n).collect::<Vec<_>>()).to_string()
}

/// Put a job in the table under `id` (random, the host's). It answers the
/// row `{"id"}`: another job's when one with the same name and key isn't over.
pub fn add(name: &str, args: &str, key: Option<&str>, in_ms: u64, id: &str, now: u64) -> Value {
    statement(
        "INSERT INTO _jobs (id, name, key, args, state, run_at, created, updated) VALUES (?1, ?2, ?3, ?4, 'waiting', ?5, ?6, ?6) \
         ON CONFLICT (name, key) WHERE key IS NOT NULL AND state IN ('waiting', 'running', 'finishing') DO UPDATE SET key = excluded.key RETURNING id",
        json!([id, name, key, args, now + in_ms, now]),
    )
}

/// One job, for `job-get`. Its result shows only once the job is done: until
/// then no `done:` function has checked it.
pub fn get(id: &str) -> Value {
    statement(
        "SELECT id, name, state, tries, progress, note, error, created, updated, CASE state WHEN 'done' THEN result END AS result FROM _jobs WHERE id = ?1",
        json!([id]),
    )
}

/// Call a job off, unless its work is over. Rows: `{"id"}` when it was.
pub fn cancel(id: &str, jobs: &[(String, JobConfig)], now: u64) -> Value {
    statement(
        "UPDATE _jobs SET state = CASE WHEN name IN (SELECT value FROM json_each(?2)) THEN 'finishing' ELSE 'cancelled' END, \
         outcome = 'cancelled', lease_until = NULL, run_at = ?3, done_tries = 0, updated = ?3 WHERE id = ?1 AND state IN ('waiting', 'running') RETURNING id",
        json!([id, names(jobs, true), now]),
    )
}

/// When the next job is due: a row `{"at"}` (nil: none waits).
pub fn next_due(jobs: &[(String, JobConfig)]) -> Value {
    statement(
        "SELECT min(run_at) AS at FROM _jobs WHERE state IN ('waiting', 'finishing') AND lease_until IS NULL AND name IN (SELECT value FROM json_each(?1))",
        json!([names(jobs, false)]),
    )
}

/// Take the job that has been due the longest. Rows: it ([`Taken::from_row`]), or none.
pub fn take(jobs: &[(String, JobConfig)], worker: &str, now: u64) -> Value {
    statement(
        "UPDATE _jobs SET state = CASE state WHEN 'waiting' THEN 'running' ELSE state END, attempt = attempt + 1, lease_until = ?2, worker = ?3, updated = ?1 \
         WHERE n = (SELECT n FROM _jobs WHERE state IN ('waiting', 'finishing') AND lease_until IS NULL AND run_at <= ?1 \
         AND name IN (SELECT value FROM json_each(?4)) ORDER BY run_at, n LIMIT 1) RETURNING *",
        json!([now, now + LEASE_MS, worker, names(jobs, false)]),
    )
}

/// The jobs whose lease ran out: whatever ran them is gone.
pub fn lost(now: u64) -> Value {
    statement("SELECT * FROM _jobs WHERE lease_until <= ?1 ORDER BY lease_until LIMIT 100", json!([now]))
}

/// Delete jobs that have been over for long, some at a time.
pub fn sweep(now: u64) -> Value {
    statement(
        "DELETE FROM _jobs WHERE n IN (SELECT n FROM _jobs WHERE (state = 'done' AND updated < ?1) OR (state IN ('failed', 'cancelled') AND updated < ?2) LIMIT 500)",
        json!([now.saturating_sub(KEEP_DONE_MS), now.saturating_sub(KEEP_FAILED_MS)]),
    )
}

/// How many jobs are in each state that isn't `done`, and the earliest
/// time one of them was due.
pub fn counts() -> Value {
    statement("SELECT state, count(*) AS n, min(run_at) AS due FROM _jobs WHERE state IN ('waiting', 'running', 'finishing', 'failed') GROUP BY state", json!([]))
}

/// The newest jobs that aren't done, for `gay-server jobs`.
pub fn list(limit: usize) -> Value {
    statement(
        "SELECT id, name, state, tries, error, created, updated, run_at FROM _jobs WHERE state IN ('waiting', 'running', 'finishing', 'failed') ORDER BY n DESC LIMIT ?1",
        json!([limit]),
    )
}

/// Run a failed or cancelled job again, with its tries back. One whose work
/// was fine and whose `done:` function kept failing only does that part.
pub fn retry(id: &str, jobs: &[(String, JobConfig)], now: u64) -> Value {
    statement(
        "UPDATE _jobs SET state = CASE WHEN outcome = 'ok' AND name IN (SELECT value FROM json_each(?2)) THEN 'finishing' ELSE 'waiting' END, \
         outcome = CASE outcome WHEN 'ok' THEN 'ok' END, error = NULL, tries = 0, done_tries = 0, lease_until = NULL, run_at = ?3, updated = ?3 \
         WHERE id = ?1 AND state IN ('failed', 'cancelled') RETURNING id",
        json!([id, names(jobs, true), now]),
    )
}

/// A job as [`take`] and [`lost`] give it.
#[derive(Debug, Clone, PartialEq)]
pub struct Taken {
    pub id: String,
    pub name: String,
    pub attempt: i64,
    /// Its work is over: what runs is its `done:` function.
    pub finishing: bool,
    pub tries: u64,
    pub done_tries: u64,
    /// `ok`, `failed` or `cancelled`, once its work is over.
    pub outcome: Option<String>,
    /// JSON text.
    pub args: String,
    pub result: Option<String>,
    pub error: Option<String>,
}

impl Taken {
    pub fn from_row(r: &Value) -> Option<Taken> {
        let text = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_string);
        let count = |k: &str| r.get(k).and_then(Value::as_u64).unwrap_or(0);
        Some(Taken {
            id: text("id")?,
            name: text("name")?,
            attempt: r.get("attempt").and_then(Value::as_i64)?,
            finishing: r.get("state").and_then(Value::as_str) == Some("finishing"),
            tries: count("tries"),
            done_tries: count("done_tries"),
            outcome: text("outcome"),
            args: text("args")?,
            result: text("result"),
            error: text("error"),
        })
    }

    fn state(&self) -> &'static str {
        if self.finishing { "finishing" } else { "running" }
    }

    /// The event its function gets, without `env` and `secrets`.
    pub fn event(&self, now: u64) -> Value {
        let mut e = json!({"id": self.id, "name": self.name, "args": data(&self.args), "now": now, "try": if self.finishing { self.done_tries } else { self.tries } + 1});
        if self.finishing {
            e["outcome"] = json!(self.outcome);
            e["result"] = self.result.as_deref().map(data).unwrap_or(Value::Null);
            e["error"] = json!(self.error);
        }
        e
    }
}

/// How a run of a job's function ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// `job-done`: the result, and statements that go in with it.
    Done { result: Value, sql: Vec<Value> },
    /// `job-fail`: no more tries.
    Fail(String),
    /// `job-retry`: try again later. From a `done:` function: the work's
    /// result is no good, so do the work again.
    Retry(String),
    /// It broke: an error, no answer in time, or whatever ran it is gone.
    Broke(String),
}

/// What a job's function gave back ([`crate::isolate::Reply::data`]).
pub fn verdict(reply: &Value) -> Verdict {
    let why = || match reply.get("error") {
        Some(Value::String(s)) => s.clone(),
        None | Some(Value::Null) => "no reason given".into(),
        Some(other) => other.to_string(),
    };
    match reply.get("job").and_then(Value::as_str) {
        Some("done") => {
            let result = reply.get("result").cloned().unwrap_or(Value::Null);
            let size = result.to_string().len();
            if size > MAX_JSON {
                return Verdict::Fail(format!("the result is {size} bytes, more than {MAX_JSON}: keep it in a blob or a table"));
            }
            let sql = match reply.get("sql") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(l)) => l.clone(),
                Some(other) => return Verdict::Broke(format!("job-done wants a list of statements, not {other}")),
            };
            Verdict::Done { result, sql }
        }
        Some("fail") => Verdict::Fail(why()),
        Some("retry") => Verdict::Retry(why()),
        _ => Verdict::Broke("a job's function ends with job-done(..), job-fail(..) or job-retry(..)".into()),
    }
}

/// The wait before the next try, after `failures` of them: `retry-ms`,
/// twice as long each time, and up to a fifth more by `chance` (0 to 1) so
/// jobs that failed together don't all come back together.
pub fn wait_ms(retry_ms: u64, failures: u64, chance: f64) -> u64 {
    let base = retry_ms.saturating_mul(1u64.checked_shl(failures.saturating_sub(1).min(40) as u32).unwrap_or(u64::MAX)).min(MAX_WAIT_MS);
    base + (base as f64 * 0.2 * chance.clamp(0.0, 1.0)) as u64
}

/// The first statement of each transaction that ends a run: it fails (and
/// the transaction with it) unless `job` is still that run's.
fn guard(job: &Taken) -> Value {
    statement(
        "INSERT INTO _jobs_guard (held) SELECT NULL WHERE NOT EXISTS (SELECT 1 FROM _jobs WHERE id = ?1 AND attempt = ?2 AND state = ?3 AND lease_until IS NOT NULL)",
        json!([job.id, job.attempt, job.state()]),
    )
}

/// Say the run is alive. No row changed: the job is no longer its.
pub fn beat(job: &Taken, now: u64) -> Value {
    statement(
        "UPDATE _jobs SET lease_until = ?4 WHERE id = ?1 AND attempt = ?2 AND state = ?3 AND lease_until IS NOT NULL",
        json!([job.id, job.attempt, job.state(), now + LEASE_MS]),
    )
}

pub fn progress(job: &Taken, progress: f64, note: Option<&str>, now: u64) -> Value {
    statement(
        "UPDATE _jobs SET progress = ?4, note = ?5, updated = ?6 WHERE id = ?1 AND attempt = ?2 AND state = ?3 AND lease_until IS NOT NULL",
        json!([job.id, job.attempt, job.state(), progress, note, now]),
    )
}

/// Give the job back as it was, for the next one to take: the server stops.
pub fn release(job: &Taken, now: u64) -> Value {
    statement(
        "UPDATE _jobs SET state = CASE state WHEN 'running' THEN 'waiting' ELSE state END, lease_until = NULL, run_at = ?4, updated = ?4 WHERE id = ?1 AND attempt = ?2 AND state = ?3 AND lease_until IS NOT NULL",
        json!([job.id, job.attempt, job.state(), now]),
    )
}

/// Where a run's end takes its job.
#[derive(Debug, Clone, PartialEq)]
pub struct Next {
    /// The job's state from here.
    pub state: &'static str,
    /// When it runs again, for `waiting` and `finishing`.
    pub run_at: u64,
    pub error: Option<String>,
    /// The transaction. When its first statement fails, the job was no
    /// longer this run's, and nothing changed.
    pub statements: Vec<Value>,
    /// How many of them are the app's own (after the first).
    pub own: usize,
    /// In how many ms each job that the app's own add is due.
    pub added: Vec<u64>,
}

/// What became of a [`Next`]'s transaction.
#[derive(Debug, Clone, PartialEq)]
pub enum Wrote {
    Yes,
    /// The job was no longer this run's.
    Lost,
    /// One of the app's own statements failed, and so nothing went in:
    /// settle the job with this verdict instead.
    Again(Verdict),
    /// The database can't be written: the job's lease runs out, and it is tried again.
    No(String),
}

/// Read the `sql-batch` answer `a` to a transaction with `own` statements of
/// the app's. Not every database says which statement failed (`"at"`): D1
/// never does, and SQLite not when the end of the transaction fails, as with
/// a foreign key that is checked there.
pub fn wrote(a: &Value, own: usize) -> Wrote {
    if a.get("ok") == Some(&Value::Bool(true)) {
        return Wrote::Yes;
    }
    let why = a.get("error").and_then(Value::as_str).unwrap_or("no answer");
    match a.get("at").and_then(Value::as_u64) {
        None | Some(0) if why.contains("_jobs_guard") => Wrote::Lost,
        Some(i) if i > 0 && i <= own as u64 => Wrote::Again(Verdict::Broke(format!("job-done's statement {i}: {why}"))),
        None if own > 0 => Wrote::Again(Verdict::Broke(format!("job-done's statements: {why}"))),
        _ => Wrote::No(why.to_string()),
    }
}

/// [`settle`] for the job as app.yaml has it, with each `job(..)` among
/// `job-done`'s statements made its own.
pub fn end(job: &Taken, mut verdict: Verdict, jobs: &[(String, JobConfig)], id: &mut dyn FnMut() -> Result<String, String>, now: u64, chance: f64) -> Next {
    // A job no longer in app.yaml can't get here, except on a reload that
    // took it out while it ran.
    let gone = JobConfig::default();
    let mut added = Vec::new();
    if let Verdict::Done { sql, .. } = &mut verdict {
        // D1 would run a second statement; SQLite refuses it.
        let many = crate::sql::more_than_one(&json!({"sql-batch": sql})).map(|a| (a["at"].as_u64().unwrap_or(0) as usize, a["error"].as_str().unwrap_or("").to_string()));
        match many.map_or_else(|| batch(sql, jobs, id, now), Err) {
            Ok((list, then)) => {
                *sql = list;
                added = then.iter().flatten().filter_map(|t| if let Then::Added { in_ms, .. } = t { Some(*in_ms) } else { None }).collect();
            }
            Err((i, e)) => verdict = Verdict::Broke(format!("job-done's statement {}: {e}", i + 1)),
        }
    }
    Next { added, ..settle(job, verdict, config(jobs, &job.name).unwrap_or(&gone), now, chance) }
}

/// What `verdict` on `job` writes. `chance`: 0 to 1, random ([`wait_ms`]).
pub fn settle(job: &Taken, verdict: Verdict, config: &JobConfig, now: u64, chance: f64) -> Next {
    let (mut tries, mut done_tries) = (job.tries, 0);
    let mut outcome = job.outcome.clone();
    let mut result = job.result.clone();
    let mut run_at = now;
    let mut statements = vec![guard(job)];
    let mut error = job.error.clone();
    // The work is over: on to the `done:` function, or to the end.
    let over = |last: &'static str| if config.done.is_some() { "finishing" } else { last };
    let worked = job.outcome.as_deref() == Some("ok");
    let state = match (job.finishing, verdict) {
        (false, Verdict::Done { result: r, sql }) => {
            (outcome, result, error) = (Some("ok".into()), Some(r.to_string()), None);
            statements.extend(sql);
            over("done")
        }
        (false, Verdict::Fail(why)) => {
            tries += 1;
            (outcome, error) = (Some("failed".into()), Some(why));
            over("failed")
        }
        (false, Verdict::Retry(why) | Verdict::Broke(why)) => {
            tries += 1;
            error = Some(why);
            if tries >= config.tries {
                outcome = Some("failed".into());
                over("failed")
            } else {
                run_at = now + wait_ms(config.retry_ms, tries, chance);
                "waiting"
            }
        }
        (true, Verdict::Done { result: r, sql }) => {
            statements.extend(sql);
            if worked && !r.is_null() {
                result = Some(r.to_string());
            }
            match job.outcome.as_deref() {
                Some("ok") => {
                    error = None;
                    "done"
                }
                Some("cancelled") => "cancelled",
                _ => "failed",
            }
        }
        // It turned the result down: a rerun does the work again.
        (true, Verdict::Fail(why)) if worked => {
            (outcome, error) = (Some("failed".into()), Some(why));
            "failed"
        }
        (true, Verdict::Retry(why)) if worked => {
            tries += 1;
            (result, error) = (None, Some(why));
            if tries >= config.tries {
                outcome = Some("failed".into());
                "finishing"
            } else {
                outcome = None;
                run_at = now + wait_ms(config.retry_ms, tries, chance);
                "waiting"
            }
        }
        (true, Verdict::Fail(why) | Verdict::Retry(why) | Verdict::Broke(why)) => {
            done_tries = job.done_tries + 1;
            let fails = format!("{}: {why}", config.done.as_deref().unwrap_or("done"));
            if done_tries >= config.tries {
                error = Some(fails);
                if job.outcome.as_deref() == Some("cancelled") { "cancelled" } else { "failed" }
            } else {
                // The work's own error stays for the function's next try to see.
                if worked {
                    error = Some(fails);
                }
                run_at = now + wait_ms(config.retry_ms, done_tries, chance);
                "finishing"
            }
        }
    };
    let own = statements.len() - 1;
    // Statements of the app's go before the row's: a failing one stops both.
    statements.push(statement(
        "UPDATE _jobs SET state = ?2, tries = ?3, done_tries = ?4, outcome = ?5, result = ?6, error = ?7, run_at = ?8, lease_until = NULL, updated = ?9 WHERE id = ?1",
        json!([job.id, state, tries, done_tries, outcome, result, error, run_at, now]),
    ));
    Next { state, run_at, error, statements, own, added: Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(finishing: bool, outcome: Option<&str>, tries: u64, done_tries: u64) -> Taken {
        Taken { id: "a".into(), name: "work".into(), attempt: 3, finishing, tries, done_tries, outcome: outcome.map(Into::into), args: "{}".into(), result: None, error: None }
    }

    fn ends(job: Taken, v: Verdict, done: bool) -> (&'static str, u64) {
        let c = JobConfig { done: done.then(|| "check".into()), tries: 3, retry_ms: 100, ..JobConfig::default() };
        let n = settle(&job, v, &c, 1000, 0.0);
        (n.state, n.run_at)
    }

    #[test]
    fn a_run_ends_where_it_should() {
        let ok = || Verdict::Done { result: json!(1), sql: Vec::new() };
        let no = |f: fn(String) -> Verdict| f("no".into());
        for done in [false, true] {
            let over = |s| if done { "finishing" } else { s };
            assert_eq!(ends(job(false, None, 0, 0), ok(), done), (over("done"), 1000));
            assert_eq!(ends(job(false, None, 0, 0), no(Verdict::Fail), done), (over("failed"), 1000));
            assert_eq!(ends(job(false, None, 0, 0), no(Verdict::Broke), done), ("waiting", 1100));
            assert_eq!(ends(job(false, None, 1, 0), no(Verdict::Retry), done), ("waiting", 1200));
            assert_eq!(ends(job(false, None, 2, 0), no(Verdict::Broke), done), (over("failed"), 1000));
        }
        for (outcome, last) in [("ok", "done"), ("failed", "failed"), ("cancelled", "cancelled")] {
            let j = |t, d| job(true, Some(outcome), t, d);
            assert_eq!(ends(j(0, 0), ok(), true), (last, 1000));
            // Its own errors have their own count, whatever the work's was.
            assert_eq!(ends(j(2, 0), no(Verdict::Broke), true), ("finishing", 1100));
            assert_eq!(ends(j(0, 2), no(Verdict::Broke), true).0, if outcome == "ok" { "failed" } else { last });
        }
        // It sends the work back, until the work has no tries left.
        assert_eq!(ends(job(true, Some("ok"), 0, 0), no(Verdict::Retry), true), ("waiting", 1100));
        assert_eq!(ends(job(true, Some("ok"), 2, 0), no(Verdict::Retry), true), ("finishing", 1000));
        assert_eq!(ends(job(true, Some("ok"), 0, 0), no(Verdict::Fail), true), ("failed", 1000));
    }

    #[test]
    fn what_a_transaction_came_to() {
        let no = |at: Value, e: &str, own| wrote(&json!({"ok": false, "error": e, "at": at}), own);
        assert_eq!(wrote(&json!({"ok": true, "results": []}), 1), Wrote::Yes);
        // SQLite says where; D1 doesn't.
        for at in [json!(0), json!(null)] {
            assert_eq!(no(at, "NOT NULL constraint failed: _jobs_guard.held", 1), Wrote::Lost);
        }
        assert_eq!(no(json!(2), "no", 2), Wrote::Again(Verdict::Broke("job-done's statement 2: no".into())));
        assert_eq!(no(json!(null), "no", 2), Wrote::Again(Verdict::Broke("job-done's statements: no".into())));
        // Only the job's own row was to be written.
        for at in [json!(null), json!(1)] {
            assert_eq!(no(at, "no", 0), Wrote::No("no".into()));
        }
    }

    #[test]
    fn waits_grow_to_an_hour() {
        assert_eq!([1, 2, 3, 4].map(|n| wait_ms(10_000, n, 0.0)), [10_000, 20_000, 40_000, 80_000]);
        assert_eq!(wait_ms(10_000, 1, 1.0), 12_000);
        assert_eq!(wait_ms(10_000, 500, 0.0), MAX_WAIT_MS);
    }

    #[test]
    fn asks_are_checked() {
        let jobs = [("work".to_string(), JobConfig::default())];
        let p = |v: Value| parse(&v, &jobs);
        assert_eq!(p(json!({"add": "work", "args": {"a": 1}, "key": 7})), Ok(Ask::Add { name: "work".into(), args: "{\"a\":1}".into(), key: Some("7".into()), in_ms: 0 }));
        assert_eq!(p(json!({"add": "nope"})), Err("app.yaml jobs has no nope".into()));
        assert!(p(json!({"add": "work", "args": "x".repeat(MAX_JSON)})).unwrap_err().contains("in a blob"));
        assert!(p(json!({"add": "work", "in-ms": -1})).is_err());
        assert_eq!(p(json!({"progress": 7, "note": "n"})), Ok(Ask::Progress { progress: 1.0, note: Some("n".into()) }));
        assert!(p(json!(["add"])).is_err());
    }

    #[test]
    fn a_function_must_say_how_it_ended() {
        assert_eq!(verdict(&json!({"status": 200, "job": "done", "result": 2})), Verdict::Done { result: json!(2), sql: Vec::new() });
        assert_eq!(verdict(&json!({"job": "fail", "error": {"a": 1}})), Verdict::Fail("{\"a\":1}".into()));
        assert!(matches!(verdict(&json!({"status": 204})), Verdict::Broke(_)));
    }
}
