//! Rooms: WebSockets grouped by a name, each group run as an actor whose
//! rules are a pure YS reducer (app.yaml `rooms`, docs/server.md "Rooms").
//!
//! The host (gay-server natively; a Durable Object per room on Workers)
//! owns the sockets, the order of events, the timer and the room's log.
//! For each event it calls main.ys's `room(state event)` with the room's
//! state, and carries out the reply this file reads:
//!
//! ```yaml
//! state: ...                 # the room's new state (left out: unchanged)
//! send:                      # in order, before any close
//! - {to: 3, text: "hi"}      # to: a socket, a list of them, all, or others
//! - {to: all, json: {a: 1}}  # json: sent as its JSON text
//! - {to: 3, replay: 120}     # the log's entries at 120 or later, and those with no `at`
//! close: [3, {socket: 4, code: 4000, reason: "full"}]
//! alarm: 30000               # an alarm event in 30 s (nil: no alarm; left out: unchanged)
//! log: ["text", {at: 12, text: "..."}]   # append to the room's log
//! log-reset: true            # empty the log first
//! tell: [{room: lobby, data: {...}}]     # a tell event in another room
//! ```
//!
//! A room ends once its state is nil and it has no sockets. Only
//! serde_json here, so the Workers build shares it.

use serde_json::{Map, Value as Json};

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
}

#[derive(Debug, Clone, PartialEq)]
pub struct Close {
    pub socket: u64,
    pub code: u16,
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
    pub room: String,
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
    let Json::Object(m) = v else { return Err(format!("room: a send is a map like {{to: all, text: hi}}, not {v}")) };
    let to = match m.get("to") {
        Some(Json::String(s)) if s == "all" => To::All,
        Some(Json::String(s)) if s == "others" => To::Others,
        Some(Json::Array(a)) => To::Sockets(a.iter().map(|s| socket(s, "room: send's to")).collect::<Result<_, _>>()?),
        Some(n @ Json::Number(_)) => To::Sockets(vec![socket(n, "room: send's to")?]),
        other => return Err(format!("room: send's to is a socket, a list of them, all or others, not {}", other.unwrap_or(&Json::Null))),
    };
    let what = match (m.get("text"), m.get("json"), m.get("replay")) {
        (Some(t), None, None) => What::Text(text(t)),
        (None, Some(j), None) => What::Text(j.to_string()),
        (None, None, Some(r)) => match r.as_f64() {
            Some(n) if n >= 0.0 => What::Replay(n as u64),
            _ => return Err(format!("room: send's replay wants the first `at` to send, not {r}")),
        },
        _ => return Err(format!("room: a send has one of text, json or replay: {v}")),
    };
    if let Some(k) = m.keys().find(|k| !["to", "text", "json", "replay"].contains(&k.as_str())) {
        return Err(format!("room: a send has no {k:?} (to, and text, json or replay)"));
    }
    Ok(Send { to, what })
}

fn close(v: &Json) -> Result<Close, String> {
    match v {
        Json::Object(m) => {
            let socket = socket(m.get("socket").unwrap_or(&Json::Null), "room: close's socket")?;
            let code = match m.get("code") {
                None | Some(Json::Null) => 1000,
                Some(c) => match c.as_u64() {
                    Some(c @ (1000 | 1001 | 1008 | 1011 | 3000..=4999)) => c as u16,
                    _ => return Err(format!("room: close's code is 1000, 1001, 1008, 1011 or 3000 to 4999, not {c}")),
                },
            };
            let reason = m.get("reason").map(text).unwrap_or_default();
            // A close frame's reason is at most 123 bytes.
            let mut cut = reason.len().min(123);
            while !reason.is_char_boundary(cut) {
                cut -= 1;
            }
            Ok(Close { socket, code, reason: reason[..cut].to_string() })
        }
        n => Ok(Close { socket: socket(n, "room: close")?, code: 1000, reason: String::new() }),
    }
}

fn entry(v: &Json) -> Result<Entry, String> {
    match v {
        Json::String(s) => Ok(Entry { at: None, text: s.clone() }),
        Json::Object(m) => {
            let at = match m.get("at") {
                None | Some(Json::Null) => None,
                Some(a) => Some(a.as_f64().filter(|n| *n >= 0.0).ok_or(format!("room: a log entry's at is a number, not {a}"))? as u64),
            };
            let text = match (m.get("text"), m.get("json")) {
                (Some(t), None) => text(t),
                (None, Some(j)) => j.to_string(),
                _ => return Err(format!("room: a log entry has text or json: {v}")),
            };
            Ok(Entry { at, text })
        }
        _ => Err(format!("room: a log entry is text or {{at: n, text: ..}}, not {v}")),
    }
}

fn tell(v: &Json) -> Result<Tell, String> {
    let room = v.get("room").and_then(Json::as_str).filter(|r| crate::config::room_name_ok(r)).ok_or(format!("room: a tell wants {{room: name, data: ..}}, not {v}"))?;
    Ok(Tell { room: room.to_string(), data: v.get("data").cloned().unwrap_or(Json::Null) })
}

/// Read what `room(state event)` gave back (nil: nothing to do).
pub fn reply(v: &Json) -> Result<RoomReply, String> {
    let mut r = RoomReply::default();
    let m = match v {
        Json::Null => return Ok(r),
        Json::Object(m) => m,
        other => return Err(format!("room gives back a map like {{state: .., send: [..]}} or nil, not {other}")),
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
                        _ => return Err(format!("room: alarm wants ms from now (or nil for none), not {n}")),
                    },
                }
            }
            "log" => r.log = list(v).iter().map(entry).collect::<Result<_, _>>()?,
            "log-reset" => r.log_reset = v.as_bool().ok_or(format!("room: log-reset is true or false, not {v}"))?,
            "tell" => r.tell = list(v).iter().map(tell).collect::<Result<_, _>>()?,
            k => return Err(format!("room: unknown key {k:?} in its reply (known: {})", KEYS.join(", "))),
        }
    }
    Ok(r)
}

/// What the reducer sees of the room's log.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LogInfo {
    pub entries: usize,
    pub bytes: usize,
    /// It grew past `max-log-mb` and was dropped.
    pub full: bool,
}

/// An event as the reducer gets it: `kind` (open, message, close, alarm,
/// tell), the room, the time, the sockets open now and the log's size,
/// with `extra` (socket, text, ip, query, code, from, data).
pub fn event(kind: &str, room: &str, now: u64, sockets: &[u64], log: LogInfo, extra: Map<String, Json>) -> Json {
    let mut m = Map::new();
    m.insert("type".into(), Json::from(kind));
    m.insert("room".into(), Json::from(room));
    m.insert("now".into(), Json::from(now));
    m.insert("sockets".into(), Json::from(sockets.to_vec()));
    m.insert("log".into(), serde_json::json!({"entries": log.entries, "bytes": log.bytes, "full": log.full}));
    m.extend(extra);
    Json::Object(m)
}

/// A room's name from a WebSocket's path, under app.yaml `rooms.path`
/// (`prefix`, ending in /): the rest of the path, or `index` for the
/// prefix itself. None: not a room's path.
pub fn room_of(path: &str, prefix: &str, index: Option<&str>) -> Option<String> {
    let rest = if path.len() + 1 == prefix.len() && prefix.starts_with(path) { "" } else { path.strip_prefix(prefix)? };
    let name = rest.trim_matches('/');
    if name.is_empty() {
        return index.map(str::to_string);
    }
    crate::config::room_name_ok(name).then(|| name.to_string())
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
            "tell": {"room": "lobby", "data": [1]},
        }))
        .unwrap();
        assert_eq!(r.state, Some(json!({"n": 1})));
        assert_eq!(r.send[0], Send { to: To::Sockets(vec![3]), what: What::Text("hi".into()) });
        assert_eq!(r.send[1], Send { to: To::Others, what: What::Text("{\"a\":1}".into()) });
        assert_eq!(r.send[2], Send { to: To::Sockets(vec![1, 2]), what: What::Replay(5) });
        assert_eq!(r.close[1], Close { socket: 5, code: 4000, reason: "full".into() });
        assert_eq!(r.alarm, Alarm::In(30000));
        assert_eq!(r.log, vec![Entry { at: None, text: "note".into() }, Entry { at: Some(2), text: "x".into() }]);
        assert_eq!(r.tell, vec![Tell { room: "lobby".into(), data: json!([1]) }]);
        assert_eq!(reply(&json!({"alarm": null})).unwrap().alarm, Alarm::Clear);
        assert_eq!(reply(&json!({})).unwrap().state, None);
        assert_eq!(reply(&json!({"state": null})).unwrap().state, Some(Json::Null));
        assert_eq!(reply(&Json::Null).unwrap(), RoomReply::default());
    }

    #[test]
    fn refuses_bad_replies() {
        for bad in [json!(3), json!({"sent": []}), json!({"send": [{"to": "me", "text": "x"}]}), json!({"send": [{"to": 1}]}), json!({"close": [{"socket": 1, "code": 1006}]}), json!({"alarm": -1}), json!({"tell": {"data": 1}})] {
            assert!(reply(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rooms_from_paths() {
        assert_eq!(room_of("/pong-1", "/", Some("lobby")).as_deref(), Some("pong-1"));
        assert_eq!(room_of("/", "/", Some("lobby")).as_deref(), Some("lobby"));
        assert_eq!(room_of("/", "/", None), None);
        assert_eq!(room_of("/rooms/a", "/rooms/", None).as_deref(), Some("a"));
        assert_eq!(room_of("/rooms", "/rooms/", Some("i")).as_deref(), Some("i"));
        assert_eq!(room_of("/other/a", "/rooms/", None), None);
        assert_eq!(room_of(&format!("/{}", "x".repeat(201)), "/", None), None);
    }
}
