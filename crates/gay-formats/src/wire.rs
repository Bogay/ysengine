//! The multiplayer wire format: one KYAML map per message (strict flow-style
//! YAML, crates/gay-formats/src/kyaml.rs; JSON is KYAML too), the protocol
//! version, how a URL path names a room, and the shape of a player's `meta`.
//! The clients use this file: the engine's (crates/gay-formats/src/netcode.rs,
//! crates/gay/src/network/net.rs) and the browser's (web/engine). The relay
//! itself is a gay-server app (examples/server/relay), whose Rust side reads
//! the same KYAML (crates/gay-formats/src/kyaml.rs). It only depends on
//! serde_json and the loader, so it builds for wasm32.
//!
//! The messages themselves are listed at the top of crates/gay/src/network/net.rs.

use crate::auth::Account;
use crate::serde_read::read;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The protocol version in `hello`; the relay refuses other versions.
/// 2: messages are KYAML (1 was any YAML).
pub const VERSION: u64 = 2;
/// Ticks of input delay when the command line does not choose.
pub const DEFAULT_DELAY: u64 = 4;

/// A message as KYAML on one line: `{type: "input", tick: 3, input: {..}}`.
pub fn encode(v: &Value) -> String {
    crate::kyaml::write(v)
}

/// Why a message could not be read.
#[derive(Debug, thiserror::Error)]
pub enum DecodeError {
    #[error("bad message: {0}")]
    Kyaml(#[from] crate::kyaml::Error),
    #[error("a message must be a map")]
    NotAMap,
}

/// Parse a message (KYAML, so JSON works too). Whole-number floats become
/// integers (see `canon`). The parsing itself is crates/gay-formats/src/load.rs's
/// [`NetMessage`](crate::load::NetMessage), so it is fuzzed.
pub fn decode(text: &str) -> Result<Value, DecodeError> {
    match crate::load::NetMessage::decode(text) {
        Ok(m) => Ok(m.0),
        Err(crate::load::NetMessageError::Kyaml(e)) => Err(DecodeError::Kyaml(e)),
        Err(crate::load::NetMessageError::NotAMap) => Err(DecodeError::NotAMap),
    }
}

/// The canonical form of a value on the wire: whole-number floats become
/// integers, as they are in JavaScript, and keys are sorted. A machine runs its own input through
/// `encode`/`decode` too, so every machine hands YS exactly the same input,
/// whether the players are native or in a browser.
pub use crate::load::canon;

//------------------------------------------------------------------ messages

/// A message of the wire, by its `type` (the list is at the top of
/// crates/gay/src/network/net.rs). [`parse`] reads one that [`decode`] gave;
/// [`write()`] writes one. A type or field this enum doesn't have is ignored
/// (docs/stability.md rule 4): `hello` and `list` are only written here, and
/// read by the relay, so they are [`Message::Unknown`] too. What a game sends
/// or gets (`input`, `state`, `meta`, `accounts`, a room's listing) stays a [`Value`].
#[derive(Debug, Clone, PartialEq)]
pub enum Message {
    // both ways: the relay adds `player` to what a client sends
    Input(Input),
    Hash(Hash),
    State(State),
    Inputs(Inputs),
    Leave(Leave),
    // relay -> client
    Welcome(Welcome),
    Start(Start),
    Rooms(Rooms),
    Error(RelayError),
    Away(Away),
    Back(Back),
    Joined(Change),
    Left(Change),
    Unknown,
}

/// `t` as the message `kind`, `type` first.
pub fn write<T: Serialize>(kind: &str, t: &T) -> Option<Value> {
    let Value::Object(fields) = serde_json::to_value(t).ok()? else { return None };
    let mut m = Map::new();
    m.insert("type".into(), kind.into());
    m.extend(fields);
    Some(Value::Object(m))
}

/// Read `v` (a decoded message) as the [`Message`] its `type` names. An error
/// names the type and the field: `relay: hash.tick: invalid type: text "x", expected a whole number`.
/// (Each kind is read on its own: serde loses the field's name inside an
/// internally tagged enum.)
pub fn parse(v: &Value) -> Result<Message, String> {
    let at = v.get("type").and_then(Value::as_str).unwrap_or("");
    Ok(match at {
        "input" => Message::Input(read("relay", at, v)?),
        "hash" => Message::Hash(read("relay", at, v)?),
        "state" => Message::State(read("relay", at, v)?),
        "inputs" => Message::Inputs(read("relay", at, v)?),
        "leave" => Message::Leave(read("relay", at, v)?),
        "welcome" => Message::Welcome(read("relay", at, v)?),
        "start" => Message::Start(read("relay", at, v)?),
        "rooms" => Message::Rooms(read("relay", at, v)?),
        "error" => Message::Error(read("relay", at, v)?),
        "away" => Message::Away(read("relay", at, v)?),
        "back" => Message::Back(read("relay", at, v)?),
        "joined" => Message::Joined(read("relay", at, v)?),
        "left" => Message::Left(read("relay", at, v)?),
        _ => Message::Unknown,
    })
}

/// `input`: a player's input for `tick`. The relay adds `player`.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Input {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player: Option<u64>,
    pub tick: u64,
    pub input: Value,
}

/// `hash` of the state after `tick`, with the `earlier` ones, `every` ticks apart.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Hash {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player: Option<u64>,
    pub tick: u64,
    pub hash: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub every: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier: Vec<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ack: Option<u64>,
}

/// `state`: a whole state, sent once the hashes disagree.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct State {
    pub player: Option<u64>,
    #[serde(default)]
    pub tick: u64,
    #[serde(default)]
    pub state: Value,
}

/// `inputs`: a WebTransport datagram of the last inputs, newest first.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Inputs {
    pub inputs: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player: Option<u64>,
}

/// One input of `inputs`: whole, or the `changed` top-level fields, or neither (same as the newer one).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Entry {
    pub tick: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<Map<String, Value>>,
}

/// `leave`: the relay says who left.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Leave {
    pub player: Option<u64>,
}

/// `welcome`: your seat (a spectator has none, and `watching`).
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct Welcome {
    pub player: Option<u64>,
    pub players: Option<u64>,
    pub room: Option<String>,
    pub rejoin: Option<String>,
    pub account: Option<Account>,
    #[serde(default)]
    pub rejoined: bool,
    #[serde(default)]
    pub joined: bool,
    #[serde(default)]
    pub watching: bool,
    pub resume: Option<u64>,
    pub webtransport: Option<Offer>,
}

impl Welcome {
    /// `v` as a `welcome`, with what it can't read left out (`join` has
    /// read it already).
    pub fn of(v: &Value) -> Welcome {
        read("relay", "welcome", v).unwrap_or_default()
    }
}

/// The WebTransport session a `welcome` offers (crates/gay/src/network/wt.rs).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Offer {
    pub port: u16,
    pub key: String,
    /// SHA-256 of a self-signed certificate, in hex.
    #[serde(default)]
    pub hashes: Vec<String>,
}

/// `start`: everyone is here. `accounts` and `meta` are by player number.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct Start {
    pub seed: Option<u64>,
    pub players: Option<u64>,
    pub delay: Option<u64>,
    pub seats: Option<String>,
    #[serde(default)]
    pub seated: Vec<u64>,
    pub accounts: Option<Vec<Value>>,
    pub meta: Option<Vec<Value>>,
    pub netcode: Option<String>,
}

impl Start {
    /// `v` as a `start`, with what it can't read left out: `join` has read
    /// it already (`parse`), and the callers say what a missing `seed` means.
    pub fn of(v: &Value) -> Start {
        read("relay", "start", v).unwrap_or_default()
    }

    /// An open room (#485): `players` is how many seats it may have.
    pub fn is_open(&self) -> bool {
        self.seats.as_deref() == Some("open")
    }
}

/// `rooms`: the lobby's answer to `list`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Rooms {
    #[serde(default)]
    pub rooms: Vec<Value>,
    pub account: Option<Value>,
}

/// `error`: the relay refuses.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct RelayError {
    pub message: String,
}

/// `away`: a player dropped out; the relay holds their seat for `seconds`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Away {
    pub player: u64,
    #[serde(default)]
    pub seconds: u64,
}

/// `back`: a player took their seat back.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Back {
    pub player: u64,
}

/// `joined` or `left`: seat `player` changed hands on `tick`; `n` counts the changes.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Change {
    pub player: u64,
    pub tick: u64,
    pub n: Option<u64>,
    pub meta: Option<Map<String, Value>>,
    pub account: Option<Map<String, Value>>,
}

/// The lobby's path: a socket at `<relay>/_rooms` lists the open rooms
/// (`list` messages) instead of joining one. No room can have this name.
pub const LOBBY_PATH: &str = "_rooms";

/// The room named by a URL path: `/pong-1` is `pong-1`, and `/` is `lobby`.
/// (A full URL works too; see `netcode::room_of`.)
pub fn room_of_path(path: &str) -> String {
    let path = path.split(['?', '#']).next().unwrap_or("").trim_matches('/');
    if path.is_empty() { "lobby".into() } else { path.into() }
}

/// A seat's `meta` (`check_meta`): at most this many keys...
pub const MAX_META_KEYS: usize = 16;
/// ...and this many bytes as JSON.
pub const MAX_META_BYTES: usize = 256;

/// A hello's `meta`: what a player tells the others about themselves, such
/// as a display name or a colour (#486). The relay checks its shape (the
/// YS relay keeps these numbers in step; so does the client, before it sends): a
/// flat map (each value a string, number, true/false or null) of at most
/// `MAX_META_KEYS` keys and `MAX_META_BYTES` bytes as JSON. What it means,
/// and whether to trust it, is the game's call: anyone can send anything.
/// None (or null) is an empty map.
pub fn check_meta(v: Option<&Value>) -> Result<Map<String, Value>, String> {
    let m = match v {
        None | Some(Value::Null) => return Ok(Map::new()),
        Some(Value::Object(m)) => m,
        Some(other) => return Err(format!("meta must be a map, not {other}")),
    };
    if m.len() > MAX_META_KEYS {
        return Err(format!("meta can have at most {MAX_META_KEYS} keys, not {}", m.len()));
    }
    if let Some((k, _)) = m.iter().find(|(_, v)| v.is_array() || v.is_object()) {
        return Err(format!("meta is a flat map: {k:?} holds a list or a map"));
    }
    let n = Value::Object(m.clone()).to_string().len();
    if n > MAX_META_BYTES {
        return Err(format!("meta can be at most {MAX_META_BYTES} bytes as JSON, not {n}"));
    }
    Ok(m.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A hello's `meta` (#486): only its shape is checked.
    #[test]
    fn meta_is_a_small_flat_map() {
        assert_eq!(check_meta(None), Ok(Map::new()));
        assert_eq!(check_meta(Some(&Value::Null)), Ok(Map::new()));
        let ok = json!({"name": "Ann", "hue": 210, "ready": true, "team": null});
        assert_eq!(Value::Object(check_meta(Some(&ok)).unwrap()), ok);
        assert!(check_meta(Some(&json!("Ann"))).unwrap_err().contains("must be a map"));
        assert!(check_meta(Some(&json!({"name": ["A"]}))).unwrap_err().contains("flat map: \"name\""));
        assert!(check_meta(Some(&json!({"x": {"y": 1}}))).unwrap_err().contains("flat map"));
        let many: Map<String, Value> = (0..17).map(|i| (format!("k{i}"), json!(i))).collect();
        assert!(check_meta(Some(&Value::Object(many))).unwrap_err().contains("at most 16 keys"));
        assert!(check_meta(Some(&json!({"name": "x".repeat(250)}))).unwrap_err().contains("at most 256 bytes"));
    }

    /// The messages the engine writes, with every field set (keys in the order the structs write them).
    fn written() -> Vec<Value> {
        vec![
            json!({"type": "input", "player": 0, "tick": 120, "input": {"keys": {"up": true}, "x": 0.5}}),
            json!({"type": "input", "tick": 120, "input": null}),
            json!({"type": "hash", "player": 0, "tick": 120, "hash": -2113240371, "every": 1, "earlier": [1, 2], "ack": 100}),
            json!({"type": "hash", "tick": 120, "hash": 5}),
            json!({"type": "inputs", "inputs": [{"tick": 2, "input": {"a": 1}}, {"tick": 1, "changed": {"a": 0}}, {"tick": 0}], "player": 1}),
        ]
    }

    /// A written message reads, and writes back the same bytes, through the KYAML text.
    #[test]
    fn written_messages_round_trip() {
        for v in written() {
            let text = encode(&v);
            let kind = v["type"].as_str().unwrap();
            let json = match parse(&decode(&text).unwrap()).unwrap_or_else(|e| panic!("{text}: {e}")) {
                Message::Input(m) => write(kind, &m),
                Message::Hash(m) => write(kind, &m),
                Message::Inputs(m) => write(kind, &m),
                m => panic!("{text}: {m:?}"),
            };
            assert_eq!(encode(&json.unwrap()), text);
        }
    }

    /// The messages the engine only reads parse, with every field set.
    #[test]
    fn read_messages_parse() {
        let sample = |v: Value| parse(&decode(&encode(&v)).unwrap()).unwrap();
        let Message::Welcome(w) = sample(json!({"type": "welcome", "player": 1, "players": 2, "room": "pong-1", "rejoin": "s3cret",
            "account": {"id": "github:42", "name": "Ann"}, "rejoined": true, "joined": true, "watching": true, "resume": 30,
            "webtransport": {"port": 7878, "key": "5c1d", "hashes": ["9f3a"]}})) else { panic!() };
        assert_eq!((w.player, w.players, w.room.as_deref(), w.rejoin.as_deref(), w.resume), (Some(1), Some(2), Some("pong-1"), Some("s3cret"), Some(30)));
        assert!(w.rejoined && w.joined && w.watching);
        assert_eq!(w.account.unwrap().name, "Ann");
        let offer = w.webtransport.unwrap();
        assert_eq!((offer.port, offer.key.as_str(), offer.hashes), (7878, "5c1d", vec!["9f3a".to_string()]));
        let Message::Start(s) = sample(json!({"type": "start", "seed": 12345, "players": 2, "delay": 4, "seats": "open", "seated": [0, 1],
            "accounts": [{"id": "github:7", "name": "Bob"}, null], "meta": [{"name": "Bob"}, {}], "netcode": "rollback"})) else { panic!() };
        assert!(s.is_open());
        assert_eq!((s.seed, s.players, s.delay, s.seated, s.netcode.as_deref()), (Some(12345), Some(2), Some(4), vec![0, 1], Some("rollback")));
        assert_eq!((s.accounts.unwrap().len(), s.meta.unwrap().len()), (2, 2));
        let Message::Rooms(r) = sample(json!({"type": "rooms", "rooms": [{"room": "pong-1"}], "account": {"id": "a:1"}})) else { panic!() };
        assert_eq!((r.rooms.len(), r.account.is_some()), (1, true));
        assert_eq!(sample(json!({"type": "error", "message": "full"})), Message::Error(RelayError { message: "full".into() }));
        assert_eq!(sample(json!({"type": "away", "player": 0, "seconds": 30})), Message::Away(Away { player: 0, seconds: 30 }));
        assert_eq!(sample(json!({"type": "back", "player": 0})), Message::Back(Back { player: 0 }));
        assert_eq!(sample(json!({"type": "leave", "player": 1})), Message::Leave(Leave { player: Some(1) }));
        assert_eq!(sample(json!({"type": "leave"})), Message::Leave(Leave { player: None }));
        let Message::State(st) = sample(json!({"type": "state", "player": 0, "tick": 120, "state": {"ball": {"x": 1.5}}})) else { panic!() };
        assert_eq!((st.player, st.tick, st.state["ball"]["x"].as_f64()), (Some(0), 120, Some(1.5)));
        let Message::Joined(c) = sample(json!({"type": "joined", "player": 2, "tick": 3, "n": 0, "meta": {"name": "Cy"}, "account": {"id": "a:1"}})) else { panic!() };
        assert_eq!((c.player, c.tick, c.n, c.meta.unwrap().len(), c.account.unwrap().len()), (2, 3, Some(0), 1, 1));
        let Message::Left(c) = sample(json!({"type": "left", "player": 0, "tick": 5, "n": 1})) else { panic!() };
        assert_eq!((c.player, c.tick, c.n), (0, 5, Some(1)));
    }

    #[test]
    fn a_missing_field_or_a_wrong_type_names_the_message_and_the_field() {
        let err = |v: Value| parse(&v).unwrap_err();
        assert_eq!(err(json!({"type": "hash", "hash": 1})), "relay: hash: missing field `tick`");
        assert_eq!(err(json!({"type": "away"})), "relay: away: missing field `player`");
        assert_eq!(err(json!({"type": "error"})), "relay: error: missing field `message`");
        assert_eq!(err(json!({"type": "input", "tick": 1})), "relay: input: missing field `input`");
        assert_eq!(err(json!({"type": "away", "player": "x"})), "relay: away.player: invalid type: text \"x\", expected a whole number");
        assert_eq!(err(json!({"type": "hash", "tick": 1, "hash": 1, "earlier": [1, "x"]})), "relay: hash.earlier[1]: invalid type: text \"x\", expected i64");
        assert_eq!(err(json!({"type": "welcome", "player": -1})), "relay: welcome.player: invalid value: integer `-1`, expected a whole number");
        assert_eq!(err(json!({"type": "welcome", "webtransport": {"port": 7878}})), "relay: welcome.webtransport: missing field `key`");
        assert_eq!(err(json!({"type": "joined", "player": 1, "tick": 2, "meta": "x"})), "relay: joined.meta: invalid type: text \"x\", expected a map");
        assert_eq!(err(json!({"type": "inputs", "inputs": [{"tick": 1}, {"input": {}}]})), "relay: inputs.inputs[1]: missing field `tick`");
    }

    /// A type this engine doesn't know, or none, is not an error: the engine
    /// has always passed such messages by. So are fields it doesn't know.
    #[test]
    fn unknown_types_and_fields_are_ignored() {
        assert_eq!(parse(&json!({"type": "attached"})), Ok(Message::Unknown));
        assert_eq!(parse(&json!({"type": 5, "player": "x"})), Ok(Message::Unknown));
        assert_eq!(parse(&json!({"player": 1})), Ok(Message::Unknown));
        assert_eq!(parse(&json!({"type": "hello", "room": "r"})), Ok(Message::Unknown));
        let m = parse(&json!({"type": "back", "player": 3, "since": 12, "new": {"a": 1}})).unwrap();
        assert_eq!(m, Message::Back(Back { player: 3 }));
    }

    #[test]
    fn paths_name_rooms() {
        assert_eq!(room_of_path("/pong-1?token=x"), "pong-1");
        assert_eq!(room_of_path("/"), "lobby");
    }
}
