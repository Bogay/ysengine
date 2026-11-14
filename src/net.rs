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
//! ---
//! type: input          # my input for a tick
//! tick: 120
//! input: {keys: {up: true}, ...}
//! # relay -> client
//! ---
//! type: welcome        # you are player 1 of 2; waiting for the others
//! player: 1
//! players: 2
//! ---
//! type: start          # everyone is here: the shared seed and settings
//! seed: 12345
//! players: 2
//! delay: 4
//! ---
//! type: input          # another player's input, with their number
//! player: 0
//! tick: 120
//! input: {...}
//! ---
//! type: leave          # a player disconnected; the game cannot go on
//! player: 0
//! ---
//! type: error
//! message: room pong-1 is full
//! ```
//!
//! `gay-engine serve` runs the relay. The client side is `Client` (a
//! background thread holding the socket) and `Lockstep` (which inputs are
//! here, and which tick may run next).

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::io::ErrorKind;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};

/// The protocol version in `hello`; the relay refuses other versions.
pub const VERSION: u64 = 1;
/// Ticks of input delay when the command line does not choose.
pub const DEFAULT_DELAY: u64 = 4;
/// Turn-based games (tick-rate 0) exchange input at this rate, and update
/// only on the network ticks where some player pressed something.
pub const TURN_RATE: u32 = 20;
/// The default relay port.
pub const DEFAULT_PORT: u16 = 7878;

//------------------------------------------------------------------ messages

/// A message as one YAML document.
pub fn encode(v: &Value) -> String {
    serde_yaml_ng::to_string(v).unwrap_or_else(|_| v.to_string())
}

/// Parse a message (YAML, so JSON works too). Whole-number floats become
/// integers (see `canon`).
pub fn decode(text: &str) -> Result<Value> {
    let v: Value = serde_yaml_ng::from_str(text).context("bad YAML message")?;
    if !v.is_object() {
        bail!("a message must be a map");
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

/// The room named by a relay URL's path: `ws://host:7878/pong-1` is `pong-1`
/// (`lobby` when there is no path).
pub fn room_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let path = rest.split_once('/').map_or("", |(_, p)| p);
    let path = path.split(['?', '#']).next().unwrap_or("").trim_matches('/');
    if path.is_empty() { "lobby".into() } else { path.into() }
}

/// The `token` query parameter of a relay URL (`ws://host/room?token=X`),
/// sent in `hello` for relays started with `--token`.
pub fn token_of(url: &str) -> Option<String> {
    let query = url.split_once('?')?.1.split('#').next()?;
    query.split('&').find_map(|kv| kv.strip_prefix("token=")).map(str::to_string)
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
pub struct Client {
    tx: Sender<Value>,
    rx: Receiver<Event>,
}

impl Client {
    pub fn connect(url: &str) -> Result<Client> {
        if url.starts_with("wss://") {
            bail!("wss:// is not supported by the desktop engine yet; connect to the relay with ws://");
        }
        let (socket, _) = tungstenite::connect(url).with_context(|| format!("connecting to {url}"))?;
        if let tungstenite::stream::MaybeTlsStream::Plain(s) = socket.get_ref() {
            s.set_nodelay(true)?;
            s.set_read_timeout(Some(Duration::from_millis(2)))?;
        }
        let (tx, out_rx) = channel::<Value>();
        let (in_tx, rx) = channel::<Event>();
        std::thread::spawn(move || pump(socket, out_rx, in_tx));
        Ok(Client { tx, rx })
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
}

fn would_block(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(io) if matches!(io.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut))
}

/// The client socket thread: write what the game sends, read what the relay
/// sends, until either side goes away.
fn pump<S: std::io::Read + std::io::Write>(mut ws: WebSocket<S>, out: Receiver<Value>, inbox: Sender<Event>) {
    loop {
        loop {
            match out.try_recv() {
                Ok(m) => {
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
    let mut hello = json!({"type": "hello", "room": room, "players": players, "delay": delay,
        "game": game, "version": VERSION});
    if let Some(t) = token_of(url) {
        hello["token"] = json!(t);
    }
    client.send(hello);
    let mut me = None;
    loop {
        match client.wait() {
            Event::Closed(why) => bail!("relay: {why}"),
            Event::Message(m) => match m.get("type").and_then(Value::as_str) {
                Some("welcome") => {
                    let p = m.get("player").and_then(Value::as_u64).context("welcome without a player")?;
                    let n = m.get("players").and_then(Value::as_u64).unwrap_or(players as u64);
                    println!("[net] joined room {room} as player {} of {n}; waiting for the others", p + 1);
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

//--------------------------------------------------------------------- relay

struct Room {
    players: usize,
    delay: u64,
    game: String,
    started: bool,
    /// Each player's outbox, by player number; None once they left.
    members: Vec<Option<Sender<String>>>,
}

type Rooms = Arc<Mutex<HashMap<String, Room>>>;

/// What every connection shares: the rooms, and the token players must
/// present when the relay has one.
#[derive(Clone, Default)]
struct Relay {
    rooms: Rooms,
    token: Option<Arc<str>>,
}

/// `gay-engine serve [--port N] [--host ADDR] [--token T]`: the relay. It
/// pairs players into rooms and forwards each one's inputs to the others; it
/// never runs a game. With `--token`, only clients that send that token in
/// their hello (`?token=T` in their URL) get a seat.
pub fn serve(args: impl Iterator<Item = String>) -> Result<()> {
    let mut port = DEFAULT_PORT;
    let mut host = "0.0.0.0".to_string();
    let mut token = std::env::var("GAY_RELAY_TOKEN").ok().filter(|t| !t.is_empty());
    let mut it = args;
    while let Some(a) = it.next() {
        match a.as_str() {
            "--port" => port = it.next().context("--port needs a value")?.parse()?,
            "--host" => host = it.next().context("--host needs a value")?,
            "--token" => token = Some(it.next().context("--token needs a value")?),
            other => bail!("unknown argument {other}\nusage: gay-engine serve [--port N] [--host ADDR] [--token T]"),
        }
    }
    let listener = TcpListener::bind((host.as_str(), port)).with_context(|| format!("listening on {host}:{port}"))?;
    println!(
        "GAY Engine relay on ws://{host}:{port}/<room>{}",
        if token.is_some() { "?token=<token> (players need the token)" } else { "" }
    );
    serve_on(listener, token)
}

/// Accept connections forever (tests start this on a thread).
pub fn serve_on(listener: TcpListener, token: Option<String>) -> Result<()> {
    let relay = Relay { rooms: Arc::default(), token: token.map(Into::into) };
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
    // The hello comes first, so a blocking read is fine here.
    ws.get_mut().set_read_timeout(Some(Duration::from_secs(30)))?;
    let hello = loop {
        match ws.read()? {
            Message::Text(t) => break decode(&t)?,
            Message::Close(_) => return Ok(()),
            _ => {}
        }
    };
    let s = |k: &str| hello.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let n = |k: &str, d: u64| hello.get(k).and_then(Value::as_u64).unwrap_or(d);
    if s("type") != "hello" {
        return send_text(&mut ws, &json!({"type": "error", "message": "say hello first"}));
    }
    if n("version", 0) != VERSION {
        let msg = format!("this relay speaks protocol version {VERSION}; update the engine");
        return send_text(&mut ws, &json!({"type": "error", "message": msg}));
    }
    if relay.token.as_deref().is_some_and(|t| t != s("token")) {
        let msg = "this relay needs a token: add ?token=... to the relay URL";
        return send_text(&mut ws, &json!({"type": "error", "message": msg}));
    }
    let room_name = if s("room").is_empty() { "lobby".to_string() } else { s("room") };
    let (players, delay) = (n("players", 2).clamp(1, 16) as usize, n("delay", DEFAULT_DELAY).min(60));
    let (tx, outbox) = channel::<String>();

    // Take a seat, or explain why not.
    let me = {
        let mut rooms = rooms.lock().unwrap();
        let room = rooms.entry(room_name.clone()).or_insert_with(|| Room {
            players,
            delay,
            game: s("game"),
            started: false,
            members: Vec::new(),
        });
        // A seat freed by someone who left before the start is taken again.
        let free = room.members.iter().position(Option::is_none);
        let refuse = if room.started || (free.is_none() && room.members.len() >= room.players) {
            Some(format!("room {room_name} is full or already playing; pick another room name"))
        } else if room.game != s("game") {
            Some(format!("room {room_name} is playing {:?}, not {:?}", room.game, s("game")))
        } else {
            None
        };
        if let Some(message) = refuse {
            drop(rooms);
            return send_text(&mut ws, &json!({"type": "error", "message": message}));
        }
        let me = match free {
            Some(i) => {
                room.members[i] = Some(tx);
                i
            }
            None => {
                room.members.push(Some(tx));
                room.members.len() - 1
            }
        };
        let welcome = json!({"type": "welcome", "player": me, "players": room.players, "room": room_name});
        let _ = room.members[me].as_ref().unwrap().send(encode(&welcome));
        if room.members.iter().flatten().count() == room.players {
            room.started = true;
            let start = encode(&json!({"type": "start", "seed": seed(), "players": room.players, "delay": room.delay}));
            for m in room.members.iter().flatten() {
                let _ = m.send(start.clone());
            }
            println!("[relay] room {room_name} started ({} players)", room.players);
        }
        me
    };
    println!("[relay] {peer} is player {} in room {room_name}", me + 1);

    ws.get_mut().set_read_timeout(Some(Duration::from_millis(2)))?;
    let result = relay_loop(&mut ws, &outbox, &rooms, &room_name, me);

    // Leave: tell the others, and drop the room once it is empty.
    let mut rooms = rooms.lock().unwrap();
    if let Some(room) = rooms.get_mut(&room_name) {
        room.members[me] = None;
        let leave = encode(&json!({"type": "leave", "player": me}));
        for m in room.members.iter().flatten() {
            let _ = m.send(leave.clone());
        }
        if room.members.iter().all(Option::is_none) {
            rooms.remove(&room_name);
            println!("[relay] room {room_name} closed");
        }
    }
    result
}

fn relay_loop(ws: &mut WebSocket<TcpStream>, outbox: &Receiver<String>, rooms: &Rooms, room: &str, me: usize) -> Result<()> {
    let mut last_heard = Instant::now();
    loop {
        while let Ok(text) = outbox.try_recv() {
            ws.send(Message::text(text))?;
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                last_heard = Instant::now();
                let Ok(mut m) = decode(&t) else { continue };
                if m.get("type").and_then(Value::as_str) != Some("input") {
                    continue;
                }
                m["player"] = json!(me);
                let text = encode(&m);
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
        % 2147483648
}

#[cfg(test)]
mod tests {
    use super::*;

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
        std::thread::spawn(move || serve_on(listener, Some("sesame".into())));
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

    /// A player who leaves before the room starts frees their seat, so the
    /// room still fills and starts with every seat taken.
    #[test]
    fn a_seat_left_before_the_start_is_taken_again() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/early", listener.local_addr().unwrap());
        std::thread::spawn(move || serve_on(listener, None));
        let quitter = Client::connect(&url).unwrap();
        quitter.send(json!({"type": "hello", "room": "early", "players": 2, "game": "Test", "version": VERSION}));
        match quitter.wait() {
            Event::Message(m) => assert_eq!(m["type"], json!("welcome")),
            Event::Closed(why) => panic!("closed: {why}"),
        }
        drop(quitter);
        std::thread::sleep(Duration::from_millis(100));
        let u2 = url.clone();
        let second = std::thread::spawn(move || join(&u2, "Test", 2, 3).unwrap());
        let (_a, start_a, me_a) = join(&url, "Test", 2, 3).unwrap();
        let (_b, start_b, me_b) = second.join().unwrap();
        assert_eq!(start_a["seed"], start_b["seed"]);
        let mut seats = [me_a, me_b];
        seats.sort();
        assert_eq!(seats, [0, 1]);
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

    /// Two clients meet in a room on a real relay, get the same seed and
    /// trade inputs; a third is turned away.
    #[test]
    fn relay_pairs_players_and_forwards_inputs() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/test-room", listener.local_addr().unwrap());
        std::thread::spawn(move || serve_on(listener, None));
        let u2 = url.clone();
        let second = std::thread::spawn(move || join(&u2, "Test", 2, 3).unwrap());
        let (a, start_a, me_a) = join(&url, "Test", 2, 3).unwrap();
        let (b, start_b, me_b) = second.join().unwrap();
        assert_eq!(start_a["seed"], start_b["seed"]);
        assert_eq!(start_a["delay"], json!(3));
        let mut seats = [me_a, me_b];
        seats.sort();
        assert_eq!(seats, [0, 1]);

        a.send(json!({"type": "input", "tick": 3, "input": {"keys": {"up": true}}}));
        let got = loop {
            match b.wait() {
                Event::Message(m) if m["type"] == "input" => break m,
                Event::Message(_) => {}
                Event::Closed(why) => panic!("closed: {why}"),
            }
        };
        assert_eq!(got["player"], json!(me_a));
        assert_eq!(got["tick"], json!(3));
        assert_eq!(got["input"]["keys"]["up"], json!(true));

        let third = join(&url, "Test", 2, 3);
        assert!(third.is_err_and(|e| e.to_string().contains("full")));

        drop(a);
        let left = loop {
            match b.wait() {
                Event::Message(m) if m["type"] == "leave" => break m,
                Event::Message(_) => {}
                Event::Closed(why) => panic!("closed: {why}"),
            }
        };
        assert_eq!(left["player"], json!(me_a));
    }
}
