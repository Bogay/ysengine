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
//! type: leave          # a player disconnected; the game cannot go on
//! player: 0
//! ---
//! type: error
//! message: room pong-1 is full
//! ```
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
//! here, and which tick may run next).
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
    relay::decode(text).map_err(anyhow::Error::msg)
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
}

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
}

impl DesyncCheck {
    /// Whether to hash after running up to network tick `next` (exclusive).
    pub fn due(next: u64) -> bool {
        next > 0 && next % HASH_EVERY == 0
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
        if mine == theirs || self.found.is_some() {
            return None;
        }
        self.found = Some(Desync { tick, player, mine, theirs });
        self.found.clone()
    }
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

    /// Our own input, sampled now: it is for the tick `delay` ahead of the
    /// next one. Returns that tick, to send with it.
    pub fn local(&mut self, input: Value) -> u64 {
        let tick = self.next + self.delay;
        self.receive(self.me, tick, input);
        tick
    }

    /// Take every player's input for the next tick and move on. Call only
    /// when `ready()`.
    pub fn take(&mut self) -> Vec<Value> {
        let slot = self.inputs.remove(&self.next).unwrap_or_default();
        self.next += 1;
        slot.into_iter().map(|i| i.unwrap_or(Value::Null)).collect()
    }
}

/// The input `update` gets in an online game: one input per player, in
/// player order, the same on every machine.
/// `dt` goes through `canon` like everything else (a whole dt, such as the
/// 0 of a turn-based game, is an integer in the browser too).
pub fn merged_input(dt: f64, tick: u64, players: Vec<Value>) -> Value {
    canon(json!({"dt": dt, "tick": tick, "players": players}))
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
                        if let (Some(w), Some(tick), Some(input)) = (&wt, m["tick"].as_u64(), m.get("input")) {
                            if !w.send(tick, input.clone()) {
                                wt = None;
                                link.up.store(false, Ordering::Relaxed);
                            }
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

/// Join a room and wait until it starts. Returns the client, the start
/// message (`seed`, `players`, `delay`) and our player number.
pub fn join(url: &str, game: &str, players: usize, delay: u64) -> Result<(Client, Value, usize)> {
    let client = Client::connect(url)?;
    let room = room_of(url);
    client.send(hello(&room, game, players, delay, url));
    let mut me = None;
    loop {
        match client.wait() {
            Event::Closed(why) => bail!("relay: {why}"),
            Event::Message(m) => match m.get("type").and_then(Value::as_str) {
                Some("welcome") => {
                    let p = m.get("player").and_then(Value::as_u64).context("welcome without a player")?;
                    let n = m.get("players").and_then(Value::as_u64).unwrap_or(players as u64);
                    let who = m.get("account").and_then(Account::from_json).map(|a| format!(" ({})", a.name));
                    println!(
                        "[net] joined room {room} as player {} of {n}{}; waiting for the others",
                        p + 1,
                        who.unwrap_or_default()
                    );
                    me = Some(p as usize);
                }
                Some("start") => {
                    let me = me.context("start before welcome")?;
                    return Ok((client, m, me));
                }
                Some("error") => bail!("relay: {}", m.get("message").and_then(Value::as_str).unwrap_or("error")),
                _ => {}
            },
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
}

struct Joining {
    client: Client,
    room: String,
    players: usize,
    delay: u64,
    me: Option<usize>,
}

impl Lobby {
    pub fn new(relay: &str, game: &str) -> Lobby {
        Lobby { relay: relay.into(), game: game.into(), lister: None, rooms: Value::Null, account: None, joining: None, error: None, notice: None, made: 0 }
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
                self.join(&room, n("players", 2) as usize, n("delay", DEFAULT_DELAY), private, &s("password"));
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
        let mut msg = json!({"type": "list", "game": self.game, "version": VERSION});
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
        let mut h = hello(room, &self.game, players, delay, &self.relay);
        if private {
            h["private"] = json!(true);
        }
        if !password.is_empty() {
            h["password"] = json!(password);
        }
        client.send(h);
        self.error = None;
        self.notice = None;
        self.joining = Some(Joining { client, room: room.into(), players, delay, me: None });
    }

    /// Read what the relay said. Returns the room once it starts: the
    /// client, the `start` message, our player number, and the room's name.
    pub fn poll(&mut self) -> Option<(Client, Value, usize, String)> {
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
                    }
                    Some("start") => {
                        let j = self.joining.take()?;
                        let Some(me) = j.me else {
                            self.error = Some("relay: start before welcome".into());
                            return None;
                        };
                        return Some((j.client, m, me, j.room));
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
        "game": game, "version": VERSION});
    if let Some(t) = token_of(url) {
        hello["token"] = json!(t);
    }
    if let Some(l) = login_of(url) {
        hello["login"] = json!(l);
    }
    hello
}

//--------------------------------------------------------------------- relay

/// A room on this relay: the shared rules (`relay::Room`) plus each seat's
/// outbox, by player number (None once they left).
struct Room {
    state: relay::Room,
    members: Vec<Option<Sender<String>>>,
}

type Rooms = Arc<Mutex<HashMap<String, Room>>>;

/// What every connection shares: the rooms, and who may come in.
#[derive(Clone, Default)]
struct Relay {
    rooms: Rooms,
    gate: Arc<Gate>,
    /// The WebTransport side, when the relay offers it (see src/wt.rs).
    wt: Option<WtRelay>,
}

const SERVE_USAGE: &str = "usage: gay-engine serve [--port N] [--host ADDR] [--token T] \
    [--jwt-key KEY|FILE [--jwt-issuer ISS] [--jwt-audience AUD]] \
    [--wt-port N] [--cert PEM --key PEM] [--no-wt]";

/// A key list given on the command line: the text itself, or a file that
/// holds it.
pub fn read_keys(arg: &str) -> Result<String> {
    if !arg.contains(':') || std::path::Path::new(arg).is_file() {
        return std::fs::read_to_string(arg).with_context(|| format!("reading the key file {arg}"));
    }
    Ok(arg.to_string())
}

/// `gay-engine serve [--port N] [--host ADDR] [--token T] [--jwt-key KEY]
/// [--wt-port N] [--cert PEM --key PEM] [--no-wt]`: the relay. It pairs
/// players into rooms and forwards each one's inputs to the others; it never
/// runs a game. With `--token`, only clients that send that token in their
/// hello (`?token=T` in their URL) get a seat. With `--jwt-key`, only players
/// with a login token signed by that key do, and every player in a room
/// learns the others' accounts (see src/auth.rs). It also offers
/// WebTransport on UDP (the same port number by default), with a self-signed
/// certificate unless `--cert` and `--key` give one; see src/wt.rs.
pub fn serve(args: impl Iterator<Item = String>) -> Result<()> {
    let mut port = DEFAULT_PORT;
    let mut host = "0.0.0.0".to_string();
    let env = |k: &str| std::env::var(k).ok().filter(|t| !t.is_empty());
    let mut token = env("GAY_RELAY_TOKEN");
    let (mut keys, mut issuer, mut audience) = (env("GAY_JWT_KEY"), env("GAY_JWT_ISSUER"), env("GAY_JWT_AUDIENCE"));
    let (mut wt_port, mut cert, mut key, mut no_wt) = (None, None, None, false);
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
            other => bail!("unknown argument {other}\n{SERVE_USAGE}"),
        }
    }
    let accounts = match keys {
        Some(k) => Some(auth::Verifier::new(&read_keys(&k)?, issuer, audience).map_err(anyhow::Error::msg)?),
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
    serve_with(listener, Gate { token, accounts }, wt)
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
            let public = auth::Key::parse(&secret).map_err(anyhow::Error::msg)?.public_text();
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
            let keys = auth::parse_keys(&key()?).map_err(anyhow::Error::msg)?;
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
            println!("{}", auth::issue(&keys[0], &claims).map_err(anyhow::Error::msg)?);
        }
        "check" => {
            let token = positional.first().context(TOKEN_USAGE)?;
            let v = auth::Verifier::new(&key()?, opt.get("issuer").cloned(), opt.get("audience").cloned())
                .map_err(anyhow::Error::msg)?;
            let a = v.verify(token, now_secs()).map_err(anyhow::Error::msg)?;
            println!("ok: account {:?}, name {:?}", a.id, a.name);
        }
        other => bail!("unknown token command {other}\n{TOKEN_USAGE}"),
    }
    Ok(())
}

/// Accept connections forever (tests start this on a thread).
#[cfg_attr(not(test), allow(dead_code))]
pub fn serve_on(listener: TcpListener, gate: Gate) -> Result<()> {
    serve_with(listener, gate, None)
}

/// `serve_on`, offering WebTransport too.
pub fn serve_with(listener: TcpListener, gate: Gate, wt: Option<WtRelay>) -> Result<()> {
    let relay = Relay { rooms: Arc::default(), gate: Arc::new(gate), wt };
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let relay = relay.clone();
        std::thread::spawn(move || {
            if let Err(e) = connection(stream, relay) {
                eprintln!("[relay] {e:#}");
            }
        });
    }
    Ok(())
}

fn send_text(ws: &mut WebSocket<TcpStream>, v: &Value) -> Result<()> {
    ws.send(Message::text(encode(v)))?;
    Ok(())
}

/// One player's connection: read their hello, seat them in a room, then
/// forward their inputs and deliver everyone else's.
fn connection(stream: TcpStream, relay: Relay) -> Result<()> {
    let rooms = relay.rooms;
    stream.set_nodelay(true)?;
    let peer = stream.peer_addr().map(|a| a.to_string()).unwrap_or_default();
    let mut ws = tungstenite::accept(stream).context("WebSocket handshake")?;
    // The hello comes first, so a blocking read is fine here. A lobby
    // (a `list` instead) may ask again and again, then goes quiet or away.
    ws.get_mut().set_read_timeout(Some(Duration::from_secs(30)))?;
    let hello = loop {
        let msg = match ws.read() {
            Ok(Message::Text(t)) => decode(&t)?,
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => continue,
            Err(e) if would_block(&e) || gone(&e) => return Ok(()),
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

    // Take a seat, or explain why not.
    let me = {
        let mut rooms = rooms.lock().unwrap();
        let room = rooms
            .entry(room_name.clone())
            .or_insert_with(|| Room { state: relay::Room::new(&hello), members: Vec::new() });
        let seated = match room.state.seat(&room_name, &hello, seed) {
            Ok(s) => s,
            Err(refusal) => {
                drop(rooms);
                return send_text(&mut ws, &refusal);
            }
        };
        let me = seated.me;
        room.members.resize_with(room.state.seats.len(), || None);
        room.members[me] = Some(tx);
        let mut welcome = seated.welcome;
        if let Some(wt) = &relay.wt {
            welcome["webtransport"] = wt.seat(&room_name, me);
        }
        let _ = room.members[me].as_ref().unwrap().send(encode(&welcome));
        if let Some(start) = seated.start {
            let start = encode(&start);
            for m in room.members.iter().flatten() {
                let _ = m.send(start.clone());
            }
            println!("[relay] room {room_name} started ({} players)", room.state.players);
        }
        me
    };
    let who = hello.account.as_ref().map(|a| format!(" ({} {:?})", a.id, a.name)).unwrap_or_default();
    println!("[relay] {peer}{who} is player {} in room {room_name}", me + 1);

    ws.get_mut().set_read_timeout(Some(Duration::from_millis(2)))?;
    let result = relay_loop(&mut ws, &outbox, &rooms, &room_name, me);

    // Leave: tell the others, and drop the room once it is empty.
    if let Some(wt) = &relay.wt {
        wt.unseat(&room_name, me);
    }
    let mut rooms = rooms.lock().unwrap();
    if let Some(room) = rooms.get_mut(&room_name) {
        room.members[me] = None;
        if let Some(leave) = room.state.leave(me) {
            let leave = encode(&leave);
            for m in room.members.iter().flatten() {
                let _ = m.send(leave.clone());
            }
        }
        if room.state.is_empty() {
            rooms.remove(&room_name);
            println!("[relay] room {room_name} closed");
        }
    }
    result
}

fn relay_loop(ws: &mut WebSocket<TcpStream>, outbox: &Receiver<String>, rooms: &Rooms, room: &str, me: usize) -> Result<()> {
    let mut last_heard = Instant::now();
    let mut last_ping = Instant::now();
    loop {
        // A player waiting in the lobby for others sends nothing, so ping
        // them: their pong says they are still there.
        if last_ping.elapsed() > PING_EVERY {
            last_ping = Instant::now();
            ws.send(Message::Ping(Default::default()))?;
        }
        while let Ok(text) = outbox.try_recv() {
            ws.send(Message::text(text))?;
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                last_heard = Instant::now();
                let Some(text) = relay::forward(&t, me) else { continue };
                let rooms = rooms.lock().unwrap();
                if let Some(r) = rooms.get(room) {
                    for (i, member) in r.members.iter().enumerate() {
                        if let (true, Some(tx)) = (i != me, member) {
                            let _ = tx.send(text.clone());
                        }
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
            Err(e) => return Err(e.into()),
        }
    }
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

    #[test]
    fn desync_check_compares_hashes_as_they_meet() {
        assert!(!DesyncCheck::due(0) && DesyncCheck::due(HASH_EVERY) && !DesyncCheck::due(HASH_EVERY + 1));
        let mut c = DesyncCheck::default();
        // Theirs before ours, then ours: equal, nothing to say.
        assert_eq!(c.theirs(1, 60, 7), None);
        assert_eq!(c.mine(60, 7), None);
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
        let (_c, start, me) = join(&format!("ws://{addr}/r?token=sesame"), "Test", 1, 2).unwrap();
        assert_eq!((me, start["players"].as_u64()), (0, Some(1)));
    }

    #[test]
    fn lockstep_waits_for_every_player() {
        let neutral = json!({"keys": {}});
        let mut l = Lockstep::new(0, 2, 2, &neutral);
        // The first `delay` ticks are neutral for everyone.
        for t in 0..2 {
            assert!(l.ready());
            assert_eq!(l.local(json!({"me": t})), t + 2);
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
        let (a, start_a, me_a) = join(&url("pair"), "Test", 2, 3).unwrap();
        let (b, start_b, me_b) = second.join().unwrap();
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

        // A leaving player is announced to the others.
        drop(a);
        assert_eq!(expect(&b, "leave")["player"], json!(me_a));
        drop(b);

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
        let (_c, start_c, me_c) = join(&url("early"), "Test", 2, 3).unwrap();
        let (_d, start_d, me_d) = second.join().unwrap();
        assert_eq!(start_c["seed"], start_d["seed"]);
        let mut seats = [me_c, me_d];
        seats.sort();
        assert_eq!(seats, [0, 1]);

        // The game-mismatch room's first player gets a seat, then the room
        // is filled by a matching player.
        let (_e, _, _) = join(&url("game"), "Test", 2, 3).unwrap();
        other.join().unwrap().unwrap();

        lobby_conformance(base, token, tag);

        // Without the token, nobody gets in.
        if token.is_some() {
            let base = format!("{}/nope-{tag}", base.trim_end_matches('/'));
            assert!(join(&base, "Test", 1, 2).is_err_and(|e| e.to_string().contains("token")));
        }
    }

    /// Poll a lobby until its snapshot passes `ok`; returns the room that
    /// started, if one did.
    fn settle(l: &mut Lobby, what: &str, ok: impl Fn(&Value) -> bool) -> Option<(Client, Value, usize, String)> {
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
            {"room": locked, "game": game, "players": 3, "seated": 1, "delay": 5, "locked": true},
            {"room": open, "game": game, "players": 2, "seated": 1, "delay": 3, "locked": false},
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
        let (_g, start_g, me_g, room_g) = settle(&mut guest, "the start", |_| false).unwrap();
        let (_h, start_h, me_h, _) = settle(&mut hidden, "the start", |_| false).unwrap();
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
        std::thread::spawn(move || serve_with(listener, Gate::default(), Some(w)));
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
    }

    #[test]
    fn a_failed_webtransport_falls_back_to_the_websocket() {
        let (_, wt) = wt_relay(0);
        // A wrong key is refused, and a port nobody answers on times out:
        // both leave the client on its WebSocket.
        let (inbox, _rx) = channel();
        let mut welcome = json!({"type": "welcome", "player": 0, "players": 2, "room": "r",
            "webtransport": wt.seat("r", 0)});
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
        std::thread::spawn(move || serve_with(listener, Gate::default(), Some(blocked)));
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
                runs.push(std::thread::spawn(move || play(c, me, delay, Duration::from_secs(secs))));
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
    fn play(c: Client, me: usize, delay: u64, length: Duration) -> Played {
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
        assert_eq!((a.2, b.2), (0, 1));
        assert_eq!(a.1["accounts"], want);
        assert_eq!(b.1["accounts"], want);
        assert_eq!(net_env(b.2, 2, &b.1), json!({"me": 1, "players": 2, "accounts": want}));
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
