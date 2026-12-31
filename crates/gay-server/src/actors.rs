//! Actors (app.yaml `actors`, docs/server.md "Actors"): WebSockets joined
//! by key, each actor a task that runs its events one at a time through
//! main.ys's reducer on the isolates.
//!
//! ```text
//!   socket task ──frames──▶ actor task (one per kind + key) ──Job::Actor──▶ isolate
//!        ▲                        │ reply: send, close, alarm, log, tell
//!        └────────text────────────┘
//! ```
//!
//! A socket's frames are checked first (crates/gay-server-core/src/actors.rs
//! `check_frame`: size, rate, `messages:` schemas), so the reducer only sees
//! frames that pass. The actor's state lives here as JSON between events, so
//! a reload (dev save, SIGHUP) runs the next event on the new code with the
//! same state, as a Durable Object's storage does on Workers. The registry
//! lives in the server's State, across reloads.

use futures_util::{SinkExt, StreamExt};
use gay_server_core::actors::{self as rules, Alarm, CloseCode as Code, LogInfo, To, What, check_frame, error_frame, Frame, Rate};
use gay_server_core::config::ActorConfig;
use gay_server_core::lag::{Delayed, Lag};
use serde_json::{json, Map, Value as Json};
use std::collections::{BTreeMap, HashMap};
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, oneshot, watch, OwnedSemaphorePermit, Semaphore};
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role, WebSocketConfig};
use tokio_tungstenite::tungstenite::{Message, Utf8Bytes};
use tokio_tungstenite::WebSocketStream;

/// What the actors need from the server: the current settings and a way
/// to run a reducer (on the current generation of isolates).
pub trait Host: Send + Sync + 'static {
    /// app.yaml `actors.<kind>` as it is now (None: gone after a reload).
    fn config(&self, kind: &str) -> Option<ActorConfig>;
    /// Run `actor(state event now)` for `kind`: its reply, or an error.
    fn run(&self, kind: &str, state: Json, event: Json, now: u64) -> oneshot::Receiver<Result<Json, String>>;
    /// The app's name, for log lines.
    fn app(&self) -> String;
}

/// How often a socket is pinged, so proxies keep it and a dead peer shows.
const PING: Duration = Duration::from_secs(30);
/// How long a closed socket waits for the client's close frame.
const CLOSE_WAIT: Duration = Duration::from_secs(5);
/// Bytes waiting to go to one socket before it counts as too slow, past
/// the log's own size (a replay sends the whole log).
const SLACK: usize = 16 << 20;
/// How long a socket told to close may take over what was sent to it before.
const DRAIN: Duration = Duration::from_secs(30);
/// What a message in an actor's queue costs its socket's [`Inbox`] besides its bytes.
const EVENT_COST: usize = 1024;

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// What goes out to one socket.
pub(crate) enum Out {
    /// Shared with the log and with the other sockets it goes to.
    Text(Utf8Bytes),
    /// A WebTransport datagram (on a WebSocket: as text).
    Datagram(Utf8Bytes),
    Close(Code, String),
}

/// One socket as its actor holds it.
pub(crate) struct Sock {
    pub(crate) tx: mpsc::UnboundedSender<Out>,
    pub(crate) queued: Arc<AtomicUsize>,
    pub(crate) ip: IpAddr,
    /// When it was told to close: what it is still being sent then has [`DRAIN`].
    pub(crate) told: watch::Sender<Option<Instant>>,
}

/// The room one socket has in its actor's queue. A socket that sends faster than its actor runs
/// is not read until the actor has caught up.
#[derive(Clone)]
pub(crate) struct Inbox(Arc<Semaphore>);

impl Inbox {
    pub(crate) fn new(message_bytes: usize) -> Inbox {
        Inbox(Arc::new(Semaphore::new((2 * message_bytes).max(256 * EVENT_COST))))
    }

    /// Room for a message of `len` bytes, kept until the permit is dropped.
    pub(crate) async fn room(&self, len: usize) -> Option<OwnedSemaphorePermit> {
        self.0.clone().acquire_many_owned((len + EVENT_COST) as u32).await.ok()
    }

    /// As `room`, but None when there is none now.
    pub(crate) fn try_room(&self, len: usize) -> Option<OwnedSemaphorePermit> {
        self.0.clone().try_acquire_many_owned((len + EVENT_COST) as u32).ok()
    }
}

/// A message that waits for room in the actor's queue: its text, and its data when checked.
pub(crate) type Held = (String, Option<Json>);

impl Sock {
    /// Queue `text`; false when the socket is gone or too far behind.
    fn send(&self, text: Utf8Bytes, max: usize, datagram: bool) -> bool {
        let n = self.queued.fetch_add(text.len(), Ordering::Relaxed) + text.len();
        if n > max {
            self.close(Code::Policy, "too slow: messages piled up".into());
            return false;
        }
        self.tx.send(if datagram { Out::Datagram(text) } else { Out::Text(text) }).is_ok()
    }

    fn close(&self, code: Code, why: String) {
        let _ = self.tx.send(Out::Close(code, why));
        self.told.send_if_modified(|t| t.is_none() && t.replace(Instant::now()).is_none());
    }
}

pub(crate) enum Ev {
    /// `transport`: "websocket" or "webtransport".
    Open { id: u64, sock: Sock, query: Json, transport: &'static str },
    /// `datagram`: it came as a WebTransport datagram.
    /// `room`: its place in its socket's inbox, until its event has run.
    Message { id: u64, text: String, data: Option<Json>, datagram: bool, room: OwnedSemaphorePermit },
    Close { id: u64, code: Code },
    Tell { from: (String, String), data: Json },
    /// A socket let in never became one (its upgrade failed).
    Gone { ip: IpAddr },
    /// The actor's alarm went off (made by its own task, never sent).
    Alarm,
    /// The server is stopping: close every socket (going away) and end.
    Stop,
}

struct Entry {
    tx: mpsc::UnboundedSender<Ev>,
    /// Sockets joined (counted when they join, before their open runs).
    sockets: usize,
    next_id: u64,
}

#[derive(Default)]
struct Inner {
    actors: HashMap<(String, String), Entry>,
    per_ip: HashMap<(String, IpAddr), usize>,
    stopping: bool,
}

/// Every live actor, by kind and key.
#[derive(Default)]
pub struct Registry {
    inner: Mutex<Inner>,
    /// What kinds with `webtransport: true` see as the event's
    /// `webtransport` (`{port, hashes}`), once its endpoint is up.
    offer: Mutex<Option<Json>>,
    /// Test lag on what sockets are sent (`--lag`; off by default).
    lag: Mutex<Lag>,
    /// The bytes of every log of a kind, against its `limits.logs-mb`.
    logs: Mutex<HashMap<String, Arc<AtomicUsize>>>,
}

/// A socket let in, before its WebSocket is up.
pub struct Joined {
    pub(crate) id: u64,
    pub(crate) ip: IpAddr,
    pub(crate) tx: mpsc::UnboundedSender<Ev>,
    pub(crate) lag: Lag,
}

impl Joined {
    /// The upgrade never happened: count the socket out again.
    pub fn abandon(self) {
        let _ = self.tx.send(Ev::Gone { ip: self.ip });
    }
}

/// Why a socket isn't let in: an HTTP status and a message.
pub type Refused = (u16, String);

impl Registry {
    pub fn new() -> Arc<Registry> {
        Arc::new(Registry::default())
    }

    /// The WebTransport endpoint's offer (src/wt.rs), or none.
    pub fn set_offer(&self, offer: Option<Json>) {
        *self.offer.lock().unwrap() = offer;
    }

    /// Hold what every socket is sent for `lag` (`--lag`, to try netcode on
    /// a bad network from one machine).
    pub fn set_lag(&self, lag: Lag) {
        *self.lag.lock().unwrap() = lag;
    }

    /// The bytes of a kind's logs, all its actors together.
    fn logs_of(&self, kind: &str) -> Arc<AtomicUsize> {
        self.logs.lock().unwrap().entry(kind.to_string()).or_default().clone()
    }

    /// Bytes in all the logs of a kind now (for tests and metrics).
    pub fn log_bytes(&self, kind: &str) -> usize {
        self.logs_of(kind).load(Ordering::Relaxed)
    }

    /// Actors alive, sockets open and their logs' bytes, for /metrics.
    pub fn counts(&self) -> (usize, usize, usize) {
        let logs = self.logs.lock().unwrap().values().map(|n| n.load(Ordering::Relaxed)).sum();
        let i = self.inner.lock().unwrap();
        (i.actors.len(), i.actors.values().map(|e| e.sockets).sum(), logs)
    }

    fn kind_count(i: &Inner, kind: &str) -> usize {
        i.actors.keys().filter(|(k, _)| k == kind).count()
    }

    /// The actor, started if it isn't running yet (None: too many).
    fn entry<'a>(i: &'a mut Inner, host: &Arc<dyn Host>, reg: &Arc<Registry>, kind: &str, key: &str, max: usize) -> Option<&'a mut Entry> {
        let k = (kind.to_string(), key.to_string());
        if !i.actors.contains_key(&k) {
            if Registry::kind_count(i, kind) >= max {
                return None;
            }
            let (tx, rx) = mpsc::unbounded_channel();
            tokio::spawn(run(reg.clone(), host.clone(), kind.to_string(), key.to_string(), rx));
            i.actors.insert(k.clone(), Entry { tx, sockets: 0, next_id: 1 });
        }
        i.actors.get_mut(&k)
    }

    /// Let a socket from `ip` into actor `kind`/`key`, within its limits.
    pub fn join(self: &Arc<Registry>, host: &Arc<dyn Host>, kind: &str, key: &str, ip: IpAddr, cfg: &ActorConfig) -> Result<Joined, Refused> {
        let l = &cfg.limits;
        let mut i = self.inner.lock().unwrap();
        if i.stopping {
            return Err((503, "the server is stopping".into()));
        }
        if l.per_ip > 0 && i.per_ip.get(&(kind.to_string(), ip)).copied().unwrap_or(0) >= l.per_ip {
            return Err((429, format!("more than {} sockets from one address (app.yaml actors.{kind}.limits.per-ip)", l.per_ip)));
        }
        let Some(e) = Registry::entry(&mut i, host, self, kind, key, l.actors) else {
            return Err((503, format!("more than {} actors (app.yaml actors.{kind}.limits.actors)", l.actors)));
        };
        if e.sockets >= l.sockets {
            return Err((503, format!("{key} is full: {} sockets (app.yaml actors.{kind}.limits.sockets)", l.sockets)));
        }
        e.sockets += 1;
        let id = e.next_id;
        e.next_id += 1;
        let tx = e.tx.clone();
        *i.per_ip.entry((kind.to_string(), ip)).or_default() += 1;
        Ok(Joined { id, ip, tx, lag: *self.lag.lock().unwrap() })
    }

    /// A socket's close ran: count it out.
    fn left(&self, kind: &str, key: &str, ip: IpAddr) {
        let mut i = self.inner.lock().unwrap();
        if let Some(e) = i.actors.get_mut(&(kind.to_string(), key.to_string())) {
            e.sockets = e.sockets.saturating_sub(1);
        }
        let k = (kind.to_string(), ip);
        if let Some(n) = i.per_ip.get_mut(&k) {
            *n -= 1;
            if *n == 0 {
                i.per_ip.remove(&k);
            }
        }
    }

    /// Hand a tell to actor `kind`/`key`, started if need be.
    fn tell(self: &Arc<Registry>, host: &Arc<dyn Host>, kind: &str, key: &str, from: (String, String), data: Json) -> Result<(), String> {
        let cfg = host.config(kind).ok_or(format!("no actors.{kind} in app.yaml"))?;
        let mut i = self.inner.lock().unwrap();
        if i.stopping {
            return Ok(());
        }
        let e = Registry::entry(&mut i, host, self, kind, key, cfg.limits.actors).ok_or(format!("more than {} actors of {kind}", cfg.limits.actors))?;
        let _ = e.tx.send(Ev::Tell { from, data });
        Ok(())
    }

    /// The actor may end (no state, no sockets): it does if nothing joined
    /// or was sent to it meanwhile. True: it ended.
    fn end(&self, kind: &str, key: &str, rx: &mpsc::UnboundedReceiver<Ev>) -> bool {
        let mut i = self.inner.lock().unwrap();
        let k = (kind.to_string(), key.to_string());
        match i.actors.get(&k) {
            Some(e) if e.sockets == 0 && rx.is_empty() => {
                i.actors.remove(&k);
                true
            }
            _ => false,
        }
    }

    /// The server is stopping: every actor closes its sockets and ends.
    pub fn close(&self) {
        let mut i = self.inner.lock().unwrap();
        i.stopping = true;
        for e in i.actors.values() {
            let _ = e.tx.send(Ev::Stop);
        }
    }
}

/// The room's log (`log` in replies), for replays. Its bytes count in
/// `total`, the kind's logs together, until it is dropped.
struct Log {
    entries: Vec<(Option<u64>, Utf8Bytes)>,
    bytes: usize,
    full: bool,
    total: Arc<AtomicUsize>,
}

impl Log {
    fn new(total: Arc<AtomicUsize>, full: bool) -> Log {
        Log { entries: Vec::new(), bytes: 0, full, total }
    }

    fn info(&self) -> LogInfo {
        LogInfo { entries: self.entries.len(), bytes: self.bytes, full: self.full }
    }

    /// Keep an entry, unless it takes this log past `max` or the kind's
    /// logs past `all` (bytes): then the log is dropped, for good.
    fn push(&mut self, at: Option<u64>, text: String, max: usize, all: usize) {
        if self.full {
            return;
        }
        let n = text.len();
        if self.bytes + n > max || self.total.load(Ordering::Relaxed) + n > all {
            *self = Log::new(self.total.clone(), true);
            return;
        }
        self.total.fetch_add(n, Ordering::Relaxed);
        self.bytes += n;
        self.entries.push((at, text.into()));
    }
}

impl Drop for Log {
    fn drop(&mut self) {
        self.total.fetch_sub(self.bytes, Ordering::Relaxed);
    }
}

fn line(app: &str, kind: &str, key: &str, e: &str) {
    crate::log::server(&format!("{app}: actor {kind}/{key}: {e}"));
}

/// One actor: its events, one at a time, until it ends.
async fn run(reg: Arc<Registry>, host: Arc<dyn Host>, kind: String, key: String, mut rx: mpsc::UnboundedReceiver<Ev>) {
    let mut state = Json::Null;
    let mut socks: BTreeMap<u64, Sock> = BTreeMap::new();
    let mut log = Log::new(reg.logs_of(&kind), false);
    let mut alarm: Option<Instant> = None;
    let app = host.app();
    loop {
        let ev = match alarm {
            Some(at) => tokio::select! {
                ev = rx.recv() => ev,
                _ = tokio::time::sleep_until(at.into()) => {
                    alarm = None;
                    Some(Ev::Alarm)
                }
            },
            None => rx.recv().await,
        };
        let Some(ev) = ev else { return };
        let Some(cfg) = host.config(&kind) else {
            // The kind left app.yaml in a reload: close up.
            for (_, s) in std::mem::take(&mut socks) {
                s.close(Code::GoingAway, "gone from app.yaml".into());
                reg.left(&kind, &key, s.ip);
            }
            if reg.end(&kind, &key, &rx) {
                return;
            }
            continue;
        };
        let max_queue = cfg.limits.log_mb * (1 << 20) + SLACK;
        let mut extra = Map::new();
        let mut _room = None;
        let (type_, me) = match ev {
            Ev::Stop => {
                for (_, s) in std::mem::take(&mut socks) {
                    s.close(Code::GoingAway, "the server is stopping".into());
                }
                return;
            }
            Ev::Open { id, sock, query, transport } => {
                extra.insert("socket".into(), json!(id));
                extra.insert("ip".into(), json!(sock.ip.to_string()));
                extra.insert("query".into(), query);
                extra.insert("transport".into(), json!(transport));
                socks.insert(id, sock);
                ("open", Some(id))
            }
            Ev::Alarm => ("alarm", None),
            Ev::Gone { ip } => {
                reg.left(&kind, &key, ip);
                if state.is_null() && socks.is_empty() && alarm.is_none() && reg.end(&kind, &key, &rx) {
                    return;
                }
                continue;
            }
            Ev::Message { id, text, data, datagram, room } => {
                if !socks.contains_key(&id) {
                    continue;
                }
                _room = Some(room);
                extra.insert("socket".into(), json!(id));
                extra.insert("text".into(), json!(text));
                if let Some(d) = data {
                    extra.insert("data".into(), d);
                }
                if datagram {
                    extra.insert("datagram".into(), json!(true));
                }
                ("message", Some(id))
            }
            Ev::Close { id, code } => {
                let Some(s) = socks.remove(&id) else { continue };
                reg.left(&kind, &key, s.ip);
                extra.insert("socket".into(), json!(id));
                extra.insert("code".into(), code.to_json());
                ("close", Some(id))
            }
            Ev::Tell { from, data } => {
                extra.insert("from".into(), json!({"actor": from.0, "key": from.1}));
                extra.insert("data".into(), data);
                ("tell", None)
            }
        };
        if cfg.webtransport
            && let Some(o) = reg.offer.lock().unwrap().clone()
        {
            extra.insert("webtransport".into(), o);
        }
        let ids: Vec<u64> = socks.keys().copied().collect();
        let event = rules::event(type_, &kind, &key, &ids, log.info(), extra);
        let now = now_ms();
        let answer = match host.run(&kind, state.clone(), event, now).await {
            Ok(r) => r,
            Err(_) => Err("the isolate stopped".into()),
        };
        let reply = answer.and_then(|v| rules::reply(&v));
        let r = match reply {
            Ok(r) => r,
            Err(e) => {
                line(&app, &kind, &key, &format!("{type_}: {e}"));
                // A socket whose open failed isn't in.
                if type_ == "open"
                    && let Some(id) = me
                    && let Some(s) = socks.get(&id)
                {
                    s.close(Code::Error, "the actor failed".into());
                }
                continue;
            }
        };
        if let Some(s) = r.state {
            state = s;
        }
        if r.log_reset {
            log = Log::new(log.total.clone(), false);
        }
        for e in r.log {
            log.push(e.at, e.text, cfg.limits.log_mb << 20, cfg.limits.logs_mb << 20);
        }
        for s in r.send {
            let to: Vec<u64> = match s.to {
                To::All => ids.clone(),
                To::Others => ids.iter().copied().filter(|i| Some(*i) != me).collect(),
                To::Sockets(list) => list,
            };
            let text = match &s.what {
                What::Text(t) => Utf8Bytes::from(t.as_str()),
                What::Replay(_) => Utf8Bytes::default(),
            };
            for id in to {
                let Some(sock) = socks.get(&id) else { continue };
                match &s.what {
                    What::Text(_) => {
                        sock.send(text.clone(), max_queue, s.datagram);
                    }
                    What::Replay(from) => {
                        for (at, t) in &log.entries {
                            if at.is_none_or(|a| a >= *from) && !sock.send(t.clone(), max_queue, false) {
                                break;
                            }
                        }
                    }
                }
            }
        }
        for c in r.close {
            if let Some(s) = socks.get(&c.socket) {
                s.close(c.code, c.reason);
            }
        }
        match r.alarm {
            Alarm::Keep => {}
            Alarm::Clear => alarm = None,
            Alarm::In(ms) => alarm = Some(Instant::now() + Duration::from_millis(ms)),
        }
        for t in r.tell {
            let to_kind = t.actor.unwrap_or_else(|| kind.clone());
            if let Err(e) = reg.tell(&host, &to_kind, &t.key, (kind.clone(), key.clone()), t.data) {
                line(&app, &kind, &key, &format!("tell {to_kind}/{}: {e}", t.key));
            }
        }
        if state.is_null() && socks.is_empty() && alarm.is_none() && reg.end(&kind, &key, &rx) {
            return;
        }
    }
}

/// A socket's outbox: what its actor sends it, held for the test `lag`
/// when there is one. Text and closes keep their order (as on a real
/// connection, jitter only bunches them up); datagrams go each on its own.
pub(crate) fn outbox(lag: Lag, id: u64) -> (mpsc::UnboundedSender<Out>, mpsc::UnboundedReceiver<Out>) {
    let (tx, rx) = mpsc::unbounded_channel();
    if lag.is_off() {
        return (tx, rx);
    }
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut rx = rx;
        let mut rng = lag.rng(id);
        let mut held: Delayed<Out> = Delayed::default();
        let mut open = true;
        while open || !held.is_empty() {
            let due = held.next_due();
            let wait = async {
                match due {
                    Some(d) => tokio::time::sleep(Duration::from_millis(d.saturating_sub(now_ms()))).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                o = rx.recv(), if open => match o {
                    Some(Out::Datagram(t)) => {
                        let (out, d) = (out_tx.clone(), rng.delay());
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(d)).await;
                            let _ = out.send(Out::Datagram(t));
                        });
                    }
                    Some(o) => held.push(now_ms(), rng.delay(), o),
                    None => open = false,
                },
                _ = wait => {
                    while let Some(o) = held.pop_due(now_ms()) {
                        if out_tx.send(o).is_err() {
                            return;
                        }
                    }
                }
            }
        }
    });
    (tx, out_rx)
}

/// Send `m`; false when the connection is gone, or is still at it [`DRAIN`] after the socket was
/// told to close.
async fn send(ws: &mut WebSocketStream<hyper_util::rt::TokioIo<hyper::upgrade::Upgraded>>, m: Message, told: &watch::Receiver<Option<Instant>>) -> bool {
    let mut told = told.clone();
    let late = async {
        let at = told.wait_for(Option::is_some).await.ok().and_then(|t| *t);
        match at {
            Some(t) => tokio::time::sleep_until((t + DRAIN).into()).await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        r = ws.send(m) => r.is_ok(),
        _ = late => false,
    }
}

/// Send `error`, if any, and a close frame; false when the client doesn't take them in [`DRAIN`].
async fn close(ws: &mut WebSocketStream<hyper_util::rt::TokioIo<hyper::upgrade::Upgraded>>, code: CloseCode, why: String, error: Option<Message>) -> bool {
    let frames = async {
        if let Some(m) = error {
            let _ = ws.send(m).await;
        }
        let _ = ws.close(Some(CloseFrame { code, reason: why.into() })).await;
    };
    tokio::time::timeout(DRAIN, frames).await.is_ok()
}

/// Serve one socket once its connection is a WebSocket: frames in (checked,
/// then to the actor), text and closes out, a ping every 30 s.
pub async fn serve(io: hyper::upgrade::Upgraded, joined: Joined, query: Json, cfg: ActorConfig) {
    let ws_cfg = WebSocketConfig::default().max_message_size(Some(cfg.limits.message_bytes + 1024)).max_frame_size(Some(cfg.limits.message_bytes + 1024));
    let mut ws = WebSocketStream::from_raw_socket(hyper_util::rt::TokioIo::new(io), Role::Server, Some(ws_cfg)).await;
    let Joined { id, ip, tx: actor, lag } = joined;
    let (out_tx, mut out_rx) = outbox(lag, id);
    let queued = Arc::new(AtomicUsize::new(0));
    let (told_tx, told) = watch::channel(None);
    let sock = Sock { tx: out_tx, queued: queued.clone(), ip, told: told_tx };
    if actor.send(Ev::Open { id, sock, query, transport: "websocket" }).is_err() {
        return;
    }
    let mut rate = Rate::new(&cfg.limits, now_ms());
    let mut ping = tokio::time::interval(PING);
    ping.tick().await;
    let mut closing: Option<Instant> = None;
    let mut code = Code::Abnormal;
    let inbox = Inbox::new(cfg.limits.message_bytes);
    let mut held: Option<Held> = None;
    loop {
        let wait = closing.map(|t| t + CLOSE_WAIT);
        tokio::select! {
            room = inbox.room(held.as_ref().map_or(0, |h| h.0.len())), if held.is_some() => {
                if let (Some(room), Some((text, data))) = (room, held.take()) {
                    let _ = actor.send(Ev::Message { id, text, data, datagram: false, room });
                }
            }
            m = ws.next(), if held.is_none() => match m {
                Some(Ok(Message::Text(t))) if closing.is_none() => {
                    let text = t.as_str().to_string();
                    match check_frame(&cfg, &mut rate, now_ms(), &text) {
                        Frame::Pass(data) => held = Some((text, data)),
                        Frame::Refuse(e) => {
                            if !send(&mut ws, Message::text(error_frame(&e)), &told).await {
                                break;
                            }
                        }
                        Frame::Close(c, why) => {
                            code = c;
                            let error = Message::text(error_frame(&why));
                            if !close(&mut ws, CloseCode::from(c.number()), why, Some(error)).await {
                                break;
                            }
                            closing = Some(Instant::now());
                        }
                    }
                }
                Some(Ok(Message::Binary(_))) if closing.is_none() => {
                    code = Code::Unsupported;
                    if !close(&mut ws, CloseCode::Unsupported, "text frames only".into(), None).await {
                        break;
                    }
                    closing = Some(Instant::now());
                }
                Some(Ok(Message::Close(f))) => {
                    if closing.is_none() {
                        code = f.as_ref().map(|f| Code::from_number(u16::from(f.code))).unwrap_or(Code::NoStatus);
                    }
                    break;
                }
                Some(Ok(_)) => {}
                Some(Err(tokio_tungstenite::tungstenite::Error::Capacity(_))) => {
                    code = Code::TooBig;
                    break;
                }
                Some(Err(_)) | None => break,
            },
            o = out_rx.recv(), if closing.is_none() => match o {
                Some(Out::Text(t) | Out::Datagram(t)) => {
                    queued.fetch_sub(t.len(), Ordering::Relaxed);
                    if !send(&mut ws, Message::Text(t), &told).await {
                        break;
                    }
                }
                Some(Out::Close(c, why)) => {
                    // What it still had to say goes nowhere now.
                    held = None;
                    code = c;
                    if !close(&mut ws, CloseCode::from(c.number()), why, None).await {
                        break;
                    }
                    closing = Some(Instant::now());
                }
                None => break,
            },
            _ = ping.tick(), if closing.is_none() => {
                if !send(&mut ws, Message::Ping(Vec::new().into()), &told).await {
                    break;
                }
            }
            _ = async { tokio::time::sleep_until(wait.unwrap().into()).await }, if wait.is_some() => break,
        }
    }
    let _ = actor.send(Ev::Close { id, code });
}

/// Is this request a WebSocket handshake? Its `sec-websocket-key` if so.
pub fn handshake_key(req: &hyper::Request<hyper::body::Incoming>) -> Option<String> {
    let h = req.headers();
    let has = |name: &str, word: &str| h.get_all(name).iter().any(|v| v.to_str().unwrap_or("").split(',').any(|p| p.trim().eq_ignore_ascii_case(word)));
    let ok = req.method() == hyper::Method::GET && has("upgrade", "websocket") && has("connection", "upgrade") && h.get("sec-websocket-version").and_then(|v| v.to_str().ok()) == Some("13");
    if !ok {
        return None;
    }
    h.get("sec-websocket-key").and_then(|v| v.to_str().ok()).map(str::to_string)
}

/// The `sec-websocket-accept` for a handshake's key.
pub fn accept(key: &str) -> String {
    tokio_tungstenite::tungstenite::handshake::derive_accept_key(key.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logs_count_against_their_kind_and_give_back_when_dropped() {
        let total = Arc::new(AtomicUsize::new(0));
        let mut a = Log::new(total.clone(), false);
        let mut b = Log::new(total.clone(), false);
        a.push(Some(1), "x".repeat(60), 100, 100);
        assert_eq!((a.bytes, total.load(Ordering::Relaxed)), (60, 60));
        // b would take the kind past 100 bytes: b's log is dropped, a's stays.
        b.push(None, "y".repeat(50), 100, 100);
        assert!(b.full && b.entries.is_empty() && !a.full);
        b.push(None, "z".into(), 100, 100);
        assert!(b.entries.is_empty(), "a dropped log stays dropped");
        // Past its own cap, a log is dropped too, and gives its bytes back.
        a.push(Some(2), "x".repeat(50), 100, 1000);
        assert!(a.full && total.load(Ordering::Relaxed) == 0);
        let mut c = Log::new(total.clone(), false);
        c.push(None, "abc".into(), 100, 100);
        assert_eq!(total.load(Ordering::Relaxed), 3);
        drop(c);
        assert_eq!(total.load(Ordering::Relaxed), 0);
    }

    #[tokio::test]
    async fn an_inbox_holds_what_its_actor_has_not_run() {
        let inbox = Inbox::new(1000);
        let mut rooms = Vec::new();
        while let Some(r) = inbox.try_room(1000) {
            rooms.push(r);
        }
        assert!((100..=256).contains(&rooms.len()), "{}", rooms.len());
        assert!(tokio::time::timeout(Duration::from_millis(20), inbox.room(1000)).await.is_err(), "the next one waits");
        rooms.pop();
        assert!(inbox.room(1000).await.is_some(), "until an event has run");
        // The largest message fits however large it may be.
        assert!(Inbox::new(64 << 20).try_room(64 << 20).is_some());
    }
}
