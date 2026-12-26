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
mod tests;
