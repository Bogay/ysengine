//! A player's engine: the real netcode, with a copy of what the desktop does around it
//! (`NetPlay` in crates/gay/src/app/netplay.rs, `App::net_step` in crates/gay/src/app/online.rs).
//! It does no IO: it takes what it hears and gives back what it wants done.

use crate::Setup;
use gay_formats::netcode::{Lockstep, Rollback, hello_message, rejoin_message};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const URL: &str = "ws://h/r";
const GAME: &str = "G";

/// What the engine wants from its connection.
pub enum Act {
    /// Open a new one and say this first.
    Dial(Value),
    Send(Value),
    HangUp,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// Not running: before the start, or killed.
    Off,
    /// Said hello, not in the game yet. Holds the `welcome`.
    Joining(Option<Value>),
    Playing,
    /// The game ended, and the player was told why.
    Ended(String),
}

/// The netcode. Rollback also keeps the last inputs each unsettled tick ran on.
#[derive(Clone, Debug)]
enum Sync {
    Lock(Lockstep),
    Roll(Box<Rollback>, BTreeMap<u64, Vec<Value>>),
}

#[derive(Clone, Debug)]
pub struct Client {
    number: usize,
    /// Counts restarts, so that an input made again differs from the first.
    life: u8,
    pub phase: Phase,
    /// The seat's secret: it outlives the engine.
    secret: Option<String>,
    sync: Option<Sync>,
    sent: Vec<(u64, Value)>,
    pub reconnecting: bool,
    catch_up: u64,
    pub away: BTreeSet<usize>,
    /// The inputs of every tick that won't run again.
    pub ran: Vec<Vec<Value>>,
}

impl Client {
    pub fn new(number: usize) -> Client {
        Client {
            number,
            life: 0,
            phase: Phase::Off,
            secret: None,
            sync: None,
            sent: Vec::new(),
            reconnecting: false,
            catch_up: 0,
            away: BTreeSet::new(),
            ran: Vec::new(),
        }
    }

    /// The player runs the game, for the first time or again.
    pub fn start(&mut self, setup: &Setup) -> Act {
        let mut hello = hello_message("r", GAME, 2, setup.delay, URL, "x", None);
        if let Some(s) = &self.secret {
            hello["rejoin"] = json!([s]);
        }
        self.phase = Phase::Joining(None);
        Act::Dial(seats(setup, hello))
    }

    /// The engine dies, and keeps only its seat's secret.
    pub fn kill(&mut self) {
        *self = Client { life: self.life + 1, secret: self.secret.take(), ..Client::new(self.number) };
    }

    /// The connection closed or was lost.
    pub fn disconnected(&mut self, setup: &Setup) -> Option<Act> {
        match &self.phase {
            Phase::Joining(_) => self.phase = Phase::Off,
            Phase::Playing => {
                self.reconnecting = true;
                let from = match self.sync() {
                    Sync::Lock(l) => l.next,
                    Sync::Roll(r, _) => r.confirmed(),
                };
                let hello = rejoin_message(URL, GAME, self.secret.as_deref().expect("a seat has a secret"), from, "x", None);
                return Some(Act::Dial(seats(setup, hello)));
            }
            Phase::Off | Phase::Ended(_) => {}
        }
        None
    }

    fn end(&mut self, why: &str) -> Vec<Act> {
        self.phase = Phase::Ended(why.into());
        vec![Act::HangUp]
    }

    pub fn hear(&mut self, setup: &Setup, m: &Value) -> Vec<Act> {
        let kind = m["type"].as_str().unwrap_or_default();
        match &self.phase {
            _ if kind == "error" => return self.end(m["message"].as_str().unwrap_or_default()),
            Phase::Joining(_) => return self.join(setup, kind, m),
            Phase::Playing => {}
            Phase::Off | Phase::Ended(_) => return vec![],
        }
        let who = m["player"].as_u64().unwrap_or(0) as usize;
        match kind {
            "input" => match self.sync_mut() {
                Sync::Lock(l) => l.receive(who, tick(m), m["input"].clone()),
                Sync::Roll(r, _) => r.receive(who, tick(m), m["input"].clone()),
            },
            "away" => drop(self.away.insert(who)),
            "back" => drop(self.away.remove(&who)),
            "welcome" if m["rejoined"] == true => {
                self.reconnecting = false;
                self.away.clear();
                let resume = m["resume"].as_u64().unwrap_or(0);
                return self.sent.iter().filter(|(t, _)| *t >= resume).map(|(t, i)| input(*t, i)).collect();
            }
            "welcome" if self.reconnecting => return self.end("the relay lost the room"),
            "leave" => return self.end("the other player left"),
            "joined" | "left" => {
                self.away.remove(&who);
                match self.sync_mut() {
                    Sync::Lock(l) => l.change(m),
                    Sync::Roll(r, _) => r.change(m),
                }
                .expect("seats change on a tick that hasn't run");
            }
            _ => {}
        }
        self.settle();
        vec![]
    }

    /// `net::join`, then `NetPlay::new`.
    fn join(&mut self, setup: &Setup, kind: &str, m: &Value) -> Vec<Act> {
        let Phase::Joining(welcome) = &mut self.phase else { return vec![] };
        match kind {
            // The old game is over, and this is a new one of the same name.
            "welcome" if self.secret.is_some() && m["rejoined"] != true && !setup.open_seats => return self.end("seated in a new game"),
            "welcome" => *welcome = Some(m.clone()),
            "start" => {
                let w = welcome.take().expect("welcome comes before start");
                let me = w["player"].as_u64().expect("a seat") as usize;
                let resume = w["resume"].as_u64().filter(|_| w["rejoined"] == true || w["joined"] == true);
                let (players, delay) = (m["players"].as_u64().expect("players") as usize, m["delay"].as_u64().expect("delay"));
                let (neutral, from) = (json!("-"), resume.filter(|_| !setup.forgets_resume));
                let mut sync = match setup.rollback {
                    None => Sync::Lock(Lockstep::new(me, players, delay, &neutral)),
                    Some(window) => Sync::Roll(Box::new(Rollback::new(me, players, delay, window, &neutral)), BTreeMap::new()),
                };
                match &mut sync {
                    Sync::Lock(l) => l.seat(m, from),
                    Sync::Roll(r, _) => r.seat(m, from),
                }
                self.sync = Some(sync);
                self.catch_up = resume.unwrap_or(0);
                self.secret = w["rejoin"].as_str().map(str::to_string);
                self.phase = Phase::Playing;
            }
            _ => {}
        }
        vec![]
    }

    pub fn can_run(&self, setup: &Setup) -> bool {
        self.phase == Phase::Playing
            && match self.sync() {
                Sync::Lock(l) => l.next < setup.ticks && l.ready(),
                // Nothing runs on a guess while the log replays.
                Sync::Roll(r, _) if r.next + r.delay < self.catch_up => r.next < setup.ticks && r.next < r.confirmed(),
                Sync::Roll(r, _) => r.next < setup.ticks && r.can_advance(),
            }
    }

    /// Run a tick, and make an input for the one `delay` ahead.
    pub fn run(&mut self) -> Option<Act> {
        let mine = json!(format!("player {}, life {}", self.number, self.life));
        let at = match self.sync_mut() {
            Sync::Lock(l) => l.local(mine.clone()),
            Sync::Roll(r, _) => r.local(mine.clone()),
        };
        match self.sync.as_mut().expect("playing") {
            Sync::Lock(l) => self.ran.push(l.take()),
            Sync::Roll(r, last) => drop(last.insert(r.next, r.run(r.next).inputs)),
        }
        self.settle();
        let act = at.map(|t| input(t, &mine)).filter(|_| !self.reconnecting);
        self.sent.extend(at.map(|t| (t, mine)));
        act
    }

    /// Roll back to what came late, and keep the ticks that won't run again.
    fn settle(&mut self) {
        let Some(Sync::Roll(r, last)) = &mut self.sync else { return };
        if let Some(from) = r.rollback_to() {
            for t in from..r.next {
                last.insert(t, r.run(t).inputs);
            }
        }
        while (self.ran.len() as u64) < r.settled() {
            self.ran.push(last.remove(&(self.ran.len() as u64)).expect("a settled tick ran"));
        }
    }

    /// Ran every tick there is to run.
    pub fn finished(&self, setup: &Setup) -> bool {
        self.phase == Phase::Playing && self.ran.len() as u64 >= setup.ticks
    }

    fn sync(&self) -> &Sync {
        self.sync.as_ref().expect("playing")
    }

    fn sync_mut(&mut self) -> &mut Sync {
        self.sync.as_mut().expect("playing")
    }
}

fn tick(m: &Value) -> u64 {
    m["tick"].as_u64().expect("a tick")
}

fn input(tick: u64, input: &Value) -> Act {
    Act::Send(json!({"type": "input", "tick": tick, "input": input}))
}

fn seats(setup: &Setup, mut hello: Value) -> Value {
    if setup.open_seats {
        hello["seats"] = json!("open");
        // The first player starts alone, so that the log has the other's `joined`.
        hello["players"] = json!(1);
        hello["max"] = json!(3);
    }
    hello
}
