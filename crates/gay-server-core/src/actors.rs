//! Actors: WebSockets grouped by a key, each group run as one actor whose
//! rules are a pure YS reducer (app.yaml `actors`, docs/server.md "Actors").
//!
//! The host (gay-server natively; a Durable Object per actor on Workers)
//! owns the sockets, the order of events, the timer and the actor's log.
//! For each event it calls main.ys's `actor(state event now)` with the
//! actor's state, and carries out the reply this file reads:
//!
//! ```yaml
//! state: ...                 # the actor's new state (left out: unchanged)
//! send:                      # in order, before any close
//! - {to: 3, text: "hi"}      # to: a socket, a list of them, all, or others
//! - {to: all, json: {a: 1}}  # json: sent as its JSON text
//! - {to: 3, replay: 120}     # the log's entries at 120 or later, and those with no `at`
//! - {to: 5, json: {..}, datagram: true}   # a WebTransport datagram (lost if it doesn't fit)
//! close: [3, {socket: 4, code: 4000, reason: "full"}]   # code: normal, going-away, policy, error or 3000-4999
//! alarm: 30000               # an alarm event in 30 s (nil: no alarm; left out: unchanged)
//! log: ["text", {at: 12, text: "..."}]   # append to the actor's log
//! log-reset: true            # empty the log first
//! tell: [{key: lobby, data: {...}}]      # a tell event for another actor (actor: kind, default this one's)
//! ```
//!
//! An actor ends once its state is nil and it has no sockets. No I/O here
//! (the reply, the per-socket limits and `messages:` checks), so the
//! Workers build shares it.

use crate::config::{ActorConfig, ActorLimits};
use serde_json::{Map, Value as Json};

/// A WebSocket close code (RFC 6455 section 7.4). YS sees and writes the
/// named ones as names (`"policy"`) and an app's own as its number (3000
/// to 4999); only the host turns them into numbers on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseCode {
    Normal,
    GoingAway,
    /// A frame of a kind the server doesn't take (binary).
    Unsupported,
    /// The peer's close frame had no code.
    NoStatus,
    /// The connection ended with no close frame.
    Abnormal,
    Policy,
    TooBig,
    Error,
    /// An app's own code, 3000 to 4999.
    App(u16),
    /// Any other code a peer sent.
    Other(u16),
}

const NAMES: [(CloseCode, &str, u16); 8] = [
    (CloseCode::Normal, "normal", 1000),
    (CloseCode::GoingAway, "going-away", 1001),
    (CloseCode::Unsupported, "unsupported", 1003),
    (CloseCode::NoStatus, "no-status", 1005),
    (CloseCode::Abnormal, "abnormal", 1006),
    (CloseCode::Policy, "policy", 1008),
    (CloseCode::TooBig, "too-big", 1009),
    (CloseCode::Error, "error", 1011),
];

/// The names a reply's `close` may use; the others are only the host's.
const SENDABLE: [CloseCode; 4] = [CloseCode::Normal, CloseCode::GoingAway, CloseCode::Policy, CloseCode::Error];

impl CloseCode {
    /// The number on the wire.
    pub fn number(self) -> u16 {
        match self {
            CloseCode::App(n) | CloseCode::Other(n) => n,
            c => NAMES.iter().find(|(k, ..)| *k == c).map(|(.., n)| *n).unwrap_or(1011),
        }
    }

    /// A code read off the wire.
    pub fn from_number(n: u16) -> CloseCode {
        match NAMES.iter().find(|(.., k)| *k == n) {
            Some((c, ..)) => *c,
            None if (3000..=4999).contains(&n) => CloseCode::App(n),
            None => CloseCode::Other(n),
        }
    }

    /// As a close event shows it: the name, or the number.
    pub fn to_json(self) -> Json {
        match NAMES.iter().find(|(k, ..)| *k == self) {
            Some((_, name, _)) => Json::from(*name),
            None => Json::from(self.number()),
        }
    }

    /// A reply's `close` code: a name an app may send, or 3000 to 4999.
    fn read(v: &Json) -> Result<CloseCode, String> {
        let named = NAMES.iter().find(|(c, name, _)| SENDABLE.contains(c) && v.as_str() == Some(*name));
        match (named, v.as_u64()) {
            (Some((c, ..)), _) => Ok(*c),
            (None, Some(n @ 3000..=4999)) => Ok(CloseCode::App(n as u16)),
            _ => {
                let names: Vec<_> = NAMES.iter().filter(|(c, ..)| SENDABLE.contains(c)).map(|(_, name, _)| *name).collect();
                Err(format!("actor: close's code is {} or a number from 3000 to 4999, not {v}", names.join(", ")))
            }
        }
    }
}

/// Who a `send` goes to.
#[derive(Debug, Clone, PartialEq)]
pub enum To {
    /// These sockets.
    Sockets(Vec<u64>),
    All,
    /// Every socket but the event's own.
    Others,
}

/// What a `send` sends.
#[derive(Debug, Clone, PartialEq)]
pub enum What {
    Text(String),
    /// The log's entries with `at` from this on (and those with no `at`).
    Replay(u64),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Send {
    pub to: To,
    pub what: What,
    /// To a WebTransport socket: as a datagram, unreliable (gay-server's
    /// `webtransport`); to a WebSocket it is an ordinary message.
    pub datagram: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Close {
    pub socket: u64,
    pub code: CloseCode,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Alarm {
    Keep,
    Clear,
    /// In this many ms.
    In(u64),
}

/// An entry of the room's log: its text, and the number a replay picks it
/// by (none: every replay sends it).
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub at: Option<u64>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tell {
    /// The actor kind (app.yaml `actors` name); None: the teller's own.
    pub actor: Option<String>,
    pub key: String,
    pub data: Json,
}

/// A reducer's reply, checked.
#[derive(Debug, Clone, PartialEq)]
pub struct RoomReply {
    /// None: the state stays as it was.
    pub state: Option<Json>,
    pub send: Vec<Send>,
    pub close: Vec<Close>,
    pub alarm: Alarm,
    pub log_reset: bool,
    pub log: Vec<Entry>,
    pub tell: Vec<Tell>,
}

impl Default for RoomReply {
    fn default() -> Self {
        RoomReply { state: None, send: Vec::new(), close: Vec::new(), alarm: Alarm::Keep, log_reset: false, log: Vec::new(), tell: Vec::new() }
    }
}

const KEYS: &[&str] = &["state", "send", "close", "alarm", "log", "log-reset", "tell"];

/// The most alarm delay: a day.
pub const MAX_ALARM_MS: u64 = 86_400_000;

fn list(v: &Json) -> Vec<Json> {
    match v {
        Json::Null => Vec::new(),
        Json::Array(a) => a.clone(),
        one => vec![one.clone()],
    }
}

fn socket(v: &Json, what: &str) -> Result<u64, String> {
    match v.as_f64() {
        Some(n) if n >= 0.0 && n.fract() == 0.0 => Ok(n as u64),
        _ => Err(format!("{what} wants a socket number, not {v}")),
    }
}

fn text(v: &Json) -> String {
    match v {
        Json::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn send(v: &Json) -> Result<Send, String> {
    let Json::Object(m) = v else { return Err(format!("actor: a send is a map like {{to: all, text: hi}}, not {v}")) };
    let to = match m.get("to") {
        Some(Json::String(s)) if s == "all" => To::All,
        Some(Json::String(s)) if s == "others" => To::Others,
        Some(Json::Array(a)) => To::Sockets(a.iter().map(|s| socket(s, "actor: send's to")).collect::<Result<_, _>>()?),
        Some(n @ Json::Number(_)) => To::Sockets(vec![socket(n, "actor: send's to")?]),
        other => return Err(format!("actor: send's to is a socket, a list of them, all or others, not {}", other.unwrap_or(&Json::Null))),
    };
    let what = match (m.get("text"), m.get("json"), m.get("replay")) {
        (Some(t), None, None) => What::Text(text(t)),
        (None, Some(j), None) => What::Text(j.to_string()),
        (None, None, Some(r)) => match r.as_f64() {
            Some(n) if n >= 0.0 => What::Replay(n as u64),
            _ => return Err(format!("actor: send's replay wants the first `at` to send, not {r}")),
        },
        _ => return Err(format!("actor: a send has one of text, json or replay: {v}")),
    };
    if let Some(k) = m.keys().find(|k| !["to", "text", "json", "replay", "datagram"].contains(&k.as_str())) {
        return Err(format!("actor: a send has no {k:?} (to, and text, json or replay; datagram)"));
    }
    let datagram = match m.get("datagram") {
        None | Some(Json::Null) | Some(Json::Bool(false)) => false,
        Some(Json::Bool(true)) => true,
        Some(d) => return Err(format!("actor: send's datagram is true or false, not {d}")),
    };
    if datagram && matches!(what, What::Replay(_)) {
        return Err("actor: a replay can't go as a datagram".into());
    }
    Ok(Send { to, what, datagram })
}

fn close(v: &Json) -> Result<Close, String> {
    match v {
        Json::Object(m) => {
            let socket = socket(m.get("socket").unwrap_or(&Json::Null), "actor: close's socket")?;
            let code = match m.get("code") {
                None | Some(Json::Null) => CloseCode::Normal,
                Some(c) => CloseCode::read(c)?,
            };
            let reason = m.get("reason").map(text).unwrap_or_default();
            // A close frame's reason is at most 123 bytes.
            let mut cut = reason.len().min(123);
            while !reason.is_char_boundary(cut) {
                cut -= 1;
            }
            Ok(Close { socket, code, reason: reason[..cut].to_string() })
        }
        n => Ok(Close { socket: socket(n, "actor: close")?, code: CloseCode::Normal, reason: String::new() }),
    }
}

fn entry(v: &Json) -> Result<Entry, String> {
    match v {
        Json::String(s) => Ok(Entry { at: None, text: s.clone() }),
        Json::Object(m) => {
            let at = match m.get("at") {
                None | Some(Json::Null) => None,
                Some(a) => Some(a.as_f64().filter(|n| *n >= 0.0).ok_or(format!("actor: a log entry's at is a number, not {a}"))? as u64),
            };
            let text = match (m.get("text"), m.get("json")) {
                (Some(t), None) => text(t),
                (None, Some(j)) => j.to_string(),
                _ => return Err(format!("actor: a log entry has text or json: {v}")),
            };
            Ok(Entry { at, text })
        }
        _ => Err(format!("actor: a log entry is text or {{at: n, text: ..}}, not {v}")),
    }
}

fn tell(v: &Json) -> Result<Tell, String> {
    let key = v.get("key").and_then(Json::as_str).filter(|k| crate::config::actor_key_ok(k)).ok_or(format!("actor: a tell wants {{key: lobby, data: ..}}, not {v}"))?;
    let actor = match v.get("actor") {
        None | Some(Json::Null) => None,
        Some(Json::String(a)) => Some(a.clone()),
        Some(other) => return Err(format!("actor: a tell's actor is a kind's name, not {other}")),
    };
    Ok(Tell { actor, key: key.to_string(), data: v.get("data").cloned().unwrap_or(Json::Null) })
}

/// Read what `actor(state event now)` gave back (nil: nothing to do).
pub fn reply(v: &Json) -> Result<RoomReply, String> {
    let mut r = RoomReply::default();
    let m = match v {
        Json::Null => return Ok(r),
        Json::Object(m) => m,
        other => return Err(format!("an actor gives back a map like {{state: .., send: [..]}} or nil, not {other}")),
    };
    for (k, v) in m {
        match k.as_str() {
            "state" => r.state = Some(v.clone()),
            "send" => r.send = list(v).iter().map(send).collect::<Result<_, _>>()?,
            "close" => r.close = list(v).iter().map(close).collect::<Result<_, _>>()?,
            "alarm" => {
                r.alarm = match v {
                    Json::Null | Json::Bool(false) => Alarm::Clear,
                    n => match n.as_f64() {
                        Some(ms) if ms >= 0.0 => Alarm::In((ms as u64).min(MAX_ALARM_MS)),
                        _ => return Err(format!("actor: alarm wants ms from now (or nil for none), not {n}")),
                    },
                }
            }
            "log" => r.log = list(v).iter().map(entry).collect::<Result<_, _>>()?,
            "log-reset" => r.log_reset = v.as_bool().ok_or(format!("actor: log-reset is true or false, not {v}"))?,
            "tell" => r.tell = list(v).iter().map(tell).collect::<Result<_, _>>()?,
            k => return Err(format!("actor: unknown key {k:?} in its reply (known: {})", KEYS.join(", "))),
        }
    }
    Ok(r)
}

impl RoomReply {
    /// The checked reply in a form a host in another language carries out
    /// without reading YS's shapes again (the Worker's actor objects):
    /// `{"state"? "send" [{"to" [ids]|"all"|"others" "text"|"replay"}]
    /// "close" [{"socket" "code" n "reason"}] "alarm" "keep"|"clear"|ms
    /// "log-reset" "log" [[at|null text]] "tell" [{"actor"? "key" "data"}]}`.
    pub fn to_json(&self) -> Json {
        let mut m = Map::new();
        if let Some(s) = &self.state {
            m.insert("state".into(), s.clone());
        }
        let send: Vec<Json> = self
            .send
            .iter()
            .map(|s| {
                let to = match &s.to {
                    To::All => Json::from("all"),
                    To::Others => Json::from("others"),
                    To::Sockets(ids) => Json::from(ids.clone()),
                };
                match &s.what {
                    What::Text(t) if s.datagram => serde_json::json!({"to": to, "text": t, "datagram": true}),
                    What::Text(t) => serde_json::json!({"to": to, "text": t}),
                    What::Replay(n) => serde_json::json!({"to": to, "replay": n}),
                }
            })
            .collect();
        m.insert("send".into(), Json::from(send));
        let close: Vec<Json> = self.close.iter().map(|c| serde_json::json!({"socket": c.socket, "code": c.code.number(), "reason": c.reason})).collect();
        m.insert("close".into(), Json::from(close));
        m.insert(
            "alarm".into(),
            match self.alarm {
                Alarm::Keep => Json::from("keep"),
                Alarm::Clear => Json::from("clear"),
                Alarm::In(ms) => Json::from(ms),
            },
        );
        m.insert("log-reset".into(), Json::from(self.log_reset));
        m.insert("log".into(), Json::from(self.log.iter().map(|e| serde_json::json!([e.at, e.text])).collect::<Vec<_>>()));
        let tell: Vec<Json> = self.tell.iter().map(|t| serde_json::json!({"actor": t.actor, "key": t.key, "data": t.data})).collect();
        m.insert("tell".into(), Json::from(tell));
        Json::Object(m)
    }
}

/// What the reducer sees of the actor's log.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LogInfo {
    pub entries: usize,
    pub bytes: usize,
    /// It grew past `max-log-mb` and was dropped.
    pub full: bool,
}

/// An event as the reducer gets it: its `type` (open, message, close,
/// alarm, tell), the actor's kind and key, the sockets open now and the
/// log's size, with `extra` (socket, text, ip, query, code, from, data).
/// The time is the reducer's third argument.
pub fn event(type_: &str, actor: &str, key: &str, sockets: &[u64], log: LogInfo, extra: Map<String, Json>) -> Json {
    let mut m = Map::new();
    m.insert("type".into(), Json::from(type_));
    m.insert("actor".into(), Json::from(actor));
    m.insert("key".into(), Json::from(key));
    m.insert("sockets".into(), Json::from(sockets.to_vec()));
    m.insert("log".into(), serde_json::json!({"entries": log.entries, "bytes": log.bytes, "full": log.full}));
    m.extend(extra);
    Json::Object(m)
}

/// An actor's key from a WebSocket's path, under the part of its
/// app.yaml `path` before the key (`prefix`, `/room/` for `/room/:name`):
/// the rest of the path, or `index` for the prefix itself. None: not
/// this kind's path.
pub fn key_of(path: &str, prefix: &str, index: Option<&str>) -> Option<String> {
    let rest = if path.len() + 1 == prefix.len() && prefix.starts_with(path) { "" } else { path.strip_prefix(prefix)? };
    let name = rest.trim_matches('/');
    if name.is_empty() {
        return index.map(str::to_string);
    }
    crate::config::actor_key_ok(name).then(|| name.to_string())
}

/// The actor a WebSocket at `path` joins: its kind, config and key. When
/// paths of several kinds fit (`/_rooms` under both `/_rooms/:name` and
/// `/:name`), the longest prefix wins, whatever their order in app.yaml.
pub fn route<'a>(actors: &'a [(String, ActorConfig)], path: &str) -> Option<(&'a String, &'a ActorConfig, String)> {
    actors
        .iter()
        .filter_map(|(kind, a)| Some((kind, a, key_of(path, a.prefix(), a.index.as_deref())?)))
        .max_by_key(|(_, a, _)| a.prefix().len())
}

/// A WebSocket URL's query as the `open` event's `query`: a map of text
/// (a name given twice keeps the last).
pub fn query_map(q: &str) -> Json {
    Json::Object(url::form_urlencoded::parse(q.as_bytes()).map(|(k, v)| (k.into_owned(), Json::from(v.into_owned()))).collect())
}

//------------------------------------------------------------ socket checks

/// One socket's token buckets for `limits` (messages-per-sec with burst,
/// bytes-per-sec with bursts of two frames), refilled by the time between
/// frames. No I/O: the native host and the Worker both keep one per socket.
#[derive(Debug, Clone)]
pub struct Rate {
    messages: f64,
    bytes: f64,
    at: u64,
}

impl Rate {
    pub fn new(l: &ActorLimits, now: u64) -> Rate {
        Rate { messages: l.burst, bytes: Rate::byte_burst(l), at: now }
    }

    fn byte_burst(l: &ActorLimits) -> f64 {
        (2 * l.message_bytes) as f64
    }

    /// As the Worker keeps it in a socket's attachment between frames.
    pub fn to_json(&self) -> Json {
        serde_json::json!([self.messages, self.bytes, self.at])
    }

    /// A Rate [`Rate::to_json`] made; a new one when `v` isn't one.
    pub fn from_json(v: &Json, l: &ActorLimits, now: u64) -> Rate {
        match v.as_array().map(Vec::as_slice) {
            Some([m, b, at]) => match (m.as_f64(), b.as_f64(), at.as_u64()) {
                (Some(messages), Some(bytes), Some(at)) => Rate { messages, bytes, at },
                _ => Rate::new(l, now),
            },
            _ => Rate::new(l, now),
        }
    }

    /// Take one frame of `len` bytes at `now` (ms); false when over a limit.
    pub fn take(&mut self, l: &ActorLimits, now: u64, len: usize) -> bool {
        let secs = now.saturating_sub(self.at) as f64 / 1000.0;
        self.at = self.at.max(now);
        self.messages = (self.messages + secs * l.messages_per_sec).min(l.burst);
        self.bytes = (self.bytes + secs * l.bytes_per_sec).min(Rate::byte_burst(l));
        if self.messages < 1.0 || self.bytes < len as f64 {
            return false;
        }
        self.messages -= 1.0;
        self.bytes -= len as f64;
        true
    }
}

/// What becomes of a frame a socket sent.
#[derive(Debug, Clone, PartialEq)]
pub enum Frame {
    /// To the reducer: as text, and, when the kind has `messages:`, as the
    /// checked data.
    Pass(Option<Json>),
    /// Not passed on: send the socket this error (`{"type": "error",
    /// "message": ..}`) and keep it open.
    Refuse(String),
    /// Close the socket with this code and reason.
    Close(CloseCode, String),
}

/// The `{"type" "error" "message" ..}` frame a refused message gets.
pub fn error_frame(message: &str) -> String {
    serde_json::json!({"type": "error", "message": message}).to_string()
}

/// Check one frame against `a`'s limits and `messages:`, before any YS.
pub fn check_frame(a: &ActorConfig, rate: &mut Rate, now: u64, text: &str) -> Frame {
    let l = &a.limits;
    if text.len() > l.message_bytes {
        return Frame::Close(CloseCode::TooBig, format!("a message over {} bytes", l.message_bytes));
    }
    if !rate.take(l, now, text.len()) {
        return Frame::Close(CloseCode::Policy, "too many messages".into());
    }
    if a.messages.is_empty() {
        return Frame::Pass(None);
    }
    let data = match gay_formats::load::NetMessage::decode(text) {
        Ok(m) => m.0,
        Err(gay_formats::load::NetMessageError::Kyaml(e)) => return Frame::Refuse(format!("a message that doesn't read: {e}")),
        Err(gay_formats::load::NetMessageError::NotAMap) => return Frame::Refuse("a message is a map with a type".into()),
    };
    let Some(t) = data.get("type").and_then(Json::as_str) else {
        return Frame::Refuse("a message has a type".into());
    };
    let Some((_, shape)) = a.messages.iter().find(|(n, _)| n == t) else {
        let known: Vec<&str> = a.messages.iter().map(|(n, _)| n.as_str()).collect();
        return Frame::Refuse(format!("no message type {t:?} here (known: {})", known.join(", ")));
    };
    match shape.check(&data).first() {
        None => Frame::Pass(Some(data)),
        Some(p) => Frame::Refuse(format!("{t}: {}: {}", gay_schema::check::path_text(&p.path), p.message)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_a_reply() {
        let r = reply(&json!({
            "state": {"n": 1},
            "send": [{"to": 3, "text": "hi"}, {"to": "others", "json": {"a": 1}}, {"to": [1, 2], "replay": 5}],
            "close": [4, {"socket": 5, "code": 4000, "reason": "full"}],
            "alarm": 30000,
            "log": ["note", {"at": 2, "text": "x"}],
            "tell": {"key": "lobby", "data": [1]},
        }))
        .unwrap();
        assert_eq!(r.state, Some(json!({"n": 1})));
        assert_eq!(r.send[0], Send { to: To::Sockets(vec![3]), what: What::Text("hi".into()), datagram: false });
        assert_eq!(r.send[1], Send { to: To::Others, what: What::Text("{\"a\":1}".into()), datagram: false });
        assert_eq!(r.send[2], Send { to: To::Sockets(vec![1, 2]), what: What::Replay(5), datagram: false });
        assert_eq!(r.close[1], Close { socket: 5, code: CloseCode::App(4000), reason: "full".into() });
        let d = reply(&json!({"send": [{"to": 2, "json": {"a": 1}, "datagram": true}]})).unwrap();
        assert!(d.send[0].datagram);
        assert_eq!(d.to_json()["send"][0], json!({"to": [2], "text": "{\"a\":1}", "datagram": true}));
        assert!(reply(&json!({"send": [{"to": 2, "replay": 0, "datagram": true}]})).is_err());
        assert!(reply(&json!({"send": [{"to": 2, "text": "x", "datagram": 1}]})).is_err());
        let p = reply(&json!({"close": [{"socket": 1, "code": "policy"}]})).unwrap();
        assert_eq!(p.close[0].code.number(), 1008);
        assert_eq!(CloseCode::from_number(1006).to_json(), json!("abnormal"));
        assert_eq!(CloseCode::from_number(4001).to_json(), json!(4001));
        assert_eq!(CloseCode::from_number(1002), CloseCode::Other(1002));
        let w = reply(&json!({"send": [{"to": "others", "text": "x"}, {"to": 2, "replay": 3}], "close": [{"socket": 1, "code": "policy"}], "alarm": null, "log": ["a", {"at": 4, "text": "b"}], "tell": [{"key": "k", "data": 1}]})).unwrap().to_json();
        assert_eq!(
            w,
            json!({"send": [{"to": "others", "text": "x"}, {"to": [2], "replay": 3}], "close": [{"socket": 1, "code": 1008, "reason": ""}], "alarm": "clear", "log-reset": false, "log": [[null, "a"], [4, "b"]], "tell": [{"actor": null, "key": "k", "data": 1}]})
        );
        assert_eq!(r.alarm, Alarm::In(30000));
        assert_eq!(r.log, vec![Entry { at: None, text: "note".into() }, Entry { at: Some(2), text: "x".into() }]);
        assert_eq!(r.tell, vec![Tell { actor: None, key: "lobby".into(), data: json!([1]) }]);
        assert_eq!(reply(&json!({"alarm": null})).unwrap().alarm, Alarm::Clear);
        assert_eq!(reply(&json!({})).unwrap().state, None);
        assert_eq!(reply(&json!({"state": null})).unwrap().state, Some(Json::Null));
        assert_eq!(reply(&Json::Null).unwrap(), RoomReply::default());
    }

    #[test]
    fn refuses_bad_replies() {
        for bad in [json!(3), json!({"sent": []}), json!({"send": [{"to": "me", "text": "x"}]}), json!({"send": [{"to": 1}]}), json!({"close": [{"socket": 1, "code": 1006}]}), json!({"close": [{"socket": 1, "code": "abnormal"}]}), json!({"alarm": -1}), json!({"tell": {"data": 1}})] {
            assert!(reply(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn frames_are_checked_before_ys() {
        let cfg = crate::config::config_from_text_for_test(
            "actors:\n  chat:\n    path: /c/:name\n    limits: {message-bytes: 64, messages-per-sec: 2, burst: 3}\n    messages:\n      say: {type: map, extra: false, keys: {type: string, text: {type: string, max: 10}}}\n",
        );
        let a = &cfg.actors[0].1;
        let r = Rate::new(&a.limits, 0);
        // The Worker keeps a socket's rate as JSON between frames.
        let mut r = Rate::from_json(&r.to_json(), &a.limits, 0);
        assert_eq!(check_frame(a, &mut r, 0, r#"{"type": "say", "text": "hi"}"#), Frame::Pass(Some(json!({"type": "say", "text": "hi"}))));
        assert!(matches!(check_frame(a, &mut r, 0, r#"{"type": "say", "text": "far too long"}"#), Frame::Refuse(e) if e.contains("text: wants at most 10")));
        assert!(matches!(check_frame(a, &mut r, 0, r#"{"type": "shout"}"#), Frame::Refuse(e) if e.contains("no message type")));
        // Three at once was the burst; a fourth is too fast, half a second later one more fits.
        assert!(matches!(check_frame(a, &mut r, 0, "{}"), Frame::Close(CloseCode::Policy, _)));
        assert!(matches!(check_frame(a, &mut r, 500, "{\"type\": \"say\"}"), Frame::Refuse(e) if e.contains("text: is missing")));
        assert!(matches!(check_frame(a, &mut r, 10_000, &"x".repeat(65)), Frame::Close(CloseCode::TooBig, _)));
    }

    #[test]
    fn keys_from_paths() {
        let cfg = crate::config::config_from_text_for_test("actors:\n  room:\n    path: /:name\n    index: lobby\n  list:\n    path: /_rooms/:name\n    index: all\n");
        let r = |p: &str| route(&cfg.actors, p).map(|(k, _, key)| format!("{k}/{key}"));
        assert_eq!(r("/_rooms").as_deref(), Some("list/all"));
        assert_eq!(r("/_rooms/x").as_deref(), Some("list/x"));
        assert_eq!(r("/pong-1").as_deref(), Some("room/pong-1"));
        assert_eq!(r("/").as_deref(), Some("room/lobby"));
        assert_eq!(key_of("/pong-1", "/", Some("lobby")).as_deref(), Some("pong-1"));
        assert_eq!(key_of("/", "/", Some("lobby")).as_deref(), Some("lobby"));
        assert_eq!(key_of("/", "/", None), None);
        assert_eq!(key_of("/rooms/a", "/rooms/", None).as_deref(), Some("a"));
        assert_eq!(key_of("/rooms", "/rooms/", Some("i")).as_deref(), Some("i"));
        assert_eq!(key_of("/other/a", "/rooms/", None), None);
        assert_eq!(key_of(&format!("/{}", "x".repeat(201)), "/", None), None);
    }
}
