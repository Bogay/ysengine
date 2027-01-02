//! Two players, the relay and the network between them: one `State`, the moves that can come next
//! and what each does. The relay's rules run on a real isolate; around them is a copy of what the
//! host does with a reply (crates/gay-server/src/actors.rs), simpler in three ways: time passes
//! only while a seat is held, the log's limit counts entries, and a connection the relay closes is
//! gone at once.

use crate::Setup;
use crate::client::{Act, Client, Phase};
use gay_server_core::actors::{self, Alarm, LogInfo, RoomReply, To, What};
use gay_server_core::isolate::{App, Isolate};
use gay_server_core::secrets::Secrets;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fmt::Write;
use std::hash::{DefaultHasher, Hasher};
use std::path::Path;
use std::rc::Rc;

const NOW: u64 = 1_800_000_000_000;
/// How far one `Move::Wait` goes: half of what the relay holds a seat for.
const WAIT_MS: u64 = 15_000;
/// An alarm further off than this may as well never come, for a player who waits.
const PATIENCE_MS: u64 = 60_000;
/// A seat's WebTransport session has its connection's id plus this.
const SESSION: u64 = 100;

#[derive(Clone, Debug, PartialEq)]
enum Frame {
    Opened,
    Json(Rc<Value>),
    Closed,
}

/// A WebSocket: each way keeps its order, and each end learns on its own that it is gone.
#[derive(Clone, Debug)]
struct Conn {
    player: usize,
    up: VecDeque<Frame>,
    down: VecDeque<Frame>,
    client_open: bool,
    relay_open: bool,
}

#[derive(Clone, Debug)]
pub struct State {
    relay: Rc<Value>,
    log: Vec<(Option<u64>, Rc<Value>)>,
    log_full: bool,
    alarm: Option<u64>,
    conns: BTreeMap<u64, Conn>,
    /// Each player's connection.
    lines: [Option<u64>; 2],
    clients: [Client; 2],
    cuts: u8,
    kills: u8,
    datagrams: u8,
    /// Seats given out, for secrets that differ.
    seated: u8,
    /// A seat ran out or the log was dropped, so the game may end.
    may_end: bool,
    /// A rule this state breaks.
    pub broken: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Move {
    /// The relay gets the next frame of a connection.
    Up(u64),
    /// The player gets theirs.
    Down(u64),
    /// The nth waiting input gets there first, in a datagram.
    Datagram(u64, usize),
    /// A connection is lost, and the player notices first.
    PlayerLoses(u64),
    /// Or the relay does.
    RelayLoses(u64),
    /// The relay notices a connection that the player left.
    RelayNotices(u64),
    Kill(usize),
    Start(usize),
    Run(usize),
    Wait,
}

/// The sum of a value's debug text, 128 bits wide: two states with the same one are taken as one.
pub fn sum(x: &dyn std::fmt::Debug) -> u128 {
    struct Both(DefaultHasher, DefaultHasher);
    impl Write for Both {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            self.0.write(s.as_bytes());
            self.1.write(s.as_bytes());
            Ok(())
        }
    }
    let mut both = Both(DefaultHasher::new(), DefaultHasher::new());
    both.1.write_u8(1);
    write!(both, "{x:?}").expect("hashing text can't fail");
    (u128::from(both.0.finish()) << 64) | u128::from(both.1.finish())
}

pub struct World {
    setup: Setup,
    relay: Isolate,
    secrets: Secrets,
    /// The relay's answers so far: the same state and event come up again and again.
    answers: HashMap<u128, Rc<RoomReply>>,
}

impl World {
    /// The world, and a game in it that has just started.
    pub fn new(setup: Setup) -> (World, State) {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/server/relay");
        let relay = Isolate::load(&App::read(&dir).expect("the relay's folder")).expect("the relay loads");
        let mut world = World { setup: Setup { ticks: 0, ..setup }, relay, secrets: Secrets::new("n", &Map::new()), answers: HashMap::new() };
        let mut s = State {
            relay: Rc::new(Value::Null),
            log: Vec::new(),
            log_full: false,
            alarm: None,
            conns: BTreeMap::new(),
            lines: [None; 2],
            clients: [Client::new(0), Client::new(1)],
            cuts: 0,
            kills: 0,
            datagrams: 0,
            seated: 0,
            may_end: false,
            broken: None,
        };
        for player in 0..2 {
            s = world.step(&s, Move::Start(player));
            while let Some(m) = world.moves(&s).into_iter().find(|m| matches!(m, Move::Up(_) | Move::Down(_))) {
                s = world.step(&s, m);
            }
        }
        assert!(s.clients.iter().all(|c| c.phase == Phase::Playing), "the game starts: {s:#?}");
        world.setup = setup;
        (s.cuts, s.kills, s.datagrams) = (setup.cuts, setup.kills, setup.datagrams);
        world.after(&mut s);
        (world, s)
    }

    /// Both players finished, or know that they can't.
    pub fn done(&self, s: &State) -> bool {
        s.clients.iter().all(|c| match c.phase {
            Phase::Ended(_) => true,
            Phase::Playing => c.finished(&self.setup),
            Phase::Off => self.setup.quitters,
            Phase::Joining(_) => false,
        })
    }

    pub fn moves(&self, s: &State) -> Vec<Move> {
        let mut out = vec![];
        for (&id, c) in &s.conns {
            if c.relay_open && !c.up.is_empty() {
                out.push(Move::Up(id));
            }
            if c.client_open && !c.down.is_empty() {
                out.push(Move::Down(id));
            }
            if c.relay_open && s.datagrams > 0 && c.up.front() != Some(&Frame::Opened) {
                out.extend((1..c.up.len()).filter(|&n| is_input(&c.up[n])).map(|n| Move::Datagram(id, n)));
            }
            if c.client_open && c.relay_open && s.cuts > 0 {
                out.extend([Move::PlayerLoses(id), Move::RelayLoses(id)]);
            }
            if !c.client_open && c.relay_open {
                out.push(Move::RelayNotices(id));
            }
        }
        for (p, c) in s.clients.iter().enumerate() {
            if c.phase == Phase::Playing && s.kills > 0 {
                out.push(Move::Kill(p));
            }
            if c.phase == Phase::Off && !self.setup.quitters {
                out.push(Move::Start(p));
            }
            if self.setup.slow_ticks && c.can_run(&self.setup) {
                out.push(Move::Run(p));
            }
        }
        if s.alarm.is_some_and(|ms| ms <= PATIENCE_MS) {
            out.push(Move::Wait);
        }
        out
    }

    pub fn step(&mut self, before: &State, m: Move) -> State {
        let mut s = before.clone();
        match m {
            Move::Up(id) => match s.conn(id).up.pop_front() {
                Some(Frame::Json(m)) => self.tell_relay(&mut s, "message", Some(id), Some(&m)),
                _ => self.tell_relay(&mut s, "open", Some(id), None),
            },
            Move::Down(id) => {
                let p = s.conn(id).player;
                match s.conn(id).down.pop_front() {
                    Some(Frame::Json(m)) => {
                        let acts = s.clients[p].hear(&self.setup, &m);
                        s.act(p, acts);
                    }
                    _ => self.hang_up(&mut s, id),
                }
            }
            Move::Datagram(id, n) => {
                s.datagrams -= 1;
                self.datagram(&mut s, id, n);
            }
            Move::PlayerLoses(id) => {
                s.cuts -= 1;
                self.hang_up(&mut s, id);
            }
            Move::RelayLoses(id) => {
                s.cuts -= 1;
                self.relay_loses(&mut s, id);
            }
            Move::RelayNotices(id) => self.relay_loses(&mut s, id),
            Move::Kill(p) => {
                s.kills -= 1;
                s.clients[p].kill();
                s.leave_line(p);
            }
            Move::Start(p) => {
                let act = s.clients[p].start(&self.setup);
                s.act(p, [act]);
            }
            Move::Run(p) => {
                let act = s.clients[p].run();
                s.act(p, act);
            }
            Move::Wait => self.wait(&mut s),
        }
        self.after(&mut s);
        s
    }

    /// The player's end of a connection is gone.
    fn hang_up(&mut self, s: &mut State, id: u64) {
        let p = s.conn(id).player;
        s.leave_line(p);
        let act = s.clients[p].disconnected(&self.setup);
        s.act(p, act);
    }

    /// The relay's end is, with all that was on its way there.
    fn relay_loses(&mut self, s: &mut State, id: u64) {
        let heard_of = s.conn(id).up.front() != Some(&Frame::Opened);
        s.close_relay_end(id);
        if heard_of {
            self.tell_relay(s, "close", Some(id), None);
        }
        s.forget_dead_conns();
    }

    /// Real datagrams repeat up to 8 inputs (`REPEAT` in crates/gay-formats/src/netcode.rs). This
    /// one carries a single input, so that a few ticks are enough to leave a hole.
    fn datagram(&mut self, s: &mut State, id: u64, n: usize) {
        let Frame::Json(m) = s.conn(id).up[n].clone() else { return };
        let Some(seat) = s.relay["socks"][id.to_string()]["seat"].as_u64() else { return };
        let session = SESSION + id;
        if s.relay["seats"][seat as usize]["wt"] != json!(session) {
            // The key from the seat's welcome.
            let key = s.relay["seats"][seat as usize]["wt-key"].clone();
            self.tell_relay(s, "open", Some(session), None);
            self.tell_relay(s, "message", Some(session), Some(&json!({"type": "attach", "room": "r", "player": seat, "key": key})));
        }
        let inputs = json!({"type": "inputs", "inputs": [{"tick": m["tick"], "input": m["input"]}]});
        self.tell_relay(s, "message", Some(session), Some(&inputs));
    }

    /// Time passes: every seat that is held runs out sooner.
    fn wait(&mut self, s: &mut State) {
        let mut relay = (*s.relay).clone();
        for seat in relay["seats"].as_array_mut().into_iter().flatten() {
            if let Some(until) = seat["away"].as_u64() {
                seat["away"] = json!(until - WAIT_MS);
            }
        }
        s.relay = Rc::new(relay);
        s.alarm = s.alarm.map(|ms| ms.saturating_sub(WAIT_MS));
        if s.alarm == Some(0) {
            s.alarm = None;
            let before = s.relay.clone();
            self.tell_relay(s, "alarm", None, None);
            s.may_end |= before != s.relay;
        }
    }

    /// An event for the relay, and everything its reply asks for.
    fn tell_relay(&mut self, s: &mut State, kind: &str, id: Option<u64>, data: Option<&Value>) {
        let sockets: Vec<u64> = s.conns.iter().filter(|(_, c)| c.relay_open).map(|(id, _)| *id).collect();
        let session = id.is_some_and(|id| id >= SESSION);
        let mut extra = Map::new();
        extra.extend(id.map(|id| ("socket".into(), json!(id))));
        extra.extend(data.map(|d| ("data".into(), d.clone())));
        if kind == "open" {
            extra.insert("transport".into(), json!(if session { "webtransport" } else { "websocket" }));
        }
        if data.is_some_and(|d| d["type"] == "inputs") {
            extra.insert("datagram".into(), json!(true));
        }
        if self.setup.datagrams > 0 {
            extra.insert("webtransport".into(), json!({"port": 1, "hashes": []}));
        }
        let event = actors::event(kind, "room", "r", &sockets, LogInfo { entries: 0, bytes: 0, full: s.log_full }, extra);
        let reply = match self.answer(&s.relay, &event, s.seated + 1) {
            Ok(r) => r,
            Err(why) => return s.breaks(format!("the relay failed: {why}")),
        };
        if let Some(state) = &reply.state {
            s.relay = Rc::new(state.clone());
        }
        s.keep_log(&reply, self.setup.log_cap);
        for m in &reply.send {
            let to = match &m.to {
                To::Sockets(ids) => ids.clone(),
                To::All => sockets.clone(),
                To::Others => sockets.iter().copied().filter(|x| Some(*x) != id).collect(),
            };
            s.send(&to, &m.what);
        }
        match reply.alarm {
            Alarm::Keep => {}
            Alarm::Clear => s.alarm = None,
            Alarm::In(ms) => s.alarm = Some(ms),
        }
        for c in &reply.close {
            if s.conns.get(&c.socket).is_some_and(|c| c.relay_open) {
                s.close_relay_end(c.socket);
                self.tell_relay(s, "close", Some(c.socket), None);
            }
        }
        s.forget_dead_conns();
    }

    /// `random`: the byte the relay's random asks are filled with.
    fn answer(&mut self, state: &Value, event: &Value, random: u8) -> Result<Rc<RoomReply>, String> {
        let key = sum(&(state, event, random));
        if let Some(r) = self.answers.get(&key) {
            return Ok(r.clone());
        }
        let mut fill = |bytes: &mut [u8]| {
            bytes.fill(random);
            Ok(())
        };
        let reply = self.relay.actor("room", state, event, NOW, &self.secrets, &mut fill)?;
        let reply = Rc::new(actors::reply(&sorted(&reply))?);
        self.answers.insert(key, reply.clone());
        Ok(reply)
    }

    /// What follows each move: ticks that run at once, and the rules.
    fn after(&mut self, s: &mut State) {
        for p in 0..2 {
            while !self.setup.slow_ticks && s.clients[p].can_run(&self.setup) {
                let act = s.clients[p].run();
                s.act(p, act);
            }
        }
        let [a, b] = &s.clients;
        if let Some((t, (a, b))) = a.ran.iter().zip(&b.ran).enumerate().find(|(_, (a, b))| a != b) {
            let why = format!("tick {t}: player 0 ran {} and player 1 ran {}", json!(a), json!(b));
            return s.breaks(why);
        }
        for p in 0..2 {
            let c = &s.clients[p];
            if let Phase::Ended(why) = &c.phase
                && !s.may_end
            {
                let why = format!("player {p}'s game ended with nobody too late: {why}");
                return s.breaks(why);
            }
            let heard_all = s.lines[p].and_then(|id| s.conns.get(&id)).is_some_and(|c| c.relay_open && c.up.is_empty() && c.down.is_empty());
            if heard_all && c.phase == Phase::Playing && !c.reconnecting && !c.away.iter().copied().eq(s.held()) {
                let why = format!("player {p} thinks {:?} are away, and the relay holds {:?}", c.away, s.held().collect::<Vec<_>>());
                return s.breaks(why);
            }
        }
    }
}

impl State {
    fn conn(&mut self, id: u64) -> &mut Conn {
        self.conns.get_mut(&id).expect("a move names a connection there is")
    }

    fn breaks(&mut self, why: String) {
        self.broken.get_or_insert(why);
    }

    /// The seats the relay holds for players who are away.
    fn held(&self) -> impl Iterator<Item = usize> {
        self.relay["seats"].as_array().into_iter().flatten().enumerate().filter(|(_, seat)| !seat["away"].is_null()).map(|(p, _)| p)
    }

    /// Do what a player's engine asks for.
    fn act(&mut self, p: usize, acts: impl IntoIterator<Item = Act>) {
        for act in acts {
            match act {
                Act::Dial(hello) => {
                    let id = (1..).find(|id| !self.conns.contains_key(id)).expect("a free id");
                    let up = [Frame::Opened, Frame::Json(Rc::new(hello))].into();
                    self.conns.insert(id, Conn { player: p, up, down: VecDeque::new(), client_open: true, relay_open: true });
                    self.lines[p] = Some(id);
                }
                Act::Send(m) => {
                    if let Some(c) = self.lines[p].and_then(|id| self.conns.get_mut(&id)).filter(|c| c.relay_open) {
                        c.up.push_back(Frame::Json(Rc::new(m)));
                    }
                }
                Act::HangUp => self.leave_line(p),
            }
        }
    }

    fn leave_line(&mut self, p: usize) {
        if let Some(id) = self.lines[p].take() {
            let c = self.conn(id);
            c.client_open = false;
            c.down.clear();
        }
        self.forget_dead_conns();
    }

    fn close_relay_end(&mut self, id: u64) {
        let c = self.conn(id);
        c.relay_open = false;
        c.up.clear();
        if c.client_open {
            c.down.push_back(Frame::Closed);
        }
    }

    fn forget_dead_conns(&mut self) {
        self.conns.retain(|_, c| c.client_open || c.relay_open);
    }

    fn keep_log(&mut self, reply: &RoomReply, cap: usize) {
        if reply.log_reset {
            self.log.clear();
            self.log_full = false;
        }
        for e in &reply.log {
            if !self.log_full && self.log.len() >= cap {
                self.log.clear();
                (self.log_full, self.may_end) = (true, true);
            }
            if !self.log_full {
                self.log.push((e.at, Rc::new(parsed(&e.text))));
            }
        }
    }

    fn send(&mut self, to: &[u64], what: &What) {
        let frames: Vec<Frame> = match what {
            What::Text(t) => {
                let m = parsed(t);
                if m["type"] == "welcome" && m["rejoined"] != true {
                    self.seated += 1;
                }
                vec![Frame::Json(Rc::new(m))]
            }
            What::Replay(from) => self.log.iter().filter(|(at, _)| at.is_none_or(|t| t >= *from)).map(|(_, m)| Frame::Json(m.clone())).collect(),
        };
        for id in to {
            if let Some(c) = self.conns.get_mut(id).filter(|c| c.relay_open && c.client_open) {
                c.down.extend(frames.iter().cloned());
            }
        }
    }

    /// What the step `m` from here is about, for a failure's story.
    pub fn about(&self, m: Move) -> String {
        let (id, frame) = match m {
            Move::Up(id) => (id, self.conns[&id].up.front()),
            Move::Datagram(id, n) => (id, self.conns[&id].up.get(n)),
            Move::Down(id) => (id, self.conns[&id].down.front()),
            Move::PlayerLoses(id) | Move::RelayLoses(id) | Move::RelayNotices(id) => (id, None),
            Move::Kill(_) | Move::Start(_) | Move::Run(_) | Move::Wait => return format!("{m:?}"),
        };
        let text = match frame {
            Some(Frame::Json(m)) => m.to_string(),
            Some(f) => format!("{f:?}"),
            None => String::new(),
        };
        format!("{m:?}, player {}'s: {text}", self.conns[&id].player)
    }
}

fn is_input(f: &Frame) -> bool {
    matches!(f, Frame::Json(m) if m["type"] == "input")
}

fn parsed(text: &str) -> Value {
    gay_formats::load::trusted_json(text).expect("the host sends JSON")
}

/// Maps in key order, so that equal states read the same.
fn sorted(v: &Value) -> Value {
    match v {
        Value::Object(m) => {
            let by_key: BTreeMap<_, _> = m.iter().collect();
            Value::Object(by_key.into_iter().map(|(k, v)| (k.clone(), sorted(v))).collect())
        }
        Value::Array(a) => Value::Array(a.iter().map(sorted).collect()),
        other => other.clone(),
    }
}
