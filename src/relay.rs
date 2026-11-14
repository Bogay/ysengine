//! The relay's rooms and wire format, with no networking: who sits where,
//! when a room starts, and which messages go out.
//!
//! Two relays share this file. `gay-engine serve` (src/net.rs) runs it on
//! threads with tungstenite, and the Cloudflare Worker in `relay/cloudflare`
//! includes it with `#[path]` and runs it in a Durable Object. Keeping the
//! rules here keeps the two relays speaking exactly the same protocol, so it
//! only depends on serde_json and serde_yaml_ng (both build for wasm32).
//!
//! The messages themselves are listed at the top of src/net.rs.

use serde_json::{json, Value};

/// The protocol version in `hello`; the relay refuses other versions.
pub const VERSION: u64 = 1;
/// Ticks of input delay when the command line does not choose.
pub const DEFAULT_DELAY: u64 = 4;

//------------------------------------------------------------------ messages

/// A message as one YAML document.
pub fn encode(v: &Value) -> String {
    serde_yaml_ng::to_string(v).unwrap_or_else(|_| v.to_string())
}

/// Parse a message (YAML, so JSON works too). Whole-number floats become
/// integers (see `canon`).
pub fn decode(text: &str) -> Result<Value, String> {
    let v: Value = serde_yaml_ng::from_str(text).map_err(|e| format!("bad YAML message: {e}"))?;
    if !v.is_object() {
        return Err("a message must be a map".into());
    }
    Ok(canon(v))
}

/// The canonical form of a value on the wire: whole-number floats become
/// integers, as they are in JavaScript. A machine runs its own input through
/// `encode`/`decode` too, so every machine hands YS exactly the same input,
/// whether the players are native or in a browser.
pub fn canon(v: Value) -> Value {
    match v {
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 9.0e15 => json!(f as i64),
            _ => Value::Number(n),
        },
        Value::Array(a) => Value::Array(a.into_iter().map(canon).collect()),
        Value::Object(m) => Value::Object(m.into_iter().map(|(k, v)| (k, canon(v))).collect()),
        other => other,
    }
}

/// An `error` message, sent just before the relay closes a connection.
pub fn error(message: impl Into<String>) -> Value {
    json!({"type": "error", "message": message.into()})
}

/// The room named by a URL path: `/pong-1` is `pong-1`, and `/` is `lobby`.
/// (A full URL works too; see `net::room_of`.)
pub fn room_of_path(path: &str) -> String {
    let path = path.split(['?', '#']).next().unwrap_or("").trim_matches('/');
    if path.is_empty() { "lobby".into() } else { path.into() }
}

//--------------------------------------------------------------------- hello

/// A checked `hello`: what a player asks for when they join.
#[derive(Debug, Clone, PartialEq)]
pub struct Hello {
    pub room: String,
    pub players: usize,
    pub delay: u64,
    pub game: String,
}

/// Check a client's first message against the relay's protocol version and
/// token. `Err` holds the `error` message to send before hanging up.
pub fn check_hello(hello: &Value, token: Option<&str>) -> Result<Hello, Value> {
    let s = |k: &str| hello.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let n = |k: &str, d: u64| hello.get(k).and_then(Value::as_u64).unwrap_or(d);
    if s("type") != "hello" {
        return Err(error("say hello first"));
    }
    if n("version", 0) != VERSION {
        return Err(error(format!("this relay speaks protocol version {VERSION}; update the engine")));
    }
    if token.is_some_and(|t| t != s("token")) {
        return Err(error("this relay needs a token: add ?token=... to the relay URL"));
    }
    Ok(Hello {
        room: if s("room").is_empty() { "lobby".into() } else { s("room") },
        players: n("players", 2).clamp(1, 16) as usize,
        delay: n("delay", DEFAULT_DELAY).min(60),
        game: s("game"),
    })
}

//---------------------------------------------------------------------- room

/// One room: its settings (from the first player in), whether it started,
/// and which seats are taken.
#[derive(Debug, Clone, PartialEq)]
pub struct Room {
    pub players: usize,
    pub delay: u64,
    pub game: String,
    pub started: bool,
    /// By player number: true while that player is connected.
    pub seats: Vec<bool>,
}

/// A player just sat down: their number, their `welcome`, and the `start`
/// for everyone when they were the last one the room waited for.
#[derive(Debug)]
pub struct Seated {
    pub me: usize,
    pub welcome: Value,
    pub start: Option<Value>,
}

impl Room {
    /// A new, empty room with the settings of the player who opens it.
    pub fn new(hello: &Hello) -> Room {
        Room { players: hello.players, delay: hello.delay, game: hello.game.clone(), started: false, seats: vec![] }
    }

    /// Seat a player, or say why not (`Err` is the `error` message). When
    /// the room fills, it starts with `seed()`.
    pub fn seat(&mut self, name: &str, hello: &Hello, seed: impl FnOnce() -> u64) -> Result<Seated, Value> {
        // A seat freed by someone who left before the start is taken again.
        let free = self.seats.iter().position(|&s| !s);
        if self.started || (free.is_none() && self.seats.len() >= self.players) {
            return Err(error(format!("room {name} is full or already playing; pick another room name")));
        }
        if self.game != hello.game {
            return Err(error(format!("room {name} is playing {:?}, not {:?}", self.game, hello.game)));
        }
        let me = match free {
            Some(i) => {
                self.seats[i] = true;
                i
            }
            None => {
                self.seats.push(true);
                self.seats.len() - 1
            }
        };
        let welcome = json!({"type": "welcome", "player": me, "players": self.players, "room": name});
        let start = (self.seated() == self.players).then(|| {
            self.started = true;
            json!({"type": "start", "seed": seed() % 2147483648, "players": self.players, "delay": self.delay})
        });
        Ok(Seated { me, welcome, start })
    }

    /// A player left: free their seat and return the `leave` for the others.
    pub fn leave(&mut self, me: usize) -> Option<Value> {
        let seat = self.seats.get_mut(me).filter(|s| **s)?;
        *seat = false;
        Some(json!({"type": "leave", "player": me}))
    }

    /// How many players are connected.
    pub fn seated(&self) -> usize {
        self.seats.iter().filter(|&&s| s).count()
    }

    /// Nobody is left: the room can go.
    pub fn is_empty(&self) -> bool {
        self.seated() == 0
    }

    /// The room as JSON, for a relay that must store it (a Durable Object
    /// forgets its memory while it hibernates). The native relay keeps its
    /// rooms in memory and does not need these.
    #[allow(dead_code)]
    pub fn to_json(&self) -> Value {
        json!({"players": self.players, "delay": self.delay, "game": self.game,
            "started": self.started, "seats": self.seats})
    }

    #[allow(dead_code)]
    pub fn from_json(v: &Value) -> Option<Room> {
        Some(Room {
            players: v.get("players")?.as_u64()? as usize,
            delay: v.get("delay")?.as_u64()?,
            game: v.get("game")?.as_str()?.to_string(),
            started: v.get("started")?.as_bool()?,
            seats: v.get("seats")?.as_array()?.iter().map(|s| s.as_bool().unwrap_or(false)).collect(),
        })
    }
}

/// The messages players send each other through the relay: inputs, and the
/// desync check's state hashes (and, on a mismatch, the states themselves).
/// Clients ignore types they do not know, and relays from before `hash` and
/// `state` drop them, so the check is simply off there.
pub const FORWARDED: [&str; 3] = ["input", "hash", "state"];

/// What the relay does with a message from a seated player: an `input`,
/// `hash` or `state` goes to everyone else, stamped with the sender's
/// number; anything else is dropped (`None`).
pub fn forward(text: &str, me: usize) -> Option<String> {
    let mut m = decode(text).ok()?;
    if !m.get("type").and_then(Value::as_str).is_some_and(|t| FORWARDED.contains(&t)) {
        return None;
    }
    m["player"] = json!(me);
    Some(encode(&m))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello(game: &str) -> Hello {
        check_hello(&json!({"type": "hello", "room": "r", "players": 2, "delay": 3, "game": game, "version": VERSION}), None)
            .unwrap()
    }

    #[test]
    fn hellos_are_checked() {
        let h = json!({"type": "hello", "version": VERSION, "token": "a"});
        assert_eq!(check_hello(&h, Some("a")).unwrap(), Hello { room: "lobby".into(), players: 2, delay: 4, game: "".into() });
        assert!(check_hello(&h, Some("b")).unwrap_err()["message"].as_str().unwrap().contains("token"));
        assert!(check_hello(&json!({"type": "hello", "version": 0}), None).is_err());
        assert!(check_hello(&json!({"type": "input"}), None).is_err());
        let big = json!({"type": "hello", "version": VERSION, "players": 99, "delay": 999});
        let big = check_hello(&big, None).unwrap();
        assert_eq!((big.players, big.delay), (16, 60));
    }

    #[test]
    fn rooms_seat_start_and_refuse() {
        let mut r = Room::new(&hello("G"));
        let a = r.seat("r", &hello("G"), || 1).unwrap();
        assert_eq!((a.me, a.start.is_none()), (0, true));
        assert!(r.seat("r", &hello("Other"), || 1).unwrap_err()["message"].as_str().unwrap().contains("Other"));
        // Leaving before the start frees the seat for the next player.
        assert_eq!(r.leave(0).unwrap()["player"], json!(0));
        assert_eq!(r.leave(0), None);
        let a = r.seat("r", &hello("G"), || 1).unwrap();
        let b = r.seat("r", &hello("G"), || 2147483648 + 7).unwrap();
        assert_eq!((a.me, b.me), (0, 1));
        assert_eq!(b.start.unwrap(), json!({"type": "start", "seed": 7, "players": 2, "delay": 3}));
        assert!(r.seat("r", &hello("G"), || 1).unwrap_err()["message"].as_str().unwrap().contains("full"));
        assert_eq!(Room::from_json(&r.to_json()), Some(r.clone()));
        r.leave(0);
        assert!(!r.is_empty());
        r.leave(1);
        assert!(r.is_empty());
    }

    #[test]
    fn only_player_messages_are_forwarded() {
        let out = forward("{type: input, tick: 3, player: 9, input: {x: 1.0}}", 1).unwrap();
        assert_eq!(decode(&out).unwrap(), json!({"type": "input", "tick": 3, "player": 1, "input": {"x": 1}}));
        let out = forward("{type: hash, tick: 60, hash: 2113240371}", 0).unwrap();
        assert_eq!(decode(&out).unwrap(), json!({"type": "hash", "tick": 60, "hash": 2113240371u64, "player": 0}));
        assert!(forward("{type: state, tick: 60, state: {a: 1}}", 0).is_some());
        assert_eq!(forward("{type: hello}", 1), None);
        assert_eq!(forward("not: [yaml", 1), None);
    }
}
