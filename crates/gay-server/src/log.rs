//! The server's log on stderr: plain text lines (the default, for dev), or
//! with `run --log json` one JSON object per line, for a log pipeline:
//!
//! - a request: `{"time" "id" "method" "path" "status" "ms" "asks" "bytes" "log"}`,
//!   where `log` holds the lines the app logged while answering it (and an
//!   `error: ..` line when it failed); `bytes` is the body sent (none for a
//!   streamed reply);
//! - a scheduled run: `{"time" "id" "cron" "status" "ms" "asks" "log"}`;
//! - a background job's run: `{"time" "id" "job" "attempt" "finishing"
//!   "state" "error" "ms" "asks" "log"}`;
//! - lines about a request after its reply went (a streamed reply's later
//!   parts, `later` effects that failed): `{"time" "id" "log"}`;
//! - the server's own messages (start, reload, stop): `{"time" "msg"}`.
//!
//! The format is the process's: `gay-server run` sets it once.

use serde_json::{json, Map, Value as Json};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static JSON: AtomicBool = AtomicBool::new(false);

/// Log JSON lines from now on (`--log json`).
pub fn set_json(on: bool) {
    JSON.store(on, Ordering::Relaxed);
}

pub fn json() -> bool {
    JSON.load(Ordering::Relaxed)
}

fn now() -> String {
    gay_server_core::config::utc_time(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0))
}

fn put(fields: Map<String, Json>) {
    let mut line = Map::new();
    line.insert("time".into(), Json::String(now()));
    line.extend(fields);
    eprintln!("{}", Json::Object(line));
}

fn obj(v: Json) -> Map<String, Json> {
    match v {
        Json::Object(m) => m,
        _ => Map::new(),
    }
}

/// One of the server's own messages: `[gay-server] msg` in text.
pub fn server(msg: &str) {
    if json() {
        put(obj(json!({"msg": msg})));
    } else {
        eprintln!("[gay-server] {msg}");
    }
}

/// Lines about request `id` outside its request line: in text, the app's
/// lines as `[app] line`, as they come.
pub fn lines(app: &str, id: &str, lines: Vec<String>) {
    if lines.is_empty() {
        return;
    }
    if json() {
        put(obj(json!({"id": id, "log": lines})));
    } else {
        for l in lines {
            eprintln!("[{app}] {l}");
        }
    }
}

/// Something went wrong with request `id` after its reply went: in text,
/// `[app] request id: msg`.
pub fn error(app: &str, id: &str, msg: &str) {
    if json() {
        put(obj(json!({"id": id, "log": [format!("error: {msg}")]})));
    } else {
        eprintln!("[{app}] request {id}: {msg}");
    }
}

/// What a request ended with.
pub struct Done<'a> {
    pub id: &'a str,
    pub method: &'a str,
    /// Path and query; the log has the path only ([`path_shown`]).
    pub target: &'a str,
    pub status: u16,
    pub ms: f64,
    pub asks: usize,
    /// None for a streamed reply.
    pub bytes: Option<usize>,
    pub log: Vec<String>,
}

/// A target as the text log shows it: `?...` in place of a query, which may
/// hold a token.
fn path_shown(target: &str) -> String {
    match target.split_once('?') {
        Some((path, _)) => format!("{path}?..."),
        None => target.to_string(),
    }
}

/// A request's line. `quiet` leaves it out, unless (in JSON) it carries
/// log lines or a 5xx.
pub fn request(d: Done, quiet: bool) {
    if json() {
        if quiet && d.log.is_empty() && d.status < 500 {
            return;
        }
        let mut m = obj(json!({"id": d.id, "method": d.method, "path": d.target.split('?').next().unwrap_or("/"), "status": d.status, "ms": round(d.ms), "asks": d.asks}));
        if let Some(b) = d.bytes {
            m.insert("bytes".into(), json!(b));
        }
        m.insert("log".into(), json!(d.log));
        put(m);
    } else if !quiet {
        let streamed = if d.bytes.is_none() { " (streaming)" } else { "" };
        eprintln!("{} {} {}{streamed} {:.1} ms", d.method, path_shown(d.target), d.status, d.ms);
    }
}

/// A scheduled run's line: in text, only when not quiet or a 5xx.
pub fn scheduled(id: &str, cron: &str, status: u16, ms: f64, asks: usize, log: Vec<String>, quiet: bool) {
    if json() {
        if quiet && log.is_empty() && status < 500 {
            return;
        }
        put(obj(json!({"id": id, "cron": cron, "status": status, "ms": round(ms), "asks": asks, "log": log})));
    } else if !quiet || status >= 500 {
        eprintln!("cron {cron:?} {status} {ms:.1} ms (id {id})");
    }
}

/// One run of a background job and the state it left the job in: in text,
/// only when not quiet.
pub fn job(job: &gay_server_core::jobs::Taken, end: &str, error: Option<&str>, ms: f64, asks: usize, log: Vec<String>, quiet: bool) {
    if json() {
        if quiet && log.is_empty() {
            return;
        }
        put(obj(json!({"id": job.id, "job": job.name, "attempt": job.attempt, "finishing": job.finishing, "state": end, "error": error, "ms": round(ms), "asks": asks, "log": log})));
    } else if !quiet {
        let part = if job.finishing { " (done)" } else { "" };
        let why = error.map(|e| format!(": {e}")).unwrap_or_default();
        eprintln!("job {}{part} {end} {ms:.1} ms (id {}, attempt {}){why}", job.name, job.id, job.attempt);
    }
}

/// ms to a tenth, as the text lines.
fn round(ms: f64) -> f64 {
    (ms * 10.0).round() / 10.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_stays_out_of_the_text_log() {
        assert_eq!(path_shown("/email-link?token=5ec7e7&x=?"), "/email-link?...");
        assert_eq!(path_shown("/hi"), "/hi");
    }
}
