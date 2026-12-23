//! Online multiplayer: delay-based lockstep over a WebSocket relay.
//!
//! Games are deterministic, so every machine runs the same game on the same
//! inputs. Each tick, every player sends their input for a tick `delay` ticks
//! ahead; a machine runs tick `t` only once it holds every player's input for
//! `t`, so all of them see the same `input.players` list in the same order.
//! Nothing is ever rolled back, so a tick runs exactly once (ticks cost
//! milliseconds in YS, too much to re-run several of them every frame).
//!
//! Messages are KYAML maps, one per WebSocket text frame (strict flow-style
//! YAML, crates/gay-formats/src/kyaml.rs: `{type: "input", tick: 120, ..}`;
//! JSON is KYAML too). Below, each message's fields are shown as YAML:
//!
//! ```yaml
//! # client -> relay
//! type: hello          # join a room; the room starts when `players` joined
//! room: pong-1
//! players: 2
//! delay: 4
//! game: YS Pong        # every client in a room must run the same game
//! version: 2
//! token: secret        # only when the relay asks for one (RELAY_TOKEN)
//! login: eyJhbGci...   # a login token, only on a relay with accounts
//! meta: {name: Ann}    # optional: what the player says about themselves
//!                      # (a flat map, wire::check_meta), untrusted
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
//! meta: [{name: Bob}, {name: Ann}]
//!                      # when anyone sent meta: every player's, by number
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
//! `seat` in examples/server/relay/main.ys.
//!
//! A `hello` may also say `private: true` (the room is not listed) and
//! `password: ...` (set by the first player, required from the rest). The
//! lobby is a socket at `/_rooms` (`wire::LOBBY_PATH`): it answers each
//! `list` with the open rooms, and stays open for the next one:
//!
//! ```yaml
//! type: list           # client -> relay
//! game: YS Pong        # this game's rooms only
//! version: 2
//! ---
//! type: rooms          # relay -> client
//! rooms: [{room: pong-1, game: YS Pong, players: 2, seated: 1, delay: 4, locked: false}]
//! account: {id: github:42, name: Ann}   # with accounts: who asked
//! ```
//!
//! A relay with accounts (`JWT_KEY` in its environment) seats only players whose
//! `login` it can verify (crates/gay-formats/src/auth.rs), and adds the accounts above; a
//! listed room then also has `names`, the names of the players waiting in
//! it. Without accounts, none of these appear.
//!
//! A game started with a relay but no room plays through `Lobby` (below).
//!
//! The relay is a gay-server app, examples/server/relay (seating, refusals,
//! what is forwarded); `gay-server run` hosts it, and `gay-server build
//! --target workers` makes a Cloudflare Worker of it. The client side is `Client` (a
//! background thread holding the socket) and `Lockstep` (which inputs are
//! here, and which tick may run next). `Rollback` is the bookkeeping for
//! games that run ahead on predicted inputs instead of waiting.
//!
//! A relay may also offer WebTransport in `welcome`; the client then sends
//! inputs as datagrams too, so a lost packet does not stall the game. That
//! is all inside `Client` (see src/network/wt.rs).

use gay_formats::wire;
use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};
use std::io::ErrorKind;
use std::net::TcpStream;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};
use crate::wt::WtClient;

pub use gay_formats::wire::{encode, DEFAULT_DELAY};
// The client's bookkeeping (Lockstep, Rollback, the desync check, message
// helpers) is crates/gay-formats/src/netcode.rs, which the browser shares; this file adds the
// sockets and the lobby.
pub use gay_formats::netcode::*;

//------------------------------------------------------------------ messages

/// Parse a message (YAML, so JSON works too); see `wire::decode`.
pub fn decode(text: &str) -> Result<Value> {
    Ok(wire::decode(text)?)
}

/// The login token to send when the relay URL has none (`login_param`):
/// the `GAY_LOGIN` environment variable. Only relays with accounts need
/// one; others ignore it.
fn env_login() -> Option<String> {
    std::env::var("GAY_LOGIN").ok().filter(|t| !t.is_empty())
}

/// The id of the running game's package files (crates/gay-formats/src/package.rs
/// `Lock::id`), sent in every hello (`set_packs`).
static PACKS: Mutex<Option<String>> = Mutex::new(None);

/// Say which package files the game plays with (`package::game_packs`)
/// before it goes online: its hellos carry them.
pub fn set_packs(packs: Option<String>) {
    *PACKS.lock().unwrap_or_else(|e| e.into_inner()) = packs;
}

fn packs() -> Option<String> {
    PACKS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The running game's open seats (`seats: open` and `max-players` in its
/// `config()`, #485), sent in every hello (`set_seats`).
static SEATS: Mutex<Option<usize>> = Mutex::new(None);

/// Say whether the game has open seats, and how many at most, before it
/// goes online: its hellos say so.
pub fn set_seats(open: Option<usize>) {
    *SEATS.lock().unwrap_or_else(|e| e.into_inner()) = open;
}

fn seats() -> Option<usize> {
    *SEATS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Seconds since 1970, for checking login tokens.
pub fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

//------------------------------------------------------------------ rollback

/// What rollback does with an effect from a tick it may run more than once
/// (a predicted tick, then again with the real inputs): see
/// docs/multiplayer.md, "Rollback".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FxClass {
    /// Part of the simulation (`physics`, `tick-rate`, `locale`, `video`): applied on
    /// every run and rolled back with the frame (`Game::advance` does it).
    State,
    /// A one-shot sound, a rumble, a log line: carried out the first time
    /// the tick runs, never again when it is re-simulated, never taken back.
    OneShot,
    /// A voice (a sound with an id or a loop, `sound-stop`), music, volume,
    /// `sound-make` (making the same sound again changes nothing):
    /// carried out on every run, so the last run of the tick wins, as when
    /// a rejoining player catches up.
    Voice,
    /// Anything that must not happen on a guess (`save`, `http`, `lobby`, `copy`,
    /// the window and cursor, `quit`, `mesh-make` and `mesh-free`, and effects
    /// rollback doesn't know). A mesh made on a guess would stay drawn when the
    /// real run of the tick makes none, since a game makes a mesh only when it
    /// changes; waiting costs a few ticks of lag instead:
    /// carried out once every machine has confirmed the tick, from its last run.
    Commit,
    /// Off in online games anyway (`fs`, `load`, hosted `game`s, picks, `open`:
    /// every machine runs every player's update, so one player's click would
    /// open the page on everyone's).
    Offline,
}

/// Sort an effect for rollback.
pub fn fx_class(e: &Value) -> FxClass {
    if gay_physics::Physics::is_effect(e) || gay_core::game::tick_rate_effect(e).is_some() || gay_core::game::is_locale_effect(e) || gay_core::videos::is_effect(e) {
        FxClass::State
    } else if gay_core::files::is_effect(e) || crate::host::Hosts::is_effect(e) || gay_render::draw::is_pick(e) || e.get("load").is_some() || e.get("open").is_some()
        || e.get("update-again").is_some()
        || e.get("wake-in").is_some()
        || gay_http::is_secret_effect(e)
        || gay_core::notify::is_effect(e)
    {
        FxClass::Offline
    } else if gay_desktop::audio::is_one_shot(e) || e.get("rumble").is_some() || e.get("log").is_some() {
        FxClass::OneShot
    } else if e.get("sound").is_some_and(Value::is_string)
        || e.get("sound-stop").is_some()
        || e.get("sound-make").is_some()
        || e.get("music").is_some()
        || gay_desktop::audio::is_volume_effect(e)
        || gay_desktop::audio::is_bus_effect(e)
        || gay_desktop::audio::is_listener_effect(e)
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
/// datagrams (see src/network/wt.rs); nothing else changes for the caller.
pub struct Client {
    tx: Sender<Value>,
    rx: Receiver<Event>,
    #[cfg(test)]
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
        Ok(Client { tx, rx, #[cfg(test)] datagrams })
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
        Client { tx, rx, #[cfg(test)] datagrams }
    }

    pub fn send(&self, msg: Value) {
        let _ = self.tx.send(msg);
    }

    /// A client with no connection, standing in for one handed to `finish`.
    pub fn gone() -> Client {
        let (tx, _) = channel();
        let (_, rx) = channel();
        Client { tx, rx, #[cfg(test)] datagrams: Default::default() }
    }

    /// Send `msg` last, close the connection, and wait (at most `wait`)
    /// until it went out: for a goodbye from an engine about to exit.
    pub fn finish(self, msg: Value, wait: Duration) {
        let Client { tx, rx, .. } = self;
        let _ = tx.send(msg);
        drop(tx);
        // The socket's thread ends (and drops its end) once it sent it.
        let until = Instant::now() + wait;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            if rx.recv_timeout(left).is_err() {
                break;
            }
        }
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
    #[cfg(test)]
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
fn dial(url: &str) -> Result<ClientSocket> {
    let url = without_query(url);
    let (socket, _) = tungstenite::connect(url).with_context(|| format!("connecting to {url}"))?;
    if let Some(s) = tcp_of(&socket) {
        s.set_nodelay(true)?;
        s.set_read_timeout(Some(Duration::from_millis(2)))?;
    }
    Ok(socket)
}

pub(crate) fn would_block(e: &tungstenite::Error) -> bool {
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
                Err(e) => gay_formats::note!("[net] {e:#}"),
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
    /// Our seat; a spectator's is one past the last seat (`players`), which
    /// no input comes from.
    pub me: usize,
    /// The relay's `welcome`: our `rejoin` secret (relays from before
    /// rejoining send none), and when we came back, `rejoined` and `resume`.
    pub welcome: Value,
}

impl Joined {
    /// We watch: no seat, no input.
    pub fn watching(&self) -> bool {
        wire::Welcome::of(&self.welcome).watching
    }

    /// The secret that takes our seat back after a disconnect.
    pub fn secret(&self) -> Option<String> {
        wire::Welcome::of(&self.welcome).rejoin
    }

    /// When we took our seat back: the first tick the relay needs our
    /// input for. Ticks before it replay from the relay's log.
    /// The same for a player who joined an open room while it played:
    /// the tick their seat counts from.
    /// And for a spectator of a game that plays already: the tick the log
    /// they replay reaches.
    pub fn resume(&self) -> Option<u64> {
        let w = wire::Welcome::of(&self.welcome);
        w.resume.filter(|_| w.rejoined || w.joined || w.watching)
    }
}

/// Join a room and wait until it starts.
#[cfg(test)]
pub fn join(url: &str, game: &str, players: usize, delay: u64) -> Result<Joined> {
    join_with(url, game, players, delay, false, &[], &Map::new())
}

/// `join`, offering rejoin secrets: if one of them holds a seat in the
/// room's game, we take it back and the game replays from the relay's log.
/// `rollback`: the game's `config()` says `netcode: rollback`. `meta`: what
/// the player says about themselves (`run --name`, `--meta`).
pub fn join_with(url: &str, game: &str, players: usize, delay: u64, rollback: bool, rejoin: &[String], meta: &Map<String, Value>) -> Result<Joined> {
    let client = Client::connect(url)?;
    let room = room_of(url);
    let mut h = with_meta(with_netcode(hello(&room, game, players, delay, url), rollback), meta);
    if !rejoin.is_empty() {
        h["rejoin"] = json!(rejoin);
    }
    join_hello(client, &room, players, h)
}

/// Watch a room's game (`run --net URL --watch`), from its start, and wait
/// until it plays. `rollback` and the game's seats and packages go in the
/// hello as a player's do: the room must play the same game.
pub fn watch_with(url: &str, game: &str, rollback: bool, meta: &Map<String, Value>) -> Result<Joined> {
    let client = Client::connect(url)?;
    let room = room_of(url);
    let h = watch_hello(url, game, 0, rollback, meta);
    join_hello(client, &room, 0, h)
}

/// A spectator's `hello` for the room at `url`; `from`: the first tick
/// whose inputs we still need (past 0 when we come back after a drop).
pub fn watch_hello(url: &str, game: &str, from: u64, rollback: bool, meta: &Map<String, Value>) -> Value {
    let mut h = with_meta(with_netcode(hello(&room_of(url), game, 0, 0, url), rollback), meta);
    h["watch"] = json!(true);
    if from > 0 {
        h["from"] = json!(from);
    }
    h
}

/// Send `hello` over `client` and wait until the room starts.
fn join_hello(client: Client, room: &str, players: usize, hello: Value) -> Result<Joined> {
    client.send(hello.clone());
    let mut welcome = None;
    loop {
        match client.wait() {
            Event::Closed(why) => bail!("relay: {why}"),
            Event::Message(m) => match wire::parse(&m).map_err(anyhow::Error::msg)? {
                wire::Message::Welcome(w) => {
                    let n = w.players.unwrap_or(players as u64);
                    let who = w.account.as_ref().map(|a| format!(" ({})", a.name)).unwrap_or_default();
                    let watch = hello["watch"] == true;
                    if watch != w.watching {
                        // A relay from before spectators seats a spectator.
                        client.finish(json!({"type": "leave"}), Duration::from_millis(500));
                        bail!("this relay does not take spectators; it needs a newer gay-engine (or Worker)");
                    }
                    if watch {
                        let how = if w.resume.is_some() { "; catching up" } else { "; waiting for it to start" };
                        println!("[net] watching room {room}{who}{how}");
                        welcome = Some((w, m));
                        continue;
                    }
                    let p = w.player.context("welcome without a player")?;
                    if w.rejoined {
                        println!("[net] back in room {room} as player {} of {n}{who}", p + 1);
                    } else if w.joined {
                        println!("[net] joined room {room}'s game as player {}{who}; catching up", p + 1);
                    } else {
                        println!("[net] joined room {room} as player {} of {n}{who}; waiting for the others", p + 1);
                    }
                    welcome = Some((w, m));
                }
                wire::Message::Start(start) => {
                    let (w, welcome) = welcome.context("start before welcome")?;
                    let me = match w.watching {
                        // One past the last seat: no input is ours.
                        true => start.players.unwrap_or(0) as usize,
                        false => w.player.unwrap_or(0) as usize,
                    };
                    return Ok(Joined { client, start: m, me, welcome });
                }
                wire::Message::Error(e) => bail!("relay: {}", e.message),
                _ => {}
            },
        }
    }
}

/// The `hello` that takes our seat back over a new connection, after the
/// old one dropped mid-game. `from` is the first tick we still need inputs
/// for.
pub fn rejoin_hello(url: &str, game: &str, secret: &str, from: u64, rollback: bool) -> Value {
    let h = rejoin_message(url, game, secret, from, &gay_core::ys::runtime_id(), env_login().as_deref());
    with_seats(with_packs(with_netcode(h, rollback), packs().as_deref()), seats())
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
        // FNV-1a: stable across runs, unlike std's hasher.
        let hash = secrets_key(url, game).bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
        Secrets { path: std::env::temp_dir().join(format!("gay-engine-rejoin-{hash:016x}.json")) }
    }

    fn read(&self) -> Seats {
        Seats::read(&std::fs::read_to_string(&self.path).unwrap_or_default())
    }

    fn write(&self, seats: &Seats) {
        let _ = match seats.text() {
            None => std::fs::remove_file(&self.path),
            Some(text) => Self::write_private(&self.path, text.as_bytes()),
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
        self.read().all()
    }

    /// Keep our seat's secret.
    pub fn keep(&self, me: usize, secret: &str) {
        let mut seats = self.read();
        seats.keep(me, secret);
        self.write(&seats);
    }

    /// The game is over: forget our seat.
    pub fn forget(&self, me: usize) {
        let mut seats = self.read();
        if seats.forget(me) {
            self.write(&seats);
        }
    }
}

//--------------------------------------------------------------------- lobby

/// The relay's lobby, for a game started with a relay but no room (`run
/// --relay URL`, or `relay:` in config). The game drives it with `lobby`
/// effects and sees it as `input.lobby`:
///
/// - `{"lobby" "list"}`: ask which rooms are open; they arrive as `rooms`.
///   With `"watch" true`, also the rooms only open to spectators (`full`).
/// - `{"lobby" "watch" "room" name "password" p}`: watch a room's game
///   without a seat (a spectator, docs/multiplayer.md#spectators).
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
    /// What the player says about themselves in every hello (`run --name`,
    /// `--meta`); a join's own `meta` goes over it.
    pub meta: Map<String, Value>,
}

struct Joining {
    client: Client,
    room: String,
    players: usize,
    delay: u64,
    me: Option<usize>,
    welcome: Value,
    /// A spectator's join (`lobby-watch`).
    watching: bool,
}

impl Lobby {
    pub fn new(relay: &str, game: &str) -> Lobby {
        Lobby { relay: relay.into(), game: game.into(), lister: None, rooms: Value::Null, account: None, joining: None, error: None, notice: None, made: 0, rollback: false, meta: Map::new() }
    }

    /// The relay URL without its token, for the game to show.
    pub fn shown_relay(&self) -> String {
        self.relay.split(['?', '#']).next().unwrap_or("").trim_end_matches('/').to_string()
    }

    /// Do a `lobby` effect.
    pub fn effect(&mut self, e: &Value) {
        let s = |k: &str| e.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        match s("lobby").as_str() {
            "list" => self.list_for(e.get("watch").and_then(Value::as_bool).unwrap_or(false)),
            "watch" => {
                let room = clean_room(&s("room"));
                if room.is_empty() {
                    self.error = Some("lobby watch: which room?".into());
                    return;
                }
                let mut meta = self.meta.clone();
                match wire::check_meta(e.get("meta")) {
                    Ok(m) => meta.extend(m),
                    Err(m) => {
                        self.error = Some(m);
                        return;
                    }
                }
                self.watch(&room, &s("password"), &meta);
            }
            "join" => {
                let n = |k: &str, d: u64| e.get(k).and_then(Value::as_u64).unwrap_or(d);
                let room = clean_room(&s("room"));
                let room = if room.is_empty() { self.made_up_name() } else { room };
                let private = e.get("private").and_then(Value::as_bool).unwrap_or(false);
                let delay = n("delay", if self.rollback { ROLLBACK_DELAY } else { DEFAULT_DELAY });
                let mut meta = self.meta.clone();
                match wire::check_meta(e.get("meta")) {
                    Ok(m) => meta.extend(m),
                    Err(m) => {
                        // It may quote the player's name: the terminal only, not the log.
                        gay_core::notes::record("[lobby] join: the effect's meta can't be used");
                        eprintln!("[lobby] join: {m}");
                        self.error = Some(m);
                        return;
                    }
                }
                if let Err(m) = wire::check_meta(Some(&Value::Object(meta.clone()))) {
                    gay_formats::note!("[lobby] join: {m}");
                    self.error = Some(m);
                    return;
                }
                // A game with open seats starts its rooms with one player.
                let players = n("players", if seats().is_some() { 1 } else { 2 });
                self.join(&room, players as usize, delay, private, &s("password"), &meta);
            }
            "leave" => self.joining = None,
            other => gay_formats::note!("[lobby] unknown lobby effect {other:?} (use list, join, watch or leave)"),
        }
    }

    fn made_up_name(&mut self) -> String {
        self.made += 1;
        let slug = clean_room(&self.game.to_lowercase());
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1);
        let n = (now ^ self.made.wrapping_mul(0x9e37_79b9_7f4a_7c15)) % 10000;
        format!("{}-{n:04}", if slug.is_empty() { "room" } else { &slug })
    }

    /// Ask the relay for its open rooms (over one socket, kept open).
    #[cfg(test)]
    pub fn list(&mut self) {
        self.list_for(false);
    }

    /// `list`; `watch`: rooms to watch too.
    pub fn list_for(&mut self, watch: bool) {
        let lister = self.lister.get_or_insert_with(|| Client::open(&room_url(&self.relay, wire::LOBBY_PATH)));
        let mut msg = with_packs(list_message(&self.game, &self.relay, &gay_core::ys::runtime_id(), env_login().as_deref()), packs().as_deref());
        if watch {
            msg["watch"] = json!(true);
        }
        lister.send(msg);
    }

    /// Watch a room's game (leaving any other room).
    pub fn watch(&mut self, room: &str, password: &str, meta: &Map<String, Value>) {
        let url = room_url(&self.relay, room);
        let client = Client::open(&url);
        let mut h = watch_hello(&url, &self.game, 0, self.rollback, meta);
        if !password.is_empty() {
            h["password"] = json!(password);
        }
        client.send(h);
        self.error = None;
        self.notice = None;
        self.joining = Some(Joining { client, room: room.into(), players: 0, delay: 0, me: None, welcome: Value::Null, watching: true });
    }

    /// Sit in a room (leaving any other one).
    pub fn join(&mut self, room: &str, players: usize, delay: u64, private: bool, password: &str, meta: &Map<String, Value>) {
        let client = Client::open(&room_url(&self.relay, room));
        let mut h = with_meta(with_netcode(hello(room, &self.game, players, delay, &self.relay), self.rollback), meta);
        if private {
            h["private"] = json!(true);
        }
        if !password.is_empty() {
            h["password"] = json!(password);
        }
        client.send(h);
        self.error = None;
        self.notice = None;
        self.joining = Some(Joining { client, room: room.into(), players, delay, me: None, welcome: Value::Null, watching: false });
    }

    /// Read what the relay said. Returns the room once it starts, with its
    /// name.
    pub fn poll(&mut self) -> Option<(Joined, String)> {
        if let Some(l) = &self.lister {
            while let Some(ev) = l.poll() {
                match ev {
                    Event::Message(m) => match wire::parse(&m) {
                        Ok(wire::Message::Rooms(r)) => {
                            self.rooms = Value::Array(r.rooms);
                            self.account = r.account;
                            if self.joining.is_none() {
                                self.error = None;
                            }
                        }
                        Ok(wire::Message::Error(e)) => self.error = Some(e.message),
                        Ok(_) => {}
                        Err(e) => self.error = Some(e),
                    },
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
                Event::Message(m) => match wire::parse(&m) {
                    Err(e) => {
                        self.error = Some(e);
                        self.joining = None;
                        return None;
                    }
                    // A relay from before spectators seats a spectator.
                    Ok(wire::Message::Welcome(w)) if j.watching && !w.watching => {
                        let j = self.joining.take()?;
                        j.client.finish(json!({"type": "leave"}), Duration::from_millis(200));
                        self.error = Some("this relay does not take spectators; it needs a newer gay-engine (or Worker)".into());
                        return None;
                    }
                    Ok(wire::Message::Welcome(w)) => {
                        j.me = w.player.map(|p| p as usize);
                        if let Some(n) = w.players {
                            j.players = n as usize;
                        }
                        j.welcome = m;
                    }
                    Ok(wire::Message::Start(start)) => {
                        let j = self.joining.take()?;
                        // A spectator's place is one past the last seat.
                        let me = if j.watching { start.players.map(|p| p as usize) } else { j.me };
                        let Some(me) = me else {
                            self.error = Some("relay: start before welcome".into());
                            return None;
                        };
                        return Some((Joined { client: j.client, start: m, me, welcome: j.welcome }, j.room));
                    }
                    Ok(wire::Message::Error(e)) => {
                        self.error = Some(e.message);
                        self.joining = None;
                        return None;
                    }
                    Ok(_) => {}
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
            // A spectator waiting for the room to start: `watching`, no seat.
            Some(j) if j.watching => {
                v["status"] = json!(if j.welcome.is_null() { "joining" } else { "waiting" });
                v["room"] = json!(j.room);
                v["watching"] = json!(true);
                if let Some(n) = j.welcome.get("players") {
                    v["players"] = n.clone();
                }
            }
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
    let h = with_packs(hello_message(room, game, players, delay, url, &gay_core::ys::runtime_id(), env_login().as_deref()), packs().as_deref());
    with_seats(h, seats())
}

#[cfg(test)]
mod tests {
    use super::*;
    use gay_formats::auth::Account;
    use gay_formats::auth;
    use gay_formats::wire::VERSION;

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
            (json!({"video": "intro", "seek": 2}), State),
            (json!({"sound": "hit"}), OneShot),
            (json!({"sound": "hit", "volume": 0.5}), OneShot),
            (json!({"rumble": 0, "strong": 1, "ms": 100}), OneShot),
            (json!({"log": "hi"}), OneShot),
            (json!({"sound": "engine", "id": "car"}), Voice),
            (json!({"sound": "wind", "loop": true}), Voice),
            (json!({"sound-stop": "car"}), Voice),
            (json!({"sound-make": "blip", "samples": [0]}), Voice),
            (json!({"music": "theme"}), Voice),
            (json!({"volume": {"music": 0.5}}), Voice),
            (json!({"save": "slot1", "data": {}}), Commit),
            (json!({"_save": "_x", "data": {}}), Commit),
            (json!({"lobby": "leave"}), Commit),
            (json!({"http": "post", "url": "https://x", "from": 0}), Commit),
            (json!({"mesh-make": "m", "positions": [0, 0, 0]}), Commit),
            (json!({"mesh-free": "m"}), Commit),
            (json!({"copy": "text"}), Commit),
            (json!({"ask-close": true}), Commit),
            (json!({"content-scale": 2}), Commit),
            (json!({"font-fallback": "ja"}), Commit),
            (json!({"title": "t"}), Commit),
            (json!({"fullscreen": true}), Commit),
            (json!({"cursor": "none"}), Commit),
            (json!({"ime": false}), Commit),
            (json!({"screen-keyboard": true}), Commit),
            (json!({"quit": true}), Commit),
            (json!({"something-new": 1}), Commit),
            (json!({"fs": "read", "path": "a"}), Offline),
            (json!({"game": "start", "id": "g"}), Offline),
            (json!({"pick": [1, 2], "id": "p"}), Offline),
            (json!({"load": "world"}), Offline),
            (json!({"open": "https://example.com"}), Offline),
            (json!({"update-again": true}), Offline),
            (json!({"wake-in": 1}), Offline),
        ];
        for (e, want) in cases {
            assert_eq!(fx_class(&e), want, "{e}");
        }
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
        open_conformance(&url("drop-in"));
        watch_conformance(&url("watched"), &url("watched-open"));

        // What each player says about themselves reaches everyone (#486).
        let meta = |m: Value| m.as_object().unwrap().clone();
        let second = std::thread::spawn({
            let u = url("meta");
            move || join_with(&u, "Test", 2, 3, false, &[], &meta(json!({"name": "Bo"}))).unwrap()
        });
        std::thread::sleep(Duration::from_millis(200));
        let a = join_with(&url("meta"), "Test", 2, 3, false, &[], &meta(json!({"name": "Ann", "hue": 210}))).unwrap();
        let b = second.join().unwrap();
        let want = if b.me == 0 { json!([{"name": "Bo"}, {"name": "Ann", "hue": 210}]) } else { json!([{"name": "Ann", "hue": 210}, {"name": "Bo"}]) };
        assert_eq!(a.start["meta"], want);
        assert_eq!(net_env(b.me, 2, &b.start)["meta"], want);
        drop((a, b));
        let bad = join_with(&url("meta-bad"), "Test", 2, 3, false, &[], &meta(json!({"name": ["x"]})));
        assert!(bad.is_err_and(|e| e.to_string().contains("flat map")));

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
        /// In an open room: the ticks the seats changed on, and how.
        changes: Vec<(u64, Value)>,
    }

    impl Player {
        fn new(j: Joined) -> Player {
            let players = j.start["players"].as_u64().unwrap() as usize;
            let delay = j.start["delay"].as_u64().unwrap();
            let mut lock = Lockstep::new(j.me, players, delay, &json!("neutral"));
            lock.seat(&j.start, j.resume().filter(|_| !j.watching()));
            Player { lock, client: j.client, ran: vec![], heard: vec![], changes: vec![] }
        }

        /// Read what arrived and run every tick that is ready, up to `until`.
        fn step(&mut self, until: usize) {
            while let Some(Event::Message(m)) = self.client.poll() {
                if m["type"] == "input" {
                    let (p, t) = (m["player"].as_u64().unwrap() as usize, m["tick"].as_u64().unwrap());
                    self.lock.receive(p, t, m["input"].clone());
                } else {
                    if m["type"] == "joined" || m["type"] == "left" {
                        self.lock.change(&m).unwrap();
                    }
                    self.heard.push(m);
                }
            }
            while self.ran.len() < until && self.lock.ready() {
                let input = json!({"p": self.lock.me, "t": self.lock.next + self.lock.delay});
                if let Some(tick) = self.lock.local(input.clone()) {
                    self.client.send(json!({"type": "input", "tick": tick, "input": input}));
                }
                if let Some(c) = self.lock.changes() {
                    self.changes.push((self.lock.next, c));
                }
                self.ran.push(self.lock.take());
            }
        }
    }

    /// Join an open room (#485) of at most `max` players that starts with one.
    fn join_open(url: &str, max: usize) -> Joined {
        let h = with_seats(hello_message(&room_of(url), "Test", 1, 2, url, "ysc test", None), Some(max));
        join_hello(Client::connect(url).unwrap(), &room_of(url), 1, h).unwrap()
    }

    /// An open room starts with its first player, takes a second one in
    /// while it plays (who catches up from the log and runs every tick the
    /// first one ran, the same), lets them go with `leave` (the first plays
    /// on, not waiting), and gives the free seat to a third.
    fn open_conformance(url: &str) {
        let mut a = Player::new(join_open(url, 3));
        assert_eq!(a.lock.roster, Roster::of_start(3, &json!({"seats": "open", "seated": [0]})));
        play(&mut [&mut a], 30);
        let bj = join_open(url, 3);
        assert_eq!((bj.me, bj.welcome["joined"].clone()), (1, json!(true)));
        let resume = bj.resume().expect("a newcomer resumes like a rejoin");
        assert!(resume >= 30, "B counts from {resume}, after the ticks A ran");
        let mut b = Player::new(bj);
        play(&mut [&mut a, &mut b], resume as usize + 40);
        assert_eq!(a.ran, b.ran, "B replayed the game and plays the same ticks");
        assert_eq!(a.changes, vec![(resume, json!({"joined": [{"player": 1}]}))]);
        assert_eq!(b.changes, a.changes);
        assert_eq!(a.ran[resume as usize - 1][1], Value::Null);
        assert_eq!(a.ran[resume as usize][1], json!({"p": 1, "t": resume}));
        // B leaves: A hears it on a tick after B's last input, and goes on.
        b.client.send(json!({"type": "leave"}));
        let left = hear(&mut a, "left");
        let gone = left["tick"].as_u64().unwrap() as usize;
        let n = a.ran.len();
        play(&mut [&mut a], (gone + 20).max(n + 20));
        assert_eq!(a.ran[gone - 1][1]["p"], json!(1));
        assert_eq!(a.ran[gone][1], Value::Null);
        assert_eq!(a.changes.last(), Some(&(gone as u64, json!({"left": [{"player": 1}]}))));
        // C gets the free seat, and the same game again.
        let mut c = Player::new(join_open(url, 3));
        assert_eq!(c.lock.me, 1);
        let n = a.ran.len() + 20;
        play(&mut [&mut a, &mut c], n);
        assert_eq!(a.ran, c.ran);
        assert_eq!(a.changes, c.changes);
    }

    /// A spectator's hello to `url`, with `extra` fields over it.
    fn watch_raw(url: &str, extra: Value) -> Result<Joined> {
        let mut h = watch_hello(url, "Test", 0, false, &Map::new());
        for (k, v) in extra.as_object().unwrap() {
            h[k.as_str()] = v.clone();
        }
        join_hello(Client::connect(url)?, &room_of(url), 0, h)
    }

    /// Spectators: one who comes before the start and one who comes in the
    /// middle both run every tick the players run, the same, without a seat
    /// and without the players hearing of them; one who comes back after a
    /// drop gets the log from where they were; an open room's watchers see
    /// its players come and go on the same ticks. Rooms nobody opened, and
    /// spectators of another game or without the password, are refused.
    fn watch_conformance(url: &str, open_url: &str) {
        let none = watch_raw(url, json!({}));
        assert!(none.is_err_and(|e| e.to_string().contains("no game to watch")));
        let u = url.to_string();
        let first = std::thread::spawn(move || join_with(&u, "Test", 2, 3, false, &[], &Map::new()).unwrap());
        std::thread::sleep(Duration::from_millis(200));
        let u = url.to_string();
        let early = std::thread::spawn(move || watch_raw(&u, json!({})).unwrap());
        std::thread::sleep(Duration::from_millis(200));
        assert!(watch_raw(url, json!({"game": "Other"})).is_err_and(|e| e.to_string().contains("Other")));
        let b = join_with(url, "Test", 2, 3, false, &[], &Map::new()).unwrap();
        let (a, w1) = (first.join().unwrap(), early.join().unwrap());
        assert!(w1.watching());
        assert_eq!(w1.me, 2, "a spectator's place is past the last seat");
        assert_eq!(w1.start["seed"], a.start["seed"]);
        assert_eq!(net_env(w1.me, 2, &w1.start), json!({"watching": true, "players": 2}));
        let (mut a, mut b, mut w1) = (Player::new(a), Player::new(b), Player::new(w1));
        play(&mut [&mut a, &mut b, &mut w1], 40);
        // One more comes in the middle and catches up from the log.
        let w2 = watch_raw(url, json!({})).unwrap();
        let resume = w2.resume().expect("a late spectator knows where the log ends");
        assert!(resume >= 40, "the log reaches tick {resume}");
        let mut w2 = Player::new(w2);
        play(&mut [&mut a, &mut b, &mut w1, &mut w2], 80);
        assert_eq!(w1.ran, a.ran[..80]);
        assert_eq!(w2.ran, a.ran[..80]);
        assert_eq!(a.ran[50][0], json!({"p": 0, "t": 50}));
        // Back after a drop: the log from tick 60 on, not before.
        let w3 = watch_raw(url, json!({"from": 60})).unwrap();
        let mut first_tick = None;
        let end = Instant::now() + PATIENCE;
        while Instant::now() < end {
            if let Some(Event::Message(m)) = w3.client.poll() {
                if m["type"] == "input" {
                    first_tick = m["tick"].as_u64();
                    break;
                }
            } else {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        assert!(first_tick.is_some_and(|t| t >= 60), "first input after a rejoin: {first_tick:?}");
        drop((w1, w3));
        // A spectator who floods the relay is cut off, as a player is.
        let flood = raw_until_error(url, |ws| {
            ws.send(Message::text(encode(&watch_hello(url, "Test", 0, false, &Map::new())))).unwrap();
            // Plenty past the burst (2400, the relay's limits.burst): a Durable Object takes them slower than
            // a native relay does, and the bucket refills meanwhile.
            for t in 0..(2400u64 * 5) {
                if ws.send(Message::text(format!("{{type: \"hash\", tick: {t}, hash: 1}}"))).is_err() {
                    break;
                }
            }
        });
        assert!(flood.contains("too many messages"), "{flood}");
        play(&mut [&mut a, &mut b, &mut w2], 100);
        assert!(!a.heard.iter().chain(&b.heard).any(|m| m["type"] != "hash"), "players hear nothing of spectators: {:?}", a.heard);
        drop((a, b, w2));

        // An open room: the spectator sees who comes and goes, on their tick.
        let mut a = Player::new(join_open(open_url, 3));
        let open = json!({"runtime": "ysc test", "seats": "open", "max": 3});
        assert!(watch_raw(open_url, json!({"runtime": "ysc test"})).is_err_and(|e| e.to_string().contains("open seats")));
        play(&mut [&mut a], 20);
        let mut w = Player::new(watch_raw(open_url, open.clone()).unwrap());
        let mut b = Player::new(join_open(open_url, 3));
        play(&mut [&mut a, &mut b, &mut w], 80);
        assert_eq!(w.ran, a.ran[..80]);
        assert_eq!(w.changes, a.changes);
        assert_eq!(w.changes.len(), 1, "{:?}", w.changes);
    }

    /// Run players until each has run `ticks` ticks.
    /// How long `play` and `hear` wait. A time, not a count of polls: a busy
    /// machine (CI, a relay in YS on a loaded runner) is slow, not stuck.
    const PATIENCE: Duration = Duration::from_secs(30);

    fn play(players: &mut [&mut Player], ticks: usize) {
        let end = Instant::now() + PATIENCE;
        while Instant::now() < end {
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
        let end = Instant::now() + PATIENCE;
        while Instant::now() < end {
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
        let stranger = join_with(url, "Test", 2, 3, false, &["not-the-secret".into()], &Map::new());
        assert!(stranger.is_err_and(|e| e.to_string().contains("full")));

        // With it, A is back in its seat, with the room's seed, and the log
        // brings a fresh machine back to where B is.
        let back = join_with(url, "Test", 2, 3, false, &[secret.clone()], &Map::new()).unwrap();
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
        let end = Instant::now() + PATIENCE;
        while Instant::now() < end {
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
        host.join(&open, 2, 3, false, "", &Map::new());
        let mut hidden = Lobby::new(&relay, &game);
        hidden.join(&secret, 2, 3, true, "", &Map::new());
        let mut keeper = Lobby::new(&relay, &game);
        keeper.join(&locked, 3, 5, false, "pw", &Map::new());
        for l in [&mut host, &mut hidden, &mut keeper] {
            settle(l, "waiting", |s| s["status"] == "waiting");
        }
        assert_eq!(host.snapshot()["me"], json!(0));

        let mut browser = Lobby::new(&relay, &game);
        browser.list();
        settle(&mut browser, "a list", |s| s["rooms"].is_array());
        assert_eq!(browser.snapshot()["rooms"], json!([
            {"room": locked, "game": game, "players": 3, "seated": 1, "delay": 5, "locked": true, "runtime": gay_core::ys::runtime_id()},
            {"room": open, "game": game, "players": 2, "seated": 1, "delay": 3, "locked": false, "runtime": gay_core::ys::runtime_id()},
        ]));
        let mut other_game = Lobby::new(&relay, &format!("Other {tag}"));
        other_game.list();
        settle(&mut other_game, "a list", |s| s["rooms"].is_array());
        assert_eq!(other_game.snapshot()["rooms"], json!([]));

        // A locked room needs its password; a private one is joined by name.
        let mut guest = Lobby::new(&relay, &game);
        guest.join(&locked, 2, 3, false, "", &Map::new());
        settle(&mut guest, "a refusal", |s| s["error"].is_string());
        assert!(guest.snapshot()["error"].as_str().unwrap().contains("password"), "{}", guest.snapshot());
        assert_eq!(guest.snapshot()["status"], "idle");
        guest.join(&secret, 2, 3, false, "", &Map::new());
        let (Joined { client: _g, start: start_g, me: me_g, .. }, room_g) = settle(&mut guest, "the start", |_| false).unwrap();
        let (Joined { client: _h, start: start_h, me: me_h, .. }, _) = settle(&mut hidden, "the start", |_| false).unwrap();
        assert_eq!((room_g.as_str(), me_g, me_h), (secret.as_str(), 1, 0));
        assert_eq!(start_g["seed"], start_h["seed"]);

        // Leaving before the start takes the room off the list.
        host.join(&format!("moved-{tag}"), 2, 3, false, "", &Map::new());
        settle(&mut host, "waiting", |s| s["status"] == "waiting" && s["room"] == json!(format!("moved-{tag}")));
        std::thread::sleep(Duration::from_millis(300));
        browser.list();
        settle(&mut browser, "the new list", |s| s["rooms"].as_array().is_some_and(|r| r.iter().any(|r| r["room"] == json!(format!("moved-{tag}")))));
        let names: Vec<Value> = browser.snapshot()["rooms"].as_array().unwrap().iter().map(|r| r["room"].clone()).collect();
        assert_eq!(names, vec![json!(locked), json!(format!("moved-{tag}"))]);

        // A room that plays is listed to a lobby that asks for rooms to
        // watch (with `full`), and `watch` makes a spectator of it.
        let played = format!("played-{tag}");
        let (mut p1, mut p2) = (Lobby::new(&relay, &game), Lobby::new(&relay, &game));
        p1.join(&played, 2, 3, false, "", &Map::new());
        settle(&mut p1, "waiting", |s| s["status"] == "waiting");
        p2.join(&played, 2, 3, false, "", &Map::new());
        let (_a, _) = settle(&mut p2, "the start", |_| false).unwrap();
        let (_b, _) = settle(&mut p1, "the start", |_| false).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        let listed = |l: &Lobby| l.snapshot()["rooms"].as_array().and_then(|r| r.iter().find(|r| r["room"] == json!(played)).cloned());
        let mut fan = Lobby::new(&relay, &game);
        fan.list_for(true);
        settle(&mut fan, "the room to watch", |s| s["rooms"].as_array().is_some_and(|r| r.iter().any(|r| r["room"] == json!(played))));
        assert_eq!(listed(&fan).unwrap()["full"], json!(true));
        browser.list();
        std::thread::sleep(Duration::from_millis(300));
        browser.poll();
        assert_eq!(listed(&browser), None, "a plain list leaves out rooms to watch");
        fan.effect(&json!({"lobby": "watch", "room": played}));
        let (w, room) = settle(&mut fan, "watching", |_| false).unwrap();
        assert!(w.watching());
        assert_eq!((w.me, room), (2, played.clone()));
        assert!(w.resume().is_some(), "a spectator of a game that plays catches up");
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
    fn lobby_names() {
        let mut l = Lobby::new("ws://h:1?token=t", "YS Pong");
        assert_eq!(l.shown_relay(), "ws://h:1");
        assert!(l.made_up_name().starts_with("ys-pong-"));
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

    /// WebTransport beside WebSockets in one room, against any relay that
    /// offers it: a datagram-and-WebSocket client with a WebSocket-only
    /// one, and inputs that only went out as datagrams.
    fn wt_mixes(base: &str, tag: &str) {
        let dg = Transports { webtransport: true, ws_inputs: false };
        let ws = Transports { webtransport: false, ws_inputs: true };
        // A room can mix a WebTransport client with a WebSocket-only one
        // (an old engine, or a browser without WebTransport).
        let url = format!("{base}/mixed{tag}");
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
        let url = format!("{base}/dg-only{tag}");
        let pair = seat_all(&url, &[dg, ws]);
        for t in 2..30 {
            pair[0].0.send(json!({"type": "input", "tick": t, "input": {"n": t}}));
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(inputs_from(&pair[1].0, 0, 2..30), 28, "each input over the WebSocket exactly once");
    }

    #[test]
    fn a_failed_webtransport_falls_back_to_the_websocket() {
        // A port nobody answers on times out and leaves the client on its
        // WebSocket (a relay whose UDP is blocked, say).
        let (inbox, _rx) = channel();
        let silent = UdpSocketHold::new();
        let welcome = json!({"type": "welcome", "player": 0, "players": 2, "room": "r",
            "webtransport": {"port": silent.port(), "key": "k", "hashes": ["00".repeat(32)]}});
        let timed_out = Arc::new(AtomicBool::new(false));
        let ip = Some("127.0.0.1".parse().unwrap());
        let w = WtClient::open(&welcome, ip, "127.0.0.1", inbox, timed_out.clone()).unwrap();
        std::thread::sleep(Duration::from_millis(5500));
        assert!(!timed_out.load(Ordering::Relaxed));
        assert!(!w.send(1, json!({})), "the session is gone");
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
    /// gay-server run examples/server/relay --port 7979 &
    /// for d in --dport --sport; do for p in tcp udp; do
    ///   iptables -A INPUT -i lo -p $p $d 7979 -m statistic --mode random --probability 0.05 -j DROP
    /// done; done
    /// GAY_RELAY_URL=ws://127.0.0.1:7979 GAY_LOSS_SECS=60 cargo test --release -- --ignored --nocapture stalls_under_loss
    /// iptables -F INPUT
    /// ```
    #[test]
    #[ignore = "a measurement; see its comment"]
    fn stalls_under_loss() {
        let secs: u64 = std::env::var("GAY_LOSS_SECS").ok().and_then(|s| s.parse().ok()).unwrap_or(20);
        let delay: u64 = std::env::var("GAY_LOSS_DELAY").ok().and_then(|s| s.parse().ok()).unwrap_or(DEFAULT_DELAY);
        let base = std::env::var("GAY_RELAY_URL").unwrap_or_else(|_| "ws://127.0.0.1:7979".into());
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

    /// `stalls_under_loss` for a rollback match (`netcode: rollback`, delay
    /// 2, an 8-tick window): how often guesses were wrong, how many ticks
    /// ran again, and how long the game stalled at the window's edge, over
    /// WebSockets alone and then with WebTransport. Drop packets as for
    /// `stalls_under_loss` (port 7980 here). Start the relay with a lag, so
    /// inputs arrive after their tick and guesses are made, and tell the
    /// test that lag in `GAY_LOSS_LAG` (ms, default 30):
    ///
    /// ```sh
    /// gay-server run examples/server/relay --port 7980 --lag 30 --jitter 10 &
    /// GAY_RELAY_URL=ws://127.0.0.1:7980 GAY_LOSS_SECS=60 cargo test --release -- --ignored --nocapture rollback_under_loss
    /// ```
    #[test]
    #[ignore = "a measurement; see its comment"]
    fn rollback_under_loss() {
        let env = |k: &str, d: u64| std::env::var(k).ok().and_then(|s| s.parse().ok()).unwrap_or(d);
        let secs = env("GAY_LOSS_SECS", 20);
        let lag_ms = env("GAY_LOSS_LAG", 30);
        let base = std::env::var("GAY_RELAY_URL").unwrap_or_else(|_| "ws://127.0.0.1:7980".into());
        // Both ways through the relay's lag, in ticks.
        let rtt = (2 * lag_ms) as f64 * 60.0 / 1000.0;
        let delay = gay_formats::netcode::ROLLBACK_DELAY;
        for (name, webtransport) in [("WebSocket", false), ("WebTransport", true)] {
            let how = Transports { webtransport, ws_inputs: true };
            let url = format!("{base}/rb-loss-{name}");
            let players: Vec<_> = (0..2)
                .map(|_| {
                    let c = Client::connect_with(&url, how).unwrap();
                    c.send(gay_formats::netcode::with_netcode(hello(&room_of(&url), "Test", 2, delay, &url), true));
                    c
                })
                .collect();
            let mut runs = vec![];
            for c in players {
                let me = expect(&c, "welcome")["player"].as_u64().unwrap() as usize;
                expect(&c, "start");
                runs.push(std::thread::spawn(move || play_rollback(c, me, delay, rtt, Duration::from_secs(secs))));
            }
            for (p, r) in runs.into_iter().enumerate() {
                let s = r.join().unwrap();
                let over = |ms: u128| s.stalls.iter().filter(|d| d.as_millis() > ms).count();
                let total: Duration = s.stalls.iter().sum();
                println!(
                    "{name:12} player {}: {} ticks, {} rollbacks ({} ticks re-run, deepest {}), {} skips, {} stalls ({} over 100 ms), {} ms stalled, longest {} ms, datagrams {}",
                    p + 1, s.ticks, s.rollbacks, s.reran, s.deepest, s.skips, s.stalls.len(), over(100),
                    total.as_millis(), s.stalls.iter().max().unwrap_or(&Duration::ZERO).as_millis(), s.datagrams,
                );
            }
        }
    }

    #[derive(Default)]
    struct RolledBack {
        ticks: u64,
        rollbacks: u64,
        reran: u64,
        deepest: u64,
        skips: u64,
        stalls: Vec<Duration>,
        datagrams: bool,
    }

    /// What the engine's rollback net_step does (src/network/rollplay.rs), without a
    /// game: run ticks on guesses, re-run them when a guess was wrong, and
    /// stall only when `window` ticks run ahead of the confirmed frontier.
    /// The input changes every 15 ticks, as a held key would.
    fn play_rollback(c: Client, me: usize, delay: u64, rtt: f64, length: Duration) -> RolledBack {
        let dt = Duration::from_micros(16_667);
        let mut r = Rollback::new(me, 2, delay, gay_formats::netcode::ROLLBACK_WINDOW, &json!({}));
        let (start, mut last, mut acc) = (Instant::now(), Instant::now(), Duration::ZERO);
        let mut stalled: Option<Instant> = None;
        let mut out = RolledBack::default();
        let mut sampled = 0u64;
        while start.elapsed() < length {
            while let Some(ev) = c.poll() {
                match ev {
                    Event::Message(m) if m["type"] == "input" => {
                        let (p, t) = (m["player"].as_u64().unwrap(), m["tick"].as_u64().unwrap());
                        r.receive(p as usize, t, m["input"].clone());
                    }
                    Event::Message(_) => {}
                    Event::Closed(why) => panic!("closed: {why}"),
                }
            }
            if let Some(t) = r.rollback_to() {
                out.rollbacks += 1;
                out.reran += r.next - t;
                out.deepest = out.deepest.max(r.next - t);
                for u in t..r.next {
                    r.run(u);
                }
            }
            acc += last.elapsed();
            last = Instant::now();
            if acc >= dt && r.should_skip(rtt) {
                out.skips += 1;
                acc -= dt;
            }
            while acc >= dt {
                if !r.can_advance() {
                    stalled.get_or_insert_with(Instant::now);
                    acc = acc.min(dt);
                    break;
                }
                if let Some(s) = stalled.take() {
                    out.stalls.push(s.elapsed());
                }
                let input = json!({"keys": {"up": (sampled / 15).is_multiple_of(2)}, "pressed": {}});
                sampled += 1;
                if let Some(tick) = r.local(input.clone()) {
                    c.send(json!({"type": "input", "tick": tick, "input": input}));
                }
                r.run(r.next);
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
    fn logins_come_from_the_url() {
        assert_eq!(login_param("ws://h:1/room?token=t&login=abc.def.ghi").as_deref(), Some("abc.def.ghi"));
        assert_eq!(net_env(0, 2, &json!({"type": "start"})), json!({"me": 0, "players": 2}));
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

    /// The protocol checks against a running relay: examples/server/relay
    /// under `gay-server run`, or its Worker under `wrangler dev`:
    /// `GAY_RELAY_URL=ws://127.0.0.1:8787 [GAY_RELAY_TOKEN=T] cargo test -- --ignored external_relay`
    #[test]
    #[ignore = "needs a running relay in GAY_RELAY_URL"]
    fn external_relay_follows_the_protocol() {
        let base = std::env::var("GAY_RELAY_URL").expect("set GAY_RELAY_URL to ws://host:port");
        let token = std::env::var("GAY_RELAY_TOKEN").ok().filter(|t| !t.is_empty());
        let tag = format!("{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis());
        relay_conformance(&base, token.as_deref(), &tag);
    }

    /// WebTransport against another relay that offers it, such as
    /// examples/server/relay on gay-server:
    /// `GAY_RELAY_URL=ws://127.0.0.1:7878 cargo test -- --ignored external_relay_webtransport`
    #[test]
    #[ignore = "needs a running relay with WebTransport in GAY_RELAY_URL"]
    fn external_relay_webtransport() {
        let base = std::env::var("GAY_RELAY_URL").expect("set GAY_RELAY_URL to ws://host:port");
        let tag = format!("{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis());
        let dg = Transports { webtransport: true, ws_inputs: false };
        let pair = seat_all(&format!("{base}/datagrams{tag}"), &[dg, dg]);
        for t in 2..40 {
            pair[0].0.send(json!({"type": "input", "tick": t, "input": {"n": t}}));
            std::thread::sleep(Duration::from_millis(1));
        }
        let seen = inputs_from(&pair[1].0, 0, 2..40);
        assert!(seen > 38, "each datagram repeats the last inputs ({seen} messages)");
        wt_mixes(&base, &tag);
    }
}
