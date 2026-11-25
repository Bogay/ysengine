//! Online multiplayer: delay-based lockstep over a WebSocket relay.
//!
//! Games are deterministic, so every machine runs the same game on the same
//! inputs. Each tick, every player sends their input for a tick `delay` ticks
//! ahead; a machine runs tick `t` only once it holds every player's input for
//! `t`, so all of them see the same `input.players` list in the same order.
//! Nothing is ever rolled back, so a tick runs exactly once (ticks cost
//! milliseconds in YS, too much to re-run several of them every frame).
//!
//! Messages are YAML documents, one per WebSocket text frame (YAML is a
//! superset of JSON, so a JSON message is accepted as well):
//!
//! ```yaml
//! # client -> relay
//! type: hello          # join a room; the room starts when `players` joined
//! room: pong-1
//! players: 2
//! delay: 4
//! game: YS Pong        # every client in a room must run the same game
//! version: 1
//! token: secret        # only when the relay runs with --token
//! login: eyJhbGci...   # a login token, only on a relay with accounts
//! ---
//! type: input          # my input for a tick
//! tick: 120
//! input: {keys: {up: true}, ...}
//! ---
//! type: hash           # the hash of my state after network tick 120
//! tick: 120            # (every HASH_EVERY ticks), for the desync check
//! hash: 2113240371
//! every: 1             # on ysc, every tick is hashed and HASH_BATCH
//! earlier: [...]       # hashes go together: these are ticks 111 to 119
//! ---
//! type: state          # my state after tick 120, sent once when the
//! tick: 120            # hashes disagree, so each side can show the other's
//! state: {...}
//! # relay -> client
//! ---
//! type: welcome        # you are player 1 of 2; waiting for the others
//! player: 1
//! players: 2
//! account: {id: github:42, name: Ann}   # with accounts: who you are
//! ---
//! type: start          # everyone is here: the shared seed and settings
//! seed: 12345
//! players: 2
//! delay: 4
//! accounts: [{id: github:7, name: Bob}, {id: github:42, name: Ann}]
//!                      # with accounts: every player's, by number
//! ---
//! type: input          # another player's input, with their number
//! player: 0
//! tick: 120
//! input: {...}
//! ---
//! type: hash           # another player's hash (and `state`), with their
//! player: 0            # number, forwarded like an input
//! tick: 120
//! hash: 2113240371
//! ---
//! type: away           # a player dropped out of a started game; the relay
//! player: 0            # holds their seat for `seconds` (see "Rejoining")
//! seconds: 30
//! ---
//! type: back           # they took their seat back
//! player: 0
//! ---
//! type: leave          # a player left for good; the game cannot go on
//! player: 0
//! ---
//! type: error
//! message: room pong-1 is full
//! ```
//!
//! Rejoining: `welcome` carries a `rejoin` secret. A `hello` with
//! `rejoin: <secret>` (one or a list) for a started room takes that seat
//! back: the relay answers `welcome` with `rejoined: true` and `resume` (the
//! first tick it needs our input for), then `start`, then every input it
//! logged from the hello's `from` tick on, and tells the others `back`. See
//! `relay::Room::seat` and `relay::Log`.
//!
//! A `hello` may also say `private: true` (the room is not listed) and
//! `password: ...` (set by the first player, required from the rest). The
//! lobby is a socket at `/_rooms` (`relay::LOBBY_PATH`): it answers each
//! `list` with the open rooms, and stays open for the next one:
//!
//! ```yaml
//! type: list           # client -> relay
//! game: YS Pong        # this game's rooms only
//! version: 1
//! ---
//! type: rooms          # relay -> client
//! rooms: [{room: pong-1, game: YS Pong, players: 2, seated: 1, delay: 4, locked: false}]
//! account: {id: github:42, name: Ann}   # with accounts: who asked
//! ```
//!
//! A relay with accounts (`serve --jwt-key`) seats only players whose
//! `login` it can verify (src/auth.rs), and adds the accounts above; a
//! listed room then also has `names`, the names of the players waiting in
//! it. Without accounts, none of these appear.
//!
//! A game started with a relay but no room plays through `Lobby` (below).
//!
//! `gay-engine serve` runs the relay; its rules (seating, refusals, what is
//! forwarded) are in src/relay.rs, which the Cloudflare Worker relay
//! (relay/cloudflare) shares. The client side is `Client` (a
//! background thread holding the socket) and `Lockstep` (which inputs are
//! here, and which tick may run next). `Rollback` is the bookkeeping for
//! games that run ahead on predicted inputs instead of waiting.
//!
//! A relay may also offer WebTransport in `welcome`; the client then sends
//! inputs as datagrams too, so a lost packet does not stall the game. That
//! is all inside `Client` (see src/wt.rs).

use crate::auth::{self, Account};
use crate::relay::{self, Gate, Hello};
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::ErrorKind;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};
use crate::wt::{WtClient, WtRelay};

pub use crate::relay::{canon, encode, DEFAULT_DELAY, VERSION};
/// Turn-based games (tick-rate 0) exchange input at this rate, and update
/// only on the network ticks where some player pressed something.
pub const TURN_RATE: u32 = 20;
/// The default relay port.
pub const DEFAULT_PORT: u16 = 7878;
/// How often the relay pings a quiet player (one that says nothing for a
/// minute is taken for gone).
const PING_EVERY: Duration = Duration::from_secs(15);

//------------------------------------------------------------------ messages

/// Parse a message (YAML, so JSON works too); see `relay::decode`.
pub fn decode(text: &str) -> Result<Value> {
    Ok(relay::decode(text)?)
}

/// The room named by a relay URL's path: `ws://host:7878/pong-1` is `pong-1`
/// (`lobby` when there is no path).
pub fn room_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    relay::room_of_path(rest.split_once('/').map_or("", |(_, p)| p))
}

/// The `token` query parameter of a relay URL (`ws://host/room?token=X`),
/// sent in `hello` for relays started with `--token`.
pub fn token_of(url: &str) -> Option<String> {
    let query = url.split_once('?')?.1.split('#').next()?;
    query.split('&').find_map(|kv| kv.strip_prefix("token=")).map(str::to_string)
}

/// The login token to send to a relay: the `login` query parameter of its
/// URL (`ws://host/room?login=JWT`), or else the `GAY_LOGIN` environment
/// variable. Only relays with accounts need one; others ignore it.
pub fn login_of(url: &str) -> Option<String> {
    let query = url.split_once('?').and_then(|(_, q)| q.split('#').next());
    query
        .and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("login=")).map(str::to_string))
        .or_else(|| std::env::var("GAY_LOGIN").ok())
        .filter(|t| !t.is_empty())
}

/// What init sees as env.net: `{"me" n "players" n}`, plus `accounts`
/// (`[{"id" "name"} ...]` by player number) when the relay has accounts.
/// Every machine gets the same `accounts` from `start`.
pub fn net_env(me: usize, players: usize, start: &Value) -> Value {
    let mut env = json!({"me": me, "players": players});
    if let Some(a) = start.get("accounts").filter(|a| a.is_array()) {
        env["accounts"] = a.clone();
    }
    env
}

/// Seconds since 1970, for checking login tokens.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// One player's input as it travels: the input map without `dt` and `tick`,
/// which the merged input carries once for everybody.
pub fn player_input(mut input: Value) -> Value {
    if let Value::Object(m) = &mut input {
        m.remove("dt");
        m.remove("tick");
    }
    canon(input)
}

/// What a turn-based game updates on, in one player's input map (the same
/// rule as `Input::has_edge`).
pub fn has_edge(p: &Value) -> bool {
    let nonempty = |k: &str| p.get(k).and_then(Value::as_object).is_some_and(|m| !m.is_empty());
    nonempty("pressed")
        || nonempty("repeated")
        || p.get("text").and_then(Value::as_str).is_some_and(|t| !t.is_empty())
        || p.get("pads").and_then(Value::as_array).is_some_and(|ps| {
            ps.iter().any(|pad| pad.get("pressed").and_then(Value::as_object).is_some_and(|m| !m.is_empty()))
        })
        || touch_edge(p)
}

// A touch went down or came up (src/host_input.rs, which the browser shares).
pub use crate::host_input::touch_edge;

//------------------------------------------------------------------- desync

/// How often (in network ticks) the players compare state hashes: once a
/// second at 60 ticks/s.
pub const HASH_EVERY: u64 = 60;
/// How many hashes (and hashed states) to keep while the others' arrive.
pub const HASHES_KEPT: u64 = 10;
/// A `state` message bigger than this is not sent (the Cloudflare relay
/// takes messages up to 1 MiB).
pub const MAX_STATE_BYTES: usize = 512 * 1024;

/// Two machines that disagree: their states after `tick` hash differently.
#[derive(Debug, Clone, PartialEq)]
pub struct Desync {
    pub tick: u64,
    pub player: usize,
    pub mine: i64,
    pub theirs: i64,
}

impl std::fmt::Display for Desync {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "out of sync with player {} since tick {} or earlier", self.player + 1, self.tick)
    }
}

/// The desync check: our state hashes and the others', compared as they
/// meet. Pure bookkeeping, so it is tested without a network.
#[derive(Default)]
pub struct DesyncCheck {
    mine: BTreeMap<u64, i64>,
    theirs: BTreeMap<u64, Vec<(usize, i64)>>,
    /// The first mismatch; later ones are not reported again.
    pub found: Option<Desync>,
    /// The last tick whose hash matched another player's.
    pub matched: Option<u64>,
}

impl DesyncCheck {
    /// Whether to hash after running up to network tick `next` (exclusive).
    #[allow(dead_code)]
    pub fn due(next: u64) -> bool {
        Self::due_every(next, HASH_EVERY)
    }

    /// Whether to hash at `next` when hashing every `every` ticks.
    pub fn due_every(next: u64, every: u64) -> bool {
        every > 0 && next > 0 && next.is_multiple_of(every)
    }

    /// The hashed tick to forget when `tick` is hashed.
    pub fn forget(tick: u64) -> Option<u64> {
        tick.checked_sub(HASH_EVERY * HASHES_KEPT)
    }

    /// Our hash for `tick`. Returns the mismatch if this finds the first one.
    pub fn mine(&mut self, tick: u64, hash: i64) -> Option<Desync> {
        self.mine.insert(tick, hash);
        if let Some(old) = Self::forget(tick) {
            self.mine = self.mine.split_off(&(old + 1));
            self.theirs = self.theirs.split_off(&(old + 1));
        }
        let theirs = self.theirs.get(&tick).cloned().unwrap_or_default();
        theirs.into_iter().find_map(|(p, h)| self.compare(tick, p, h))
    }

    /// Another player's hash for `tick`.
    pub fn theirs(&mut self, player: usize, tick: u64, hash: i64) -> Option<Desync> {
        if self.mine.contains_key(&tick) {
            return self.compare(tick, player, hash);
        }
        // Not hashed here yet (they are ahead), or long gone (too old).
        if self.mine.keys().next().is_none_or(|&first| tick > first) {
            self.theirs.entry(tick).or_default().push((player, hash));
        }
        None
    }

    fn compare(&mut self, tick: u64, player: usize, theirs: i64) -> Option<Desync> {
        let mine = *self.mine.get(&tick)?;
        if mine == theirs {
            self.matched = self.matched.max(Some(tick));
        }
        if mine == theirs || self.found.is_some() {
            return None;
        }
        self.found = Some(Desync { tick, player, mine, theirs });
        self.found.clone()
    }
}

/// On ysc the state is hashed after every network tick, but the hashes go
/// out this many at a time, in one `hash` message: a message per tick would
/// double what the relay carries (the inputs are one per tick already). A
/// desync is still pinned to its tick, and found at most this many ticks
/// later (a sixth of a second at 60 ticks/s).
pub const HASH_BATCH: usize = 10;

/// Our hashes waiting to go out together. The message is a plain `hash` for
/// the newest tick, so clients from before batches still compare that one;
/// `earlier` holds the ones before it, oldest first, `every` ticks apart:
///
/// ```yaml
/// type: hash
/// tick: 120
/// hash: 2113240371
/// every: 1
/// earlier: [-81630917, 1180934411, ...]   # ticks 111 to 119
/// ```
#[derive(Default)]
pub struct HashBatch {
    pending: Vec<(u64, i64)>,
    every: u64,
}

impl HashBatch {
    /// Our hash for `tick`, hashed every `every` ticks and sent `batch` at a
    /// time. Returns the messages to send now: the batch once it is full,
    /// and the one before when `tick` does not follow on from it.
    pub fn push(&mut self, tick: u64, hash: i64, every: u64, batch: usize) -> Vec<Value> {
        let mut out = vec![];
        let follows = self.pending.last().is_none_or(|&(t, _)| t + every == tick && every == self.every);
        if !follows {
            out.extend(self.flush());
        }
        self.every = every;
        self.pending.push((tick, hash));
        if self.pending.len() >= batch.max(1) {
            out.extend(self.flush());
        }
        out
    }

    /// The message for the hashes still waiting, if any.
    pub fn flush(&mut self) -> Option<Value> {
        let (&(tick, hash), earlier) = self.pending.split_last()?;
        let mut msg = json!({"type": "hash", "tick": tick, "hash": hash});
        if !earlier.is_empty() {
            msg["every"] = json!(self.every);
            msg["earlier"] = json!(earlier.iter().map(|&(_, h)| h).collect::<Vec<_>>());
        }
        self.pending.clear();
        Some(msg)
    }
}

/// The (tick, hash) pairs in a `hash` message, oldest first: the newest one
/// and, from a batch, the `earlier` ones.
pub fn hashes_in(m: &Value) -> Vec<(u64, i64)> {
    let (Some(tick), Some(hash)) = (m.get("tick").and_then(Value::as_u64), m.get("hash").and_then(Value::as_i64)) else {
        return vec![];
    };
    let earlier: Vec<i64> = m.get("earlier").and_then(Value::as_array).map_or(vec![], |a| a.iter().filter_map(Value::as_i64).collect());
    let every = m.get("every").and_then(Value::as_u64).unwrap_or(0);
    if every == 0 || earlier.len() as u64 * every > tick {
        return vec![(tick, hash)];
    }
    let n = earlier.len() as u64;
    earlier.into_iter().enumerate().map(|(i, h)| (tick - (n - i as u64) * every, h)).chain([(tick, hash)]).collect()
}

/// Where two states differ, as paths like `ball.x: 1.5 vs 1.5000000000000002`,
/// at most `max` of them, to say what drifted.
pub fn state_diff(a: &Value, b: &Value, max: usize) -> Vec<String> {
    fn walk(a: &Value, b: &Value, path: &str, out: &mut Vec<String>, max: usize) {
        if out.len() >= max {
            return;
        }
        let at = |k: &str| if path.is_empty() { k.to_string() } else { format!("{path}.{k}") };
        match (a, b) {
            (Value::Object(x), Value::Object(y)) => {
                let keys: std::collections::BTreeSet<&String> = x.keys().chain(y.keys()).collect();
                for k in keys {
                    match (x.get(k), y.get(k)) {
                        (Some(p), Some(q)) => walk(p, q, &at(k), out, max),
                        (p, q) => out.push(format!("{}: {} vs {}", at(k), show(p), show(q))),
                    }
                    if out.len() >= max {
                        return;
                    }
                }
            }
            (Value::Array(x), Value::Array(y)) if x.len() == y.len() => {
                for (i, (p, q)) in x.iter().zip(y).enumerate() {
                    walk(p, q, &at(&i.to_string()), out, max);
                }
            }
            _ if a == b => {}
            // A browser cannot tell 2 from 2.0 in JSON, so neither can this.
            (Value::Number(x), Value::Number(y)) if x.as_f64() == y.as_f64() => {}
            _ => out.push(format!("{}: {} vs {}", if path.is_empty() { "(the state)" } else { path }, short(a), short(b))),
        }
    }
    fn short(v: &Value) -> String {
        let s = v.to_string();
        if s.len() > 60 { format!("{}...", &s[..s.floor_char_boundary(57)]) } else { s }
    }
    fn show(v: Option<&Value>) -> String {
        v.map_or("(missing)".into(), short)
    }
    let mut out = Vec::new();
    walk(a, b, "", &mut out, max);
    out
}

//------------------------------------------------------------------ lockstep

/// Which inputs have arrived and which tick may run next. Pure bookkeeping,
/// so it is tested without a network.
pub struct Lockstep {
    pub me: usize,
    pub players: usize,
    pub delay: u64,
    /// The next network tick to run.
    pub next: u64,
    inputs: BTreeMap<u64, Vec<Option<Value>>>,
}

impl Lockstep {
    /// The first `delay` ticks run on `neutral` (nothing pressed) for
    /// everybody, since nobody's input can be there yet.
    pub fn new(me: usize, players: usize, delay: u64, neutral: &Value) -> Lockstep {
        let mut l = Lockstep { me, players, delay, next: 0, inputs: BTreeMap::new() };
        for t in 0..delay {
            l.inputs.insert(t, vec![Some(neutral.clone()); players]);
        }
        l
    }

    /// Store a player's input for a tick (another player's from the relay,
    /// or our own from `local`). Inputs for ticks already run are dropped.
    pub fn receive(&mut self, player: usize, tick: u64, input: Value) {
        if player >= self.players || tick < self.next {
            return;
        }
        let slot = self.inputs.entry(tick).or_insert_with(|| vec![None; self.players]);
        slot[player] = Some(input);
    }

    /// Every player's input for the next tick is here.
    pub fn ready(&self) -> bool {
        self.inputs.get(&self.next).is_some_and(|s| s.iter().all(Option::is_some))
    }

    /// The players whose input for the next tick has not arrived.
    pub fn waiting_for(&self) -> Vec<usize> {
        let slot = self.inputs.get(&self.next);
        (0..self.players).filter(|&p| slot.is_none_or(|s| s[p].is_none())).collect()
    }

    /// Whether `player`'s input for `tick` is here.
    pub fn has(&self, player: usize, tick: u64) -> bool {
        self.inputs.get(&tick).is_some_and(|s| s.get(player).is_some_and(Option::is_some))
    }

    /// Our own input, sampled now: it is for the tick `delay` ahead of the
    /// next one. Returns that tick, to send with it, or None when our input
    /// for it is already here (a player who rejoined replays their own
    /// inputs from the relay's log until they reach the present).
    pub fn local(&mut self, input: Value) -> Option<u64> {
        let tick = self.next + self.delay;
        if self.has(self.me, tick) {
            return None;
        }
        self.receive(self.me, tick, input);
        Some(tick)
    }

    /// Take every player's input for the next tick and move on. Call only
    /// when `ready()`.
    pub fn take(&mut self) -> Vec<Value> {
        let slot = self.inputs.remove(&self.next).unwrap_or_default();
        self.next += 1;
        slot.into_iter().map(|i| i.unwrap_or(Value::Null)).collect()
    }
}

//------------------------------------------------------------------ rollback

/// The input delay of a rollback game (plan D3): 2 ticks, 33 ms at 60/s.
#[allow(dead_code)] // used from rollback R3/R4 (net_step, web wiring)
pub const ROLLBACK_DELAY: u64 = 2;
/// How many ticks a rollback game may run on predicted inputs before it
/// stalls as lockstep does (plan D3): 8, 133 ms at 60/s.
#[allow(dead_code)] // used from rollback R3/R4 (net_step, web wiring)
pub const ROLLBACK_WINDOW: u64 = 8;
/// How many frame-advantage samples `Rollback::should_skip` averages.
#[allow(dead_code)] // used from rollback R3/R4 (net_step, web wiring)
pub const SKIP_SAMPLES: usize = 16;

/// What a player probably does next: their last input with every edge
/// cleared (plan D6). Held keys, buttons, sticks, the pointer and touches
/// that stay down are kept; `pressed`, `released`, `repeated`, typed and
/// pasted text, clicks, the wheel, mouse motion, and touches that begin or
/// end are not, because an edge is exactly what can't be guessed. The
/// result is canonical, like every input on the wire. web/net.js
/// `withoutEdges` is the same.
#[allow(dead_code)] // used from rollback R3/R4 (net_step, web wiring)
pub fn without_edges(input: &Value) -> Value {
    fn set(m: &mut serde_json::Map<String, Value>, keys: &[&str], to: Value) {
        for k in keys {
            if let Some(v) = m.get_mut(*k) {
                *v = to.clone();
            }
        }
    }
    let mut v = input.clone();
    let Value::Object(m) = &mut v else { return canon(v) };
    set(m, &["pressed", "released", "repeated"], json!({}));
    set(m, &["text"], json!(""));
    m.remove("paste");
    if let Some(Value::Object(mouse)) = m.get_mut("mouse") {
        set(mouse, &["pressed", "released"], json!(false));
        set(mouse, &["wheel", "wheel-x", "clicks", "dx", "dy"], json!(0));
    }
    if let Some(Value::Array(pads)) = m.get_mut("pads") {
        for pad in pads.iter_mut().filter_map(Value::as_object_mut) {
            set(pad, &["pressed", "released"], json!({}));
        }
    }
    if let Some(Value::Array(touches)) = m.get_mut("touches") {
        touches.retain(|t| t.get("released") != Some(&Value::Bool(true)));
        for t in touches.iter_mut().filter_map(Value::as_object_mut) {
            set(t, &["pressed"], json!(false));
        }
    }
    canon(v)
}

/// The inputs one tick runs on, by player, and which of them are guesses.
#[allow(dead_code)] // used from rollback R3/R4 (net_step, web wiring)
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub tick: u64,
    pub inputs: Vec<Value>,
    pub predicted: Vec<bool>,
}

/// Rollback bookkeeping (GGRS-style): which
/// inputs are real, what each tick ran on, the earliest tick that ran on a
/// wrong guess, and how far ahead of the others we may run. Pure, like
/// `Lockstep`: the caller keeps the snapshots and runs the ticks.
///
/// A frame goes: `receive` what arrived; if `rollback_to()` is `Some(t)`,
/// load the snapshot taken before `t` and `run(u)` every `u` in
/// `t..next` again (quietly); then, unless `should_skip`, when
/// `can_advance()` snapshot, `run(next)`, and send `local`'s tick.
/// Ticks below `settled()` ran on real inputs only and never run again:
/// they are the ones to hash and record. web/net.js `Rollback` is the
/// same, and tests/net/rollback-vectors.yaml holds both to it.
#[allow(dead_code)] // used from rollback R3/R4 (net_step, web wiring)
pub struct Rollback {
    pub me: usize,
    pub players: usize,
    pub delay: u64,
    /// At most this many ticks run ahead of the confirmed frontier.
    pub window: u64,
    /// The next tick to run for the first time.
    pub next: u64,
    /// Ticks below this are settled and forgotten.
    base: u64,
    /// Each player's last real input below `base`: where predictions start.
    last: Vec<Value>,
    /// Real inputs by tick, from `base` on.
    inputs: BTreeMap<u64, Vec<Option<Value>>>,
    /// What each tick in `base..next` last ran on.
    ran: BTreeMap<u64, Vec<Value>>,
    /// The latest tick each player's input was for.
    heard: Vec<Option<u64>>,
    /// Recent frame advantages, for `should_skip`.
    samples: std::collections::VecDeque<f64>,
}

#[allow(dead_code)] // used from rollback R3/R4 (net_step, web wiring)
impl Rollback {
    /// As `Lockstep::new`, the first `delay` ticks run on `neutral` for
    /// everybody. `window` 0 never guesses, so it plays lockstep.
    pub fn new(me: usize, players: usize, delay: u64, window: u64, neutral: &Value) -> Rollback {
        let mut r = Rollback {
            me,
            players,
            delay,
            window,
            next: 0,
            base: 0,
            last: vec![neutral.clone(); players],
            inputs: BTreeMap::new(),
            ran: BTreeMap::new(),
            heard: vec![None; players],
            samples: Default::default(),
        };
        for t in 0..delay {
            r.inputs.insert(t, vec![Some(neutral.clone()); players]);
        }
        r
    }

    /// Store a player's real input for a tick. The first copy wins (an
    /// input may come both as a datagram and on the WebSocket); inputs for
    /// settled ticks are dropped.
    pub fn receive(&mut self, player: usize, tick: u64, input: Value) {
        if player >= self.players || tick < self.base {
            return;
        }
        self.heard[player] = Some(self.heard[player].map_or(tick, |h| h.max(tick)));
        let slot = self.inputs.entry(tick).or_insert_with(|| vec![None; self.players]);
        if slot[player].is_none() {
            slot[player] = Some(input);
        }
        self.forget();
    }

    /// Whether `player`'s real input for `tick` is here.
    pub fn has(&self, player: usize, tick: u64) -> bool {
        self.real(player, tick).is_some()
    }

    fn real(&self, player: usize, tick: u64) -> Option<&Value> {
        self.inputs.get(&tick)?.get(player)?.as_ref()
    }

    /// Our own input, sampled now, for the tick `delay` after the next one.
    /// Returns that tick, or None when our input for it is already here
    /// (replayed from the relay's log after a rejoin), as `Lockstep::local`.
    pub fn local(&mut self, input: Value) -> Option<u64> {
        let tick = self.next + self.delay;
        if self.has(self.me, tick) {
            return None;
        }
        self.receive(self.me, tick, input);
        Some(tick)
    }

    /// The guess for `player`'s input at `tick`: their latest real input
    /// before it, without edges.
    pub fn predicted(&self, player: usize, tick: u64) -> Value {
        let latest = self.inputs.range(..tick).rev().find_map(|(_, s)| s.get(player)?.as_ref());
        without_edges(latest.unwrap_or(&self.last[player]))
    }

    fn inputs_for(&self, tick: u64) -> (Vec<Value>, Vec<bool>) {
        (0..self.players)
            .map(|p| match self.real(p, tick) {
                Some(i) => (i.clone(), false),
                None => (self.predicted(p, tick), true),
            })
            .unzip()
    }

    /// The inputs to run `tick` on (`tick <= next`, and not settled), real
    /// or predicted, noted as what that tick ran on. Running `next` moves
    /// `next` on; running an earlier tick is a re-run after `rollback_to`.
    pub fn run(&mut self, tick: u64) -> Step {
        assert!(tick >= self.base && tick <= self.next, "run({tick}) outside {}..={}", self.base, self.next);
        let (inputs, predicted) = self.inputs_for(tick);
        self.ran.insert(tick, inputs.clone());
        if tick == self.next {
            self.next += 1;
        }
        // In the middle of a re-run, the ticks after this one still run
        // again (their state follows from this one's), even when their
        // inputs were guessed right: they don't settle before that.
        self.forget_below(if tick + 1 < self.next { tick + 1 } else { u64::MAX });
        Step { tick, inputs, predicted }
    }

    /// The earliest tick that ran on inputs other than the ones it would
    /// run on now (a guess that turned out wrong, or a guess built from an
    /// input that has since changed): reload the state from before it and
    /// run it and every later tick again.
    pub fn rollback_to(&self) -> Option<u64> {
        self.ran.iter().find(|(t, ran)| self.inputs_for(**t).0 != **ran).map(|(t, _)| *t)
    }

    /// The confirmed frontier: the first tick some player's real input for
    /// is still missing. Every tick below it has every real input.
    pub fn confirmed(&self) -> u64 {
        let mut t = self.base;
        while self.inputs.get(&t).is_some_and(|s| s.iter().all(Option::is_some)) {
            t += 1;
        }
        t
    }

    /// Ticks below this ran on real inputs only and are done with: hash
    /// them, record them, apply their deferred effects, drop their snapshots.
    pub fn settled(&self) -> u64 {
        self.base
    }

    /// The players whose real input for the confirmed frontier is missing
    /// (whom a stalled game waits for).
    pub fn waiting_for(&self) -> Vec<usize> {
        let t = self.confirmed();
        (0..self.players).filter(|&p| !self.has(p, t)).collect()
    }

    /// Whether `next` may run: it is fewer than `window` ticks past the
    /// confirmed frontier. Otherwise the game stalls, as lockstep does.
    pub fn can_advance(&self) -> bool {
        self.next < self.confirmed() + self.window
    }

    /// Frame advantage (GGRS's time sync): call once a frame, with the
    /// round trip in ticks. Each input says its tick, which was the
    /// sender's `next + delay`, half a round trip ago; so the furthest
    /// behind of the others is at about `heard - delay + rtt / 2` now.
    /// When we run more than a tick ahead of that on average over the last
    /// `SKIP_SAMPLES` frames, this says to skip one tick (run nothing this
    /// frame), and starts averaging afresh.
    pub fn should_skip(&mut self, rtt_ticks: f64) -> bool {
        let others: Option<Vec<u64>> = (0..self.players).filter(|&p| p != self.me).map(|p| self.heard[p]).collect();
        let Some(theirs) = others.and_then(|h| h.into_iter().min()) else { return false };
        let theirs = theirs as f64 - self.delay as f64 + rtt_ticks / 2.0;
        self.samples.push_back(self.next as f64 - theirs);
        if self.samples.len() > SKIP_SAMPLES {
            self.samples.pop_front();
        }
        let ahead = self.samples.len() == SKIP_SAMPLES && self.samples.iter().sum::<f64>() / SKIP_SAMPLES as f64 > 1.0;
        if ahead {
            self.samples.clear();
        }
        ahead
    }

    /// Move `base` up to the first tick that may still change, forgetting
    /// the inputs below it (keeping each player's latest for predictions).
    fn forget(&mut self) {
        self.forget_below(u64::MAX);
    }

    /// `forget`, settling nothing at or past `limit`.
    fn forget_below(&mut self, limit: u64) {
        let settle = self.confirmed().min(self.next).min(self.rollback_to().unwrap_or(u64::MAX)).min(limit);
        while self.base < settle {
            // A confirmed tick has every input.
            for (last, i) in self.last.iter_mut().zip(self.inputs.remove(&self.base).unwrap_or_default()) {
                if let Some(i) = i {
                    *last = i;
                }
            }
            self.ran.remove(&self.base);
            self.base += 1;
        }
    }
}

/// The input `update` gets in an online game: one input per player, in
/// player order, the same on every machine.
/// `dt` goes through `canon` like everything else (a whole dt, such as the
/// 0 of a turn-based game, is an integer in the browser too).
pub fn merged_input(dt: f64, tick: u64, players: Vec<Value>) -> Value {
    canon(json!({"dt": dt, "tick": tick, "players": players}))
}

//------------------------------------------------------------------ rollback

/// What rollback does with an effect from a tick it may run more than once
/// (a predicted tick, then again with the real inputs): see
/// /mnt/project-files/rollback/plan.md, decisions D4 and D5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // the rollback wiring (plan R3) uses it
pub enum FxClass {
    /// Part of the simulation (`physics`, `tick-rate`, `locale`): applied on
    /// every run and rolled back with the frame (`Game::advance` does it).
    State,
    /// A one-shot sound, a rumble, a log line: carried out the first time
    /// the tick runs, never again when it is re-simulated, never taken back.
    OneShot,
    /// A voice (a sound with an id or a loop, `sound-stop`), music, volume:
    /// carried out on every run, so the last run of the tick wins, as when
    /// a rejoining player catches up.
    Voice,
    /// Anything that must not happen on a guess (`save`, `lobby`, `copy`,
    /// the window and cursor, `quit`, and effects rollback doesn't know):
    /// carried out once every machine has confirmed the tick, from its last run.
    Commit,
    /// Off in online games anyway (`fs`, `http`, hosted `game`s, picks).
    Offline,
}

/// Sort an effect for rollback.
#[allow(dead_code)] // the rollback wiring (plan R3) uses it
pub fn fx_class(e: &Value) -> FxClass {
    if crate::physics::Physics::is_effect(e) || crate::game::tick_rate_effect(e).is_some() || crate::game::is_locale_effect(e) {
        FxClass::State
    } else if crate::files::is_effect(e) || crate::http::is_effect(e) || crate::host::Hosts::is_effect(e) || crate::draw::is_pick(e) {
        FxClass::Offline
    } else if crate::audio::is_one_shot(e) || e.get("rumble").is_some() || e.get("log").is_some() {
        FxClass::OneShot
    } else if e.get("sound").is_some_and(Value::is_string)
        || e.get("sound-stop").is_some()
        || e.get("music").is_some()
        || crate::audio::is_volume_effect(e)
    {
        FxClass::Voice
    } else {
        FxClass::Commit
    }
}

//-------------------------------------------------------------------- client

/// Something the relay told us.
#[derive(Debug)]
pub enum Event {
    Message(Value),
    Closed(String),
}

/// A connection to the relay. A background thread owns the socket; the game
/// loop sends and receives through channels and never blocks on the network.
/// When the relay offers WebTransport (in `welcome`), inputs also go out as
/// datagrams (see src/wt.rs); nothing else changes for the caller.
pub struct Client {
    tx: Sender<Value>,
    rx: Receiver<Event>,
    #[cfg_attr(not(test), allow(dead_code))]
    datagrams: Arc<AtomicBool>,
}

/// How a client uses the relay's transports.
#[derive(Clone, Copy)]
pub struct Transports {
    /// Take the relay's WebTransport offer (off with GAY_NO_WEBTRANSPORT=1).
    pub webtransport: bool,
    /// Also send inputs over the WebSocket once datagrams flow. Always on,
    /// except in tests that check the datagrams alone get through.
    pub ws_inputs: bool,
}

impl Default for Transports {
    fn default() -> Transports {
        let off = std::env::var("GAY_NO_WEBTRANSPORT").is_ok_and(|v| !v.is_empty() && v != "0");
        Transports { webtransport: !off, ws_inputs: true }
    }
}

impl Client {
    /// Connect, waiting for the handshake.
    pub fn connect(url: &str) -> Result<Client> {
        Client::connect_with(url, Transports::default())
    }

    pub fn connect_with(url: &str, how: Transports) -> Result<Client> {
        let socket = dial(url)?;
        let (tx, out_rx) = channel::<Value>();
        let (in_tx, rx) = channel::<Event>();
        let datagrams = Arc::new(AtomicBool::new(false));
        let link = Link::new(url, &socket, how, datagrams.clone());
        std::thread::spawn(move || pump(socket, out_rx, in_tx, link));
        Ok(Client { tx, rx, datagrams })
    }

    /// Connect in the background, so a running game never waits for the
    /// network: messages sent meanwhile go out once the socket is open, and
    /// a failure arrives as `Event::Closed`.
    pub fn open(url: &str) -> Client {
        let (tx, out_rx) = channel::<Value>();
        let (in_tx, rx) = channel::<Event>();
        let datagrams = Arc::new(AtomicBool::new(false));
        let up = datagrams.clone();
        let url = url.to_string();
        std::thread::spawn(move || match dial(&url) {
            Ok(socket) => {
                let link = Link::new(&url, &socket, Transports::default(), up);
                pump(socket, out_rx, in_tx, link)
            }
            Err(e) => {
                let _ = in_tx.send(Event::Closed(format!("{e:#}")));
            }
        });
        Client { tx, rx, datagrams }
    }

    pub fn send(&self, msg: Value) {
        let _ = self.tx.send(msg);
    }

    /// The next message, if one is waiting.
    pub fn poll(&self) -> Option<Event> {
        match self.rx.try_recv() {
            Ok(e) => Some(e),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Event::Closed("connection closed".into())),
        }
    }

    /// Wait for the next message (for the handshake, before the game runs).
    pub fn wait(&self) -> Event {
        self.rx.recv().unwrap_or_else(|_| Event::Closed("connection closed".into()))
    }

    /// Inputs also travel as WebTransport datagrams.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn datagrams(&self) -> bool {
        self.datagrams.load(Ordering::Relaxed)
    }
}

type ClientSocket = WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>;

fn tcp_of(socket: &ClientSocket) -> Option<&TcpStream> {
    match socket.get_ref() {
        tungstenite::stream::MaybeTlsStream::Plain(s) => Some(s),
        tungstenite::stream::MaybeTlsStream::Rustls(s) => Some(s.get_ref()),
        _ => None,
    }
}

/// Open a socket to the relay. Reads time out quickly so the socket thread
/// can also send.
/// A relay URL without its query and fragment. The `token` and `login` in a
/// URL's query go to the relay in `hello`, never in the WebSocket request
/// line, where proxies and hosts (Cloudflare's request logs) would see them.
pub fn without_query(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url)
}

fn dial(url: &str) -> Result<ClientSocket> {
    let url = without_query(url);
    let (socket, _) = tungstenite::connect(url).with_context(|| format!("connecting to {url}"))?;
    if let Some(s) = tcp_of(&socket) {
        s.set_nodelay(true)?;
        s.set_read_timeout(Some(Duration::from_millis(2)))?;
    }
    Ok(socket)
}

fn would_block(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(io) if matches!(io.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut))
}

/// What the socket thread needs to take a WebTransport offer: where the
/// relay is, and whether to.
struct Link {
    how: Transports,
    relay_ip: Option<std::net::IpAddr>,
    host: String,
    up: Arc<AtomicBool>,
}

impl Link {
    fn new(url: &str, socket: &ClientSocket, how: Transports, up: Arc<AtomicBool>) -> Link {
        let relay_ip = tcp_of(socket).and_then(|s| s.peer_addr().ok()).map(|a| a.ip());
        let rest = url.split_once("://").map_or(url, |(_, r)| r);
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        let host = match authority.strip_prefix('[') {
            Some(v6) => format!("[{}]", v6.split(']').next().unwrap_or("")),
            None => authority.split(':').next().unwrap_or("").to_string(),
        };
        Link { how, relay_ip, host, up }
    }
}

/// The client socket thread: write what the game sends, read what the relay
/// sends, until either side goes away.
fn pump<S: std::io::Read + std::io::Write>(mut ws: WebSocket<S>, out: Receiver<Value>, inbox: Sender<Event>, link: Link) {
    let mut wt: Option<WtClient> = None;
    loop {
        loop {
            match out.try_recv() {
                Ok(m) => {
                    if m["type"] == "input" {
                        if let (Some(w), Some(tick), Some(input)) = (&wt, m["tick"].as_u64(), m.get("input"))
                            && !w.send(tick, input.clone()) {
                            wt = None;
                            link.up.store(false, Ordering::Relaxed);
                        }
                        if !link.how.ws_inputs && link.up.load(Ordering::Relaxed) {
                            continue;
                        }
                    }
                    if let Err(e) = ws.send(Message::text(encode(&m))) {
                        let _ = inbox.send(Event::Closed(e.to_string()));
                        return;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    let _ = ws.close(None);
                    let _ = ws.flush();
                    return;
                }
            }
        }
        match ws.read() {
            Ok(Message::Text(t)) => match decode(&t) {
                Ok(v) => {
                    // The relay offers WebTransport: open it alongside.
                    if v["type"] == "welcome" && link.how.webtransport {
                        wt = WtClient::open(&v, link.relay_ip, &link.host, inbox.clone(), link.up.clone()).or(wt);
                    }
                    if inbox.send(Event::Message(v)).is_err() {
                        return;
                    }
                }
                Err(e) => eprintln!("[net] {e:#}"),
            },
            Ok(Message::Close(_)) => {
                let _ = inbox.send(Event::Closed("the relay closed the connection".into()));
                return;
            }
            Ok(_) => {}
            Err(e) if would_block(&e) => {}
            Err(e) => {
                let _ = inbox.send(Event::Closed(e.to_string()));
                return;
            }
        }
    }
}

/// A room that started, as `join` and the lobby hand it over.
pub struct Joined {
    pub client: Client,
    /// `seed`, `players`, `delay`.
    pub start: Value,
    pub me: usize,
    /// The relay's `welcome`: our `rejoin` secret (relays from before
    /// rejoining send none), and when we came back, `rejoined` and `resume`.
    pub welcome: Value,
}

impl Joined {
    /// The secret that takes our seat back after a disconnect.
    pub fn secret(&self) -> Option<String> {
        self.welcome.get("rejoin").and_then(Value::as_str).map(str::to_string)
    }

    /// When we took our seat back: the first tick the relay needs our
    /// input for. Ticks before it replay from the relay's log.
    pub fn resume(&self) -> Option<u64> {
        self.welcome.get("resume").and_then(Value::as_u64).filter(|_| self.welcome["rejoined"] == true)
    }
}

/// Join a room and wait until it starts.
#[allow(dead_code)]
pub fn join(url: &str, game: &str, players: usize, delay: u64) -> Result<Joined> {
    join_with(url, game, players, delay, false, &[])
}

/// `join`, offering rejoin secrets: if one of them holds a seat in the
/// room's game, we take it back and the game replays from the relay's log.
/// `rollback`: the game's `config()` says `netcode: rollback`.
pub fn join_with(url: &str, game: &str, players: usize, delay: u64, rollback: bool, rejoin: &[String]) -> Result<Joined> {
    let client = Client::connect(url)?;
    let room = room_of(url);
    let mut h = with_netcode(hello(&room, game, players, delay, url), rollback);
    if !rejoin.is_empty() {
        h["rejoin"] = json!(rejoin);
    }
    client.send(h);
    let mut welcome = None;
    loop {
        match client.wait() {
            Event::Closed(why) => bail!("relay: {why}"),
            Event::Message(m) => match m.get("type").and_then(Value::as_str) {
                Some("welcome") => {
                    let p = m.get("player").and_then(Value::as_u64).context("welcome without a player")?;
                    let n = m.get("players").and_then(Value::as_u64).unwrap_or(players as u64);
                    let who = m.get("account").and_then(Account::from_json).map(|a| format!(" ({})", a.name));
                    let who = who.unwrap_or_default();
                    if m["rejoined"] == true {
                        println!("[net] back in room {room} as player {} of {n}{who}", p + 1);
                    } else {
                        println!("[net] joined room {room} as player {} of {n}{who}; waiting for the others", p + 1);
                    }
                    welcome = Some(m);
                }
                Some("start") => {
                    let welcome = welcome.context("start before welcome")?;
                    let me = welcome["player"].as_u64().unwrap_or(0) as usize;
                    return Ok(Joined { client, start: m, me, welcome });
                }
                Some("error") => bail!("relay: {}", m.get("message").and_then(Value::as_str).unwrap_or("error")),
                _ => {}
            },
        }
    }
}

/// The `hello` that takes our seat back over a new connection, after the
/// old one dropped mid-game. `from` is the first tick we still need inputs
/// for.
pub fn rejoin_hello(url: &str, game: &str, secret: &str, from: u64, rollback: bool) -> Value {
    let mut h = with_netcode(hello(&room_of(url), game, 0, 0, url), rollback);
    h["rejoin"] = json!(secret);
    h["from"] = json!(from);
    h
}

//------------------------------------------------------------------- rejoin

/// The rejoin secrets this machine holds for a room, so a player whose
/// engine closed (or crashed) gets their seat back by starting it again
/// with the same `--net` URL. They live in a small file in the temporary
/// directory, one per room URL (without its token) and game.
pub struct Secrets {
    path: std::path::PathBuf,
}

impl Secrets {
    pub fn for_room(url: &str, game: &str) -> Secrets {
        let key = format!("{}\n{game}", url.split(['?', '#']).next().unwrap_or(url));
        // FNV-1a: stable across runs, unlike std's hasher.
        let hash = key.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
        Secrets { path: std::env::temp_dir().join(format!("gay-engine-rejoin-{hash:016x}.json")) }
    }

    fn read(&self) -> serde_json::Map<String, Value> {
        let text = std::fs::read_to_string(&self.path).unwrap_or_default();
        crate::load::load::<crate::load::Json>(text.as_bytes()).ok().and_then(|v| v.0.as_object().cloned()).unwrap_or_default()
    }

    fn write(&self, seats: serde_json::Map<String, Value>) {
        let _ = if seats.is_empty() {
            std::fs::remove_file(&self.path)
        } else {
            Self::write_private(&self.path, Value::Object(seats).to_string().as_bytes())
        };
    }

    /// The temporary directory is shared with other users of the machine:
    /// only ours may read a secret that takes our seat.
    fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        opts.open(path)?.write_all(bytes)
    }

    /// Every secret kept for this room (several when more than one player
    /// on this machine sat in it).
    pub fn all(&self) -> Vec<String> {
        self.read().values().filter_map(Value::as_str).map(str::to_string).collect()
    }

    /// Keep our seat's secret.
    pub fn keep(&self, me: usize, secret: &str) {
        let mut seats = self.read();
        seats.insert(me.to_string(), json!(secret));
        self.write(seats);
    }

    /// The game is over: forget our seat.
    pub fn forget(&self, me: usize) {
        let mut seats = self.read();
        if seats.remove(&me.to_string()).is_some() {
            self.write(seats);
        }
    }
}

//--------------------------------------------------------------------- lobby

/// A relay URL with a room as its path: `ws://host:7878?token=T` with room
/// `pong-1` is `ws://host:7878/pong-1?token=T`. The relay's own path, if it
/// has one, is replaced.
pub fn room_url(relay: &str, room: &str) -> String {
    let (base, query) = match relay.split_once('?') {
        Some((b, q)) => (b, format!("?{q}")),
        None => (relay, String::new()),
    };
    let base = base.split('#').next().unwrap_or(base);
    let (scheme, rest) = base.split_once("://").unwrap_or(("ws", base));
    let host = rest.split('/').next().unwrap_or(rest);
    format!("{scheme}://{host}/{room}{query}")
}

/// A room name as the lobby uses it in a URL path: letters, digits, `-` and
/// `_`, at most 40 of them (anything else becomes `-`).
pub fn clean_room(name: &str) -> String {
    let s: String = name
        .trim()
        .chars()
        .take(40)
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    s.trim_matches('-').to_string()
}

/// The relay's lobby, for a game started with a relay but no room (`run
/// --relay URL`, or `relay:` in config). The game drives it with `lobby`
/// effects and sees it as `input.lobby`:
///
/// - `{"lobby" "list"}`: ask which rooms are open; they arrive as `rooms`.
/// - `{"lobby" "join" "room" name "players" n "delay" n "private" b
///   "password" p}`: sit in a room, opening it when it is new (then the other
///   fields are its settings). Without `room`, open a new room with a made-up
///   name. When the room fills, the engine restarts the game online.
/// - `{"lobby" "leave"}`: stand up again (or, online, go back to the lobby).
pub struct Lobby {
    /// The relay URL as given (it may hold `?token=`).
    pub relay: String,
    pub game: String,
    lister: Option<Client>,
    rooms: Value,
    /// Who the relay says we are (from its `rooms` answer), with accounts.
    account: Option<Value>,
    joining: Option<Joining>,
    error: Option<String>,
    /// Why the last online game ended, shown until the next join.
    pub notice: Option<String>,
    /// Counts up for made-up room names.
    made: u64,
    /// The game plays by rollback (`netcode: rollback`): its hellos say so,
    /// and its rooms default to the rollback input delay.
    pub rollback: bool,
}

struct Joining {
    client: Client,
    room: String,
    players: usize,
    delay: u64,
    me: Option<usize>,
    welcome: Value,
}

impl Lobby {
    pub fn new(relay: &str, game: &str) -> Lobby {
        Lobby { relay: relay.into(), game: game.into(), lister: None, rooms: Value::Null, account: None, joining: None, error: None, notice: None, made: 0, rollback: false }
    }

    /// The relay URL without its token, for the game to show.
    pub fn shown_relay(&self) -> String {
        self.relay.split(['?', '#']).next().unwrap_or("").trim_end_matches('/').to_string()
    }

    /// Do a `lobby` effect.
    pub fn effect(&mut self, e: &Value) {
        let s = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        match s("lobby").as_str() {
            "list" => self.list(),
            "join" => {
                let n = |k: &str, d: u64| e.get(k).and_then(Value::as_u64).unwrap_or(d);
                let room = clean_room(&s("room"));
                let room = if room.is_empty() { self.made_up_name() } else { room };
                let private = e.get("private").and_then(Value::as_bool).unwrap_or(false);
                let delay = n("delay", if self.rollback { ROLLBACK_DELAY } else { DEFAULT_DELAY });
                self.join(&room, n("players", 2) as usize, delay, private, &s("password"));
            }
            "leave" => self.joining = None,
            other => eprintln!("[lobby] unknown lobby effect {other:?} (use list, join or leave)"),
        }
    }

    fn made_up_name(&mut self) -> String {
        self.made += 1;
        let slug = clean_room(&self.game.to_lowercase());
        let n = (seed() ^ self.made.wrapping_mul(0x9e37_79b9_7f4a_7c15)) % 10000;
        format!("{}-{n:04}", if slug.is_empty() { "room" } else { &slug })
    }

    /// Ask the relay for its open rooms (over one socket, kept open).
    pub fn list(&mut self) {
        let lister = self.lister.get_or_insert_with(|| Client::open(&room_url(&self.relay, relay::LOBBY_PATH)));
        let mut msg = json!({"type": "list", "game": self.game, "version": VERSION, "runtime": crate::ys::runtime_id()});
        if let Some(t) = token_of(&self.relay) {
            msg["token"] = json!(t);
        }
        if let Some(l) = login_of(&self.relay) {
            msg["login"] = json!(l);
        }
        lister.send(msg);
    }

    /// Sit in a room (leaving any other one).
    pub fn join(&mut self, room: &str, players: usize, delay: u64, private: bool, password: &str) {
        let client = Client::open(&room_url(&self.relay, room));
        let mut h = with_netcode(hello(room, &self.game, players, delay, &self.relay), self.rollback);
        if private {
            h["private"] = json!(true);
        }
        if !password.is_empty() {
            h["password"] = json!(password);
        }
        client.send(h);
        self.error = None;
        self.notice = None;
        self.joining = Some(Joining { client, room: room.into(), players, delay, me: None, welcome: Value::Null });
    }

    /// Read what the relay said. Returns the room once it starts, with its
    /// name.
    pub fn poll(&mut self) -> Option<(Joined, String)> {
        if let Some(l) = &self.lister {
            while let Some(ev) = l.poll() {
                match ev {
                    Event::Message(m) if m["type"] == "rooms" => {
                        self.rooms = m.get("rooms").cloned().unwrap_or(json!([]));
                        self.account = m.get("account").cloned();
                        if self.joining.is_none() {
                            self.error = None;
                        }
                    }
                    Event::Message(m) if m["type"] == "error" => self.error = m["message"].as_str().map(str::to_string),
                    Event::Message(_) => {}
                    Event::Closed(why) => {
                        // A relay that hangs up on an idle lobby is fine; a
                        // relay we cannot reach is worth saying.
                        if self.rooms.is_null() && self.error.is_none() {
                            self.error = Some(format!("cannot reach the relay: {why}"));
                        }
                        self.lister = None;
                        break;
                    }
                }
            }
        }
        let j = self.joining.as_mut()?;
        while let Some(ev) = j.client.poll() {
            match ev {
                Event::Message(m) => match m.get("type").and_then(Value::as_str) {
                    Some("welcome") => {
                        j.me = m.get("player").and_then(Value::as_u64).map(|p| p as usize);
                        if let Some(n) = m.get("players").and_then(Value::as_u64) {
                            j.players = n as usize;
                        }
                        j.welcome = m;
                    }
                    Some("start") => {
                        let j = self.joining.take()?;
                        let Some(me) = j.me else {
                            self.error = Some("relay: start before welcome".into());
                            return None;
                        };
                        return Some((Joined { client: j.client, start: m, me, welcome: j.welcome }, j.room));
                    }
                    Some("error") => {
                        self.error = Some(m.get("message").and_then(Value::as_str).unwrap_or("error").to_string());
                        self.joining = None;
                        return None;
                    }
                    _ => {}
                },
                Event::Closed(why) => {
                    self.error = Some(format!("lost the relay: {why}"));
                    self.joining = None;
                    return None;
                }
            }
        }
        None
    }

    /// What the game sees as `input.lobby`.
    pub fn snapshot(&self) -> Value {
        let mut v = json!({"relay": self.shown_relay(), "rooms": self.rooms});
        if let Some(a) = &self.account {
            v["account"] = a.clone();
        }
        match &self.joining {
            Some(j) => {
                v["status"] = json!(if j.me.is_some() { "waiting" } else { "joining" });
                v["room"] = json!(j.room);
                v["players"] = json!(j.players);
                v["delay"] = json!(j.delay);
                if let Some(me) = j.me {
                    v["me"] = json!(me);
                }
            }
            None => v["status"] = json!("idle"),
        }
        if let Some(e) = &self.error {
            v["error"] = json!(e);
        }
        if let Some(n) = &self.notice {
            v["notice"] = json!(n);
        }
        v
    }

    /// What init sees as `env.lobby`: the relay, why the last game ended, and
    /// online, the room.
    pub fn env(&self, room: Option<&str>) -> Value {
        let mut v = json!({"relay": self.shown_relay()});
        if let Some(n) = &self.notice {
            v["notice"] = json!(n);
        }
        if let Some(r) = room {
            v["room"] = json!(r);
        }
        v
    }

    /// Stop listing (the game went online).
    pub fn close(&mut self) {
        self.lister = None;
        self.joining = None;
    }
}

/// A `hello` for a room, with the token and login token for the relay at `url`.
fn hello(room: &str, game: &str, players: usize, delay: u64, url: &str) -> Value {
    let mut hello = json!({"type": "hello", "room": room, "players": players, "delay": delay,
        "game": game, "version": VERSION, "runtime": crate::ys::runtime_id()});
    if let Some(t) = token_of(url) {
        hello["token"] = json!(t);
    }
    if let Some(l) = login_of(url) {
        hello["login"] = json!(l);
    }
    hello
}

/// A hello for a rollback game says so (plan D7); a lockstep game's says
/// nothing, as before rollback.
pub fn with_netcode(mut hello: Value, rollback: bool) -> Value {
    if rollback {
        hello["netcode"] = json!("rollback");
    }
    hello
}

/// Whether a room's `start` says it plays by rollback.
pub fn starts_rollback(start: &Value) -> bool {
    start.get("netcode").and_then(Value::as_str) == Some("rollback")
}

//--------------------------------------------------------------------- relay

/// A room on this relay: the shared rules (`relay::Room`), each seat's
/// connection by player number (None while they are away or gone), and the
/// input log for players who come back.
struct Room {
    state: relay::Room,
    members: Vec<Option<Member>>,
    log: relay::Log,
    /// By seat, for WebTransport (see `heard`): the newest tick whose input
    /// came over the WebSocket, and the ticks after it already passed on
    /// because their datagram came first.
    ws_tick: Vec<Option<u64>>,
    ahead: Vec<std::collections::BTreeSet<u64>>,
}

/// A seated player's connection: its number among all connections (so a
/// connection that was replaced does not free the seat when it ends) and
/// its outbox.
struct Member {
    conn: u64,
    tx: Sender<String>,
}

/// How much memory the input logs of all rooms on this relay may take
/// together. Past it, a room that would grow its log drops it instead (a
/// player who drops out of that game cannot come back), so many busy rooms,
/// or one client opening room after room, cannot exhaust the relay.
const MAX_LOGS_BYTES: usize = 512 << 20;

/// What the input logs of every room on this relay take, in bytes.
static LOGS_BYTES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Room {
    /// Log a forwarded input, within the relay's budget for logs.
    fn record(&mut self, me: usize, tick: u64, text: String) {
        use std::sync::atomic::Ordering::Relaxed;
        let before = self.log.bytes();
        if LOGS_BYTES.load(Relaxed) + text.len() > MAX_LOGS_BYTES {
            if !self.log.full {
                eprintln!("[relay] input logs are over {} MiB: a room stops keeping one", MAX_LOGS_BYTES >> 20);
            }
            self.log.give_up();
        } else {
            self.log.record(me, tick, text);
        }
        let after = self.log.bytes();
        if after >= before {
            LOGS_BYTES.fetch_add(after - before, Relaxed);
        } else {
            LOGS_BYTES.fetch_sub(before - after, Relaxed);
        }
    }

    /// A seated player's input for `tick`, over the WebSocket or (`datagram`)
    /// as a WebTransport datagram: pass it on over everyone's WebSocket and
    /// log it, the first time only. Every player then gets each input over
    /// the WebSocket even when it came by datagram alone (a player whose
    /// connection died just after sending it), so they all run the same
    /// ticks, and a rejoining player resumes after it.
    fn heard(&mut self, me: usize, conn: u64, tick: u64, text: String, datagram: bool) {
        // A stale connection (replaced by a newer one) is not heard.
        if !self.members.get(me).and_then(Option::as_ref).is_some_and(|m| m.conn == conn) {
            return;
        }
        if self.ws_tick.len() <= me {
            self.ws_tick.resize(me + 1, None);
            self.ahead.resize_with(me + 1, Default::default);
        }
        let ahead = &mut self.ahead[me];
        let new = if datagram {
            self.ws_tick[me].is_none_or(|t| tick > t) && ahead.insert(tick)
        } else {
            // A player's WebSocket inputs come in tick order.
            self.ws_tick[me] = Some(tick);
            let new = !ahead.remove(&tick);
            ahead.retain(|&t| t > tick);
            new
        };
        if new {
            self.tell_others(Some(me), &text);
            self.record(me, tick, text);
        }
    }

    /// Send a message to every connected player but `except`.
    fn tell_others(&self, except: Option<usize>, text: &str) {
        for (i, m) in self.members.iter().enumerate() {
            if let (false, Some(m)) = (Some(i) == except, m) {
                let _ = m.tx.send(text.to_string());
            }
        }
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        LOGS_BYTES.fetch_sub(self.log.bytes(), std::sync::atomic::Ordering::Relaxed);
    }
}

type Rooms = Arc<Mutex<HashMap<String, Room>>>;

/// How much one relay takes on at once (`serve --max-rooms`,
/// `--max-connections`, `--max-per-ip`; 0 for no limit). The defaults are
/// `relay::MAX_ROOMS`, `MAX_CONNECTIONS` and `MAX_PER_IP`. Message size and
/// rate limits are fixed (`relay::check_message`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limits {
    pub rooms: usize,
    pub connections: usize,
    pub per_ip: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { rooms: relay::MAX_ROOMS, connections: relay::MAX_CONNECTIONS, per_ip: relay::MAX_PER_IP }
    }
}

use crate::slots::{Open, Slot};

/// How long a new connection has for its WebSocket handshake.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// How long sending to a player may block before the relay gives up on
/// them (a client that stopped reading would otherwise pile up its outbox).
const SEND_TIMEOUT: Duration = Duration::from_secs(10);

/// What every connection shares: the rooms, who may come in, and how long
/// a dropped player's seat is held.
#[derive(Clone)]
struct Relay {
    rooms: Rooms,
    gate: Arc<Gate>,
    grace: Duration,
    conns: Arc<std::sync::atomic::AtomicU64>,
    /// The WebTransport side, when the relay offers it (see src/wt.rs).
    wt: Option<WtRelay>,
    limits: Limits,
    open: Arc<Mutex<Open>>,
    /// Test lag on what each player is sent (`serve --lag`; off by default).
    lag: relay::Lag,
}

const SERVE_USAGE: &str = "usage: gay-engine serve [--port N] [--host ADDR] [--token T] \
    [--jwt-key KEY|FILE [--jwt-issuer ISS] [--jwt-audience AUD]] [--rejoin-timeout SECONDS] \
    [--wt-port N] [--cert PEM --key PEM] [--no-wt] [--stats SECONDS] \
    [--max-rooms N] [--max-connections N] [--max-per-ip N] [--lag MS [--jitter MS] [--lag-seed N]]";

/// A key list given on the command line: the text itself, or a file that
/// holds it.
pub fn read_keys(arg: &str) -> Result<String> {
    if !arg.contains(':') || std::path::Path::new(arg).is_file() {
        return std::fs::read_to_string(arg).with_context(|| format!("reading the key file {arg}"));
    }
    Ok(arg.to_string())
}

/// `gay-engine serve [--port N] [--host ADDR] [--token T] [--jwt-key KEY]
/// [--rejoin-timeout S] [--wt-port N] [--cert PEM --key PEM] [--no-wt] [--stats S]`:
/// the relay. It pairs players into rooms and forwards each one's inputs
/// to the others; it never runs a game. With `--token`, only clients that
/// send that token in their hello (`?token=T` in their URL) get a seat.
/// With `--jwt-key`, only players with a login token signed by that key
/// do, and every player in a room learns the others' accounts (see
/// src/auth.rs). A player who drops out of a started game has
/// `--rejoin-timeout` seconds (30 by default, 0 for none) to come back.
/// It also offers WebTransport on UDP (the same port number by default),
/// with a self-signed certificate unless `--cert` and `--key` give one;
/// see src/wt.rs. `--stats S` prints what it holds every S seconds.
/// `--max-rooms`, `--max-connections` and `--max-per-ip` cap what it takes
/// on at once (see `Limits`; 0 for no limit). `--lag MS --jitter MS` holds
/// what each player is sent for MS give or take the jitter, to test netcode
/// on a slow network (see `relay::Lag`; `--lag-seed N` repeats the jitter).
pub fn serve(args: impl Iterator<Item = String>) -> Result<()> {
    let mut port = DEFAULT_PORT;
    let mut host = "0.0.0.0".to_string();
    let env = |k: &str| std::env::var(k).ok().filter(|t| !t.is_empty());
    let mut token = env("GAY_RELAY_TOKEN");
    let (mut keys, mut issuer, mut audience) = (env("GAY_JWT_KEY"), env("GAY_JWT_ISSUER"), env("GAY_JWT_AUDIENCE"));
    let (mut wt_port, mut cert, mut key, mut no_wt) = (None, None, None, false);
    let mut grace = relay::DEFAULT_REJOIN_TIMEOUT;
    let mut stats = None;
    let mut limits = Limits::default();
    let mut lag = relay::Lag { seed: seed(), ..Default::default() };
    let mut it = args;
    while let Some(a) = it.next() {
        let mut val = || it.next().with_context(|| format!("{a} needs a value\n{SERVE_USAGE}"));
        match a.as_str() {
            "--port" => port = val()?.parse()?,
            "--host" => host = val()?,
            "--token" => token = Some(val()?),
            "--jwt-key" => keys = Some(val()?),
            "--jwt-issuer" => issuer = Some(val()?),
            "--jwt-audience" => audience = Some(val()?),
            "--wt-port" => wt_port = Some(val()?.parse::<u16>()?),
            "--cert" => cert = Some(val()?),
            "--key" => key = Some(val()?),
            "--no-wt" => no_wt = true,
            "--rejoin-timeout" => grace = val()?.parse()?,
            "--stats" => stats = Some(Duration::from_secs_f64(val()?.parse()?)),
            "--max-rooms" => limits.rooms = val()?.parse()?,
            "--max-connections" => limits.connections = val()?.parse()?,
            "--max-per-ip" => limits.per_ip = val()?.parse()?,
            "--lag" => lag.ms = val()?.parse()?,
            "--jitter" => lag.jitter = val()?.parse()?,
            "--lag-seed" => lag.seed = val()?.parse()?,
            other => bail!("unknown argument {other}\n{SERVE_USAGE}"),
        }
    }
    if lag.ms > relay::MAX_LAG_MS || lag.jitter > relay::MAX_LAG_MS {
        bail!("--lag and --jitter are each at most {} ms (a test option)\n{SERVE_USAGE}", relay::MAX_LAG_MS);
    }
    let accounts = match keys {
        Some(k) => Some(auth::Verifier::new(&read_keys(&k)?, issuer, audience)?),
        None if issuer.is_some() || audience.is_some() => bail!("--jwt-issuer and --jwt-audience need --jwt-key"),
        None => None,
    };
    let cert = match (cert, key) {
        (Some(c), Some(k)) => crate::wt::Cert::Files(c, k),
        (None, None) => crate::wt::Cert::SelfSigned,
        _ => bail!("--cert and --key go together\n{SERVE_USAGE}"),
    };
    let listener = TcpListener::bind((host.as_str(), port)).with_context(|| format!("listening on {host}:{port}"))?;
    let mut query = vec![];
    if token.is_some() {
        query.push("token=<token>");
    }
    if accounts.is_some() {
        query.push("login=<login token>");
    }
    let query = if query.is_empty() { String::new() } else { format!("?{}", query.join("&")) };
    println!("GAY Engine relay on ws://{host}:{port}/<room>{query}");
    if let Some(v) = &accounts {
        let kinds: Vec<&str> = v.keys.iter().map(auth::Key::alg).collect();
        println!("[relay] accounts: login tokens signed with {} key(s) ({})", kinds.len(), kinds.join(", "));
    }
    if let Some(w) = open_relay_warning(&host, token.is_some() || accounts.is_some()) {
        eprintln!("{w}");
    }
    let wt = if no_wt {
        None
    } else {
        // Without UDP, the relay still works: clients use the WebSocket.
        let self_signed = matches!(cert, crate::wt::Cert::SelfSigned);
        match WtRelay::start(&host, wt_port.unwrap_or(port), cert) {
            Ok(w) => {
                let how = if self_signed { "a self-signed certificate, trusted by its hash" } else { "your certificate" };
                println!("WebTransport on UDP port {} ({how})", w.port());
                Some(w)
            }
            Err(e) => {
                eprintln!("[relay] no WebTransport: {e:#}; clients use the WebSocket");
                None
            }
        }
    };
    if !lag.is_off() {
        println!("[relay] test lag: {} ms ± {} ms on everything sent to players (--lag-seed {})", lag.ms, lag.jitter, lag.seed);
    }
    serve_lagged(listener, Gate { token, accounts }, Duration::from_secs(grace), wt, stats, limits, lag)
}

/// The warning `serve` prints when it listens beyond this machine and
/// anyone who can reach the port gets a seat: no `--token` and no
/// `--jwt-key`. `None` on a loopback host or with either check on.
fn open_relay_warning(host: &str, gated: bool) -> Option<String> {
    let host_ip = host.trim_start_matches('[').trim_end_matches(']');
    let ip = host_ip.parse::<std::net::IpAddr>().ok();
    let local = host_ip.eq_ignore_ascii_case("localhost") || ip.is_some_and(|ip| ip.is_loopback());
    if gated || local {
        return None;
    }
    let reach = if ip.is_some_and(|ip| ip.is_unspecified()) { "every network interface" } else { host };
    Some(format!(
        "[relay] warning: listening on {reach} with no --token or --jwt-key, so anyone who can reach this port \
         can join any room. Fine on a trusted LAN; otherwise add --token T (or GAY_RELAY_TOKEN), \
         or --host 127.0.0.1 to accept only this machine."
    ))
}

const TOKEN_USAGE: &str = "usage:
  gay-engine token keygen [--hs256]
  gay-engine token new --id ID [--name NAME] [--hours N] [--key KEY|FILE] [--issuer ISS] [--audience AUD]
  gay-engine token check TOKEN [--key KEY|FILE] [--issuer ISS] [--audience AUD]
(--key defaults to GAY_JWT_KEY)";

/// `gay-engine token`: make signing keys and login tokens, for testing a
/// relay with accounts or running one yourself (see src/auth.rs). A login
/// service would do the same as `new` once a player has signed in.
pub fn token(args: impl Iterator<Item = String>) -> Result<()> {
    let mut it = args;
    let cmd = it.next().context(TOKEN_USAGE)?;
    let mut opt: HashMap<String, String> = HashMap::new();
    let mut hs256 = false;
    let mut positional = vec![];
    while let Some(a) = it.next() {
        match a.as_str() {
            "--hs256" => hs256 = true,
            "--key" | "--id" | "--name" | "--hours" | "--issuer" | "--audience" => {
                let v = it.next().with_context(|| format!("{a} needs a value\n{TOKEN_USAGE}"))?;
                opt.insert(a[2..].to_string(), v);
            }
            other if !other.starts_with("--") => positional.push(other.to_string()),
            other => bail!("unknown argument {other}\n{TOKEN_USAGE}"),
        }
    }
    let key = || -> Result<String> {
        let k = opt.get("key").cloned().or_else(|| std::env::var("GAY_JWT_KEY").ok().filter(|k| !k.is_empty()));
        read_keys(&k.context("give the signing key with --key KEY|FILE or GAY_JWT_KEY (gay-engine token keygen makes one)")?)
    };
    match cmd.as_str() {
        "keygen" => {
            let mut bytes = [0u8; 32];
            getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
            use base64::Engine;
            let b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
            let secret = if hs256 { format!("hs256:{b64}") } else { format!("ed25519-secret:{b64}") };
            let public = auth::Key::parse(&secret)?.public_text();
            println!("# Signs login tokens (gay-engine token new --key, or a login service). Keep it secret.");
            println!("{secret}");
            if hs256 {
                println!("# An hs256 secret also checks tokens: the relay needs this same text as --jwt-key.");
            } else {
                println!("# Checks login tokens: give this to the relay (serve --jwt-key, or the Worker's JWT_KEY).");
                println!("{public}");
            }
        }
        "new" => {
            let keys = auth::parse_keys(&key()?)?;
            let id = opt.get("id").context("give the account id with --id (unique per player, such as test:ann)")?;
            let name = opt.get("name").cloned().unwrap_or_else(|| id.clone());
            let hours: f64 = opt.get("hours").map_or(Ok(24.0), |h| h.parse())?;
            let account = Account { id: id.clone(), name: auth::clean_name(&name) };
            let claims = auth::claims(
                &account,
                now_secs(),
                (hours * 3600.0) as u64,
                opt.get("issuer").map(String::as_str),
                opt.get("audience").map(String::as_str),
            );
            println!("{}", auth::issue(&keys[0], &claims)?);
        }
        "check" => {
            let token = positional.first().context(TOKEN_USAGE)?;
            let v = auth::Verifier::new(&key()?, opt.get("issuer").cloned(), opt.get("audience").cloned())?;
            let a = v.verify(token, now_secs())?;
            println!("ok: account {:?}, name {:?}", a.id, a.name);
        }
        other => bail!("unknown token command {other}\n{TOKEN_USAGE}"),
    }
    Ok(())
}

/// Accept connections forever (tests start this on a thread).
#[allow(dead_code)]
pub fn serve_on(listener: TcpListener, gate: Gate) -> Result<()> {
    serve_with(listener, gate, Duration::from_secs(relay::DEFAULT_REJOIN_TIMEOUT), None, None)
}

/// `serve_on` with a rejoin timeout, offering WebTransport too, and
/// printing a `stats` line every `stats` (see `stats_line`).
pub fn serve_with(listener: TcpListener, gate: Gate, grace: Duration, wt: Option<WtRelay>, stats: Option<Duration>) -> Result<()> {
    serve_limited(listener, gate, grace, wt, stats, Limits::default())
}

/// `serve_with` with `limits` on what the relay takes on at once.
pub fn serve_limited(
    listener: TcpListener,
    gate: Gate,
    grace: Duration,
    wt: Option<WtRelay>,
    stats: Option<Duration>,
    limits: Limits,
) -> Result<()> {
    serve_lagged(listener, gate, grace, wt, stats, limits, relay::Lag::default())
}

/// `serve_limited` with test `lag` on what each player is sent: WebSocket
/// messages in order (see `relay::Delayed`), datagrams each on its own.
pub fn serve_lagged(
    listener: TcpListener,
    gate: Gate,
    grace: Duration,
    wt: Option<WtRelay>,
    stats: Option<Duration>,
    limits: Limits,
    lag: relay::Lag,
) -> Result<()> {
    if let Some(wt) = &wt {
        wt.set_lag(lag);
    }
    let relay = Relay { rooms: Arc::default(), gate: Arc::new(gate), grace, conns: Arc::default(), wt, limits, open: Arc::default(), lag };
    if let Some(every) = stats {
        let relay = relay.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(every);
            println!("{}", stats_line(&relay));
        });
    }
    if let Some(wt) = &relay.wt {
        // Inputs that come as datagrams first also go to everyone over
        // their WebSockets, and into the log (see Room::heard).
        let rooms = relay.rooms.clone();
        wt.on_inputs(move |room, me, conn, inputs| {
            let mut rooms = rooms.lock().unwrap();
            if let Some(r) = rooms.get_mut(room) {
                for (tick, input) in inputs.iter().rev() {
                    let text = encode(&json!({"type": "input", "player": me, "tick": tick, "input": input}));
                    r.heard(me, conn, *tick, text, true);
                }
            }
        });
    }
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        let Ok(peer) = stream.peer_addr() else { continue };
        // Over a limit: answer with a plain HTTP error on this thread (it
        // fits the socket's buffer) and hang up, before any thread starts.
        let slot = match Slot::take(&relay.open, peer.ip(), relay.limits.connections, relay.limits.per_ip) {
            Ok(s) => s,
            Err(why) => {
                use std::io::Write;
                let _ = stream.set_write_timeout(Some(Duration::from_millis(100)));
                let _ = write!(stream, "HTTP/1.1 {why}\n");
                continue;
            }
        };
        let relay = relay.clone();
        std::thread::spawn(move || {
            if let Err(e) = connection(stream, relay) {
                eprintln!("[relay] {e:#}");
            }
            drop(slot);
        });
    }
    Ok(())
}

/// What the relay holds right now, as one line for `serve --stats`:
/// `[relay] stats: rooms 3 seats 6 connected 5 logs 123456 connections 42`
/// (`logs` is the input logs' size in bytes, `connections` counts every
/// seated connection since the start). scripts/soak.py reads it.
fn stats_line(relay: &Relay) -> String {
    let rooms = relay.rooms.lock().unwrap();
    let seats: usize = rooms.values().map(|r| r.state.seats.iter().filter(|s| s.taken()).count()).sum();
    let connected: usize = rooms.values().map(|r| r.members.iter().flatten().count()).sum();
    format!(
        "[relay] stats: rooms {} seats {seats} connected {connected} logs {} connections {}",
        rooms.len(),
        LOGS_BYTES.load(std::sync::atomic::Ordering::Relaxed),
        relay.conns.load(std::sync::atomic::Ordering::Relaxed),
    )
}

fn send_text(ws: &mut WebSocket<TcpStream>, v: &Value) -> Result<()> {
    ws.send(Message::text(encode(v)))?;
    Ok(())
}

/// The relay's clock for held seats, in milliseconds.
fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// A rejoin secret: 128 random bits, as hex. `RandomState` is seeded from
/// the operating system's randomness.
fn secret() -> String {
    use std::hash::{BuildHasher, Hasher};
    let half = || {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u64(seed());
        h.finish()
    };
    format!("{:016x}{:016x}", half(), half())
}

/// One player's connection: read their hello, seat them in a room, then
/// forward their inputs and deliver everyone else's.
fn connection(stream: TcpStream, relay: Relay) -> Result<()> {
    let rooms = relay.rooms.clone();
    stream.set_nodelay(true)?;
    let peer = stream.peer_addr().map(|a| a.to_string()).unwrap_or_default();
    stream.set_read_timeout(Some(HANDSHAKE_TIMEOUT))?;
    stream.set_write_timeout(Some(SEND_TIMEOUT))?;
    let config = tungstenite::protocol::WebSocketConfig::default()
        .max_message_size(Some(relay::MAX_MESSAGE_BYTES))
        .max_frame_size(Some(relay::MAX_MESSAGE_BYTES));
    let mut ws = match tungstenite::accept_with_config(stream, Some(config)) {
        Ok(ws) => ws,
        // A port scan, or a client that never finished: nothing to report.
        Err(tungstenite::HandshakeError::Failure(tungstenite::Error::Io(e)))
            if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::UnexpectedEof) =>
        {
            return Ok(());
        }
        Err(e) => return Err(anyhow::anyhow!("WebSocket handshake with {peer}: {e}")),
    };
    let mut rate = relay::Rate::default();
    // The hello comes first, so a blocking read is fine here. A lobby
    // (a `list` instead) may ask again and again, then goes quiet or away.
    ws.get_mut().set_read_timeout(Some(Duration::from_secs(30)))?;
    let hello = loop {
        let msg = match ws.read() {
            Ok(Message::Text(t)) => {
                if let Err(refusal) = relay::check_message(&mut rate, now_ms(), t.len()) {
                    return send_text(&mut ws, &refusal);
                }
                decode(&t)?
            }
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => continue,
            Err(e) if would_block(&e) || gone(&e) => return Ok(()),
            Err(e) if too_big(&e) => return send_text(&mut ws, &relay::error(format!("message too big (the relay takes at most {} bytes)", relay::MAX_MESSAGE_BYTES))),
            Err(e) => return Err(e.into()),
        };
        if msg.get("type").and_then(Value::as_str) != Some("list") {
            break msg;
        }
        let answer = match relay::check_list(&msg, &relay.gate, now_secs()) {
            Ok(list) => {
                let rooms = rooms.lock().unwrap();
                relay::rooms_message(rooms.iter().filter_map(|(name, r)| r.state.listing(name)), &list)
            }
            Err(refusal) => return send_text(&mut ws, &refusal),
        };
        send_text(&mut ws, &answer)?;
    };
    let hello: Hello = match relay::check_hello(&hello, &relay.gate, now_secs()) {
        Ok(h) => h,
        Err(refusal) => return send_text(&mut ws, &refusal),
    };
    let room_name = hello.room.clone();
    let (tx, outbox) = channel::<String>();
    let conn = relay.conns.fetch_add(1, std::sync::atomic::Ordering::Relaxed);

    // Take a seat, or explain why not. Everything a player who comes back
    // must get (welcome, start, the log) goes into their outbox while the
    // room is locked, so no live input can slip in between.
    let (me, rejoined) = {
        let mut rooms = rooms.lock().unwrap();
        if relay.limits.rooms > 0 && rooms.len() >= relay.limits.rooms && !rooms.contains_key(&room_name) {
            drop(rooms);
            eprintln!("[relay] {peer}: refused room {room_name}: already {} rooms", relay.limits.rooms);
            return send_text(&mut ws, &relay::too_many_rooms(relay.limits.rooms));
        }
        let room = rooms
            .entry(room_name.clone())
            .or_insert_with(|| Room { state: relay::Room::new(&hello), members: Vec::new(), log: relay::Log::default(), ws_tick: vec![], ahead: vec![] });
        let seated = match room.state.seat(&room_name, &hello, seed, secret) {
            Ok(s) => s,
            Err(refusal) => {
                // A room made just for this refused hello goes again.
                if room.state.is_empty() {
                    rooms.remove(&room_name);
                }
                drop(rooms);
                return send_text(&mut ws, &refusal);
            }
        };
        let me = seated.me;
        room.members.resize_with(room.state.seats.len(), || None);
        // A replaced connection's outbox closes (this is its only sender),
        // which ends it.
        room.members[me] = Some(Member { conn, tx });
        let tx = &room.members[me].as_ref().unwrap().tx;
        let mut welcome = seated.welcome;
        if seated.rejoined.is_some() {
            welcome["resume"] = json!(room.log.resume(me, room.state.delay));
        }
        if let Some(wt) = &relay.wt {
            welcome["webtransport"] = wt.seat(&room_name, me, conn);
        }
        let _ = tx.send(encode(&welcome));
        if let Some(start) = seated.start {
            room.tell_others(None, &encode(&start));
            println!("[relay] room {room_name} started ({} players)", room.state.players);
        }
        if let Some(r) = &seated.rejoined {
            let _ = tx.send(encode(&r.start));
            for text in room.log.replay(r.from) {
                let _ = tx.send(text.to_string());
            }
            if let Some(back) = &r.back {
                room.tell_others(Some(me), &encode(back));
            }
        }
        (me, seated.rejoined.is_some())
    };
    let verb = if rejoined { "is back as" } else { "is" };
    let who = hello.account.as_ref().map(|a| format!(" ({} {:?})", a.id, a.name)).unwrap_or_default();
    println!("[relay] {peer}{who} {verb} player {} in room {room_name}", me + 1);

    ws.get_mut().set_read_timeout(Some(Duration::from_millis(2)))?;
    let lag = (!relay.lag.is_off()).then(|| (relay.lag.rng(conn), relay::Delayed::default()));
    let result = relay_loop(&mut ws, &outbox, &rooms, &room_name, me, conn, &mut rate, lag);

    // Gone: hold the seat (`away`) or free it (`leave`), tell the others,
    // and drop the room once nobody is left or coming back. A connection
    // replaced by a newer one for the same seat leaves it alone.
    let mut rooms = rooms.lock().unwrap();
    if let Some(room) = rooms.get_mut(&room_name)
        && room.members.get(me).and_then(Option::as_ref).is_some_and(|m| m.conn == conn) {
        room.members[me] = None;
        if let Some(wt) = &relay.wt {
            wt.unseat(&room_name, me);
        }
        let grace = if room.log.full { 0 } else { relay.grace.as_millis() as u64 };
        if let Some(msg) = room.state.disconnect(me, now_ms(), grace) {
            room.tell_others(Some(me), &encode(&msg));
            if msg["type"] == "away" {
                println!("[relay] room {room_name}: holding player {}'s seat for {} s", me + 1, relay.grace.as_secs());
                let (rooms, name) = (relay.rooms.clone(), room_name.clone());
                std::thread::spawn(move || {
                    std::thread::sleep(relay.grace + Duration::from_millis(20));
                    expire(&rooms, &name);
                });
            }
        }
        if room.state.is_empty() {
            rooms.remove(&room_name);
            println!("[relay] room {room_name} closed");
        }
    }
    result
}

/// Give up on the players of a room who did not come back in time.
fn expire(rooms: &Rooms, name: &str) {
    let mut rooms = rooms.lock().unwrap();
    let Some(room) = rooms.get_mut(name) else { return };
    for leave in room.state.expire(now_ms()) {
        room.tell_others(None, &encode(&leave));
    }
    if room.state.is_empty() {
        rooms.remove(name);
        println!("[relay] room {name} closed");
    }
}

#[allow(clippy::too_many_arguments)]
fn relay_loop(
    ws: &mut WebSocket<TcpStream>,
    outbox: &Receiver<String>,
    rooms: &Rooms,
    room: &str,
    me: usize,
    conn: u64,
    rate: &mut relay::Rate,
    mut lag: Option<(relay::LagRng, relay::Delayed<String>)>,
) -> Result<()> {
    let mut last_heard = Instant::now();
    let mut last_ping = Instant::now();
    loop {
        // A player waiting in the lobby for others sends nothing, so ping
        // them: their pong says they are still there.
        if last_ping.elapsed() > PING_EVERY {
            last_ping = Instant::now();
            ws.send(Message::Ping(Default::default()))?;
        }
        loop {
            match outbox.try_recv() {
                Ok(text) => match &mut lag {
                    Some((rng, held)) => held.push(now_ms(), rng.delay(), text),
                    None => ws.send(Message::text(text))?,
                },
                Err(TryRecvError::Empty) => {
                    if let Some((_, held)) = &mut lag {
                        let now = now_ms();
                        while let Some(text) = held.pop_due(now) {
                            ws.send(Message::text(text))?;
                        }
                    }
                    break;
                }
                // The player came back over another connection.
                Err(TryRecvError::Disconnected) => {
                    let _ = ws.close(None);
                    let _ = ws.flush();
                    return Ok(());
                }
            }
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                last_heard = Instant::now();
                if let Err(refusal) = relay::check_message(rate, now_ms(), t.len()) {
                    eprintln!("[relay] room {room}: player {}: {}", me + 1, refusal["message"].as_str().unwrap_or(""));
                    let _ = send_text(ws, &refusal);
                    return Ok(());
                }
                let Some(fwd) = relay::forward(&t, me) else { continue };
                let mut rooms = rooms.lock().unwrap();
                if let Some(r) = rooms.get_mut(room) {
                    // A stale connection (replaced by a newer one) is not heard.
                    if !r.members.get(me).and_then(Option::as_ref).is_some_and(|m| m.conn == conn) {
                        continue;
                    }
                    match fwd.input_tick {
                        Some(tick) => r.heard(me, conn, tick, fwd.text, false),
                        None => r.tell_others(Some(me), &fwd.text),
                    }
                }
            }
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => last_heard = Instant::now(),
            Err(e) if would_block(&e) => {
                // A player that says nothing for a minute is gone (a game
                // in progress sends input every tick).
                if last_heard.elapsed() > Duration::from_secs(60) {
                    return Ok(());
                }
            }
            Err(e) if gone(&e) => return Ok(()),
            Err(e) if too_big(&e) => {
                let why = format!("message too big (the relay takes at most {} bytes)", relay::MAX_MESSAGE_BYTES);
                eprintln!("[relay] room {room}: player {}: {why}", me + 1);
                let _ = send_text(ws, &relay::error(why));
                return Ok(());
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// A message over `relay::MAX_MESSAGE_BYTES` (tungstenite stops reading it).
fn too_big(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Capacity(_))
}

/// The player went away without saying goodbye (closed the window, lost
/// the network): a normal way to leave, not worth an error.
fn gone(e: &tungstenite::Error) -> bool {
    use tungstenite::error::ProtocolError;
    match e {
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => true,
        tungstenite::Error::Protocol(ProtocolError::ResetWithoutClosingHandshake) => true,
        tungstenite::Error::Io(io) => {
            matches!(io.kind(), ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe)
        }
        _ => false,
    }
}

/// A seed for a new room: the relay picks it so every player starts the same.
fn seed() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every effect the engine knows has a place in rollback (plan D4/D5).
    /// A new effect lands in Commit until it is put somewhere else here.
    #[test]
    fn every_effect_has_a_rollback_class() {
        use FxClass::*;
        let cases = [
            (json!({"physics": "add", "id": 1}), State),
            (json!({"tick-rate": 30}), State),
            (json!({"locale": "fr"}), State),
            (json!({"locale": null}), State),
            (json!({"sound": "hit"}), OneShot),
            (json!({"sound": "hit", "volume": 0.5}), OneShot),
            (json!({"rumble": 0, "strong": 1, "ms": 100}), OneShot),
            (json!({"log": "hi"}), OneShot),
            (json!({"sound": "engine", "id": "car"}), Voice),
            (json!({"sound": "wind", "loop": true}), Voice),
            (json!({"sound-stop": "car"}), Voice),
            (json!({"music": "theme"}), Voice),
            (json!({"volume": {"music": 0.5}}), Voice),
            (json!({"save": "slot1", "data": {}}), Commit),
            (json!({"_save": "_x", "data": {}}), Commit),
            (json!({"lobby": "leave"}), Commit),
            (json!({"copy": "text"}), Commit),
            (json!({"ask-close": true}), Commit),
            (json!({"content-scale": 2}), Commit),
            (json!({"title": "t"}), Commit),
            (json!({"fullscreen": true}), Commit),
            (json!({"cursor": "none"}), Commit),
            (json!({"quit": true}), Commit),
            (json!({"something-new": 1}), Commit),
            (json!({"fs": "read", "path": "a"}), Offline),
            (json!({"http": "get", "url": "https://x"}), Offline),
            (json!({"game": "start", "id": "g"}), Offline),
            (json!({"pick": [1, 2], "id": "p"}), Offline),
        ];
        for (e, want) in cases {
            assert_eq!(fx_class(&e), want, "{e}");
        }
    }

    #[test]
    fn open_relay_warns_only_when_reachable_and_ungated() {
        let w = open_relay_warning("0.0.0.0", false).expect("0.0.0.0 with no token warns");
        assert!(w.contains("every network interface") && w.contains("--token") && w.contains("--host 127.0.0.1"), "{w}");
        assert!(open_relay_warning("192.168.1.5", false).unwrap().contains("192.168.1.5"));
        for any in ["::", "[::]", "0:0:0:0:0:0:0:0"] {
            assert!(open_relay_warning(any, false).unwrap().contains("every network interface"), "{any}");
        }
        for local in ["127.0.0.1", "::1", "[::1]", "localhost", "127.0.0.2"] {
            assert_eq!(open_relay_warning(local, false), None, "{local}");
        }
        assert_eq!(open_relay_warning("0.0.0.0", true), None);
    }

    #[test]
    fn desync_check_compares_hashes_as_they_meet() {
        assert!(!DesyncCheck::due(0) && DesyncCheck::due(HASH_EVERY) && !DesyncCheck::due(HASH_EVERY + 1));
        let mut c = DesyncCheck::default();
        // Theirs before ours, then ours: equal, nothing to say.
        assert_eq!(c.theirs(1, 60, 7), None);
        assert_eq!(c.mine(60, 7), None);
        assert_eq!(c.matched, Some(60));
        // Ours first, then a different one of theirs: found, once.
        assert_eq!(c.mine(120, 8), None);
        let d = c.theirs(1, 120, 9).unwrap();
        assert_eq!(d, Desync { tick: 120, player: 1, mine: 8, theirs: 9 });
        assert!(d.to_string().contains("player 2 since tick 120"));
        assert_eq!(c.theirs(2, 120, 10), None, "only the first mismatch is reported");
        // A mismatch found when ours arrives last.
        let mut c = DesyncCheck::default();
        c.theirs(0, 60, 1);
        assert_eq!(c.mine(60, 2).map(|d| d.player), Some(0));
        // Old hashes are forgotten.
        let mut c = DesyncCheck::default();
        for i in 1..=20 {
            c.mine(i * HASH_EVERY, 5);
        }
        assert_eq!(c.mine.len() as u64, HASHES_KEPT);
        assert_eq!(c.theirs(1, HASH_EVERY, 6), None, "too old to compare");

        // Per-tick cadence (`every = 1` on ysc) keeps the 600-tick retention window.
        assert!(!DesyncCheck::due_every(0, 1));
        assert!(DesyncCheck::due_every(1, 1) && DesyncCheck::due_every(2, 1));
        assert!(!DesyncCheck::due_every(60, 0));
        assert_eq!(DesyncCheck::forget(650), Some(50));

        let mut c = DesyncCheck::default();
        for t in 1..=650 {
            assert_eq!(c.mine(t, t as i64 * 10), None);
        }
        assert_eq!(c.mine.len() as u64, HASH_EVERY * HASHES_KEPT);
        assert_eq!(c.theirs(1, 50, 999), None, "tick 50 forgotten at tick 650");
        assert_eq!(
            c.theirs(1, 51, 999),
            Some(Desync { tick: 51, player: 1, mine: 510, theirs: 999 }),
            "tick 51 still retained within 600-tick window"
        );
    }

    /// On ysc, hashes go out HASH_BATCH at a time, and every one of them
    /// arrives with its own tick, so a desync is still pinned to its tick.
    #[test]
    fn hashes_go_out_in_batches() {
        let mut b = HashBatch::default();
        let mut sent = vec![];
        for t in 1..=25 {
            sent.extend(b.push(t, t as i64 * 3, 1, HASH_BATCH));
        }
        assert_eq!(sent.len(), 2, "25 ticks are two full batches so far");
        assert_eq!(sent[0]["tick"], json!(10));
        assert_eq!(sent[0]["hash"], json!(30), "the newest is a plain hash, for older clients");
        assert_eq!(sent[0]["earlier"].as_array().unwrap().len(), HASH_BATCH - 1);
        let got: Vec<(u64, i64)> = sent.iter().flat_map(hashes_in).collect();
        assert_eq!(got, (1..=20).map(|t| (t, t as i64 * 3)).collect::<Vec<_>>());
        // A gap sends what was waiting first, so ticks never shift.
        let gap = b.push(30, 90, 1, HASH_BATCH);
        assert_eq!(gap.len(), 1);
        assert_eq!(hashes_in(&gap[0]), (21..=25).map(|t| (t, t as i64 * 3)).collect::<Vec<_>>());
        let last = b.flush().unwrap();
        assert_eq!(last, json!({"type": "hash", "tick": 30, "hash": 90}), "a lone hash is the old message");
        assert_eq!(b.flush(), None);
        // libys: every 60 ticks, one at a time, as before.
        assert_eq!(b.push(60, 1, HASH_EVERY, 1), vec![json!({"type": "hash", "tick": 60, "hash": 1})]);
        // Batches from players compare like single hashes.
        let mut c = DesyncCheck::default();
        for t in 1..=10 {
            c.mine(t, t as i64);
        }
        let theirs = json!({"type": "hash", "tick": 10, "hash": 10, "every": 1, "earlier": [1, 2, 3, 4, 5, 6, 77, 8, 9]});
        let found: Vec<Desync> = hashes_in(&theirs).into_iter().filter_map(|(t, h)| c.theirs(1, t, h)).collect();
        assert_eq!(found, vec![Desync { tick: 7, player: 1, mine: 7, theirs: 77 }]);
        // Nonsense batches fall back to the newest hash alone.
        assert_eq!(hashes_in(&json!({"tick": 2, "hash": 5, "every": 1, "earlier": [1, 2, 3]})), vec![(2, 5)]);
        assert_eq!(hashes_in(&json!({"tick": 2})), vec![]);
    }

    #[test]
    fn state_diff_names_the_paths_that_differ() {
        let a = json!({"ball": {"x": 1.5, "y": 2}, "score": [1, 2], "mode": "play"});
        let b = json!({"ball": {"x": 1.5000000000000002, "y": 2}, "score": [1, 3], "extra": true, "mode": "play"});
        assert_eq!(
            state_diff(&a, &b, 10),
            vec!["ball.x: 1.5 vs 1.5000000000000002", "extra: (missing) vs true", "score.1: 2 vs 3"]
        );
        assert_eq!(state_diff(&a, &b, 1).len(), 1);
        assert!(state_diff(&a, &a, 10).is_empty());
        assert!(state_diff(&json!({"p": 255.0}), &json!({"p": 255}), 10).is_empty());
    }

    #[test]
    fn messages_are_yaml_and_json_is_accepted() {
        let m = json!({"type": "input", "tick": 3, "input": {"keys": {"up": true}, "mouse": {"x": 12.0, "y": 0.5}}});
        let text = encode(&m);
        assert!(text.contains("type: input"), "not block YAML: {text}");
        let back = decode(&text).unwrap();
        assert_eq!(back["input"]["mouse"]["x"], json!(12), "whole floats become integers");
        assert_eq!(back["input"]["mouse"]["y"], json!(0.5));
        assert_eq!(decode(r#"{"type": "leave", "player": 1}"#).unwrap()["player"], json!(1));
        assert!(decode("- not a map").is_err());
    }

    #[test]
    fn room_names_come_from_the_path() {
        assert_eq!(room_of("ws://localhost:7878/pong-1"), "pong-1");
        assert_eq!(room_of("ws://localhost:7878/a/b?x=1"), "a/b");
        assert_eq!(room_of("ws://localhost:7878"), "lobby");
        assert_eq!(room_of("ws://localhost:7878/"), "lobby");
    }

    #[test]
    fn tokens_come_from_the_query_and_are_checked() {
        assert_eq!(token_of("ws://h:1/room?token=abc&x=1").as_deref(), Some("abc"));
        assert_eq!(token_of("ws://h:1/room"), None);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || serve_on(listener, Gate::token(Some("sesame"))));
        let refused = join(&format!("ws://{addr}/r"), "Test", 1, 2);
        assert!(refused.is_err_and(|e| e.to_string().contains("token")));
        let Joined { client: _c, start, me, .. } = join(&format!("ws://{addr}/r?token=sesame"), "Test", 1, 2).unwrap();
        assert_eq!((me, start["players"].as_u64()), (0, Some(1)));
    }

    #[test]
    fn lockstep_waits_for_every_player() {
        let neutral = json!({"keys": {}});
        let mut l = Lockstep::new(0, 2, 2, &neutral);
        // The first `delay` ticks are neutral for everyone.
        for t in 0..2 {
            assert!(l.ready());
            assert_eq!(l.local(json!({"me": t})), Some(t + 2));
            assert_eq!(l.take(), vec![neutral.clone(), neutral.clone()]);
        }
        // Tick 2 has our input but not player 1's.
        assert!(!l.ready());
        assert_eq!(l.waiting_for(), vec![1]);
        l.receive(1, 3, json!({"them": 3}));
        assert!(!l.ready());
        l.receive(1, 2, json!({"them": 2}));
        assert!(l.ready());
        assert_eq!(l.take(), vec![json!({"me": 0}), json!({"them": 2})]);
        l.receive(1, 0, json!("late")); // already run: dropped
        assert_eq!(l.take(), vec![json!({"me": 1}), json!({"them": 3})]);
        // Our input for a tick that is already here (replayed from the
        // relay's log) is not sampled again.
        l.receive(0, 6, json!({"me": "logged"}));
        assert_eq!(l.local(json!({"me": "now"})), None);
        assert!(l.has(0, 6) && !l.has(1, 6));
    }

    /// tests/net/rollback-vectors.yaml, which web/net.test.mjs runs too.
    #[test]
    fn rollback_vectors() {
        let v = decode(include_str!("../tests/net/rollback-vectors.yaml")).unwrap();
        let cases = v["without-edges"].as_array().unwrap();
        for c in cases {
            assert_eq!(without_edges(&c["in"]), c["out"], "without_edges({})", c["in"]);
        }
        let mut checked = cases.len();
        for case in v["cases"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let n = |k: &str| case[k].as_u64().unwrap();
            let mut r = Rollback::new(n("me") as usize, n("players") as usize, n("delay"), n("window"), &case["neutral"]);
            for (i, step) in case["steps"].as_array().unwrap().iter().enumerate() {
                let at = format!("{name}, step {i}: {step}");
                let tick = |v: &Value| v.as_u64().unwrap();
                if let Some(input) = step.get("local") {
                    assert_eq!(json!(r.local(input.clone())), step["tick"], "{at}");
                } else if let Some(m) = step.get("receive") {
                    r.receive(m["player"].as_u64().unwrap() as usize, tick(&m["tick"]), m["input"].clone());
                } else if let Some(t) = step.get("run") {
                    let s = r.run(tick(t));
                    assert_eq!(s.tick, tick(t), "{at}");
                    if let Some(want) = step.get("inputs") {
                        assert_eq!(&json!(s.inputs), want, "{at}");
                    }
                    if let Some(want) = step.get("predicted") {
                        assert_eq!(&json!(s.predicted), want, "{at}");
                    }
                } else if let Some(times) = step.get("advance") {
                    for _ in 0..tick(times) {
                        r.run(r.next);
                    }
                } else if let Some(m) = step.get("predicted") {
                    assert_eq!(r.predicted(m["player"].as_u64().unwrap() as usize, tick(&m["tick"])), step["input"], "{at}");
                } else if let Some(m) = step.get("skip") {
                    let rtt = m["rtt"].as_f64().unwrap();
                    let said: Vec<u64> = (0..tick(&m["times"])).filter(|_| r.should_skip(rtt)).collect();
                    assert_eq!(json!(said), step["skipped"], "{at}");
                } else if let Some(want) = step.get("expect").and_then(Value::as_object) {
                    let got = json!({
                        "next": r.next,
                        "confirmed": r.confirmed(),
                        "settled": r.settled(),
                        "rollback_to": r.rollback_to(),
                        "can_advance": r.can_advance(),
                        "waiting_for": r.waiting_for(),
                    });
                    for (k, w) in want {
                        assert_eq!(&got[k], w, "{at}: {k}");
                    }
                } else {
                    panic!("{at}: unknown step");
                }
                checked += 1;
            }
        }
        assert!(checked > 50, "only {checked} checks ran");
    }

    #[test]
    fn rollback_forgets_settled_inputs() {
        let n = json!({"keys": {}});
        let mut r = Rollback::new(0, 2, 2, ROLLBACK_WINDOW, &n);
        for t in 0..1000u64 {
            r.local(n.clone());
            if t >= 2 {
                r.receive(1, t, n.clone());
            }
            r.run(r.next);
            assert!(r.inputs.len() <= 4 && r.ran.len() <= 1, "tick {t}: {} inputs, {} ran", r.inputs.len(), r.ran.len());
        }
        assert_eq!(r.settled(), 1000);
    }

    #[test]
    fn merged_dt_is_canonical() {
        assert_eq!(merged_input(0.0, 5, vec![])["dt"], json!(0));
        assert_eq!(merged_input(1.0 / 60.0, 5, vec![])["dt"], json!(1.0 / 60.0));
    }

    #[test]
    fn edges() {
        assert!(!has_edge(&json!({"pressed": {}, "text": "", "pads": []})));
        assert!(has_edge(&json!({"pressed": {"space": true}})));
        assert!(has_edge(&json!({"text": "a"})));
        assert!(has_edge(&json!({"pads": [{"pressed": {"a": true}}]})));
        assert!(!has_edge(&json!({"touches": [{"id": 0, "pressed": false, "released": false}]})));
        assert!(has_edge(&json!({"touches": [{"id": 0, "pressed": false, "released": true}]})));
    }

    /// Wait for a message of type `ty`, skipping others.
    fn expect(c: &Client, ty: &str) -> Value {
        loop {
            match c.wait() {
                Event::Message(m) if m["type"] == ty => return m,
                Event::Message(_) => {}
                Event::Closed(why) => panic!("closed while waiting for {ty}: {why}"),
            }
        }
    }

    /// Everything a relay must do, run against a relay at `base` (a
    /// `ws://` or `wss://` URL without a room). `token` is the relay's token,
    /// if it has one. Room names get `tag` so runs do not meet.
    fn relay_conformance(base: &str, token: Option<&str>, tag: &str) {
        let url = |room: &str| {
            let t = token.map(|t| format!("?token={t}")).unwrap_or_default();
            format!("{}/{room}-{tag}{t}", base.trim_end_matches('/'))
        };

        // Two clients meet in a room, get the same seed and trade inputs.
        let u = url("pair");
        let second = std::thread::spawn(move || join(&u, "Test", 2, 3).unwrap());
        std::thread::sleep(Duration::from_millis(200));
        let Joined { client: a, start: start_a, me: me_a, .. } = join(&url("pair"), "Test", 2, 3).unwrap();
        let Joined { client: b, start: start_b, me: me_b, .. } = second.join().unwrap();
        assert_eq!(start_a["seed"], start_b["seed"]);
        assert_eq!(start_a["delay"], json!(3));
        let mut seats = [me_a, me_b];
        seats.sort();
        assert_eq!(seats, [0, 1]);
        a.send(json!({"type": "input", "tick": 3, "player": 7, "input": {"keys": {"up": true}, "x": 2.0}}));
        let got = expect(&b, "input");
        assert_eq!(got["player"], json!(me_a), "the relay stamps the sender");
        assert_eq!(got["tick"], json!(3));
        assert_eq!(got["input"], json!({"keys": {"up": true}, "x": 2}));

        // A third player is turned away, and so is another game.
        let third = join(&url("pair"), "Test", 2, 3);
        assert!(third.is_err_and(|e| e.to_string().contains("full")));
        let other = std::thread::spawn({
            let u = url("game");
            move || join(&u, "Test", 2, 3)
        });
        std::thread::sleep(Duration::from_millis(300));
        let wrong = join(&url("game"), "Other", 2, 3);
        assert!(wrong.is_err_and(|e| e.to_string().contains("Other")));

        // A player who drops out of a started game is `away` (their seat is
        // held for them), and comes back with their secret.
        drop(a);
        assert_eq!(expect(&b, "away")["player"], json!(me_a));
        drop(b);
        rejoin_conformance(&url("back"));

        // A seat left before the start goes to the next player.
        let quitter = Client::connect(&url("early")).unwrap();
        let mut hello = json!({"type": "hello", "room": room_of(&url("early")), "players": 2, "game": "Test", "version": VERSION});
        if let Some(t) = token {
            hello["token"] = json!(t);
        }
        quitter.send(hello);
        assert_eq!(expect(&quitter, "welcome")["player"], json!(0));
        drop(quitter);
        std::thread::sleep(Duration::from_millis(300));
        let u = url("early");
        let second = std::thread::spawn(move || join(&u, "Test", 2, 3).unwrap());
        std::thread::sleep(Duration::from_millis(200));
        let Joined { client: _c, start: start_c, me: me_c, .. } = join(&url("early"), "Test", 2, 3).unwrap();
        let Joined { client: _d, start: start_d, me: me_d, .. } = second.join().unwrap();
        assert_eq!(start_c["seed"], start_d["seed"]);
        let mut seats = [me_c, me_d];
        seats.sort();
        assert_eq!(seats, [0, 1]);

        // The game-mismatch room's first player gets a seat, then the room
        // is filled by a matching player.
        let Joined { client: _e, start: _, me: _, .. } = join(&url("game"), "Test", 2, 3).unwrap();
        other.join().unwrap().unwrap();

        lobby_conformance(base, token, tag);

        // Without the token, nobody gets in.
        if token.is_some() {
            let base = format!("{}/nope-{tag}", base.trim_end_matches('/'));
            assert!(join(&base, "Test", 1, 2).is_err_and(|e| e.to_string().contains("token")));
        }
    }

    /// One machine in a lockstep game, for driving games through a relay
    /// in tests: each network tick it sends an input made from its player
    /// number and the tick, and it keeps every merged input it ran.
    struct Player {
        client: Client,
        lock: Lockstep,
        ran: Vec<Vec<Value>>,
        /// Every other message, oldest first.
        heard: Vec<Value>,
    }

    impl Player {
        fn new(j: Joined) -> Player {
            let players = j.start["players"].as_u64().unwrap() as usize;
            let delay = j.start["delay"].as_u64().unwrap();
            Player { lock: Lockstep::new(j.me, players, delay, &json!("neutral")), client: j.client, ran: vec![], heard: vec![] }
        }

        /// Read what arrived and run every tick that is ready, up to `until`.
        fn step(&mut self, until: usize) {
            while let Some(Event::Message(m)) = self.client.poll() {
                if m["type"] == "input" {
                    let (p, t) = (m["player"].as_u64().unwrap() as usize, m["tick"].as_u64().unwrap());
                    self.lock.receive(p, t, m["input"].clone());
                } else {
                    self.heard.push(m);
                }
            }
            while self.ran.len() < until && self.lock.ready() {
                let input = json!({"p": self.lock.me, "t": self.lock.next + self.lock.delay});
                if let Some(tick) = self.lock.local(input.clone()) {
                    self.client.send(json!({"type": "input", "tick": tick, "input": input}));
                }
                self.ran.push(self.lock.take());
            }
        }
    }

    /// Run players until each has run `ticks` ticks.
    fn play(players: &mut [&mut Player], ticks: usize) {
        for _ in 0..2000 {
            for p in players.iter_mut() {
                p.step(ticks);
            }
            if players.iter().all(|p| p.ran.len() >= ticks) {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("the game stalled: {:?}", players.iter().map(|p| p.ran.len()).collect::<Vec<_>>());
    }

    /// Run a player until it hears a message of type `ty` (and take it).
    fn hear(p: &mut Player, ty: &str) -> Value {
        for _ in 0..2000 {
            p.step(usize::MAX);
            if let Some(i) = p.heard.iter().position(|m| m["type"] == ty) {
                return p.heard.remove(i);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("never heard {ty}");
    }

    /// Drop, rejoin and catch-up, in a two-player game at `url`.
    fn rejoin_conformance(url: &str) {
        let u = url.to_string();
        let second = std::thread::spawn(move || join(&u, "Test", 2, 3).unwrap());
        std::thread::sleep(Duration::from_millis(200));
        let a = join(url, "Test", 2, 3).unwrap();
        let b = second.join().unwrap();
        let start = a.start.clone();
        let secret = a.secret().expect("welcome carries a rejoin secret");
        let me_a = a.me;
        let (mut a, mut b) = (Player::new(a), Player::new(b));
        play(&mut [&mut a, &mut b], 40);
        drop(a);
        let away = hear(&mut b, "away");
        assert_eq!(away["player"], json!(me_a));
        assert!(away["seconds"].as_u64().is_some_and(|s| s > 0));
        // B has run what it can (up to the inputs A sent before it
        // dropped), and waits.
        let stuck = b.ran.len();
        assert!(!b.lock.ready(), "B should be waiting for A");

        // Without the secret, the seat stays held.
        let stranger = join_with(url, "Test", 2, 3, false, &["not-the-secret".into()]);
        assert!(stranger.is_err_and(|e| e.to_string().contains("full")));

        // With it, A is back in its seat, with the room's seed, and the log
        // brings a fresh machine back to where B is.
        let back = join_with(url, "Test", 2, 3, false, &[secret.clone()]).unwrap();
        assert_eq!((back.me, back.secret(), &back.start["seed"]), (me_a, Some(secret.clone()), &start["seed"]));
        let resume = back.resume().expect("welcome says where to resume");
        assert!(resume as usize >= stuck, "resume {resume} is behind B at {stuck}");
        assert_eq!(hear(&mut b, "back")["player"], json!(me_a));
        let mut a = Player::new(back);
        play(&mut [&mut a, &mut b], stuck + 40);
        assert_eq!(a.ran[..stuck + 40], b.ran[..stuck + 40], "the rejoined machine ran different inputs");
        // A's own inputs from before the drop came back from the log, not
        // from sampling again.
        assert_eq!(a.ran[10][me_a], json!({"p": me_a, "t": 10}));

        // Taking the seat over a connection that still looks open works too
        // (a dead network may take the relay a while to notice), and asks
        // only for what the new connection lacks.
        let from = a.lock.next;
        let client = Client::connect(url).unwrap();
        client.send(rejoin_hello(url, "Test", &secret, from, false));
        let w = expect(&client, "welcome");
        assert_eq!((w["player"].clone(), w["rejoined"].clone()), (json!(me_a), json!(true)));
        expect(&client, "start");
        let replayed = expect(&client, "input");
        assert!(replayed["tick"].as_u64().unwrap() >= from, "replayed from before {from}: {replayed}");
        drop(client);
        assert_eq!(hear(&mut b, "away")["player"], json!(me_a));
        assert!(!b.heard.iter().any(|m| m["type"] == "back"), "a takeover is not news to the others");
        drop(b);
    }

    /// Poll a lobby until its snapshot passes `ok`; returns the room that
    /// started, if one did.
    fn settle(l: &mut Lobby, what: &str, ok: impl Fn(&Value) -> bool) -> Option<(Joined, String)> {
        for _ in 0..400 {
            let started = l.poll();
            if started.is_some() || ok(&l.snapshot()) {
                return started;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("the lobby never got to {what}: {}", l.snapshot());
    }

    /// The lobby: open public rooms are listed, private and started ones are
    /// not, and a password keeps others out.
    fn lobby_conformance(base: &str, token: Option<&str>, tag: &str) {
        let relay = format!("{}{}", base.trim_end_matches('/'), token.map(|t| format!("?token={t}")).unwrap_or_default());
        let game = format!("Lobby {tag}");
        let (open, secret, locked) = (format!("open-{tag}"), format!("secret-{tag}"), format!("locked-{tag}"));
        let mut host = Lobby::new(&relay, &game);
        host.join(&open, 2, 3, false, "");
        let mut hidden = Lobby::new(&relay, &game);
        hidden.join(&secret, 2, 3, true, "");
        let mut keeper = Lobby::new(&relay, &game);
        keeper.join(&locked, 3, 5, false, "pw");
        for l in [&mut host, &mut hidden, &mut keeper] {
            settle(l, "waiting", |s| s["status"] == "waiting");
        }
        assert_eq!(host.snapshot()["me"], json!(0));

        let mut browser = Lobby::new(&relay, &game);
        browser.list();
        settle(&mut browser, "a list", |s| s["rooms"].is_array());
        assert_eq!(browser.snapshot()["rooms"], json!([
            {"room": locked, "game": game, "players": 3, "seated": 1, "delay": 5, "locked": true, "runtime": crate::ys::runtime_id()},
            {"room": open, "game": game, "players": 2, "seated": 1, "delay": 3, "locked": false, "runtime": crate::ys::runtime_id()},
        ]));
        let mut other_game = Lobby::new(&relay, &format!("Other {tag}"));
        other_game.list();
        settle(&mut other_game, "a list", |s| s["rooms"].is_array());
        assert_eq!(other_game.snapshot()["rooms"], json!([]));

        // A locked room needs its password; a private one is joined by name.
        let mut guest = Lobby::new(&relay, &game);
        guest.join(&locked, 2, 3, false, "");
        settle(&mut guest, "a refusal", |s| s["error"].is_string());
        assert!(guest.snapshot()["error"].as_str().unwrap().contains("password"), "{}", guest.snapshot());
        assert_eq!(guest.snapshot()["status"], "idle");
        guest.join(&secret, 2, 3, false, "");
        let (Joined { client: _g, start: start_g, me: me_g, .. }, room_g) = settle(&mut guest, "the start", |_| false).unwrap();
        let (Joined { client: _h, start: start_h, me: me_h, .. }, _) = settle(&mut hidden, "the start", |_| false).unwrap();
        assert_eq!((room_g.as_str(), me_g, me_h), (secret.as_str(), 1, 0));
        assert_eq!(start_g["seed"], start_h["seed"]);

        // Leaving before the start takes the room off the list.
        host.join(&format!("moved-{tag}"), 2, 3, false, "");
        settle(&mut host, "waiting", |s| s["status"] == "waiting" && s["room"] == json!(format!("moved-{tag}")));
        std::thread::sleep(Duration::from_millis(300));
        browser.list();
        settle(&mut browser, "the new list", |s| s["rooms"].as_array().is_some_and(|r| r.iter().any(|r| r["room"] == json!(format!("moved-{tag}")))));
        let names: Vec<Value> = browser.snapshot()["rooms"].as_array().unwrap().iter().map(|r| r["room"].clone()).collect();
        assert_eq!(names, vec![json!(locked), json!(format!("moved-{tag}"))]);
    }

    /// A raw WebSocket to a relay, for sending what a well-behaved client
    /// never would. Returns the first `error` message's text, or "closed".
    fn raw_until_error(url: &str, send: impl FnOnce(&mut WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>)) -> String {
        let (mut ws, _) = tungstenite::connect(url).unwrap();
        send(&mut ws);
        let _ = ws.flush();
        loop {
            match ws.read() {
                Ok(Message::Text(t)) => {
                    let m = decode(&t).unwrap();
                    if m["type"] == "error" {
                        return m["message"].as_str().unwrap_or("").to_string();
                    }
                }
                Ok(Message::Close(_)) | Err(_) => return "closed".into(),
                Ok(_) => {}
            }
        }
    }

    /// The relay's limits: rooms, connections per address, message size
    /// and rate. A normal game is under all of them.
    #[test]
    fn the_relay_has_limits() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("ws://{}", listener.local_addr().unwrap());
        let limits = Limits { rooms: 2, connections: 0, per_ip: 4 };
        std::thread::spawn(move || serve_limited(listener, Gate::default(), Duration::from_secs(5), None, None, limits));
        std::thread::sleep(Duration::from_millis(100));
        let url = |room: &str| format!("{base}/{room}");
        let sit = |room: &str| {
            let c = Client::connect(&url(room)).unwrap();
            c.send(hello(room, "Test", 2, 3, &url(room)));
            expect(&c, "welcome");
            c
        };

        // Two rooms fit; a third is refused, but joining one that exists works.
        let a = sit("one");
        let b = sit("two");
        let c = Client::connect(&url("three")).unwrap();
        c.send(hello("three", "Test", 2, 3, &url("three")));
        assert!(expect(&c, "error")["message"].as_str().unwrap().contains("2 rooms"));
        drop(c);
        let a2 = sit("one");
        expect(&a2, "start");

        // Four connections from one address (a, b, a2 and this one); the
        // fifth is turned away before its handshake.
        let d = Client::connect(&url("two")).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let refused = Client::connect(&url("two")).err().expect("a fifth connection from one address is refused");
        assert!(format!("{refused:#}").contains("429"), "{refused:#}");
        drop((d, b));
        std::thread::sleep(Duration::from_millis(200));

        // A message over the size limit, and a flood of small ones, each
        // close the connection with an error saying why.
        let big = raw_until_error(&url("big"), |ws| {
            let _ = ws.send(Message::text("x".repeat(relay::MAX_MESSAGE_BYTES + 1)));
        });
        assert!(big.contains("too big"), "{big}");
        let flood = raw_until_error(&url("flood"), |ws| {
            ws.send(Message::text(encode(&hello("flood", "Test", 2, 3, &url("flood"))))).unwrap();
            for t in 0..(relay::MESSAGE_BURST as u64 + 1000) {
                if ws.send(Message::text(format!("{{type: input, tick: {t}, input: {{}}}}"))).is_err() {
                    break;
                }
            }
        });
        assert!(flood.contains("too many messages"), "{flood}");
        drop((a, a2));
    }

    #[test]
    fn a_held_seat_runs_out() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/short", listener.local_addr().unwrap());
        std::thread::spawn(move || serve_with(listener, Gate::default(), Duration::from_millis(300), None, None));
        let u = url.clone();
        let second = std::thread::spawn(move || join(&u, "Test", 2, 3).unwrap());
        std::thread::sleep(Duration::from_millis(200));
        let a = join(&url, "Test", 2, 3).unwrap();
        let b = second.join().unwrap();
        let secret = a.secret().unwrap();
        drop(a);
        assert_eq!(expect(&b.client, "away")["seconds"], json!(1));
        let started = Instant::now();
        assert_eq!(expect(&b.client, "leave")["player"], json!(1 - b.me));
        assert!(started.elapsed() < Duration::from_secs(2));
        // Too late: the seat is gone.
        assert!(join_with(&url, "Test", 2, 3, false, &[secret]).is_err_and(|e| e.to_string().contains("full")));
    }

    #[test]
    fn secrets_are_kept_per_room() {
        let s = Secrets::for_room("ws://h:1/secrets-test?token=x", "G");
        assert_eq!(s.path, Secrets::for_room("ws://h:1/secrets-test", "G").path, "the token is not part of the key");
        assert_ne!(s.path, Secrets::for_room("ws://h:1/secrets-test", "H").path);
        s.keep(0, "a");
        s.keep(1, "b");
        assert_eq!(s.all(), vec!["a", "b"]);
        s.forget(0);
        s.forget(1);
        assert!(s.all().is_empty() && !s.path.exists());
    }

    #[test]
    fn room_urls() {
        assert_eq!(room_url("ws://h:7878", "pong-1"), "ws://h:7878/pong-1");
        assert_eq!(room_url("wss://h/old/?token=t", "r"), "wss://h/r?token=t");
        assert_eq!(clean_room("  My room #2! "), "My-room--2");
        let mut l = Lobby::new("ws://h:1?token=t", "YS Pong");
        assert_eq!(l.shown_relay(), "ws://h:1");
        assert_eq!(without_query("wss://h/r?token=t&login=a.b.c#x"), "wss://h/r");
        assert!(l.made_up_name().starts_with("ys-pong-"));
    }

    #[test]
    fn the_relay_follows_the_protocol() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("ws://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || serve_on(listener, Gate::default()));
        relay_conformance(&base, None, "native");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("ws://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || serve_on(listener, Gate::token(Some("sesame"))));
        relay_conformance(&base, Some("sesame"), "native-token");
    }

    /// A relay on 127.0.0.1 with WebTransport: its WebSocket URL, and its
    /// WebTransport side.
    fn wt_relay(port: u16) -> (String, WtRelay) {
        let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
        let base = format!("ws://{}", listener.local_addr().unwrap());
        let wt = WtRelay::start("127.0.0.1", port, crate::wt::Cert::SelfSigned).unwrap();
        let w = wt.clone();
        std::thread::spawn(move || serve_with(listener, Gate::default(), Duration::from_secs(relay::DEFAULT_REJOIN_TIMEOUT), Some(w), None));
        (base, wt)
    }

    /// Seat `how`-clients in a new room and wait for the start (and for
    /// those that take WebTransport to attach).
    fn seat_all(url: &str, hows: &[Transports]) -> Vec<(Client, usize)> {
        let mut clients = vec![];
        for (i, how) in hows.iter().enumerate() {
            let c = Client::connect_with(url, *how).unwrap();
            c.send(hello(&room_of(url), "Test", hows.len(), 2, url));
            let me = expect(&c, "welcome")["player"].as_u64().unwrap() as usize;
            assert_eq!(me, i);
            clients.push((c, me));
        }
        for (c, _) in &clients {
            expect(c, "start");
        }
        let t = Instant::now();
        while clients.iter().zip(hows).any(|((c, _), h)| h.webtransport && !c.datagrams()) {
            assert!(t.elapsed() < Duration::from_secs(5), "WebTransport did not come up");
            std::thread::sleep(Duration::from_millis(20));
        }
        clients
    }

    /// Collect `input` messages until every tick in `ticks` from `player`
    /// is here; returns how many messages that took.
    fn inputs_from(c: &Client, player: usize, ticks: std::ops::Range<u64>) -> usize {
        let mut want: std::collections::BTreeSet<u64> = ticks.collect();
        let mut seen = 0;
        let t = Instant::now();
        while !want.is_empty() {
            assert!(t.elapsed() < Duration::from_secs(5), "inputs for ticks {want:?} never came");
            match c.poll() {
                Some(Event::Message(m)) if m["type"] == "input" => {
                    assert_eq!(m["player"], json!(player));
                    let tick = m["tick"].as_u64().unwrap();
                    assert_eq!(m["input"], json!({"n": tick}), "tick {tick}");
                    want.remove(&tick);
                    seen += 1;
                }
                Some(Event::Closed(why)) => panic!("closed: {why}"),
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        seen
    }

    #[test]
    fn webtransport_carries_inputs_and_mixes_with_websockets() {
        let (base, wt) = wt_relay(0);
        // Everything else works as before with WebTransport on.
        relay_conformance(&base, None, "wt");
        let dg = Transports { webtransport: true, ws_inputs: false };
        let ws = Transports { webtransport: false, ws_inputs: true };

        // Inputs sent as datagrams alone get through, repeated.
        let url = format!("{base}/datagrams");
        let pair = seat_all(&url, &[dg, dg]);
        assert_eq!(wt.attached("datagrams"), 2);
        for t in 2..40 {
            pair[0].0.send(json!({"type": "input", "tick": t, "input": {"n": t}}));
            std::thread::sleep(Duration::from_millis(1));
        }
        let seen = inputs_from(&pair[1].0, 0, 2..40);
        assert!(seen > 38, "each datagram repeats the last inputs ({seen} messages)");
        // Leaving closes the session too.
        drop(pair);
        let t = Instant::now();
        while wt.attached("datagrams") > 0 {
            assert!(t.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(20));
        }

        // A room can mix a WebTransport client with a WebSocket-only one
        // (an old engine, or a browser without WebTransport).
        let url = format!("{base}/mixed");
        let mixed = seat_all(&url, &[Transports { webtransport: true, ws_inputs: true }, ws]);
        assert!(mixed[0].0.datagrams() && !mixed[1].0.datagrams());
        for t in 2..20 {
            mixed[0].0.send(json!({"type": "input", "tick": t, "input": {"n": t}}));
            mixed[1].0.send(json!({"type": "input", "tick": t, "input": {"n": t}}));
        }
        inputs_from(&mixed[1].0, 0, 2..20);
        inputs_from(&mixed[0].0, 1, 2..20);

        // An input that only ever went out as a datagram (its WebSocket copy
        // lost with a dying connection) still reaches a WebSocket-only
        // player: the relay passes it on over their WebSocket, once.
        let url = format!("{base}/dg-only");
        let pair = seat_all(&url, &[dg, ws]);
        for t in 2..30 {
            pair[0].0.send(json!({"type": "input", "tick": t, "input": {"n": t}}));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(inputs_from(&pair[1].0, 0, 2..30), 28, "each input over the WebSocket exactly once");
    }

    #[test]
    fn test_lag_holds_what_players_are_sent_and_keeps_it_in_order() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let base = format!("ws://127.0.0.1:{port}");
        let wt = WtRelay::start("127.0.0.1", port, crate::wt::Cert::SelfSigned).unwrap();
        let w = wt.clone();
        let lag = relay::Lag { ms: 80, jitter: 40, seed: 3 };
        std::thread::spawn(move || serve_lagged(listener, Gate::default(), Duration::from_secs(5), Some(w), None, Limits::default(), lag));
        // Everything else works as before, only later.
        relay_conformance(&base, None, "lagged");

        // Over the WebSocket: no input before the lag's least, all in order.
        let ws = Transports { webtransport: false, ws_inputs: true };
        let pair = seat_all(&format!("{base}/lagged-ws"), &[ws, ws]);
        let sent = Instant::now();
        for t in 2..30 {
            pair[0].0.send(json!({"type": "input", "tick": t, "input": {"n": t}}));
            pair[0].0.send(json!({"type": "hash", "tick": t, "hash": "h"}));
        }
        let (mut ticks, mut first) = (vec![], None);
        while ticks.len() < 28 {
            assert!(sent.elapsed() < Duration::from_secs(5), "inputs never came: {ticks:?}");
            match pair[1].0.poll() {
                Some(Event::Message(m)) if m["type"] == "input" => {
                    first.get_or_insert(sent.elapsed());
                    ticks.push(m["tick"].as_u64().unwrap());
                }
                Some(Event::Closed(why)) => panic!("closed: {why}"),
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(1)),
            }
        }
        assert!(first.unwrap() >= Duration::from_millis(40), "came after {:?}", first.unwrap());
        assert_eq!(ticks, (2..30).collect::<Vec<_>>(), "in the order sent");

        // As datagrams (which may come in any order): all of them get there.
        let dg = Transports { webtransport: true, ws_inputs: false };
        let pair = seat_all(&format!("{base}/lagged-dg"), &[dg, dg]);
        for t in 2..40 {
            pair[0].0.send(json!({"type": "input", "tick": t, "input": {"n": t}}));
            std::thread::sleep(Duration::from_millis(1));
        }
        inputs_from(&pair[1].0, 0, 2..40);
    }

    #[test]
    fn a_failed_webtransport_falls_back_to_the_websocket() {
        let (_, wt) = wt_relay(0);
        // A wrong key is refused, and a port nobody answers on times out:
        // both leave the client on its WebSocket.
        let (inbox, _rx) = channel();
        let mut welcome = json!({"type": "welcome", "player": 0, "players": 2, "room": "r",
            "webtransport": wt.seat("r", 0, 0)});
        welcome["webtransport"]["key"] = json!("wrong");
        let refused = Arc::new(AtomicBool::new(false));
        let ip = Some("127.0.0.1".parse().unwrap());
        WtClient::open(&welcome, ip, "127.0.0.1", inbox.clone(), refused.clone()).unwrap();
        let silent = UdpSocketHold::new();
        welcome["webtransport"]["port"] = json!(silent.port());
        let timed_out = Arc::new(AtomicBool::new(false));
        let w = WtClient::open(&welcome, ip, "127.0.0.1", inbox, timed_out.clone()).unwrap();
        std::thread::sleep(Duration::from_millis(5500));
        assert!(!refused.load(Ordering::Relaxed) && !timed_out.load(Ordering::Relaxed));
        assert!(!w.send(1, json!({})), "the session is gone");
        assert_eq!(wt.attached("r"), 0);

        // A relay whose WebTransport nobody can reach (UDP blocked, say):
        // its clients play over the WebSocket, even one set to send inputs
        // as datagrams only once they flow.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("ws://{}", listener.local_addr().unwrap());
        let blocked = wt.offering(silent.port());
        std::thread::spawn(move || serve_with(listener, Gate::default(), Duration::from_secs(relay::DEFAULT_REJOIN_TIMEOUT), Some(blocked), None));
        let url = format!("{base}/fallback");
        let a = Client::connect_with(&url, Transports { webtransport: true, ws_inputs: false }).unwrap();
        let b = Client::connect(&url).unwrap();
        a.send(hello("fallback", "Test", 2, 2, &url));
        assert!(expect(&a, "welcome").get("webtransport").is_some(), "the relay offers WebTransport");
        b.send(hello("fallback", "Test", 2, 2, &url));
        expect(&a, "start");
        expect(&b, "start");
        for t in 2..10 {
            a.send(json!({"type": "input", "tick": t, "input": {"n": t}}));
            b.send(json!({"type": "input", "tick": t, "input": {"n": t}}));
        }
        inputs_from(&b, 0, 2..10);
        inputs_from(&a, 1, 2..10);
        std::thread::sleep(Duration::from_millis(5500));
        assert!(!a.datagrams() && !b.datagrams());
        a.send(json!({"type": "input", "tick": 10, "input": {"n": 10}}));
        inputs_from(&b, 0, 10..11);
    }

    /// A UDP port that takes packets and never answers.
    struct UdpSocketHold(std::net::UdpSocket);
    impl UdpSocketHold {
        fn new() -> Self {
            UdpSocketHold(std::net::UdpSocket::bind("127.0.0.1:0").unwrap())
        }
        fn port(&self) -> u16 {
            self.0.local_addr().unwrap().port()
        }
    }

    /// Stalls of a two-player lockstep match at 60 ticks/s, over WebSockets
    /// alone and then with WebTransport. To see packet loss, drop packets
    /// to and from the relay's port first, for example 5% of them:
    ///
    /// ```sh
    /// for d in --dport --sport; do for p in tcp udp; do
    ///   iptables -A INPUT -i lo -p $p $d 7979 -m statistic --mode random --probability 0.05 -j DROP
    /// done; done
    /// GAY_LOSS_SECS=60 cargo test --release -- --ignored --nocapture stalls_under_loss
    /// iptables -F INPUT
    /// ```
    #[test]
    #[ignore = "a measurement; see its comment"]
    fn stalls_under_loss() {
        let secs: u64 = std::env::var("GAY_LOSS_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(20);
        let port: u16 = std::env::var("GAY_LOSS_PORT").ok().and_then(|s| s.parse().ok()).unwrap_or(7979);
        let delay: u64 = std::env::var("GAY_LOSS_DELAY").ok().and_then(|s| s.parse().ok()).unwrap_or(DEFAULT_DELAY);
        let (base, _wt) = wt_relay(port);
        for (name, webtransport) in [("WebSocket", false), ("WebTransport", true)] {
            let how = Transports { webtransport, ws_inputs: true };
            let url = format!("{base}/loss-{name}");
            let players: Vec<_> = (0..2)
                .map(|_| {
                    let c = Client::connect_with(&url, how).unwrap();
                    c.send(hello(&room_of(&url), "Test", 2, delay, &url));
                    c
                })
                .collect();
            let mut runs = vec![];
            for c in players {
                let me = expect(&c, "welcome")["player"].as_u64().unwrap() as usize;
                expect(&c, "start");
                runs.push(std::thread::spawn(move || play_timed(c, me, delay, Duration::from_secs(secs))));
            }
            std::thread::sleep(Duration::from_millis(100));
            for (p, r) in runs.into_iter().enumerate() {
                let s = r.join().unwrap();
                let over = |ms: u128| s.stalls.iter().filter(|d| d.as_millis() > ms).count();
                let total: Duration = s.stalls.iter().sum();
                println!(
                    "{name:12} player {}: {} ticks, {} stalls ({} over 50 ms, {} over 100 ms, {} over 250 ms), {} ms stalled, longest {} ms, datagrams {}",
                    p + 1, s.ticks, s.stalls.len(), over(50), over(100), over(250), total.as_millis(),
                    s.stalls.iter().max().unwrap_or(&Duration::ZERO).as_millis(), s.datagrams,
                );
            }
        }
    }

    struct Played {
        ticks: u64,
        stalls: Vec<Duration>,
        datagrams: bool,
    }

    /// What the engine's net_step does, at 60 ticks/s: send our input for
    /// `delay` ticks ahead, and run a tick once everyone's input is here.
    fn play_timed(c: Client, me: usize, delay: u64, length: Duration) -> Played {
        let dt = Duration::from_micros(16_667);
        let mut lock = Lockstep::new(me, 2, delay, &json!({}));
        let (start, mut last, mut acc) = (Instant::now(), Instant::now(), Duration::ZERO);
        let mut stalled: Option<Instant> = None;
        let mut out = Played { ticks: 0, stalls: vec![], datagrams: false };
        while start.elapsed() < length {
            while let Some(ev) = c.poll() {
                match ev {
                    Event::Message(m) if m["type"] == "input" => {
                        let (p, t) = (m["player"].as_u64().unwrap(), m["tick"].as_u64().unwrap());
                        lock.receive(p as usize, t, m["input"].clone());
                    }
                    Event::Message(_) => {}
                    Event::Closed(why) => panic!("closed: {why}"),
                }
            }
            acc += last.elapsed();
            last = Instant::now();
            while acc >= dt {
                if !lock.ready() {
                    stalled.get_or_insert_with(Instant::now);
                    acc = acc.min(dt);
                    break;
                }
                if let Some(s) = stalled.take() {
                    out.stalls.push(s.elapsed());
                }
                let input = json!({"keys": {"up": out.ticks % 30 < 15}, "pressed": {}, "mouse": {"x": out.ticks, "y": 0}});
                let tick = lock.local(input.clone());
                c.send(json!({"type": "input", "tick": tick, "input": input}));
                lock.take();
                out.ticks += 1;
                acc -= dt;
            }
            out.datagrams |= c.datagrams();
            std::thread::sleep(Duration::from_millis(1));
        }
        out
    }

    /// A relay with accounts (signing with `key`, which it trusts): logins
    /// are checked, and every player learns everyone's account.
    fn accounts_conformance(base: &str, key: &auth::Key, tag: &str) {
        let now = now_secs();
        let login = |id: &str, name: &str, ttl: u64| {
            let who = Account { id: format!("{id}-{tag}"), name: name.into() };
            auth::issue(key, &auth::claims(&who, now, ttl, None, None)).unwrap()
        };
        let room = format!("{base}/acc-{tag}");
        // No login, an expired one, or one signed by another key: refused.
        assert!(join(&room, "Test", 2, 2).is_err_and(|e| e.to_string().contains("needs an account")));
        let old = auth::issue(key, &json!({"sub": "old", "exp": now - 3600})).unwrap();
        assert!(join(&format!("{room}?login={old}"), "Test", 2, 2).is_err_and(|e| e.to_string().contains("expired")));
        let other = auth::Key::parse(&format!("ed25519-secret:{}", "A".repeat(43))).unwrap();
        let forged = auth::issue(&other, &json!({"sub": "x", "exp": now + 60})).unwrap();
        assert!(join(&format!("{room}?login={forged}"), "Test", 2, 2).is_err_and(|e| e.to_string().contains("signature")));

        // The lobby says who we are and who waits in a room.
        let ann = login("ann", "Ann", 600);
        let bob = login("bob", "Bob", 600);
        let mut lobby = Lobby::new(&format!("{base}?login={bob}"), "Test");
        lobby.list();
        settle(&mut lobby, "the account", |s| s["account"]["name"] == "Bob");
        let (a, b) = std::thread::scope(|s| {
            let a = s.spawn(|| join(&format!("{room}?login={ann}"), "Test", 2, 2).unwrap());
            let waiting = |s: &Value| s["rooms"].as_array().is_some_and(|r| r.iter().any(|r| r["names"] == json!(["Ann"])));
            for _ in 0..100 {
                lobby.list();
                std::thread::sleep(Duration::from_millis(50));
                lobby.poll();
                if waiting(&lobby.snapshot()) {
                    break;
                }
            }
            assert!(waiting(&lobby.snapshot()), "Ann never showed in the lobby: {}", lobby.snapshot());
            let b = join(&format!("{room}?login={bob}"), "Test", 2, 2).unwrap();
            (a.join().unwrap(), b)
        });
        let want = json!([{"id": format!("ann-{tag}"), "name": "Ann"}, {"id": format!("bob-{tag}"), "name": "Bob"}]);
        assert_eq!((a.me, b.me), (0, 1));
        assert_eq!(a.start["accounts"], want);
        assert_eq!(b.start["accounts"], want);
        assert_eq!(net_env(b.me, 2, &b.start), json!({"me": 1, "players": 2, "accounts": want}));

        // Ann drops out; her account takes her seat back without the secret
        // (from another machine, say), and nobody else's does.
        drop(a);
        assert_eq!(expect(&b.client, "away")["player"], json!(0));
        let carl = login("carl", "Carl", 600);
        assert!(join(&format!("{room}?login={carl}"), "Test", 2, 2).is_err());
        let back = join(&format!("{room}?login={ann}"), "Test", 2, 2).unwrap();
        assert_eq!((back.me, back.welcome["rejoined"].clone(), back.start["accounts"].clone()), (0, json!(true), want));
        assert_eq!(expect(&b.client, "back")["player"], json!(0));
    }

    #[test]
    fn logins_come_from_the_url_and_reach_every_player() {
        assert_eq!(login_of("ws://h:1/room?token=t&login=abc.def.ghi").as_deref(), Some("abc.def.ghi"));
        assert_eq!(net_env(0, 2, &json!({"type": "start"})), json!({"me": 0, "players": 2}));
        let key = auth::Key::parse("hs256:a-test-secret-that-is-long-enough!").unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("ws://{}", listener.local_addr().unwrap());
        let gate = Gate { token: None, accounts: Some(auth::Verifier::new(&key.public_text(), None, None).unwrap()) };
        std::thread::spawn(move || serve_on(listener, gate));
        accounts_conformance(&base, &key, "native");
    }

    /// `external_relay_follows_the_protocol` for a relay with accounts:
    /// `GAY_RELAY_URL=ws://127.0.0.1:8787 GAY_JWT_KEY=<its signing key> cargo test -- --ignored external_relay_accounts`
    #[test]
    #[ignore = "needs a running relay with accounts in GAY_RELAY_URL and its signing key in GAY_JWT_KEY"]
    fn external_relay_accounts() {
        let base = std::env::var("GAY_RELAY_URL").expect("set GAY_RELAY_URL to ws://host:port");
        let key = auth::Key::parse(&std::env::var("GAY_JWT_KEY").expect("set GAY_JWT_KEY")).unwrap();
        let tag = format!("{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis());
        accounts_conformance(base.trim_end_matches('/'), &key, &tag);
    }

    /// The same checks against another relay, such as the Cloudflare Worker
    /// under `wrangler dev` (relay/cloudflare):
    /// `GAY_RELAY_URL=ws://127.0.0.1:8787 [GAY_RELAY_TOKEN=T] cargo test -- --ignored external_relay`
    #[test]
    #[ignore = "needs a running relay in GAY_RELAY_URL"]
    fn external_relay_follows_the_protocol() {
        let base = std::env::var("GAY_RELAY_URL").expect("set GAY_RELAY_URL to ws://host:port");
        let token = std::env::var("GAY_RELAY_TOKEN").ok().filter(|t| !t.is_empty());
        let tag = format!("{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis());
        relay_conformance(&base, token.as_deref(), &tag);
    }
}
