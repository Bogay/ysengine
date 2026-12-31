//! Prometheus metrics (app.yaml `metrics: 127.0.0.1:9090`, or `--metrics`):
//! plain text at `/metrics` on an address of its own, so it isn't public
//! when the app is.

use crate::asks::KINDS;
use serde_json::Value;
use std::fmt::Write;
use std::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

/// Request latency buckets, in seconds.
const BUCKETS: [f64; 12] = [0.001, 0.0025, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 10.0];

/// What a run of a job leaves it in, and the states jobs are counted in.
const JOB_ENDS: [&str; 5] = ["done", "waiting", "finishing", "failed", "cancelled"];
const JOB_STATES: [&str; 4] = ["waiting", "running", "finishing", "failed"];

#[derive(Default)]
pub struct Metrics {
    /// Replies by status class: 1xx .. 5xx.
    statuses: [AtomicU64; 5],
    in_flight: AtomicI64,
    /// Client connections open (a WebSocket's until it closes), and the
    /// ones turned away over app.yaml limits.connections.
    connections: AtomicUsize,
    connections_refused: AtomicU64,
    /// Requests at or under each bucket, then all of them.
    latency: [AtomicU64; BUCKETS.len() + 1],
    latency_us: AtomicU64,
    /// Asks by kind (in [`KINDS`] order), then native plugins' kinds, then unknown ones.
    asks: [AtomicU64; KINDS.len() + 2],
    /// App reloads (dev on save, SIGHUP), and the ones that failed.
    reloads: AtomicU64,
    reload_failures: AtomicU64,
    /// Isolates loaded again after a panic in the runtime.
    isolate_restarts: AtomicU64,
    /// Scheduled runs (app.yaml cron), and the ones that failed (a 5xx).
    scheduled: AtomicU64,
    scheduled_failures: AtomicU64,
    /// Runs of background jobs by the state they left the job in ([`JOB_ENDS`]),
    /// and their time.
    job_runs: [AtomicU64; JOB_ENDS.len()],
    job_us: AtomicU64,
    /// Jobs in each state ([`JOB_STATES`]) and how long the first one due has waited, when last counted.
    jobs: [AtomicU64; JOB_STATES.len()],
    job_wait_ms: AtomicU64,
    /// `later` work running after its reply went out, and the asks of it
    /// that failed.
    later: AtomicI64,
    later_failures: AtomicU64,
    /// Woken when `later` drops to 0.
    later_idle: tokio::sync::Notify,
}

impl Metrics {
    /// A request came in; it counts as in flight until the guard drops,
    /// so one whose client hung up (hyper drops its future) leaves too.
    pub fn started(&self) -> InFlight<'_> {
        self.in_flight.fetch_add(1, Relaxed);
        InFlight(self)
    }

    /// A client connected: it counts as open until the guard drops. None
    /// when `limit` (0: none) are open already.
    pub fn connected(self: &Arc<Self>, limit: usize) -> Option<Connection> {
        let open = self.connections.fetch_add(1, Relaxed);
        let conn = Connection(self.clone(), Arc::new(Semaphore::new(crate::download::AT_ONCE)));
        if limit > 0 && open >= limit {
            self.connections_refused.fetch_add(1, Relaxed);
            return None;
        }
        Some(conn)
    }

    /// A reply went out after `took`.
    pub fn finished(&self, status: u16, took: Duration) {
        let class = (status / 100).clamp(1, 5) as usize - 1;
        self.statuses[class].fetch_add(1, Relaxed);
        let secs = took.as_secs_f64();
        for (i, b) in BUCKETS.iter().enumerate() {
            if secs <= *b {
                self.latency[i].fetch_add(1, Relaxed);
            }
        }
        self.latency[BUCKETS.len()].fetch_add(1, Relaxed);
        self.latency_us.fetch_add(took.as_micros() as u64, Relaxed);
    }

    /// An ask (or, with `all`, a list of them) the app made.
    pub fn asked(&self, effect: &Value, all: bool) {
        let one = |e: &Value| {
            let kind = e.as_object().and_then(|m| m.keys().next()).map(String::as_str).unwrap_or("");
            let i = KINDS.iter().position(|k| *k == kind).unwrap_or_else(|| KINDS.len() + usize::from(gay_server_core::extend::keys(kind).is_none()));
            self.asks[i].fetch_add(1, Relaxed);
        };
        match (all, effect) {
            (true, Value::Array(list)) => list.iter().for_each(one),
            _ => one(effect),
        }
    }

    pub fn reloaded(&self, ok: bool) {
        self.reloads.fetch_add(1, Relaxed);
        if !ok {
            self.reload_failures.fetch_add(1, Relaxed);
        }
    }

    pub fn isolate_restarted(&self) {
        self.isolate_restarts.fetch_add(1, Relaxed);
    }

    /// A scheduled run ended with this status.
    pub fn ran_scheduled(&self, status: u16) {
        self.scheduled.fetch_add(1, Relaxed);
        if status >= 500 {
            self.scheduled_failures.fetch_add(1, Relaxed);
        }
    }

    /// A run of a background job ended after `took`, leaving it in `state`.
    pub fn ran_job(&self, state: &str, took: Duration) {
        if let Some(i) = JOB_ENDS.iter().position(|s| *s == state) {
            self.job_runs[i].fetch_add(1, Relaxed);
        }
        self.job_us.fetch_add(took.as_micros() as u64, Relaxed);
    }

    /// The jobs now, as [`gay_server_core::jobs::counts`] gives them.
    pub fn jobs_now(&self, rows: &[Value], now: u64) {
        let row = |state: &str| rows.iter().find(|r| r["state"] == state);
        for (state, slot) in JOB_STATES.iter().zip(&self.jobs) {
            slot.store(row(state).and_then(|r| r["n"].as_u64()).unwrap_or(0), Relaxed);
        }
        let due = row("waiting").and_then(|r| r["due"].as_u64()).unwrap_or(now);
        self.job_wait_ms.store(now.saturating_sub(due), Relaxed);
    }

    /// `later` work started; it counts until the guard drops.
    pub fn later_started(self: &Arc<Self>) -> Later {
        self.later.fetch_add(1, Relaxed);
        Later(self.clone())
    }

    /// An ask done `later` failed.
    pub fn later_failed(&self) {
        self.later_failures.fetch_add(1, Relaxed);
    }

    /// Wait until no `later` work is running (for a graceful stop).
    pub async fn later_done(&self) {
        loop {
            let idle = self.later_idle.notified();
            tokio::pin!(idle);
            idle.as_mut().enable();
            if self.later.load(Relaxed) <= 0 {
                return;
            }
            idle.await;
        }
    }

    /// The Prometheus text format; `channels`: channels and their
    /// subscribers now ([`crate::channels::Hub::counts`]).
    /// `actors`: actors alive, their sockets and their logs' bytes ([`crate::actors::Registry::counts`]).
    pub fn render(&self, channels: (usize, usize), actors: (usize, usize, usize)) -> String {
        let mut o = String::new();
        let mut counter = |name: &str, help: &str, kind: &str, rows: &[(String, String)]| {
            let _ = writeln!(o, "# HELP {name} {help}\n# TYPE {name} {kind}");
            for (labels, v) in rows {
                let _ = writeln!(o, "{name}{labels} {v}");
            }
        };
        let g = |a: &AtomicU64| a.load(Relaxed).to_string();
        let statuses: Vec<_> = self.statuses.iter().enumerate().map(|(i, a)| (format!("{{class=\"{}xx\"}}", i + 1), g(a))).collect();
        counter("gay_server_requests_total", "Requests answered, by status class.", "counter", &statuses);
        counter("gay_server_requests_in_flight", "Requests not answered yet.", "gauge", &[(String::new(), self.in_flight.load(Relaxed).to_string())]);
        counter("gay_server_connections", "Client connections open.", "gauge", &[(String::new(), self.connections.load(Relaxed).to_string())]);
        counter("gay_server_connections_refused_total", "Connections turned away over limits.connections.", "counter", &[(String::new(), g(&self.connections_refused))]);
        let mut hist: Vec<_> = BUCKETS.iter().zip(&self.latency).map(|(b, a)| (format!("_bucket{{le=\"{b}\"}}"), g(a))).collect();
        hist.push(("_bucket{le=\"+Inf\"}".into(), g(&self.latency[BUCKETS.len()])));
        hist.push(("_sum".into(), format!("{}", self.latency_us.load(Relaxed) as f64 / 1e6)));
        hist.push(("_count".into(), g(&self.latency[BUCKETS.len()])));
        counter("gay_server_request_seconds", "Time from the request to the reply.", "histogram", &hist);
        let asks: Vec<_> = KINDS.iter().chain(&["plugin", "unknown"]).zip(&self.asks).map(|(k, a)| (format!("{{kind=\"{k}\"}}"), g(a))).collect();
        counter("gay_server_asks_total", "Asks apps made, by kind.", "counter", &asks);
        counter("gay_server_reloads_total", "App reloads (on save in dev, SIGHUP in run).", "counter", &[(String::new(), g(&self.reloads))]);
        counter("gay_server_reload_failures_total", "Reloads that kept the old version.", "counter", &[(String::new(), g(&self.reload_failures))]);
        counter("gay_server_isolate_restarts_total", "Isolates loaded again after the runtime panicked.", "counter", &[(String::new(), g(&self.isolate_restarts))]);
        counter("gay_server_scheduled_total", "Scheduled runs (app.yaml cron).", "counter", &[(String::new(), g(&self.scheduled))]);
        counter("gay_server_scheduled_failures_total", "Scheduled runs that failed.", "counter", &[(String::new(), g(&self.scheduled_failures))]);
        let ends: Vec<_> = JOB_ENDS.iter().zip(&self.job_runs).map(|(s, a)| (format!("{{state=\"{s}\"}}"), g(a))).collect();
        counter("gay_server_job_runs_total", "Runs of background jobs, by the state each left its job in.", "counter", &ends);
        counter("gay_server_job_seconds_total", "Time those runs took.", "counter", &[(String::new(), format!("{}", self.job_us.load(Relaxed) as f64 / 1e6))]);
        let states: Vec<_> = JOB_STATES.iter().zip(&self.jobs).map(|(s, a)| (format!("{{state=\"{s}\"}}"), g(a))).collect();
        counter("gay_server_jobs", "Background jobs in each state.", "gauge", &states);
        counter("gay_server_job_wait_seconds", "How long the first waiting job has been due.", "gauge", &[(String::new(), format!("{}", self.job_wait_ms.load(Relaxed) as f64 / 1000.0))]);
        counter("gay_server_later_in_flight", "Work asked for with later, still running after its reply.", "gauge", &[(String::new(), self.later.load(Relaxed).to_string())]);
        counter("gay_server_later_failures_total", "Asks done with later that failed.", "counter", &[(String::new(), g(&self.later_failures))]);
        counter("gay_server_channels", "Pub/sub channels with subscribers.", "gauge", &[(String::new(), channels.0.to_string())]);
        counter("gay_server_channel_subscribers", "Requests subscribed to a channel.", "gauge", &[(String::new(), channels.1.to_string())]);
        counter("gay_server_actors", "Actors alive (app.yaml actors).", "gauge", &[(String::new(), actors.0.to_string())]);
        counter("gay_server_actor_sockets", "WebSockets joined to an actor.", "gauge", &[(String::new(), actors.1.to_string())]);
        counter("gay_server_actor_log_bytes", "Bytes in actors' logs (replies' log), every kind together.", "gauge", &[(String::new(), actors.2.to_string())]);
        counter("gay_server_memory_bytes", "Memory allocated and not freed, the whole process.", "gauge", &[(String::new(), gay_ys::mem::live().to_string())]);
        o
    }
}

/// `later` work running ([`Metrics::later_started`]).
pub struct Later(Arc<Metrics>);

impl Drop for Later {
    fn drop(&mut self) {
        if self.0.later.fetch_sub(1, Relaxed) <= 1 {
            self.0.later_idle.notify_waiters();
        }
    }
}

/// An open client connection ([`Metrics::connected`]).
pub struct Connection(Arc<Metrics>, Arc<Semaphore>);

impl Connection {
    /// A place for one more stored file on its way to this client, once there is one.
    pub async fn download(&self) -> Option<OwnedSemaphorePermit> {
        self.1.clone().acquire_owned().await.ok()
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.0.connections.fetch_sub(1, Relaxed);
    }
}

/// A request in flight ([`Metrics::started`]).
pub struct InFlight<'a>(&'a Metrics);

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        self.0.in_flight.fetch_sub(1, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn renders() {
        let m = Metrics::default();
        drop(m.started());
        m.finished(200, Duration::from_millis(3));
        let _waiting = m.started();
        // A request whose client went away before the reply.
        drop(m.started());
        m.asked(&json!([{"sql": {}}, {"fetch": {}}, {"nope": 1}]), true);
        m.ran_scheduled(204);
        m.ran_scheduled(500);
        let t = m.render((2, 3), (4, 5, 6));
        assert!(t.contains("gay_server_requests_total{class=\"2xx\"} 1\n"), "{t}");
        assert!(t.contains("gay_server_requests_in_flight 1\n"), "{t}");
        assert!(t.contains("gay_server_request_seconds_bucket{le=\"0.0025\"} 0\n"), "{t}");
        assert!(t.contains("gay_server_request_seconds_bucket{le=\"0.005\"} 1\n"), "{t}");
        assert!(t.contains("gay_server_scheduled_total 2\n") && t.contains("gay_server_scheduled_failures_total 1\n"), "{t}");
        assert!(t.contains("gay_server_channels 2\n") && t.contains("gay_server_channel_subscribers 3\n"), "{t}");
        assert!(t.contains("gay_server_actors 4\n") && t.contains("gay_server_actor_sockets 5\n") && t.contains("gay_server_actor_log_bytes 6\n"), "{t}");
        assert!(t.contains("gay_server_asks_total{kind=\"sql\"} 1\n") && t.contains("gay_server_asks_total{kind=\"unknown\"} 1\n"), "{t}");
    }
}
