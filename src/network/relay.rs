//! The relay's rooms and wire format, with no networking: who sits where,
//! when a room starts, and which messages go out.
//!
//! Two relays share this file. `gay serve` (src/network/net.rs) runs it on
//! threads with tungstenite, and the Cloudflare Worker in `relay/cloudflare`
//! includes it with `#[path]` and runs it in a Durable Object. Keeping the
//! rules here keeps the two relays speaking exactly the same protocol, so it
//! only depends on serde_json and serde_yaml_ng (both build for wasm32).
//!
//! The messages themselves are listed at the top of src/network/net.rs.
//!
//! Who may come in is the relay's `Gate`: a shared token (`serve --token`),
//! player accounts (signed login tokens, see src/network/auth.rs), both, or neither.

use crate::auth::{Account, Verifier};
use serde_json::{json, Map, Value};

/// How long a started room holds a disconnected player's seat for them to
/// come back (`serve --rejoin-timeout`), in seconds.
pub const DEFAULT_REJOIN_TIMEOUT: u64 = 30;
/// A room stops keeping its input log past this size, and from then on a
/// disconnect ends the game as it did before rejoining existed. A desktop
/// input is about 240 bytes of YAML (measured with scripts/soak.py), so a
/// two-player game at 60 ticks a second fills it in about 37 minutes.
pub const MAX_LOG_BYTES: usize = 64 << 20;

//------------------------------------------------------------------ messages

// The wire format (src/network/wire.rs), which the clients share too: the engine's
// own (src/network/netcode.rs) and the browser's (web/engine).
#[allow(unused_imports)] // each relay uses its own part
pub use crate::wire::{canon, decode, encode, room_of_path, DecodeError, DEFAULT_DELAY, LOBBY_PATH, VERSION};

/// An `error` message, sent just before the relay closes a connection.
pub fn error(message: impl std::fmt::Display) -> Value {
    json!({"type": "error", "message": message.to_string()})
}

/// The most rooms one `rooms` message lists.
pub const MAX_LISTED: usize = 100;

//-------------------------------------------------------------------- limits

/// The biggest message the relay takes. The biggest a client sends is a
/// desync check's `state` (at most `net::MAX_STATE_BYTES`, 512 KiB), so this
/// leaves room to spare; anything bigger closes the connection.
pub const MAX_MESSAGE_BYTES: usize = 1 << 20;
/// Messages a second one connection may send, on average. A game at the
/// highest tick rate (1000) sends one input a tick plus a hash now and then.
pub const MESSAGES_PER_SEC: f64 = 1200.0;
/// Messages a connection may send at once before the average applies.
pub const MESSAGE_BURST: f64 = 2400.0;
/// Bytes a second one connection may send, on average (a busy game's
/// inputs are a few hundred bytes each, so about 0.3 MB a second at 1000 ticks).
pub const BYTES_PER_SEC: f64 = (4u64 << 20) as f64;
/// Bytes a connection may send at once: two of the biggest messages.
pub const BYTE_BURST: f64 = (2 * MAX_MESSAGE_BYTES) as f64;
/// The longest room name or game title a hello may give, in bytes.
pub const MAX_NAME_BYTES: usize = 200;

/// A seat's `meta` (`check_meta`): at most this many keys...
pub const MAX_META_KEYS: usize = 16;
/// ...and this many bytes as JSON.
pub const MAX_META_BYTES: usize = 256;

/// A hello's `meta`: what a player tells the others about themselves, such
/// as a display name or a colour (#486). The relay checks only its shape: a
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
/// Rooms a relay holds at once (`serve --max-rooms`). A new room past it is
/// refused; joining a room that exists still works. (The Worker has a
/// Durable Object per room and caps the rooms its lobby lists instead.)
#[allow(dead_code)]
pub const MAX_ROOMS: usize = 1000;
/// Connections a relay takes at once (`serve --max-connections`).
pub const MAX_CONNECTIONS: usize = 1024;
/// Connections a relay takes at once from one IP address (`serve
/// --max-per-ip`). A LAN party behind one router is still far below it.
pub const MAX_PER_IP: usize = 32;

/// How fast one connection is sending: two token buckets, one for messages
/// and one for bytes, that refill at `MESSAGES_PER_SEC` and `BYTES_PER_SEC`
/// up to `MESSAGE_BURST` and `BYTE_BURST`. A normal game never comes near
/// either; a client that does is flooding the relay and is hung up on.
#[derive(Debug, Clone, PartialEq)]
pub struct Rate {
    messages: f64,
    bytes: f64,
    /// When the buckets were last filled, in ms (None: not yet).
    at: Option<u64>,
}

impl Default for Rate {
    fn default() -> Self {
        Rate { messages: MESSAGE_BURST, bytes: BYTE_BURST, at: None }
    }
}

impl Rate {
    /// A message of `len` bytes at `now` (ms): may it go through? A refused
    /// message takes nothing from the buckets.
    pub fn allow(&mut self, now: u64, len: usize) -> bool {
        let secs = self.at.map_or(0.0, |at| now.saturating_sub(at) as f64 / 1000.0);
        self.at = Some(now);
        self.messages = (self.messages + secs * MESSAGES_PER_SEC).min(MESSAGE_BURST);
        self.bytes = (self.bytes + secs * BYTES_PER_SEC).min(BYTE_BURST);
        if self.messages < 1.0 || self.bytes < len as f64 {
            return false;
        }
        self.messages -= 1.0;
        self.bytes -= len as f64;
        true
    }

    /// The buckets as JSON, for a relay that keeps them with a socket (a
    /// Durable Object forgets its memory while it hibernates).
    #[allow(dead_code)]
    pub fn to_json(&self) -> Value {
        json!([self.messages, self.bytes, self.at])
    }

    /// Buckets stored by `to_json` (full ones for anything else).
    #[allow(dead_code)]
    pub fn from_json(v: &Value) -> Rate {
        match (v.get(0).and_then(Value::as_f64), v.get(1).and_then(Value::as_f64)) {
            (Some(messages), Some(bytes)) => Rate { messages, bytes, at: v.get(2).and_then(Value::as_u64) },
            _ => Rate::default(),
        }
    }
}

/// Check one incoming message of `len` bytes against the size limit and
/// the connection's `rate`. `Err` holds the `error` to send before hanging up.
pub fn check_message(rate: &mut Rate, now: u64, len: usize) -> Result<(), Value> {
    if len > MAX_MESSAGE_BYTES {
        return Err(error(format!("message too big ({len} bytes; the relay takes at most {MAX_MESSAGE_BYTES})")));
    }
    if !rate.allow(now, len) {
        return Err(error(format!("too many messages: this relay takes about {MESSAGES_PER_SEC} a second from one player")));
    }
    Ok(())
}

/// The `error` for a new room on a relay that holds `max` rooms already.
#[allow(dead_code)]
pub fn too_many_rooms(max: usize) -> Value {
    error(format!("this relay is full ({max} rooms); try again later"))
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
    /// Rejoin secrets this player holds (from earlier `welcome`s): a hello
    /// with one of a started room's secrets takes that seat back. A hello
    /// may send one secret or a list of them.
    pub rejoin: Vec<String>,
    /// When rejoining: the first tick whose inputs the player still needs
    /// (0, the whole log, for a player starting over).
    pub from: u64,
    /// The player's account, on a relay with accounts.
    pub account: Option<Account>,
    /// What the player says about themselves (`check_meta`), untrusted.
    pub meta: Map<String, Value>,
    /// The YS runtime the player's engine runs games on (`runtime_of`).
    /// Players on different runtimes can't share a room: their states would
    /// drift apart (the desync check would stop the game at once).
    pub runtime: String,
    /// How the player's game keeps the machines together (`netcode_of`).
    pub netcode: String,
    /// The id of the game's package files (src/packages/package.rs `Lock::id`), ""
    /// when it has none or the engine doesn't say (before 0.3).
    pub packs: String,
    /// `seats: open` (#485): the room starts with `players` and takes
    /// players in and lets them go while it plays, up to this many seats.
    /// None for fixed seats, the default (and every client from before).
    pub open: Option<usize>,
    /// A spectator (`watch: true`): they take no seat and send no input,
    /// and get the room's `start`, its log and every message the players
    /// get, from any room that plays (`Room::watch`).
    pub watch: bool,
}

/// The most seats a room has, fixed or open.
pub const MAX_SEATS: usize = 16;

/// The most spectators one room takes at once.
pub const MAX_WATCHERS: usize = 32;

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
    if room.len() > MAX_NAME_BYTES || s("game").len() > MAX_NAME_BYTES {
        return Err(error(format!("room names and game titles can be at most {MAX_NAME_BYTES} bytes long online")));
    }
    if room == LOBBY_PATH {
        return Err(error(format!("{LOBBY_PATH} is the lobby, not a room; pick another room name")));
    }
    let meta = check_meta(hello.get("meta")).map_err(error)?;
    let players = n("players", 2).clamp(1, MAX_SEATS as u64) as usize;
    let open = match s("seats").as_str() {
        "open" => Some((n("max", MAX_SEATS as u64) as usize).clamp(players, MAX_SEATS)),
        "" | "fixed" => None,
        other => return Err(error(format!("seats is open or fixed, not {other:?}"))),
    };
    Ok(Hello {
        room,
        players,
        delay: n("delay", DEFAULT_DELAY).min(60),
        game: s("game"),
        private: hello.get("private").and_then(Value::as_bool).unwrap_or(false),
        password: s("password"),
        rejoin: match hello.get("rejoin") {
            Some(Value::String(r)) => vec![r.clone()],
            Some(Value::Array(rs)) => rs.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            _ => vec![],
        },
        from: n("from", 0),
        account,
        meta,
        runtime: runtime_of(hello),
        netcode: netcode_of(hello),
        packs: s("packs").chars().take(64).collect(),
        open,
        watch: hello.get("watch").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// How a game keeps the machines together online: "lockstep", or
/// "rollback" for a game whose `config()` says `netcode: rollback` (plan
/// D7). Clients from before rollback, and lockstep games, don't say.
fn netcode_of(msg: &Value) -> String {
    match msg.get("netcode").and_then(Value::as_str) {
        Some(n) if !n.is_empty() => n.to_string(),
        _ => "lockstep".to_string(),
    }
}

/// The YS runtime a client runs games on: "libys" (libys and ys.wasm, both
/// Glojure) or "ysc <version>". Clients from before ysc don't say: libys.
fn runtime_of(msg: &Value) -> String {
    match msg.get("runtime").and_then(Value::as_str) {
        Some(r) if !r.is_empty() => r.to_string(),
        _ => "libys".to_string(),
    }
}

//--------------------------------------------------------------------- lobby

/// A checked `list`: the game to list rooms for ("" for every game), and
/// on a relay with accounts, who asks (the `rooms` answer says so).
#[derive(Debug, Clone, PartialEq)]
pub struct List {
    pub game: String,
    pub account: Option<Account>,
    /// The asker's YS runtime: only rooms on it are listed.
    pub runtime: String,
    /// The id of the asker's package files (see `Hello::packs`): rooms
    /// that play with other ones are left out, since joining them fails.
    pub packs: String,
    /// `watch: true`: also list rooms nobody can sit in now but anyone may
    /// watch (a fixed room that plays, a full open room).
    pub watch: bool,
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
    Ok(List {
        game: s("game"),
        account,
        runtime: runtime_of(list),
        packs: s("packs").chars().take(64).collect(),
        watch: list.get("watch").and_then(Value::as_bool).unwrap_or(false),
    })
}

/// The `rooms` answer to a `list`: the listed rooms (see `Room::listing`)
/// of its game (every game when it is ""), on the asker's runtime and with
/// package files the asker can join with (`Room::other_packs`), sorted by
/// name, and the asker's account when they have one.
pub fn rooms_message(listed: impl IntoIterator<Item = Value>, list: &List) -> Value {
    let game = list.game.as_str();
    let mut rooms: Vec<Value> = listed
        .into_iter()
        .filter(|r| game.is_empty() || r.get("game").and_then(Value::as_str) == Some(game))
        .filter(|r| r.get("runtime").and_then(Value::as_str).unwrap_or("libys") == list.runtime)
        .filter(|r| {
            let packs = r.get("packs").and_then(Value::as_str).unwrap_or("");
            packs.is_empty() || list.packs.is_empty() || packs == list.packs
        })
        // Rooms to watch only, for a lobby that asked for them.
        .filter(|r| list.watch || r.get("full") != Some(&Value::Bool(true)))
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

/// One seat in a room.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Seat {
    /// The player's socket is open.
    pub connected: bool,
    /// The secret that takes this seat back after a disconnect (`rejoin`
    /// in `welcome`). Every seat gets a new one.
    pub secret: String,
    /// While a started game holds the seat for a player who went away: when
    /// it gives up on them (milliseconds, on the relay's clock).
    pub away_until: Option<u64>,
}

impl Seat {
    /// Somebody sits here, or may come back to.
    pub fn taken(&self) -> bool {
        self.connected || self.away_until.is_some()
    }

    /// Whether this hello may take the seat back: on a relay with accounts,
    /// the account the seat was played with (`account`), and everywhere the
    /// seat's secret (the only way on a relay without accounts).
    pub fn claimed_by(&self, hello: &Hello, account: Option<&Account>) -> bool {
        let by_account = account.zip(hello.account.as_ref()).is_some_and(|(a, b)| a.id == b.id);
        let by_secret = !self.secret.is_empty() && hello.rejoin.iter().any(|r| *r == self.secret);
        by_account || by_secret
    }
}

/// One room: its settings (from the first player in), whether it started,
/// and who sits where.
#[derive(Debug, Clone, PartialEq)]
pub struct Room {
    pub players: usize,
    pub delay: u64,
    pub game: String,
    pub started: bool,
    /// By player number.
    pub seats: Vec<Seat>,
    /// Not in the lobby's list (see `Hello`).
    pub private: bool,
    /// What every player after the first must send ("" for none).
    pub password: String,
    /// The seed the room started with, for players who rejoin.
    pub seed: Option<u64>,
    /// By player number: who sits (or sat) there, on a relay with accounts.
    /// A seat freed before the start forgets its account; after the start
    /// it remembers who played it.
    pub accounts: Vec<Option<Account>>,
    /// By player number: each seat's `meta` from its hello (empty for
    /// none). Kept like `accounts`: a rejoin keeps the seat's.
    pub metas: Vec<Map<String, Value>>,
    /// The YS runtime of the player who opened it (see `Hello::runtime`).
    pub runtime: String,
    /// The netcode of the player who opened it (see `Hello::netcode`).
    pub netcode: String,
    /// The package files of the player who opened it (see `Hello::packs`).
    pub packs: String,
    /// Open seats (see `Hello::open`): at most this many.
    pub open: Option<usize>,
    /// An open room's `start`, as everyone got it when it started: a player
    /// who joins later (or comes back) starts from the same one, so every
    /// machine's `init` sees the same `env.net`.
    pub start: Option<Value>,
}

/// A player just sat down: their number, their `welcome`, and the `start`
/// for everyone when they were the last one the room waited for.
#[derive(Debug)]
pub struct Seated {
    pub me: usize,
    pub welcome: Value,
    pub start: Option<Value>,
    /// Set when the player took their seat back in a started game.
    pub rejoined: Option<Rejoined>,
}

/// A player came back to a started game. The relay sends them `welcome`,
/// then `start` (for them alone), then the room's logged inputs from
/// `from` on, and tells the others `back`.
#[derive(Debug)]
pub struct Rejoined {
    pub start: Value,
    /// For the others; None when the old connection had not closed yet
    /// (the others never heard it was away).
    pub back: Option<Value>,
    /// The seat's old connection is still open: close it, it is stale.
    /// (The native relay replaces it by seat, without asking.)
    #[allow(dead_code)]
    pub took_over: bool,
    pub from: u64,
    /// A new player in a started open room, not one coming back: `back` is
    /// their `joined`, which `Room::seat_logged` stamps with its tick.
    pub joined: bool,
}

/// A spectator came in (`Room::watch`). The relay sends them `welcome`, and
/// when the room plays, `start` and the logged messages from `from` on;
/// after that, everything it sends the players. Nobody else hears of them.
#[derive(Debug)]
pub struct Watching {
    pub welcome: Value,
    /// The room's `start`, when it plays already (otherwise it comes to
    /// them with everyone's).
    pub start: Option<Value>,
    pub from: u64,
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
            seed: None,
            accounts: vec![],
            metas: vec![],
            runtime: hello.runtime.clone(),
            netcode: hello.netcode.clone(),
            packs: hello.packs.clone(),
            open: hello.open,
            start: None,
        }
    }

    fn start_message(&self) -> Value {
        if let Some(start) = &self.start {
            return start.clone();
        }
        let mut start = json!({"type": "start", "seed": self.seed.unwrap_or(0), "players": self.players, "delay": self.delay});
        // An open room: `players` is every seat it may have, and `seated`
        // who sits now (the rest join later, by `joined` messages).
        if let Some(max) = self.open {
            start["players"] = json!(max);
            start["seats"] = json!("open");
            start["seated"] = json!((0..self.seats.len()).filter(|&i| self.seats[i].taken()).collect::<Vec<_>>());
        }
        if let Some(accounts) = self.accounts_json() {
            start["accounts"] = accounts;
        }
        if let Some(meta) = self.metas_json() {
            start["meta"] = meta;
        }
        // Lockstep rooms say nothing, as before rollback.
        if self.netcode != "lockstep" {
            start["netcode"] = json!(self.netcode);
        }
        start
    }

    /// Somebody left a started game for good: it cannot go on. (An open
    /// room goes on without them.)
    pub fn over(&self) -> bool {
        self.open.is_none() && self.started && self.seats.iter().any(|s| !s.taken())
    }

    /// `seat`, for a relay that keeps `log`: a player who comes back gets
    /// `resume` in their welcome, and a player who joins a started open
    /// room gets their `joined` stamped with its tick (`stamp`) and logged,
    /// so they replay it too. An open room whose log grew too big takes
    /// nobody new: they could not catch up.
    pub fn seat_logged(
        &mut self,
        name: &str,
        hello: &Hello,
        log: &mut Log,
        seed: impl FnOnce() -> u64,
        secret: impl FnOnce() -> String,
    ) -> Result<Seated, Value> {
        if self.open.is_some() && self.started && log.full {
            return Err(error(format!("room {name} has played too long for anyone to join it now")));
        }
        let mut seated = self.seat(name, hello, seed, secret)?;
        let me = seated.me;
        if let Some(r) = &mut seated.rejoined {
            if r.joined
                && let Some(back) = &mut r.back {
                self.stamp(log, back);
            }
            seated.welcome["resume"] = json!(log.resume(me, self.delay));
        }
        Ok(seated)
    }

    /// A `joined` or `left` (a player came into or left a started open
    /// room): give it the tick it takes effect on, and log it, so a player
    /// who joins later replays it. Every other message stays as it is.
    ///
    /// No machine can have run that tick yet: it is one the relay has not
    /// passed on every player's input for (and none from the player who
    /// left, or joined). The relay's messages to a player keep their order,
    /// so each player hears of the change before any input that could let
    /// them run that tick. (That is also why open rooms play without
    /// WebTransport datagrams, which could overtake it.) A leaving player's
    /// tick is the first one they sent no input for; a joining player's is
    /// the first one the others have not all sent theirs for, and never
    /// before their seat's last player left.
    pub fn stamp(&self, log: &mut Log, msg: &mut Value) {
        let Some(p) = msg.get("player").and_then(Value::as_u64).map(|p| p as usize) else { return };
        let tick = match msg.get("type").and_then(Value::as_str) {
            Some("left") => log.resume(p, self.delay),
            Some("joined") => {
                let others = (0..self.seats.len()).filter(|&i| i != p && self.seats[i].taken()).map(|i| log.resume(i, self.delay)).min();
                others.unwrap_or(0).max(log.resume(p, self.delay))
            }
            _ => return,
        };
        msg["tick"] = json!(tick);
        msg["n"] = json!(log.notes());
        log.note(p, tick, encode(msg));
    }

    /// Seat a player, or say why not (`Err` is the `error` message). When
    /// the room fills, it starts with `seed()`. Each seat gets a rejoin
    /// secret from `secret()`. A hello holding the secret of a seat in a
    /// started game takes that seat back (preferring a seat that is away
    /// over one whose connection still looks open).
    pub fn seat(
        &mut self,
        name: &str,
        hello: &Hello,
        seed: impl FnOnce() -> u64,
        secret: impl FnOnce() -> String,
    ) -> Result<Seated, Value> {
        // A player coming back on another runtime (say, restarted on
        // another engine version) can't take their seat back: they would desync.
        if !hello.rejoin.is_empty() && self.runtime != hello.runtime {
            return Err(self.other_runtime(name, hello));
        }
        if !hello.rejoin.is_empty() && self.netcode != hello.netcode {
            return Err(self.other_netcode(name, hello));
        }
        if !hello.rejoin.is_empty() && self.other_packs(hello) {
            return Err(self.other_packs_error(name, hello));
        }
        if self.open.is_some() != hello.open.is_some() {
            return Err(self.other_seats(name));
        }
        if self.started && !self.over() && self.game == hello.game {
            let claimed = |away: bool| {
                (0..self.seats.len()).find(|&i| {
                    let s = &self.seats[i];
                    s.taken() && s.claimed_by(hello, self.accounts.get(i).and_then(Option::as_ref)) && (s.away_until.is_some() == away)
                })
            };
            // In an open room, a fresh start (from 0) with a secret this
            // machine kept takes back only a seat that is away: the seat's
            // player may be another window on the same machine, still
            // playing. (A reconnect, from past 0, takes over as before.)
            let takeover = self.open.is_none() || hello.from > 0;
            if let Some(me) = claimed(true).or_else(|| takeover.then(|| claimed(false)).flatten()) {
                return Ok(self.reclaim(name, me, hello.from));
            }
        }
        // A reconnecting player (`from` past the start) whose game this room
        // no longer has, because the relay restarted or the game ended: say
        // so, rather than seating them in a new game of the same name.
        if !self.started && hello.from > 0 && !hello.rejoin.is_empty() {
            return Err(error(format!("room {name} has no game to go back to; your seat there is gone")));
        }
        // A seat freed by someone who left before the start (or, in an
        // open room, at any time) is taken again.
        let free = self.seats.iter().position(|s| !s.taken());
        // An open room takes newcomers while it plays, up to its size.
        let joining = self.started && self.open.is_some();
        if self.started && !hello.rejoin.is_empty() && (!joining || hello.from > 0) {
            return Err(error(format!("room {name} is full or already playing, and your seat there is gone")));
        }
        let size = if joining { self.open.unwrap_or(self.players) } else { self.players };
        if joining && free.is_none() && self.seats.len() >= size {
            return Err(error(format!("room {name} is full ({size} players); pick another room name")));
        }
        if (self.started && !joining) || (free.is_none() && self.seats.len() >= size) {
            return Err(error(format!("room {name} is full or already playing; pick another room name")));
        }
        if self.game != hello.game {
            return Err(error(format!("room {name} is playing {:?}, not {:?}", self.game, hello.game)));
        }
        if self.runtime != hello.runtime {
            return Err(self.other_runtime(name, hello));
        }
        if self.netcode != hello.netcode {
            return Err(self.other_netcode(name, hello));
        }
        if self.other_packs(hello) {
            return Err(self.other_packs_error(name, hello));
        }
        if self.password != hello.password {
            let why = if hello.password.is_empty() { "needs a password" } else { "has another password" };
            return Err(error(format!("room {name} {why}")));
        }
        if let Some(a) = &hello.account
            && self.seats.iter().zip(&self.accounts).any(|(s, b)| s.connected && b.as_ref().is_some_and(|b| b.id == a.id)) {
            return Err(error(format!("{} is already in room {name}", a.name)));
        }
        let seat = Seat { connected: true, secret: secret(), away_until: None };
        let me = match free {
            Some(i) => i,
            None => {
                self.seats.push(Seat::default());
                self.seats.len() - 1
            }
        };
        self.seats[me] = seat;
        self.accounts.resize(self.seats.len(), None);
        self.accounts[me] = hello.account.clone();
        self.metas.resize(self.seats.len(), Map::new());
        self.metas[me] = hello.meta.clone();
        let mut welcome = json!({"type": "welcome", "player": me, "players": self.players, "room": name,
            "rejoin": self.seats[me].secret});
        if let Some(a) = &hello.account {
            welcome["account"] = a.to_json();
        }
        if joining {
            // They catch up as a player who came back does: the room's
            // start, then its log, in which their own `joined` says from
            // which tick on their input counts.
            welcome["joined"] = json!(true);
            let mut joined = json!({"type": "joined", "player": me});
            if !hello.meta.is_empty() {
                joined["meta"] = Value::Object(hello.meta.clone());
            }
            if let Some(a) = &hello.account {
                joined["account"] = a.to_json();
            }
            let rejoined = Rejoined { start: self.start_message(), back: Some(joined), took_over: false, from: 0, joined: true };
            return Ok(Seated { me, welcome, start: None, rejoined: Some(rejoined) });
        }
        let start = (self.seated() == self.players).then(|| {
            self.started = true;
            self.seed = Some(seed() % 2147483648);
            let start = self.start_message();
            if self.open.is_some() {
                self.start = Some(start.clone());
            }
            start
        });
        Ok(Seated { me, welcome, start, rejoined: None })
    }

    /// Let a spectator in (`Hello::watch`), with `watchers` already
    /// watching, or say why not. They may come before the start or at any
    /// time after it, to a room with fixed or open seats, but only to a room
    /// somebody opened, and with the game, runtime, netcode, packages, seats
    /// and password the players need. A spectator of a game already playing
    /// replays it from the log, so a room whose log grew too big takes none.
    /// A spectator coming back after a drop (`from` past 0) gets the log
    /// from there.
    ///
    /// Their welcome says `watching: true` and has no player number; when
    /// the room plays, `resume` says up to which tick the log replays (the
    /// first one some player's input is not in yet).
    pub fn watch(&self, name: &str, hello: &Hello, log: &Log, watchers: usize) -> Result<Watching, Value> {
        if self.is_empty() {
            return Err(error(format!("room {name} has no game to watch")));
        }
        if self.game != hello.game {
            return Err(error(format!("room {name} is playing {:?}, not {:?}", self.game, hello.game)));
        }
        if self.runtime != hello.runtime {
            return Err(self.other_runtime(name, hello));
        }
        if self.netcode != hello.netcode {
            return Err(self.other_netcode(name, hello));
        }
        if self.other_packs(hello) {
            return Err(self.other_packs_error(name, hello));
        }
        if self.open.is_some() != hello.open.is_some() {
            return Err(self.other_seats(name));
        }
        if self.password != hello.password {
            let why = if hello.password.is_empty() { "needs a password" } else { "has another password" };
            return Err(error(format!("room {name} {why}")));
        }
        if watchers >= MAX_WATCHERS {
            return Err(error(format!("room {name} has as many spectators as it takes ({MAX_WATCHERS})")));
        }
        if self.started && log.full {
            return Err(error(format!("room {name} has played too long for anyone to watch it now")));
        }
        let mut welcome = json!({"type": "welcome", "watching": true, "players": self.players, "room": name});
        if let Some(a) = &hello.account {
            welcome["account"] = a.to_json();
        }
        if !self.started {
            return Ok(Watching { welcome, start: None, from: 0 });
        }
        welcome["resume"] = json!(self.frontier(log));
        Ok(Watching { welcome, start: Some(self.start_message()), from: hello.from })
    }

    /// The first tick some seated player's input has not reached the relay
    /// for: every tick before it is in the log.
    fn frontier(&self, log: &Log) -> u64 {
        let seated = (0..self.seats.len()).filter(|&i| self.seats[i].taken());
        seated.map(|i| log.resume(i, self.delay)).min().unwrap_or_else(|| log.resume(0, self.delay))
    }

    /// The refusal for a player whose game has fixed seats in a room with
    /// open ones, or the other way round.
    fn other_seats(&self, name: &str) -> Value {
        let (ours, theirs) = if self.open.is_some() { ("open", "fixed") } else { ("fixed", "open") };
        error(format!("room {name} has {ours} seats and your game has {theirs} ones; everyone in a room needs the same version of the game"))
    }

    /// The refusal for a player whose YS runtime is not the room's.
    fn other_runtime(&self, name: &str, hello: &Hello) -> Value {
        error(format!(
            "room {name} plays on the {} YS runtime and your engine runs {}; everyone in a room \
             needs the same one (the same gay-engine version)",
            self.runtime, hello.runtime
        ))
    }

    /// The refusal for a player whose game keeps in step another way (two
    /// versions of a game, one with `netcode: rollback`).
    fn other_netcode(&self, name: &str, hello: &Hello) -> Value {
        error(format!(
            "room {name} plays with {} netcode and your game uses {}; everyone in a room needs \
             the same version of the game",
            self.netcode, hello.netcode
        ))
    }

    /// Whether the player's package files are not the room's. Only when
    /// both say: an engine from before 0.3 and a game without packages say
    /// nothing, and play as before.
    fn other_packs(&self, hello: &Hello) -> bool {
        !self.packs.is_empty() && !hello.packs.is_empty() && self.packs != hello.packs
    }

    /// The refusal for a player whose packages are not the room's.
    fn other_packs_error(&self, name: &str, hello: &Hello) -> Value {
        error(format!(
            "room {name} plays with packages {} and your game has {}; everyone in a room needs \
             the same plugins.lock and plugins/ (gay pkg install, or the same version of the game)",
            self.packs, hello.packs
        ))
    }

    fn reclaim(&mut self, name: &str, me: usize, from: u64) -> Seated {
        let seat = &mut self.seats[me];
        let took_over = seat.connected;
        seat.connected = true;
        seat.away_until = None;
        let mut welcome = json!({"type": "welcome", "player": me, "players": self.players, "room": name,
            "rejoin": seat.secret, "rejoined": true});
        if let Some(a) = self.accounts.get(me).and_then(Option::as_ref) {
            welcome["account"] = a.to_json();
        }
        let back = (!took_over).then(|| json!({"type": "back", "player": me}));
        let rejoined = Rejoined { start: self.start_message(), back, took_over, from, joined: false };
        Seated { me, welcome, start: None, rejoined: Some(rejoined) }
    }

    /// A player's connection closed. In a started game that can still go
    /// on, the seat is held for `grace_ms` and the others hear `away`;
    /// otherwise (or with a grace of 0) the player left, and the others hear
    /// `leave`. None when there is nobody to tell about.
    pub fn disconnect(&mut self, me: usize, now_ms: u64, grace_ms: u64) -> Option<Value> {
        let hold = self.started && grace_ms > 0 && !self.over();
        let seat = self.seats.get_mut(me).filter(|s| s.connected)?;
        if !hold {
            return self.leave(me);
        }
        seat.connected = false;
        seat.away_until = Some(now_ms + grace_ms);
        Some(json!({"type": "away", "player": me, "seconds": grace_ms.div_ceil(1000)}))
    }

    /// Give up on players who did not come back in time: the `leave`
    /// messages for the others. Once one player is gone the game is over,
    /// so every other away seat goes too. (In an open room the others
    /// play on, and each away seat has its own time; see `leave`.)
    pub fn expire(&mut self, now_ms: u64) -> Vec<Value> {
        let mut out = vec![];
        for i in 0..self.seats.len() {
            if self.seats[i].away_until.is_some_and(|t| t <= now_ms) {
                out.extend(self.leave(i));
            }
        }
        if !out.is_empty() && self.open.is_none() {
            for i in 0..self.seats.len() {
                if self.seats[i].away_until.is_some() {
                    out.extend(self.leave(i));
                }
            }
        }
        out
    }

    /// When the next held seat runs out, if any is held (for a relay that
    /// sets an alarm; the native relay starts a timer per seat).
    #[allow(dead_code)]
    pub fn next_deadline(&self) -> Option<u64> {
        self.seats.iter().filter_map(|s| s.away_until).min()
    }

    /// A player left: free their seat and return the `leave` for the others.
    /// A player who leaves a started open room frees the seat for someone
    /// new, and the others hear `left` instead (which `stamp` gives a
    /// tick): their game goes on.
    pub fn leave(&mut self, me: usize) -> Option<Value> {
        let seat = self.seats.get_mut(me).filter(|s| s.taken())?;
        *seat = Seat::default();
        let open = self.started && self.open.is_some();
        if (!self.started || open)
            && let Some(a) = self.accounts.get_mut(me) {
            *a = None;
        }
        if (!self.started || open)
            && let Some(m) = self.metas.get_mut(me) {
            m.clear();
        }
        Some(json!({"type": if open { "left" } else { "leave" }, "player": me}))
    }

    /// Every seat's account by player number (`{id, name}`, or null for a
    /// seat without one), or None when nobody has one (a relay without
    /// accounts), so those relays send exactly what they always did.
    pub fn accounts_json(&self) -> Option<Value> {
        self.accounts.iter().any(Option::is_some).then(|| {
            Value::Array((0..self.seats.len()).map(|i| self.account_json(i)).collect())
        })
    }

    /// Every seat's `meta` by player number (`{}` for none), or None when
    /// nobody sent one, so rooms without meta send what they always did.
    pub fn metas_json(&self) -> Option<Value> {
        self.metas.iter().any(|m| !m.is_empty()).then(|| {
            Value::Array((0..self.seats.len()).map(|i| Value::Object(self.metas.get(i).cloned().unwrap_or_default())).collect())
        })
    }

    fn account_json(&self, i: usize) -> Value {
        self.accounts.get(i).cloned().flatten().map_or(Value::Null, |a| a.to_json())
    }

    /// How many players are connected.
    pub fn seated(&self) -> usize {
        self.seats.iter().filter(|s| s.connected).count()
    }

    /// The room as the lobby lists it, or None when it is not listed: it
    /// is private, or nobody is in it. A room nobody can sit in now (a
    /// fixed room that started, a full open room) has `full: true`: only a
    /// lobby that asks for rooms to watch gets it (`rooms_message`).
    /// `locked` says the room needs a password.
    /// An open room is listed while it has a free seat, started or not,
    /// with `open: true`, `max` and `started`.
    pub fn listing(&self, name: &str) -> Option<Value> {
        let full = self.open.is_some_and(|max| self.seats.iter().filter(|s| s.taken()).count() >= max);
        if self.private || self.seated() == 0 {
            return None;
        }
        let mut l = json!({"room": name, "game": self.game, "players": self.players, "seated": self.seated(),
            "delay": self.delay, "locked": !self.password.is_empty(), "runtime": self.runtime});
        if !self.packs.is_empty() {
            l["packs"] = json!(self.packs);
        }
        if let Some(max) = self.open {
            l["open"] = json!(true);
            l["max"] = json!(max);
            l["started"] = json!(self.started);
        }
        if self.started && self.open.is_none() {
            l["started"] = json!(true);
        }
        if full || (self.started && self.open.is_none()) {
            l["full"] = json!(true);
        }
        // On a relay with accounts: who is waiting there.
        let names: Vec<Value> = (0..self.seats.len())
            .filter(|&i| self.seats[i].connected)
            .filter_map(|i| self.accounts.get(i).cloned().flatten().map(|a| json!(a.name)))
            .collect();
        if !names.is_empty() {
            l["names"] = json!(names);
        }
        Some(l)
    }

    /// Nobody is left, or coming back: the room can go.
    pub fn is_empty(&self) -> bool {
        !self.seats.iter().any(Seat::taken)
    }

    /// The room as JSON, for a relay that must store it (a Durable Object
    /// forgets its memory while it hibernates). The native relay keeps its
    /// rooms in memory and does not need these.
    #[allow(dead_code)]
    pub fn to_json(&self) -> Value {
        let seats: Vec<Value> = self
            .seats
            .iter()
            .map(|s| json!({"connected": s.connected, "secret": s.secret, "away_until": s.away_until}))
            .collect();
        let mut v = json!({"players": self.players, "delay": self.delay, "game": self.game, "started": self.started,
            "seats": seats, "private": self.private, "password": self.password, "seed": self.seed,
            "runtime": self.runtime, "netcode": self.netcode});
        if !self.packs.is_empty() {
            v["packs"] = json!(self.packs);
        }
        if let Some(max) = self.open {
            v["open"] = json!(max);
        }
        if let Some(start) = &self.start {
            v["start"] = start.clone();
        }
        if let Some(a) = self.accounts_json() {
            v["accounts"] = a;
        }
        if let Some(m) = self.metas_json() {
            v["meta"] = m;
        }
        v
    }

    #[allow(dead_code)]
    pub fn from_json(v: &Value) -> Option<Room> {
        let seat = |s: &Value| match s {
            // Rooms stored before rejoining: whether the seat was taken.
            Value::Bool(b) => Seat { connected: *b, ..Seat::default() },
            _ => Seat {
                connected: s.get("connected").and_then(Value::as_bool).unwrap_or(false),
                secret: s.get("secret").and_then(Value::as_str).unwrap_or("").to_string(),
                away_until: s.get("away_until").and_then(Value::as_u64),
            },
        };
        Some(Room {
            players: v.get("players")?.as_u64()? as usize,
            delay: v.get("delay")?.as_u64()?,
            game: v.get("game")?.as_str()?.to_string(),
            started: v.get("started")?.as_bool()?,
            seats: v.get("seats")?.as_array()?.iter().map(seat).collect(),
            // Rooms stored before the lobby have neither.
            private: v.get("private").and_then(Value::as_bool).unwrap_or(false),
            password: v.get("password").and_then(Value::as_str).unwrap_or("").to_string(),
            seed: v.get("seed").and_then(Value::as_u64),
            // Rooms stored before ysc: libys.
            runtime: v.get("runtime").and_then(Value::as_str).unwrap_or("libys").to_string(),
            // Rooms stored before rollback: lockstep.
            netcode: netcode_of(v),
            // Rooms stored before 0.3, or of a game without packages: none.
            packs: v.get("packs").and_then(Value::as_str).unwrap_or("").to_string(),
            // Rooms stored before open seats: fixed ones.
            open: v.get("open").and_then(Value::as_u64).map(|m| m as usize),
            start: v.get("start").filter(|s| s.is_object()).cloned(),
            // Nor do rooms on a relay without accounts.
            accounts: match v.get("accounts").and_then(Value::as_array) {
                Some(a) => a.iter().map(Account::from_json).collect(),
                None => vec![None; v.get("seats")?.as_array()?.len()],
            },
            // Nor rooms stored before meta, or where nobody sent one.
            metas: match v.get("meta").and_then(Value::as_array) {
                Some(m) => m.iter().map(|x| x.as_object().cloned().unwrap_or_default()).collect(),
                None => vec![Map::new(); v.get("seats")?.as_array()?.len()],
            },
        })
    }
}

//----------------------------------------------------------------------- log

/// Every input a started room forwarded, in order, so a player who comes
/// back can replay the game from the start (games are deterministic, so
/// the inputs are all it takes). Each entry is the forwarded message as
/// sent, with its sender and tick. An open room's `joined` and `left` go
/// in too (`note`), as the sender `NOTE`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Log {
    entries: Vec<(usize, u64, String)>,
    bytes: usize,
    /// By player: one past the tick of their last logged input. Kept
    /// when the log is dropped (`give_up`), for `Room::stamp`.
    next: Vec<u64>,
    /// How many `joined` and `left` went in (each has its number, `n`),
    /// also kept when the log is dropped.
    notes: u64,
    /// It grew past `MAX_LOG_BYTES` and was dropped: nobody can rejoin.
    pub full: bool,
}

/// The sender of a logged `joined` or `left` (`Log::note`): the relay.
pub const NOTE: usize = usize::MAX;

impl Log {
    /// Keep a forwarded input.
    pub fn record(&mut self, player: usize, tick: u64, text: String) {
        if player == NOTE {
            self.notes += 1;
        } else {
            self.bump(player, tick + 1);
        }
        if self.full {
            return;
        }
        self.bytes += text.len();
        if self.bytes > MAX_LOG_BYTES {
            self.give_up();
            return;
        }
        self.entries.push((player, tick, text));
    }

    /// The number the next `joined` or `left` gets: clients that hear one
    /// again (a log replayed after a rejoin) know it by its number.
    pub fn notes(&self) -> u64 {
        self.notes
    }

    fn bump(&mut self, player: usize, next: u64) {
        if player >= MAX_SEATS {
            return;
        }
        if self.next.len() <= player {
            self.next.resize(player + 1, 0);
        }
        self.next[player] = self.next[player].max(next);
    }

    /// Keep an open room's `joined` or `left` for `player`, which takes
    /// effect on `tick` (`Room::stamp`). Their seat's inputs count from
    /// there on: whoever sits there next joins on this tick or later.
    pub fn note(&mut self, player: usize, tick: u64, text: String) {
        self.bump(player, tick);
        self.record(NOTE, tick, text);
    }

    /// The first tick whose input the relay still needs from `player` (the
    /// first `delay` ticks are nobody's: everyone starts with nothing pressed).
    pub fn resume(&self, player: usize, delay: u64) -> u64 {
        self.next.get(player).copied().unwrap_or(0).max(delay)
    }

    /// The logged messages for ticks from `from` on, oldest first, and
    /// every `joined` and `left` (a client takes each one once).
    pub fn replay(&self, from: u64) -> impl Iterator<Item = &str> {
        self.entries.iter().filter(move |e| e.1 >= from || e.0 == NOTE).map(|e| e.2.as_str())
    }

    /// The size of the logged messages, in bytes.
    #[allow(dead_code)]
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Drop the log for good (a relay short of memory): from now on nobody
    /// can rejoin this room.
    pub fn give_up(&mut self) {
        *self = Log { full: true, next: std::mem::take(&mut self.next), notes: self.notes, ..Log::default() };
    }

    /// How many entries there are (for a relay that stores them in parts).
    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Entries `from..` as JSON, `[[player, tick, text], ...]`, to store.
    #[allow(dead_code)]
    pub fn to_json(&self, from: usize) -> Value {
        let part: Vec<Value> = self.entries.get(from..).unwrap_or(&[]).iter().map(|(p, t, m)| json!([p, t, m])).collect();
        Value::Array(part)
    }

    /// Entries from `from` on, as `to_json` stores them, but only as many
    /// as fit in about `max_bytes` (at least one): the part, and how many
    /// entries it holds.
    #[allow(dead_code)]
    pub fn part(&self, from: usize, max_bytes: usize) -> (Value, usize) {
        let rest = self.entries.get(from..).unwrap_or(&[]);
        let mut size = 0;
        let n = rest
            .iter()
            .take_while(|(_, _, m)| {
                size += m.len() + 32;
                size <= max_bytes
            })
            .count()
            .max(rest.len().min(1));
        let part: Vec<Value> = rest[..n].iter().map(|(p, t, m)| json!([p, t, m])).collect();
        (Value::Array(part), n)
    }

    /// Add entries stored with `to_json`.
    #[allow(dead_code)]
    pub fn extend_json(&mut self, part: &Value) {
        for e in part.as_array().into_iter().flatten() {
            if let (Some(p), Some(t), Some(m)) = (e[0].as_u64(), e[1].as_u64(), e[2].as_str()) {
                let p = usize::try_from(p).unwrap_or(NOTE);
                // A note sets where its seat's inputs count from.
                if p == NOTE
                    && let Some(seat) = decode(m).ok().and_then(|v| v.get("player").and_then(Value::as_u64)) {
                    self.bump(seat as usize, t);
                }
                self.record(p, t, m.to_string());
            }
        }
    }
}

//----------------------------------------------------------------------- lag

/// Test lag (`serve --lag MS --jitter MS [--lag-seed N]`, or the Worker's
/// `LAG_MS` / `JITTER_MS` under `wrangler dev`): the relay holds what it
/// sends a seated player for `ms` give or take `jitter` milliseconds, to
/// try netcode on a bad network from one machine. Off (both 0) by default.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Lag {
    pub ms: u64,
    pub jitter: u64,
    /// Seeds each connection's jitter (`LagRng`), so a run can be repeated.
    pub seed: u64,
}

/// The most `Lag::ms` and `Lag::jitter` may each be: a held message stays in
/// the relay's memory, so a typo like `--lag 100000` should not hold a
/// minute and a half of a room's traffic.
pub const MAX_LAG_MS: u64 = 10_000;

impl Lag {
    pub fn is_off(&self) -> bool {
        self.ms == 0 && self.jitter == 0
    }

    /// This lag with `ms` and `jitter` each at most `MAX_LAG_MS` (the
    /// Worker's; `serve` refuses a bigger one instead).
    #[allow(dead_code)]
    pub fn capped(self) -> Lag {
        Lag { ms: self.ms.min(MAX_LAG_MS), jitter: self.jitter.min(MAX_LAG_MS), ..self }
    }

    /// The jitter for one stream of messages (a connection, or a room's
    /// datagrams): `stream` keeps streams of one seed apart.
    pub fn rng(&self, stream: u64) -> LagRng {
        LagRng { lag: *self, state: self.seed ^ stream.wrapping_mul(0x9e37_79b9_7f4a_7c15) }
    }
}

/// The delays of one stream: each is `ms` plus a uniform pick in
/// `-jitter..=jitter`, never below 0 (splitmix64, no dependency).
#[derive(Debug, Clone)]
pub struct LagRng {
    lag: Lag,
    state: u64,
}

impl LagRng {
    /// The next message's delay, in ms.
    pub fn delay(&mut self) -> u64 {
        if self.lag.jitter == 0 {
            return self.lag.ms;
        }
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        let pick = z % (2 * self.lag.jitter + 1);
        (self.lag.ms + pick).saturating_sub(self.lag.jitter)
    }
}

/// What a relay holds for one player under test lag: messages in the order
/// they were sent, each with the time it may go out. A message never goes
/// out before one sent earlier (as on a real TCP connection, jitter only
/// bunches them up), so a later message with a shorter delay waits for the
/// one before it. Pure: the caller passes the clock, in ms.
#[derive(Debug, Clone)]
pub struct Delayed<T> {
    queue: std::collections::VecDeque<(u64, T)>,
    /// When the newest message may go out.
    last: u64,
}

impl<T> Default for Delayed<T> {
    fn default() -> Self {
        Delayed { queue: Default::default(), last: 0 }
    }
}

impl<T> Delayed<T> {
    /// Hold `item`, sent at `now`, for `delay` ms (or until the message
    /// before it goes, if that is later).
    pub fn push(&mut self, now: u64, delay: u64, item: T) {
        self.last = self.last.max(now.saturating_add(delay));
        self.queue.push_back((self.last, item));
    }

    /// The oldest message whose time has come at `now`, if any.
    pub fn pop_due(&mut self, now: u64) -> Option<T> {
        if self.queue.front()?.0 <= now { self.queue.pop_front().map(|(_, t)| t) } else { None }
    }

    /// When the oldest message may go out (None: nothing held).
    #[allow(dead_code)]
    pub fn next_due(&self) -> Option<u64> {
        self.queue.front().map(|&(due, _)| due)
    }

    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }
}

//------------------------------------------------------------------- forward

/// The messages players send each other through the relay: inputs, and the
/// desync check's state hashes (and, on a mismatch, the states themselves).
/// Clients ignore types they do not know, and relays from before `hash` and
/// `state` drop them, so the check is simply off there.
pub const FORWARDED: [&str; 3] = ["input", "hash", "state"];

/// A message to pass on to the other players.
#[derive(Debug, PartialEq)]
pub struct Forward {
    pub text: String,
    /// For an `input`: its tick, so the relay can log it.
    pub input_tick: Option<u64>,
}

/// What the relay does with a message from a seated player: an `input`,
/// `hash` or `state` goes to everyone else, stamped with the sender's
/// number; anything else is dropped (`None`).
pub fn forward(text: &str, me: usize) -> Option<Forward> {
    let mut m = decode(text).ok()?;
    let kind = m.get("type").and_then(Value::as_str).filter(|t| FORWARDED.contains(t))?.to_string();
    m["player"] = json!(me);
    let input_tick = if kind == "input" { m.get("tick").and_then(Value::as_u64) } else { None };
    Some(Forward { text: encode(&m), input_tick })
}

/// A seated player says they are leaving for good (`type: leave`): the
/// relay frees their seat at once instead of holding it for a rejoin.
pub fn says_leave(text: &str) -> bool {
    // Cheap first: inputs are most of what players send.
    text.contains("leave") && decode(text).is_ok_and(|m| m.get("type").and_then(Value::as_str) == Some("leave"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hello(game: &str) -> Hello {
        check_hello(&json!({"type": "hello", "room": "r", "players": 2, "delay": 3, "game": game, "version": VERSION}), &Gate::default(), 0)
            .unwrap()
    }

    /// Players whose package files differ (src/packages/package.rs `Lock::id`) can't
    /// share a room; a hello that doesn't say (an older engine, a game
    /// without packages) plays as before. The id survives storage.
    #[test]
    fn rooms_keep_to_one_set_of_packages() {
        let on = |packs: Option<&str>, rejoin: Option<&str>| {
            let mut h = json!({"type": "hello", "room": "r", "players": 3, "delay": 2, "game": "G", "version": VERSION});
            if let Some(p) = packs {
                h["packs"] = json!(p);
            }
            if let Some(r) = rejoin {
                h["rejoin"] = json!(r);
            }
            check_hello(&h, &Gate::default(), 0).unwrap()
        };
        assert_eq!(on(None, None).packs, "");
        let mut room = Room::new(&on(Some("aaaa"), None));
        let first = room.seat("r", &on(Some("aaaa"), None), || 1, secret).unwrap();
        let msg = room.seat("r", &on(Some("bbbb"), None), || 1, secret).unwrap_err()["message"].as_str().unwrap().to_string();
        assert!(msg.contains("packages aaaa") && msg.contains("has bbbb") && msg.contains("pkg install"), "{msg}");
        assert!(room.seat("r", &on(None, None), || 1, secret).is_ok(), "an older engine still plays");
        assert_eq!(Room::from_json(&room.to_json()).unwrap().packs, "aaaa");
        assert!(Room::new(&on(None, None)).to_json().get("packs").is_none());
        let secret0 = first.welcome["rejoin"].as_str().unwrap().to_string();
        assert!(room.seat("r", &on(Some("bbbb"), Some(&secret0)), || 1, secret).is_err());

        // The lobby lists a room only to players who could join it.
        let listed = |packs: Option<&str>| {
            let mut l = json!({"type": "list", "version": VERSION, "game": "G"});
            if let Some(p) = packs {
                l["packs"] = json!(p);
            }
            let list = check_list(&l, &Gate::default(), 0).unwrap();
            rooms_message(room.listing("r"), &list)["rooms"].as_array().unwrap().len()
        };
        assert_eq!(room.listing("r").unwrap()["packs"], "aaaa");
        assert_eq!(listed(Some("aaaa")), 1);
        assert_eq!(listed(Some("bbbb")), 0, "another set of packages can't join");
        assert_eq!(listed(None), 1, "an older engine, or a game without packages, still sees it");
        let mut plain = Room::new(&on(None, None));
        plain.seat("p", &on(None, None), || 1, secret).unwrap();
        assert!(plain.listing("p").unwrap().get("packs").is_none(), "listings stay as before without packages");
    }

    /// The first player's netcode is the room's (plan D7): a hello with
    /// another one is turned away, a rollback room says so in `start`, a
    /// lockstep room says nothing (as before rollback), and the mode
    /// survives a Durable Object's storage.
    #[test]
    fn rooms_keep_to_one_netcode() {
        let on = |nc: Option<&str>, rejoin: Option<&str>| {
            let mut h = json!({"type": "hello", "room": "r", "players": 2, "delay": 2, "game": "G", "version": VERSION});
            if let Some(nc) = nc {
                h["netcode"] = json!(nc);
            }
            if let Some(r) = rejoin {
                h["rejoin"] = json!(r);
            }
            check_hello(&h, &Gate::default(), 0).unwrap()
        };
        assert_eq!(on(None, None).netcode, "lockstep");
        let mut room = Room::new(&on(Some("rollback"), None));
        let first = room.seat("r", &on(Some("rollback"), None), || 1, secret).unwrap();
        let refused = room.seat("r", &on(None, None), || 1, secret).unwrap_err();
        let msg = refused["message"].as_str().unwrap();
        assert!(msg.contains("rollback netcode") && msg.contains("uses lockstep"), "{msg}");
        let second = room.seat("r", &on(Some("rollback"), None), || 1, secret).unwrap();
        assert!(first.start.is_none());
        assert_eq!(second.start.unwrap()["netcode"], "rollback");
        assert_eq!(Room::from_json(&room.to_json()).unwrap().netcode, "rollback");
        // Coming back with the other netcode doesn't take the seat back.
        let secret0 = first.welcome["rejoin"].as_str().unwrap().to_string();
        assert!(room.seat("r", &on(None, Some(&secret0)), || 1, secret).is_err());
        // A lockstep room's start is as it always was.
        let mut old = Room::new(&on(None, None));
        old.seat("r", &on(None, None), || 1, secret).unwrap();
        let start = old.seat("r", &on(Some("lockstep"), None), || 1, secret).unwrap().start.unwrap();
        assert!(start.get("netcode").is_none(), "{start}");
        // Rooms stored before rollback are lockstep.
        let mut v = old.to_json();
        v.as_object_mut().unwrap().remove("netcode");
        assert_eq!(Room::from_json(&v).unwrap().netcode, "lockstep");
    }

    /// Players on different YS runtimes can't share a room, and the lobby
    /// lists only rooms on the asker's runtime. A hello without one is
    /// libys (engines from before ysc).
    #[test]
    fn rooms_keep_to_one_runtime() {
        let on = |rt: Option<&str>| {
            let mut h = json!({"type": "hello", "room": "r", "players": 3, "delay": 3, "game": "G", "version": VERSION});
            if let Some(rt) = rt {
                h["runtime"] = json!(rt);
            }
            check_hello(&h, &Gate::default(), 0).unwrap()
        };
        assert_eq!(on(None).runtime, "libys");
        let mut room = Room::new(&on(Some("ysc 0.1.0")));
        room.seat("r", &on(Some("ysc 0.1.0")), || 1, secret).unwrap();
        let refused = room.seat("r", &on(None), || 1, secret).unwrap_err();
        let msg = refused["message"].as_str().unwrap();
        assert!(msg.contains("ysc 0.1.0") && msg.contains("libys") && msg.contains("gay-engine version"), "{msg}");
        let third = room.seat("r", &on(Some("ysc 0.1.0")), || 1, secret).unwrap();
        // Coming back on another runtime does not take the seat back.
        let mut back = on(None);
        back.rejoin = vec![third.welcome["rejoin"].as_str().unwrap().to_string()];
        back.from = 10;
        assert!(room.seat("r", &back, || 1, secret).unwrap_err()["message"].as_str().unwrap().contains("ysc 0.1.0"));
        assert_eq!(Room::from_json(&room.to_json()).unwrap().runtime, "ysc 0.1.0");

        let list = |rt: &str| check_list(&json!({"type": "list", "version": VERSION, "game": "G", "runtime": rt}), &Gate::default(), 0).unwrap();
        let mut open = Room::new(&on(Some("ysc 0.1.0")));
        open.seat("y", &on(Some("ysc 0.1.0")), || 1, secret).unwrap();
        assert_eq!(rooms_message(open.listing("y"), &list("ysc 0.1.0"))["rooms"].as_array().unwrap().len(), 1);
        assert_eq!(rooms_message(open.listing("y"), &list("libys"))["rooms"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn rate_allows_a_burst_then_the_average() {
        let mut r = Rate::default();
        for _ in 0..MESSAGE_BURST as usize {
            assert!(r.allow(1000, 10));
        }
        assert!(!r.allow(1000, 10), "past the burst at once");
        // A second later, another second's worth.
        for _ in 0..MESSAGES_PER_SEC as usize {
            assert!(r.allow(2000, 10));
        }
        assert!(!r.allow(2000, 10));
        // Bytes too: two of the biggest messages, then wait.
        let mut r = Rate::default();
        assert!(r.allow(0, MAX_MESSAGE_BYTES) && r.allow(0, MAX_MESSAGE_BYTES));
        assert!(!r.allow(0, MAX_MESSAGE_BYTES));
        assert!(r.allow(1000, MAX_MESSAGE_BYTES), "{} bytes a second", BYTES_PER_SEC);
        // A Durable Object keeps the buckets as JSON.
        assert_eq!(Rate::from_json(&r.to_json()), r);
        assert_eq!(Rate::from_json(&Value::Null), Rate::default());
        // 60 ticks a second with a hash each second, for an hour: fine.
        let mut r = Rate::default();
        for i in 0..3600 * 61u64 {
            assert!(r.allow(i * 1000 / 61, 300), "a normal game was cut off at message {i}");
        }
    }

    #[test]
    fn big_messages_and_long_names_are_refused() {
        let mut r = Rate::default();
        assert!(check_message(&mut r, 0, MAX_MESSAGE_BYTES).is_ok());
        let e = check_message(&mut r, 0, MAX_MESSAGE_BYTES + 1).unwrap_err();
        assert!(e["message"].as_str().unwrap().contains("too big"));
        let long = "r".repeat(MAX_NAME_BYTES + 1);
        let h = json!({"type": "hello", "room": long, "version": VERSION});
        assert!(check_hello(&h, &Gate::default(), 0).unwrap_err()["message"].as_str().unwrap().contains("at most"));
        let h = json!({"type": "hello", "room": "ok", "game": long, "version": VERSION});
        assert!(check_hello(&h, &Gate::default(), 0).is_err());
    }

    fn secret() -> String {
        "s".into()
    }

    fn all_of(game: &str) -> List {
        List { game: game.into(), account: None, runtime: "libys".into(), packs: String::new(), watch: false }
    }

    #[test]
    fn hellos_are_checked() {
        let h = json!({"type": "hello", "version": VERSION, "token": "a"});
        let want = Hello { room: "lobby".into(), players: 2, delay: 4, game: "".into(), private: false, password: "".into(), account: None, meta: Map::new(), rejoin: vec![], from: 0, runtime: "libys".into(), netcode: "lockstep".into(), packs: "".into(), open: None, watch: false };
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
        let a = r.seat("r", &hello("G"), || 1, secret).unwrap();
        assert_eq!((a.me, a.start.is_none()), (0, true));
        assert!(r.seat("r", &hello("Other"), || 1, secret).unwrap_err()["message"].as_str().unwrap().contains("Other"));
        // Leaving before the start frees the seat for the next player.
        assert_eq!(r.leave(0).unwrap()["player"], json!(0));
        assert_eq!(r.leave(0), None);
        let a = r.seat("r", &hello("G"), || 1, secret).unwrap();
        let b = r.seat("r", &hello("G"), || 2147483648 + 7, secret).unwrap();
        assert_eq!((a.me, b.me), (0, 1));
        assert_eq!(b.start.unwrap(), json!({"type": "start", "seed": 7, "players": 2, "delay": 3}));
        assert!(r.seat("r", &hello("G"), || 1, secret).unwrap_err()["message"].as_str().unwrap().contains("full"));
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
        open.seat("a", &hello("G"), || 1, secret).unwrap();
        let mut locked = Room::new(&with(json!({"password": "pw"})));
        locked.seat("b", &with(json!({"password": "pw"})), || 1, secret).unwrap();
        let mut private = Room::new(&with(json!({"private": true})));
        private.seat("c", &with(json!({"private": true})), || 1, secret).unwrap();
        let mut other = Room::new(&hello("H"));
        other.seat("d", &hello("H"), || 1, secret).unwrap();
        assert_eq!(private.listing("c"), None);
        let all = [open.listing("a"), locked.listing("b"), private.listing("c"), other.listing("d")];
        let listed = rooms_message(all.iter().rev().flatten().cloned(), &all_of("G"));
        assert_eq!(listed, json!({"type": "rooms", "rooms": [
            {"room": "a", "game": "G", "players": 2, "seated": 1, "delay": 3, "locked": false, "runtime": "libys"},
            {"room": "b", "game": "G", "players": 2, "seated": 1, "delay": 3, "locked": true, "runtime": "libys"},
        ]}));
        assert_eq!(rooms_message(all.iter().flatten().cloned(), &all_of(""))["rooms"].as_array().unwrap().len(), 3);

        // The password keeps others out; a private room is joined by name.
        let refused = locked.seat("b", &hello("G"), || 1, secret).unwrap_err();
        assert!(refused["message"].as_str().unwrap().contains("needs a password"));
        assert!(locked.seat("b", &with(json!({"password": "no"})), || 1, secret).is_err());
        assert!(locked.seat("b", &with(json!({"password": "pw"})), || 1, secret).unwrap().start.is_some());
        // A started room is listed only to a lobby that asks for rooms to watch.
        let playing = locked.listing("b").unwrap();
        assert_eq!((playing["started"].clone(), playing["full"].clone()), (json!(true), json!(true)));
        assert_eq!(rooms_message([playing.clone()], &all_of("G"))["rooms"], json!([]), "a started room is not listed");
        let watchers = check_list(&json!({"type": "list", "version": VERSION, "game": "G", "runtime": "libys", "watch": true}), &Gate::default(), 0).unwrap();
        assert!(watchers.watch);
        assert_eq!(rooms_message([playing], &watchers)["rooms"][0]["room"], json!("b"));
        assert!(open.listing("a").unwrap().get("full").is_none());
        assert!(private.seat("c", &with(json!({"private": true})), || 1, secret).is_ok());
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
        let a = r.seat("r", &ann, || 1, || "s".into()).unwrap();
        assert_eq!(a.welcome["account"], json!({"id": "a", "name": "Ann"}));
        assert_eq!(r.listing("r").unwrap()["names"], json!(["Ann"]));
        // One account, one seat.
        let again = r.seat("r", &ann, || 1, || "s".into()).unwrap_err();
        assert!(again["message"].as_str().unwrap().contains("Ann is already in room r"));
        // A seat left before the start forgets who sat there.
        r.leave(0);
        assert_eq!(r.accounts_json(), None);
        r.seat("r", &bob, || 1, || "s".into()).unwrap();
        let start = r.seat("r", &ann, || 5, || "s".into()).unwrap().start.unwrap();
        assert_eq!(start["accounts"], json!([{"id": "b", "name": "Bob"}, {"id": "a", "name": "Ann"}]));
        assert_eq!(Room::from_json(&r.to_json()), Some(r.clone()));
        // After the start, a dropped player's account takes their seat back,
        // without the secret; another account only finds its own seat.
        r.disconnect(1, 0, 30_000);
        let bob_again = r.seat("r", &bob, || 1, || "s".into()).unwrap();
        assert!(bob_again.me == 0 && bob_again.rejoined.is_some_and(|r| r.took_over));
        let carl = check_hello(&hi(&login("c", "Carl")), &gate, NOW).unwrap();
        assert!(r.seat("r", &carl, || 1, || "s".into()).is_err());
        let back = r.seat("r", &ann, || 1, || "s".into()).unwrap();
        assert_eq!((back.me, back.welcome["account"]["id"].clone()), (1, json!("a")));
        assert!(back.rejoined.is_some_and(|r| r.start["accounts"].is_array()));
        // After the start, a seat remembers its player.
        r.leave(1);
        assert_eq!(r.accounts[1].as_ref().unwrap().id, "a");
        // Relays without accounts send what they always did.
        let mut plain = Room::new(&hello("G"));
        plain.seat("r", &hello("G"), || 1, || "s".into()).unwrap();
        let s = plain.seat("r", &hello("G"), || 1, || "s".into()).unwrap();
        assert_eq!(s.welcome.get("account"), None);
        assert_eq!(s.start.unwrap().get("accounts"), None);
        assert_eq!(plain.to_json().get("accounts"), None);
    }

    #[test]
    fn only_player_messages_are_forwarded() {
        let out = forward("{type: input, tick: 3, player: 9, input: {x: 1.0}}", 1).unwrap();
        assert_eq!(out.input_tick, Some(3));
        assert_eq!(decode(&out.text).unwrap(), json!({"type": "input", "tick": 3, "player": 1, "input": {"x": 1}}));
        let out = forward("{type: hash, tick: 60, hash: 2113240371}", 0).unwrap();
        assert_eq!(out.input_tick, None);
        assert_eq!(decode(&out.text).unwrap(), json!({"type": "hash", "tick": 60, "hash": 2113240371u64, "player": 0}));
        assert!(forward("{type: state, tick: 60, state: {a: 1}}", 0).is_some());
        assert_eq!(forward("{type: hello}", 1), None);
        assert_eq!(forward("not: [yaml", 1), None);
    }

    /// A hello's `meta` (#486): only its shape is checked; every machine
    /// gets every seat's in `start`, a rejoin keeps the seat's, a seat
    /// freed before the start forgets it, and it survives storage.
    #[test]
    fn seats_carry_their_meta() {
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
        let with = |meta: Value| {
            check_hello(&json!({"type": "hello", "room": "r", "players": 3, "delay": 3, "game": "G", "version": VERSION, "meta": meta}), &Gate::default(), 0)
        };
        let bad = with(json!({"name": [1]})).unwrap_err();
        assert!(bad["message"].as_str().unwrap().contains("flat map"), "{bad}");
        let mut r = Room::new(&with(json!({"name": "Ann"})).unwrap());
        let a = r.seat("r", &with(json!({"name": "Ann"})).unwrap(), || 1, secret).unwrap();
        // A seat freed before the start forgets its meta.
        let gone = r.seat("r", &with(json!({"name": "Gone"})).unwrap(), || 1, secret).unwrap();
        r.leave(gone.me);
        r.seat("r", &with(Value::Null).unwrap(), || 1, secret).unwrap();
        let c = r.seat("r", &with(json!({"name": "Cy", "hue": 3})).unwrap(), || 1, || "sc".into()).unwrap();
        let start = c.start.unwrap();
        assert_eq!(start["meta"], json!([{"name": "Ann"}, {}, {"name": "Cy", "hue": 3}]));
        assert_eq!(a.me, 0);
        let stored = Room::from_json(&r.to_json()).unwrap();
        assert_eq!(stored.metas, r.metas);
        // Rejoining keeps the seat's meta, whatever the new hello says.
        r.disconnect(2, 0, 30_000);
        let mut back = rejoining(json!("sc"), 5);
        back.meta = check_meta(Some(&json!({"name": "Mallory"}))).unwrap();
        let again = r.seat("r", &back, || 1, secret).unwrap();
        assert_eq!(again.rejoined.unwrap().start["meta"][2]["name"], json!("Cy"));
        // No meta anywhere: start says nothing, as before.
        let mut plain = Room::new(&hello("G"));
        plain.seat("r", &hello("G"), || 1, secret).unwrap();
        let s = plain.seat("r", &hello("G"), || 1, secret).unwrap().start.unwrap();
        assert!(s.get("meta").is_none(), "{s}");
        assert!(plain.to_json().get("meta").is_none());
    }

    fn rejoining(secrets: Value, from: u64) -> Hello {
        let h = json!({"type": "hello", "room": "r", "players": 2, "delay": 3, "game": "G", "version": VERSION,
            "rejoin": secrets, "from": from});
        check_hello(&h, &Gate::default(), 0).unwrap()
    }

    #[test]
    fn a_started_room_holds_a_seat_for_its_player() {
        let mut r = Room::new(&hello("G"));
        let a = r.seat("r", &hello("G"), || 5, || "sa".into()).unwrap();
        assert_eq!(a.welcome["rejoin"], json!("sa"));
        let b = r.seat("r", &hello("G"), || 5, || "sb".into()).unwrap();
        assert!(b.start.is_some());

        // Player 0 drops: their seat is held, and the others hear `away`.
        assert_eq!(r.disconnect(0, 1000, 30_000).unwrap(), json!({"type": "away", "player": 0, "seconds": 30}));
        assert_eq!((r.seated(), r.is_empty(), r.next_deadline()), (1, false, Some(31_000)));
        assert_eq!(Room::from_json(&r.to_json()), Some(r.clone()));
        // A stranger, or a wrong secret, cannot take it.
        assert!(r.seat("r", &hello("G"), || 1, secret).unwrap_err()["message"].as_str().unwrap().contains("playing"));
        assert!(r.seat("r", &rejoining(json!("nope"), 0), || 1, secret).is_err());
        // The secret takes it back: welcome, a start for them alone, and
        // `back` for the others. A list of secrets prefers the away seat.
        let back = r.seat("r", &rejoining(json!(["sb", "sa"]), 7), || 1, secret).unwrap();
        assert_eq!((back.me, back.start.is_none()), (0, true));
        assert_eq!(back.welcome["rejoined"], json!(true));
        let rj = back.rejoined.unwrap();
        assert_eq!(rj.start, json!({"type": "start", "seed": 5, "players": 2, "delay": 3}));
        assert_eq!((rj.back, rj.took_over, rj.from), (Some(json!({"type": "back", "player": 0})), false, 7));
        assert_eq!(r.next_deadline(), None);
        // Coming back over a connection that still looks open replaces it.
        let again = r.seat("r", &rejoining(json!("sb"), 0), || 1, secret).unwrap();
        assert_eq!(again.me, 1);
        assert!(again.rejoined.as_ref().is_some_and(|r| r.took_over && r.back.is_none()));

        // Not back in time: everybody hears `leave`, and the game is over.
        r.disconnect(1, 2000, 30_000);
        assert!(r.expire(31_999).is_empty());
        assert_eq!(r.expire(32_000), vec![json!({"type": "leave", "player": 1})]);
        assert!(r.over());
        assert!(r.seat("r", &rejoining(json!("sb"), 0), || 1, secret).is_err());
        assert_eq!(r.disconnect(0, 3000, 30_000), Some(json!({"type": "leave", "player": 0})));
        assert!(r.is_empty());

        // Before the start, or with no grace, a disconnect is a leave.
        let mut r = Room::new(&hello("G"));
        r.seat("r", &hello("G"), || 5, secret).unwrap();
        assert_eq!(r.disconnect(0, 0, 30_000), Some(json!({"type": "leave", "player": 0})));
        r.seat("r", &hello("G"), || 5, secret).unwrap();
        r.seat("r", &hello("G"), || 5, secret).unwrap();
        assert_eq!(r.disconnect(1, 0, 0), Some(json!({"type": "leave", "player": 1})));
        // When everyone is away, the room waits for them; one running out
        // ends it for the rest.
        let mut r = Room::new(&hello("G"));
        r.seat("r", &hello("G"), || 5, secret).unwrap();
        r.seat("r", &hello("G"), || 5, secret).unwrap();
        r.disconnect(0, 0, 1000);
        r.disconnect(1, 500, 1000);
        assert!(!r.is_empty());
        assert_eq!(r.expire(1000).len(), 2);
        assert!(r.is_empty());
        // A player reconnecting mid-game to a room that no longer has the
        // game (the relay restarted) is told so, not seated in a new game.
        let mut fresh = Room::new(&hello("G"));
        let late = fresh.seat("r", &rejoining(json!("sa"), 120), || 1, secret).unwrap_err();
        assert!(late["message"].as_str().unwrap().contains("no game to go back to"));
        assert!(fresh.is_empty());
        // Starting the engine again (from 0) with an old secret just joins.
        assert!(fresh.seat("r", &rejoining(json!("sa"), 0), || 1, secret).is_ok());
        // Rooms stored before rejoining existed still load.
        let old = json!({"players": 2, "delay": 4, "game": "G", "started": true, "seats": [true, false]});
        let old = Room::from_json(&old).unwrap();
        assert_eq!((old.seated(), old.seed), (1, None));
    }

    fn open_hello(players: u64, max: u64, rejoin: Option<&str>) -> Hello {
        let mut h = json!({"type": "hello", "room": "r", "players": players, "delay": 2, "game": "G", "version": VERSION,
            "seats": "open", "max": max});
        if let Some(r) = rejoin {
            h["rejoin"] = json!(r);
        }
        check_hello(&h, &Gate::default(), 0).unwrap()
    }

    /// A spectator (`watch: true`) takes no seat: before the start they
    /// wait for it, after it they get the start and where the log ends;
    /// they need what a player needs, and a room takes `MAX_WATCHERS`.
    #[test]
    fn spectators_watch_without_a_seat() {
        let watcher = |extra: Value| {
            let mut h = json!({"type": "hello", "room": "r", "game": "G", "version": VERSION, "watch": true});
            for (k, v) in extra.as_object().unwrap() {
                h[k.as_str()] = v.clone();
            }
            check_hello(&h, &Gate::default(), 0).unwrap()
        };
        assert!(watcher(json!({})).watch);
        assert!(!hello("G").watch);
        let mut room = Room::new(&hello("G"));
        let mut log = Log::default();
        let refused = |r: Result<Watching, Value>| r.unwrap_err()["message"].as_str().unwrap().to_string();
        assert!(refused(room.watch("r", &watcher(json!({})), &log, 0)).contains("no game to watch"));
        room.seat("r", &hello("G"), || 7, || "s0".into()).unwrap();
        let w = room.watch("r", &watcher(json!({})), &log, 0).unwrap();
        assert_eq!(w.welcome, json!({"type": "welcome", "watching": true, "players": 2, "room": "r"}));
        assert!(w.start.is_none(), "before the start the spectator waits");
        assert!(refused(room.watch("r", &watcher(json!({"game": "H"})), &log, 0)).contains("\"H\""));
        assert!(refused(room.watch("r", &watcher(json!({"netcode": "rollback"})), &log, 0)).contains("netcode"));
        assert!(refused(room.watch("r", &watcher(json!({"seats": "open"})), &log, 0)).contains("open"));
        assert!(refused(room.watch("r", &watcher(json!({})), &log, MAX_WATCHERS)).contains("spectators"));
        let started = room.seat("r", &hello("G"), || 7, || "s1".into()).unwrap();
        assert!(started.start.is_some());
        assert_eq!(room.seated(), 2, "spectators take no seat");
        input(&mut log, 0, 3..40);
        input(&mut log, 1, 3..35);
        let w = room.watch("r", &watcher(json!({"from": 20})), &log, 1).unwrap();
        assert_eq!(w.welcome["resume"], json!(35), "the log reaches the first tick a player's input is missing for");
        assert_eq!(w.start.unwrap()["seed"], json!(7));
        assert_eq!(w.from, 20);
        log.give_up();
        assert!(refused(room.watch("r", &watcher(json!({})), &log, 0)).contains("too long"));
        let mut locked = Room::new(&check_hello(&json!({"type": "hello", "room": "r", "game": "G", "version": VERSION, "password": "pw"}), &Gate::default(), 0).unwrap());
        locked.seat("r", &check_hello(&json!({"type": "hello", "room": "r", "game": "G", "version": VERSION, "password": "pw"}), &Gate::default(), 0).unwrap(), || 1, || "s".into()).unwrap();
        assert!(refused(locked.watch("r", &watcher(json!({})), &Log::default(), 0)).contains("password"));
        assert!(locked.watch("r", &watcher(json!({"password": "pw"})), &Log::default(), 0).is_ok());
    }

    fn input(log: &mut Log, p: usize, ticks: std::ops::Range<u64>) {
        for t in ticks {
            log.record(p, t, format!("in{p}@{t}"));
        }
    }

    /// An open room (#485) starts with `players`, then takes newcomers up
    /// to `max` while it plays and lets players go: each change is a
    /// `joined` or `left` on a tick no machine can have run yet, logged
    /// so later players replay it.
    #[test]
    fn open_rooms_take_players_in_and_let_them_go() {
        assert_eq!(open_hello(2, 99, None).open, Some(MAX_SEATS));
        assert_eq!(open_hello(3, 1, None).open, Some(3), "max is at least players");
        assert!(check_hello(&json!({"type": "hello", "version": VERSION, "seats": "loose"}), &Gate::default(), 0).is_err());
        let mut r = Room::new(&open_hello(1, 3, None));
        let mut log = Log::default();
        // A fixed-seat game can't sit in an open room, nor the other way.
        let fixed = r.seat("r", &hello("G"), || 1, secret).unwrap_err();
        assert!(fixed["message"].as_str().unwrap().contains("open seats"), "{fixed}");
        let a = r.seat_logged("r", &open_hello(1, 3, None), &mut log, || 9, || "sa".into()).unwrap();
        let start = a.start.unwrap();
        assert_eq!(start, json!({"type": "start", "seed": 9, "players": 3, "delay": 2, "seats": "open", "seated": [0]}));
        assert_eq!(r.listing("r").unwrap()["started"], json!(true), "a started open room is listed");
        input(&mut log, 0, 2..20);
        // B joins on the first tick A has not sent: tick 20.
        let b = r.seat_logged("r", &open_hello(1, 3, None), &mut log, || 1, || "sb".into()).unwrap();
        assert_eq!((b.me, b.welcome["joined"].clone(), b.welcome["resume"].clone()), (1, json!(true), json!(20)));
        let rj = b.rejoined.unwrap();
        assert!(rj.joined);
        assert_eq!(rj.start, start, "everyone starts from the same start");
        assert_eq!(rj.back, Some(json!({"type": "joined", "player": 1, "tick": 20, "n": 0})));
        assert!(log.replay(19).any(|m| m.contains("joined")));
        // A sent up to 25, B nothing yet: C joins on 20 too (B's first tick).
        input(&mut log, 0, 20..26);
        let c = r.seat_logged("r", &open_hello(1, 3, None), &mut log, || 1, || "sc".into()).unwrap();
        assert_eq!(c.welcome["resume"], json!(20));
        // Full now: nobody else, and it leaves the lobby's list.
        assert!(r.seat("r", &open_hello(1, 3, None), || 1, secret).unwrap_err()["message"].as_str().unwrap().contains("full (3 players)"));
        assert_eq!(r.listing("r").unwrap()["full"], json!(true), "full: listed only for watching");
        // B leaves after sending 20..23: the others go on from tick 23.
        input(&mut log, 1, 20..23);
        let mut left = r.leave(1).unwrap();
        r.stamp(&mut log, &mut left);
        assert_eq!(left, json!({"type": "left", "player": 1, "tick": 23, "n": 2}));
        assert!(!r.over() && !r.is_empty());
        // D takes B's seat, but not before B's last tick.
        input(&mut log, 0, 26..30);
        input(&mut log, 2, 20..30);
        let d = r.seat_logged("r", &open_hello(1, 3, None), &mut log, || 1, || "sd".into()).unwrap();
        assert_eq!((d.me, d.welcome["resume"].clone()), (1, json!(30)));
        // A newcomer replays every join and leave, whatever `from` says.
        assert_eq!(log.replay(1000).count(), 4);
        // A dropped player's seat is held, then they leave alone: the
        // others play on.
        assert_eq!(r.disconnect(2, 0, 1000).unwrap()["type"], json!("away"));
        let mut gone = r.expire(1000);
        assert_eq!(gone.len(), 1);
        r.stamp(&mut log, &mut gone[0]);
        assert_eq!(gone[0], json!({"type": "left", "player": 2, "tick": 30, "n": 4}));
        assert!(!r.over());
        // A stale secret with `from` (a reconnect) can't come back; from 0
        // it just joins anew.
        assert!(r.seat("r", &{ let mut h = open_hello(1, 3, Some("sc")); h.from = 40; h }, || 1, secret).is_err());
        let e = r.seat_logged("r", &open_hello(1, 3, Some("sc")), &mut log, || 1, || "se".into()).unwrap();
        assert_eq!((e.me, e.welcome["joined"].clone()), (2, json!(true)));
        // A fresh start with the secret of a seat still played (another
        // window on the same machine) joins anew rather than take it over.
        let same_machine = r.seat("r", &open_hello(1, 3, Some("sa")), || 1, secret);
        assert!(same_machine.is_err_and(|e| e["message"].as_str().unwrap().contains("full")));
        // The secret of a seat still held takes it back as before.
        r.disconnect(0, 0, 1000);
        let back = r.seat_logged("r", &open_hello(1, 3, Some("sa")), &mut log, || 1, secret).unwrap();
        assert_eq!((back.me, back.welcome["rejoined"].clone(), back.welcome["resume"].clone()), (0, json!(true), json!(30)));
        assert_eq!(back.rejoined.unwrap().start, start);
        // Storage keeps it all.
        assert_eq!(Room::from_json(&r.to_json()), Some(r.clone()));
        let mut copy = Log::default();
        copy.extend_json(&log.to_json(0));
        assert_eq!(copy, log);
        // A log too big to replay: nobody new. Leaving still gets its tick.
        log.give_up();
        let mut left = r.leave(1).unwrap();
        r.stamp(&mut log, &mut left);
        assert_eq!((left["tick"].clone(), left["n"].clone()), (json!(30), json!(6)));
        r.leave(2);
        assert!(r.seat_logged("r", &open_hello(1, 3, None), &mut log, || 1, secret).unwrap_err()["message"].as_str().unwrap().contains("too long"));
        assert!(says_leave(r#"{"type": "leave"}"#) && !says_leave(r#"{"type": "input", "input": {"leave": 1}}"#));
    }

    #[test]
    fn the_log_replays_inputs_and_knows_who_is_behind() {
        let mut log = Log::default();
        assert_eq!(log.resume(0, 4), 4);
        for t in 4..10 {
            log.record(0, t, format!("a{t}"));
            log.record(1, t + 1, format!("b{t}"));
        }
        assert_eq!((log.resume(0, 4), log.resume(1, 4), log.resume(2, 4)), (10, 11, 4));
        assert_eq!(log.replay(9).collect::<Vec<_>>(), vec!["b8", "a9", "b9"]);
        let mut copy = Log::default();
        copy.extend_json(&log.to_json(0));
        assert_eq!(copy, log);
        assert_eq!(log.to_json(10).as_array().unwrap().len(), 2);
        // Stored in parts of a bounded size, which add up to the whole log.
        let mut parts = Log::default();
        let mut done = 0;
        while done < log.len() {
            let (part, n) = log.part(done, 80);
            assert!(n >= 1 && n <= 2, "{n} entries in a part");
            parts.extend_json(&part);
            done += n;
        }
        assert_eq!(parts, log);
        let mut big = Log::default();
        big.record(0, 4, "x".repeat(MAX_LOG_BYTES + 1));
        assert!(big.full && big.replay(0).next().is_none());
    }

    #[test]
    fn lag_holds_messages_in_order_on_a_fake_clock() {
        let mut q = Delayed::default();
        assert_eq!(q.pop_due(0), None::<&str>);
        q.push(0, 100, "a");
        q.push(10, 50, "b"); // due at 60, but waits for "a"
        q.push(20, 200, "c");
        assert_eq!((q.len(), q.next_due()), (3, Some(100)));
        assert_eq!(q.pop_due(99), None);
        assert_eq!(q.pop_due(100), Some("a"));
        assert_eq!(q.pop_due(100), Some("b"));
        assert_eq!(q.pop_due(100), None);
        assert_eq!(q.next_due(), Some(220));
        assert_eq!(q.pop_due(500), Some("c"));
        assert!(q.is_empty());
        // Once the queue drains, a new message waits its own delay only.
        q.push(1000, 30, "d");
        assert_eq!((q.pop_due(1029), q.pop_due(1030)), (None, Some("d")));
    }

    #[test]
    fn lag_jitter_stays_in_range_and_repeats_with_its_seed() {
        let lag = Lag { ms: 100, jitter: 30, seed: 7 };
        let picks: Vec<u64> = { let mut r = lag.rng(1); (0..2000).map(|_| r.delay()).collect() };
        assert!(picks.iter().all(|d| (70..=130).contains(d)), "{picks:?}");
        assert!(picks.contains(&70) && picks.contains(&130), "both ends come up");
        let again: Vec<u64> = { let mut r = lag.rng(1); (0..2000).map(|_| r.delay()).collect() };
        assert_eq!(picks, again);
        let other: Vec<u64> = { let mut r = lag.rng(2); (0..2000).map(|_| r.delay()).collect() };
        assert_ne!(picks, other, "streams differ");
        // Jitter past the lag stops at 0; no jitter is the lag exactly.
        let mut r = Lag { ms: 5, jitter: 20, seed: 1 }.rng(0);
        assert!((0..500).map(|_| r.delay()).all(|d| d <= 25));
        let mut r = Lag { ms: 40, jitter: 0, seed: 1 }.rng(0);
        assert_eq!(r.delay(), 40);
        assert!(Lag::default().is_off() && !Lag { ms: 0, jitter: 1, seed: 0 }.is_off());
        let big = Lag { ms: u64::MAX, jitter: u64::MAX, seed: 1 }.capped();
        assert_eq!((big.ms, big.jitter), (MAX_LAG_MS, MAX_LAG_MS));
        assert!((0..100).map({ let mut r = big.rng(0); move |_| r.delay() }).all(|d| d <= 2 * MAX_LAG_MS));
    }
}
