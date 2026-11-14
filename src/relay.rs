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
//!
//! Who may come in is the relay's `Gate`: a shared token (`serve --token`),
//! player accounts (signed login tokens, see src/auth.rs), both, or neither.

use crate::auth::{Account, Verifier};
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

/// The lobby's path: a socket at `<relay>/_rooms` lists the open rooms
/// (`list` messages) instead of joining one. No room can have this name.
pub const LOBBY_PATH: &str = "_rooms";
/// The most rooms one `rooms` message lists.
pub const MAX_LISTED: usize = 100;

/// The room named by a URL path: `/pong-1` is `pong-1`, and `/` is `lobby`.
/// (A full URL works too; see `net::room_of`.)
pub fn room_of_path(path: &str) -> String {
    let path = path.split(['?', '#']).next().unwrap_or("").trim_matches('/');
    if path.is_empty() { "lobby".into() } else { path.into() }
}

//---------------------------------------------------------------------- gate

/// Who may use the relay. Without either, anybody may.
#[derive(Debug, Clone, Default)]
pub struct Gate {
    /// A shared password every client sends as `token`.
    pub token: Option<String>,
    /// Accounts: every client sends a login token as `login`, signed by a
    /// key the relay trusts, and plays as that account.
    pub accounts: Option<Verifier>,
}

impl Gate {
    /// A gate with just a shared token (or none).
    #[allow(dead_code)]
    pub fn token(token: Option<&str>) -> Gate {
        Gate { token: token.map(str::to_string), accounts: None }
    }

    /// Check a `hello` or `list` against the gate at `now` (seconds since
    /// 1970). Returns the client's account (None on a relay without
    /// accounts), or the `error` to send.
    pub fn check(&self, msg: &Value, now: u64) -> Result<Option<Account>, Value> {
        let s = |k: &str| msg.get(k).and_then(Value::as_str).unwrap_or("");
        if self.token.as_deref().is_some_and(|t| t != s("token")) {
            return Err(error("this relay needs a token: add ?token=... to the relay URL"));
        }
        let Some(v) = &self.accounts else { return Ok(None) };
        if s("login").is_empty() {
            return Err(error("this relay needs an account: add ?login=<login token> to the relay URL (or set GAY_LOGIN)"));
        }
        v.verify(s("login"), now).map(Some).map_err(|why| error(format!("login refused: {why}")))
    }
}

//--------------------------------------------------------------------- hello

/// A checked `hello`: what a player asks for when they join.
#[derive(Debug, Clone, PartialEq)]
pub struct Hello {
    pub room: String,
    pub players: usize,
    pub delay: u64,
    pub game: String,
    /// Left out of the lobby's list: players join by the room's name.
    pub private: bool,
    /// Set by the player who opens the room; everyone after must send it.
    pub password: String,
    /// The player's account, on a relay with accounts.
    pub account: Option<Account>,
}

/// Check a client's first message against the relay's protocol version and
/// gate, at `now` (seconds since 1970). `Err` holds the `error` message to
/// send before hanging up.
pub fn check_hello(hello: &Value, gate: &Gate, now: u64) -> Result<Hello, Value> {
    let s = |k: &str| hello.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let n = |k: &str, d: u64| hello.get(k).and_then(Value::as_u64).unwrap_or(d);
    if s("type") != "hello" {
        return Err(error("say hello first"));
    }
    if n("version", 0) != VERSION {
        return Err(error(format!("this relay speaks protocol version {VERSION}; update the engine")));
    }
    let account = gate.check(hello, now)?;
    let room = if s("room").is_empty() { "lobby".into() } else { s("room") };
    if room == LOBBY_PATH {
        return Err(error(format!("{LOBBY_PATH} is the lobby, not a room; pick another room name")));
    }
    Ok(Hello {
        room,
        players: n("players", 2).clamp(1, 16) as usize,
        delay: n("delay", DEFAULT_DELAY).min(60),
        game: s("game"),
        private: hello.get("private").and_then(Value::as_bool).unwrap_or(false),
        password: s("password"),
        account,
    })
}

//--------------------------------------------------------------------- lobby

/// A checked `list`: the game to list rooms for ("" for every game), and
/// on a relay with accounts, who asks (the `rooms` answer says so).
#[derive(Debug, Clone, PartialEq)]
pub struct List {
    pub game: String,
    pub account: Option<Account>,
}

/// Check a `list` message (the lobby asks which rooms are open) at `now`.
/// `Err` holds the `error` to send.
pub fn check_list(list: &Value, gate: &Gate, now: u64) -> Result<List, Value> {
    let s = |k: &str| list.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    if s("type") != "list" {
        return Err(error("the lobby only answers list messages"));
    }
    if list.get("version").and_then(Value::as_u64) != Some(VERSION) {
        return Err(error(format!("this relay speaks protocol version {VERSION}; update the engine")));
    }
    let account = gate.check(list, now)?;
    Ok(List { game: s("game"), account })
}

/// The `rooms` answer to a `list`: the listed rooms (see `Room::listing`)
/// of its game (every game when it is ""), sorted by name, and the asker's
/// account when they have one.
pub fn rooms_message(listed: impl IntoIterator<Item = Value>, list: &List) -> Value {
    let game = list.game.as_str();
    let mut rooms: Vec<Value> = listed
        .into_iter()
        .filter(|r| game.is_empty() || r.get("game").and_then(Value::as_str) == Some(game))
        .collect();
    let name = |r: &Value| r.get("room").and_then(Value::as_str).unwrap_or("").to_string();
    rooms.sort_by_key(name);
    rooms.truncate(MAX_LISTED);
    let mut m = json!({"type": "rooms", "rooms": rooms});
    if let Some(a) = &list.account {
        m["account"] = a.to_json();
    }
    m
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
    /// Not in the lobby's list (see `Hello`).
    pub private: bool,
    /// What every player after the first must send ("" for none).
    pub password: String,
    /// By player number: who sits (or sat) there, on a relay with accounts.
    /// A seat freed before the start forgets its account; after the start
    /// it remembers who played it.
    pub accounts: Vec<Option<Account>>,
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
        Room {
            players: hello.players,
            delay: hello.delay,
            game: hello.game.clone(),
            started: false,
            seats: vec![],
            private: hello.private,
            password: hello.password.clone(),
            accounts: vec![],
        }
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
        if self.password != hello.password {
            let why = if hello.password.is_empty() { "needs a password" } else { "has another password" };
            return Err(error(format!("room {name} {why}")));
        }
        if let Some(a) = &hello.account {
            if self.seats.iter().zip(&self.accounts).any(|(&s, b)| s && b.as_ref().is_some_and(|b| b.id == a.id)) {
                return Err(error(format!("{} is already in room {name}", a.name)));
            }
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
        self.accounts.resize(self.seats.len(), None);
        self.accounts[me] = hello.account.clone();
        let mut welcome = json!({"type": "welcome", "player": me, "players": self.players, "room": name});
        if let Some(a) = &hello.account {
            welcome["account"] = a.to_json();
        }
        let start = (self.seated() == self.players).then(|| {
            self.started = true;
            let mut start =
                json!({"type": "start", "seed": seed() % 2147483648, "players": self.players, "delay": self.delay});
            if let Some(accounts) = self.accounts_json() {
                start["accounts"] = accounts;
            }
            start
        });
        Ok(Seated { me, welcome, start })
    }

    /// A player left: free their seat and return the `leave` for the others.
    pub fn leave(&mut self, me: usize) -> Option<Value> {
        let seat = self.seats.get_mut(me).filter(|s| **s)?;
        *seat = false;
        if !self.started {
            if let Some(a) = self.accounts.get_mut(me) {
                *a = None;
            }
        }
        Some(json!({"type": "leave", "player": me}))
    }

    /// Every seat's account by player number (`{id, name}`, or null for a
    /// seat without one), or None when nobody has one (a relay without
    /// accounts), so those relays send exactly what they always did.
    pub fn accounts_json(&self) -> Option<Value> {
        self.accounts.iter().any(Option::is_some).then(|| {
            Value::Array((0..self.seats.len()).map(|i| self.account_json(i)).collect())
        })
    }

    fn account_json(&self, i: usize) -> Value {
        self.accounts.get(i).cloned().flatten().map_or(Value::Null, |a| a.to_json())
    }

    /// How many players are connected.
    pub fn seated(&self) -> usize {
        self.seats.iter().filter(|&&s| s).count()
    }

    /// The room as the lobby lists it, or None when it is not listed: it
    /// started, it is private, or nobody is in it.
    /// `locked` says the room needs a password.
    pub fn listing(&self, name: &str) -> Option<Value> {
        if self.started || self.private || self.is_empty() {
            return None;
        }
        let mut l = json!({"room": name, "game": self.game, "players": self.players, "seated": self.seated(),
            "delay": self.delay, "locked": !self.password.is_empty()});
        // On a relay with accounts: who is waiting there.
        let names: Vec<Value> = (0..self.seats.len())
            .filter(|&i| self.seats[i])
            .filter_map(|i| self.accounts.get(i).cloned().flatten().map(|a| json!(a.name)))
            .collect();
        if !names.is_empty() {
            l["names"] = json!(names);
        }
        Some(l)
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
        let mut v = json!({"players": self.players, "delay": self.delay, "game": self.game,
            "started": self.started, "seats": self.seats, "private": self.private, "password": self.password});
        if let Some(a) = self.accounts_json() {
            v["accounts"] = a;
        }
        v
    }

    #[allow(dead_code)]
    pub fn from_json(v: &Value) -> Option<Room> {
        Some(Room {
            players: v.get("players")?.as_u64()? as usize,
            delay: v.get("delay")?.as_u64()?,
            game: v.get("game")?.as_str()?.to_string(),
            started: v.get("started")?.as_bool()?,
            seats: v.get("seats")?.as_array()?.iter().map(|s| s.as_bool().unwrap_or(false)).collect(),
            // Rooms stored before the lobby have neither.
            private: v.get("private").and_then(Value::as_bool).unwrap_or(false),
            password: v.get("password").and_then(Value::as_str).unwrap_or("").to_string(),
            // Nor do rooms on a relay without accounts.
            accounts: match v.get("accounts").and_then(Value::as_array) {
                Some(a) => a.iter().map(Account::from_json).collect(),
                None => vec![None; v.get("seats")?.as_array()?.len()],
            },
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
        check_hello(&json!({"type": "hello", "room": "r", "players": 2, "delay": 3, "game": game, "version": VERSION}), &Gate::default(), 0)
            .unwrap()
    }

    fn all_of(game: &str) -> List {
        List { game: game.into(), account: None }
    }

    #[test]
    fn hellos_are_checked() {
        let h = json!({"type": "hello", "version": VERSION, "token": "a"});
        let want = Hello { room: "lobby".into(), players: 2, delay: 4, game: "".into(), private: false, password: "".into(), account: None };
        assert_eq!(check_hello(&h, &Gate::token(Some("a")), 0).unwrap(), want);
        assert!(check_hello(&json!({"type": "hello", "version": VERSION, "room": LOBBY_PATH}), &Gate::default(), 0).is_err());
        assert!(check_hello(&h, &Gate::token(Some("b")), 0).unwrap_err()["message"].as_str().unwrap().contains("token"));
        assert!(check_hello(&json!({"type": "hello", "version": 0}), &Gate::default(), 0).is_err());
        assert!(check_hello(&json!({"type": "input"}), &Gate::default(), 0).is_err());
        let big = json!({"type": "hello", "version": VERSION, "players": 99, "delay": 999});
        let big = check_hello(&big, &Gate::default(), 0).unwrap();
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
    fn the_lobby_lists_open_public_rooms() {
        let list = json!({"type": "list", "version": VERSION, "game": "G", "token": "t"});
        assert_eq!(check_list(&list, &Gate::token(Some("t")), 0).unwrap(), all_of("G"));
        assert!(check_list(&list, &Gate::token(Some("u")), 0).is_err());
        assert!(check_list(&json!({"type": "list"}), &Gate::default(), 0).is_err());
        assert!(check_list(&json!({"type": "hello", "version": VERSION}), &Gate::default(), 0).is_err());

        let with = |extra: Value| {
            let mut h = json!({"type": "hello", "room": "r", "players": 2, "delay": 3, "game": "G", "version": VERSION});
            h.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            check_hello(&h, &Gate::default(), 0).unwrap()
        };
        let mut open = Room::new(&hello("G"));
        assert_eq!(open.listing("a"), None, "an empty room is not listed");
        open.seat("a", &hello("G"), || 1).unwrap();
        let mut locked = Room::new(&with(json!({"password": "pw"})));
        locked.seat("b", &with(json!({"password": "pw"})), || 1).unwrap();
        let mut private = Room::new(&with(json!({"private": true})));
        private.seat("c", &with(json!({"private": true})), || 1).unwrap();
        let mut other = Room::new(&hello("H"));
        other.seat("d", &hello("H"), || 1).unwrap();
        assert_eq!(private.listing("c"), None);
        let all = [open.listing("a"), locked.listing("b"), private.listing("c"), other.listing("d")];
        let listed = rooms_message(all.iter().rev().flatten().cloned(), &all_of("G"));
        assert_eq!(listed, json!({"type": "rooms", "rooms": [
            {"room": "a", "game": "G", "players": 2, "seated": 1, "delay": 3, "locked": false},
            {"room": "b", "game": "G", "players": 2, "seated": 1, "delay": 3, "locked": true},
        ]}));
        assert_eq!(rooms_message(all.iter().flatten().cloned(), &all_of(""))["rooms"].as_array().unwrap().len(), 3);

        // The password keeps others out; a private room is joined by name.
        let refused = locked.seat("b", &hello("G"), || 1).unwrap_err();
        assert!(refused["message"].as_str().unwrap().contains("needs a password"));
        assert!(locked.seat("b", &with(json!({"password": "no"})), || 1).is_err());
        assert!(locked.seat("b", &with(json!({"password": "pw"})), || 1).unwrap().start.is_some());
        assert_eq!(locked.listing("b"), None, "a started room is not listed");
        assert!(private.seat("c", &with(json!({"private": true})), || 1).is_ok());
        assert_eq!(Room::from_json(&locked.to_json()), Some(locked.clone()));
        // Rooms stored before the lobby existed still load.
        let old = json!({"players": 2, "delay": 4, "game": "G", "started": false, "seats": [true]});
        assert_eq!(Room::from_json(&old).unwrap().password, "");
    }

    #[test]
    fn accounts_come_in_with_a_login_and_reach_every_player() {
        use crate::auth::{claims, issue, Key};
        const NOW: u64 = 1_800_000_000;
        let secret = "hs256:a-test-secret-that-is-long-enough!";
        let key = Key::parse(secret).unwrap();
        let gate = Gate { token: Some("t".into()), accounts: Some(Verifier::new(secret, None, None).unwrap()) };
        let login = |id: &str, name: &str| {
            issue(&key, &claims(&Account { id: id.into(), name: name.into() }, NOW, 600, None, None)).unwrap()
        };
        let hi = |login: &str| {
            json!({"type": "hello", "room": "r", "players": 2, "game": "G", "version": VERSION, "token": "t", "login": login})
        };
        let msg = |r: Result<Hello, Value>| r.unwrap_err()["message"].as_str().unwrap().to_string();
        // Both the token and a login are needed; bad logins say why.
        let mut no_login = hi("");
        no_login.as_object_mut().unwrap().remove("login");
        assert!(msg(check_hello(&no_login, &gate, NOW)).contains("?login="));
        let mut no_token = hi(&login("a", "Ann"));
        no_token["token"] = json!("x");
        assert!(msg(check_hello(&no_token, &gate, NOW)).contains("token"));
        assert!(msg(check_hello(&hi(&login("a", "Ann")), &gate, NOW + 3600)).contains("expired"));
        assert!(msg(check_hello(&hi("junk"), &gate, NOW)).starts_with("login refused"));
        let list = json!({"type": "list", "version": VERSION, "game": "G", "token": "t", "login": login("a", "Ann")});
        let list = check_list(&list, &gate, NOW).unwrap();
        assert_eq!(rooms_message([], &list)["account"], json!({"id": "a", "name": "Ann"}));

        let ann = check_hello(&hi(&login("a", "Ann")), &gate, NOW).unwrap();
        let bob = check_hello(&hi(&login("b", "Bob")), &gate, NOW).unwrap();
        assert_eq!(ann.account, Some(Account { id: "a".into(), name: "Ann".into() }));
        let mut r = Room::new(&ann);
        let a = r.seat("r", &ann, || 1).unwrap();
        assert_eq!(a.welcome["account"], json!({"id": "a", "name": "Ann"}));
        assert_eq!(r.listing("r").unwrap()["names"], json!(["Ann"]));
        // One account, one seat.
        let again = r.seat("r", &ann, || 1).unwrap_err();
        assert!(again["message"].as_str().unwrap().contains("Ann is already in room r"));
        // A seat left before the start forgets who sat there.
        r.leave(0);
        assert_eq!(r.accounts_json(), None);
        r.seat("r", &bob, || 1).unwrap();
        let start = r.seat("r", &ann, || 5).unwrap().start.unwrap();
        assert_eq!(start["accounts"], json!([{"id": "b", "name": "Bob"}, {"id": "a", "name": "Ann"}]));
        assert_eq!(Room::from_json(&r.to_json()), Some(r.clone()));
        // After the start, a seat remembers its player (for rejoining).
        r.leave(1);
        assert_eq!(r.accounts[1].as_ref().unwrap().id, "a");
        // Relays without accounts send what they always did.
        let mut plain = Room::new(&hello("G"));
        plain.seat("r", &hello("G"), || 1).unwrap();
        let s = plain.seat("r", &hello("G"), || 1).unwrap();
        assert_eq!(s.welcome.get("account"), None);
        assert_eq!(s.start.unwrap().get("accounts"), None);
        assert_eq!(plain.to_json().get("accounts"), None);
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
