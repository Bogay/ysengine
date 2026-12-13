//! The `notify` effect: the system's notifications ("toasts"), now or after
//! some seconds, for a game that wants to tell the player something while
//! they look at another window ("your crops are ready", "your turn").
//!
//! ```yaml
//! - {notify: show, id: crops, title: Farm, body: "Your crops are ready"}
//! - {notify: show, id: crops, title: Farm, body: "...", in: 3600} # an hour from now
//! - {notify: cancel, id: crops}  # a waiting one, and the one shown; no id: all of them
//! - {notify: ask}                # a later input.notify = {allowed: true, schedule: running}
//! ```
//!
//! - `id` names a notification: showing or scheduling the same id again
//!   replaces it. It defaults to `notify`.
//! - `in` (seconds, at most [`MAX_IN`]) waits before showing it.
//! - `ask` answers in a later input's `notify`: `allowed` (the system shows
//!   them) and `schedule`, how `in` works here: `system` (the system shows it
//!   even after the game closes), `running` (only while the game runs; one
//!   still waiting when it closes is dropped) or `none`.
//!
//! Determinism: games never read the clock, and only the `ask` answer comes
//! back, as input, so `--record` writes it and `replay` and `test` play it
//! back. Only an interactive `run` (or a desktop bundle) shows anything
//! ([`Mode`]); `shot`, replays and tests print `[notify] ...` instead, and
//! online games drop the effect, since every machine runs every player's
//! update.
//!
//! On the desktop one thread shows them and keeps the waiting ones, started
//! the first time the game notifies. Linux talks to the freedesktop
//! notification service over D-Bus ([`linux`]); other systems answer
//! `allowed: false` until they have a backend of their own.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

#[cfg(all(feature = "notify", any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
mod linux;

/// The longest `in`: a year and a day, in seconds.
pub const MAX_IN: f64 = 366.0 * 24.0 * 3600.0;
/// At most this many notifications wait at once; more are refused.
pub const MAX_WAITING: usize = 64;
/// The longest title and body, in characters.
pub const MAX_TITLE: usize = 200;
pub const MAX_BODY: usize = 2000;
/// The longest id, in characters.
pub const MAX_ID: usize = 200;
/// An `ask` with no answer after this long is answered `allowed: false`.
const ASK_TIMEOUT: Duration = Duration::from_secs(30);

/// Is `e` a `notify` effect?
pub fn is_effect(e: &Value) -> bool {
    e.get("notify").is_some_and(Value::is_string)
}

/// A notification to show.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub id: String,
    pub title: String,
    pub body: String,
    /// The game's title, which the system shows as the sender.
    pub app: String,
}

/// A checked `notify` effect.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// Show it after `in_secs` (0: now).
    Show { note: Note, in_secs: f64 },
    /// Cancel one by id, or all of them.
    Cancel { id: Option<String> },
    /// Ask what this system allows.
    Ask,
}

fn text(e: &Value, key: &str, max: usize) -> Result<String, String> {
    match e.get(key) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) if s.chars().count() <= max => Ok(s.clone()),
        Some(Value::String(_)) => Err(format!("notify: {key} is longer than {max} characters")),
        Some(v) => Err(format!("notify: {key} wants text, not {v}")),
    }
}

fn id_of(e: &Value) -> Result<Option<String>, String> {
    match e.get("id") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if !s.is_empty() && s.chars().count() <= MAX_ID => Ok(Some(s.clone())),
        Some(v) => Err(format!("notify: id wants text of 1 to {MAX_ID} characters, not {v}")),
    }
}

/// Check a `notify` effect from a game titled `app`.
pub fn check(e: &Value, app: &str) -> Result<Op, String> {
    let op = e.get("notify").and_then(Value::as_str).unwrap_or("");
    match op {
        "show" => {
            let title = text(e, "title", MAX_TITLE)?;
            let body = text(e, "body", MAX_BODY)?;
            if title.is_empty() && body.is_empty() {
                return Err("notify: show wants a title or a body".into());
            }
            let in_secs = match e.get("in") {
                None | Some(Value::Null) => 0.0,
                Some(v) => match v.as_f64() {
                    Some(s) if s.is_finite() && (0.0..=MAX_IN).contains(&s) => s,
                    _ => return Err(format!("notify: in wants seconds from 0 to {MAX_IN} (a year and a day), not {v}")),
                },
            };
            let id = id_of(e)?.unwrap_or_else(|| "notify".into());
            Ok(Op::Show { note: Note { id, title, body, app: app.to_string() }, in_secs })
        }
        "cancel" => Ok(Op::Cancel { id: id_of(e)? }),
        "ask" => Ok(Op::Ask),
        _ => Err(format!("notify: {op:?} is not show, cancel or ask")),
    }
}

/// How a game's notifications behave in this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// An interactive run: show them.
    Live,
    /// `shot`: print them, and answer `ask` at once with `{allowed: false,
    /// schedule: none, off: true}`.
    Off,
    /// A replay, a test or a hosted game: print them and leave `ask` to the
    /// recorded input.
    Quiet,
}

/// What this system can do: `ask`'s answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Status {
    pub allowed: bool,
    /// `"system"`, `"running"` or `"none"`.
    pub schedule: &'static str,
}

impl Status {
    pub const NONE: Status = Status { allowed: false, schedule: "none" };

    fn answer(self) -> Value {
        json!({"allowed": self.allowed, "schedule": self.schedule})
    }
}

/// A system's notifications. Its methods run on the notify thread.
pub trait Backend: Send {
    /// What it allows. May ask the player (the first time, on some systems).
    fn status(&mut self) -> Status;
    /// Show `note` now, replacing one shown with its id.
    fn show(&mut self, note: &Note) -> Result<(), String>;
    /// Take back the one shown with this id (or all, for None), where the
    /// system lets a program do that.
    fn close(&mut self, id: Option<&str>);
}

/// The backend for this system, if it has one.
fn backend() -> Option<Box<dyn Backend>> {
    #[cfg(all(feature = "notify", any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
    return Some(Box::new(linux::DBus::default()));
    #[allow(unreachable_code)]
    None
}

enum Cmd {
    Show(Note, f64),
    Cancel(Option<String>),
    /// Ask, for the answer numbered this ([`Notify::asking`]).
    Ask(u64),
}

/// The notify thread: shows notifications and keeps the waiting ones until
/// their time (by the wall clock's seconds, checked at least every
/// [`WAKE_EVERY`] so a sleeping computer catches up when it wakes).
fn worker(mut b: Box<dyn Backend>, rx: Receiver<Cmd>, answers: Sender<(u64, Value)>) {
    const WAKE_EVERY: Duration = Duration::from_secs(30);
    let mut waiting: HashMap<String, (Note, std::time::SystemTime)> = HashMap::new();
    loop {
        let now = std::time::SystemTime::now();
        let due: Vec<String> = waiting.iter().filter(|(_, (_, at))| *at <= now).map(|(id, _)| id.clone()).collect();
        for id in due {
            if let Some((n, _)) = waiting.remove(&id)
                && let Err(e) = b.show(&n)
            {
                eprintln!("[notify] {e}");
            }
        }
        let next = waiting.values().map(|(_, at)| at.duration_since(now).unwrap_or_default()).min();
        let wait = next.map_or(WAKE_EVERY, |d| d.min(WAKE_EVERY));
        match rx.recv_timeout(wait) {
            Ok(Cmd::Show(n, secs)) if secs <= 0.0 => {
                waiting.remove(&n.id);
                if let Err(e) = b.show(&n) {
                    eprintln!("[notify] {e}");
                }
            }
            Ok(Cmd::Show(n, secs)) => {
                if waiting.len() >= MAX_WAITING && !waiting.contains_key(&n.id) {
                    eprintln!("[notify] {} already wait: {} refused", MAX_WAITING, n.id);
                } else {
                    let at = std::time::SystemTime::now() + Duration::from_secs_f64(secs);
                    waiting.insert(n.id.clone(), (n, at));
                }
            }
            Ok(Cmd::Cancel(id)) => {
                match &id {
                    Some(id) => {
                        waiting.remove(id);
                    }
                    None => waiting.clear(),
                }
                b.close(id.as_deref());
            }
            Ok(Cmd::Ask(n)) => {
                let _ = answers.send((n, b.status().answer()));
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// A game's notifications: takes its `notify` effects and answers `ask` in
/// input.notify.
pub struct Notify {
    pub mode: Mode,
    /// The notify thread, started on first use; None once it failed or
    /// there is no backend.
    to: Option<Sender<Cmd>>,
    from: Option<Receiver<(u64, Value)>>,
    started: bool,
    /// `ask`s sent to the thread and not answered yet.
    asked: usize,
    /// The answer for the next input.
    ready: Option<Value>,
    /// When the last ask went out, to give up on a backend that hangs.
    asked_at: Option<Instant>,
    /// The number the thread's answers must carry: a restart or a timeout
    /// moves it on, so an answer to an ask from before then is dropped.
    asking: u64,
    /// Effects from before the run turned live (init runs before the engine
    /// sets the mode): carried out once it is, dropped at the next update if
    /// it never does ([`Notify::settle`]).
    pending: Vec<Op>,
    /// Makes the thread's backend: [`backend`], or a fake in tests.
    make: fn() -> Option<Box<dyn Backend>>,
}

impl Notify {
    pub fn new(mode: Mode) -> Notify {
        Notify { mode, to: None, from: None, started: false, asked: 0, ready: None, asked_at: None, asking: 0, pending: Vec::new(), make: backend }
    }

    /// A restart (or time travel): forget the answer not delivered yet and
    /// the asks still out, so the restarted game gets no answer to an ask it
    /// never made. Waiting notifications stay (the restarted game sends the
    /// same ids again to replace them, or cancels them all).
    pub fn reset(&mut self) {
        self.ready = None;
        self.pending.clear();
        self.forget_asks();
    }

    fn forget_asks(&mut self) {
        self.asked = 0;
        self.asked_at = None;
        self.asking += 1;
    }

    /// Before an update: when not live, forget init's effects (a replay, a
    /// test or a hosted game never carries them out).
    pub fn settle(&mut self) {
        if self.mode != Mode::Live {
            self.pending.clear();
        }
    }

    /// A `shot` on a recording: its inputs bring the answers, so `ask` isn't
    /// answered `off` (init's already was: that answer goes too). An answer
    /// at a tick where the run got none would play the recording differently.
    pub fn replaying(&mut self) {
        self.mode = Mode::Quiet;
        self.reset();
    }

    fn thread(&mut self) -> Option<&Sender<Cmd>> {
        if !self.started {
            self.started = true;
            if let Some(b) = (self.make)() {
                let (to, rx) = channel();
                let (tx, from) = channel();
                if std::thread::Builder::new().name("notify".into()).spawn(move || worker(b, rx, tx)).is_ok() {
                    self.to = Some(to);
                    self.from = Some(from);
                }
            }
        }
        self.to.as_ref()
    }

    /// Take the `notify` effects among fx; returns the rest.
    pub fn take(&mut self, fx: Vec<Value>, app: &str) -> Vec<Value> {
        let (asks, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(is_effect);
        for e in asks {
            match check(&e, app) {
                Err(m) => eprintln!("{m}"),
                Ok(a) => self.carry_out(a),
            }
        }
        rest
    }

    fn carry_out(&mut self, a: Op) {
        if self.mode == Mode::Quiet {
            self.pending.push(a.clone());
        }
        if self.mode != Mode::Live {
            match &a {
                Op::Show { note, in_secs } if *in_secs > 0.0 => println!("[notify] {} in {in_secs}s: {} | {}", note.id, note.title, note.body),
                Op::Show { note, .. } => println!("[notify] {}: {} | {}", note.id, note.title, note.body),
                Op::Cancel { id } => println!("[notify] cancel {}", id.as_deref().unwrap_or("all")),
                Op::Ask if self.mode == Mode::Off => {
                    let mut v = Status::NONE.answer();
                    v["off"] = true.into();
                    self.ready = Some(v);
                }
                Op::Ask => {}
            }
            return;
        }
        let asking = self.asking;
        let Some(to) = self.thread() else {
            match a {
                Op::Ask => self.ready = Some(Status::NONE.answer()),
                Op::Show { note, .. } => eprintln!("[notify] notifications aren't supported here yet: {} not shown", note.id),
                Op::Cancel { .. } => {}
            }
            return;
        };
        let cmd = match a {
            Op::Show { note, in_secs } => Cmd::Show(note, in_secs),
            Op::Cancel { id } => Cmd::Cancel(id),
            Op::Ask => Cmd::Ask(asking),
        };
        let is_ask = matches!(cmd, Cmd::Ask(_));
        if to.send(cmd).is_err() {
            eprintln!("[notify] the notify thread stopped");
            self.to = None;
            if is_ask {
                self.ready = Some(Status::NONE.answer());
            }
        } else if is_ask {
            self.asked += 1;
            self.asked_at = Some(Instant::now());
        }
    }

    /// Is an answer waiting for the next input? (Also carries out init's
    /// effects once the run has turned live.)
    pub fn waiting(&mut self) -> bool {
        if self.mode == Mode::Live && !self.pending.is_empty() {
            for a in std::mem::take(&mut self.pending) {
                self.carry_out(a);
            }
        }
        if let Some(rx) = &self.from {
            while let Ok((n, v)) = rx.try_recv() {
                if n == self.asking {
                    self.asked = self.asked.saturating_sub(1);
                    self.ready = Some(v);
                }
            }
        }
        // A backend that hangs is given up on; its late answer is dropped.
        if self.asked > 0 && self.asked_at.is_some_and(|t| t.elapsed() > ASK_TIMEOUT) {
            eprintln!("[notify] no answer from the system's notifications");
            self.forget_asks();
            self.ready = Some(Status::NONE.answer());
        }
        self.ready.is_some()
    }

    /// Put `ask`'s answer into input.notify (a replayed input keeps its
    /// recorded one).
    pub fn answer(&mut self, input: &mut Value) {
        if !self.waiting() || !input.is_object() {
            return;
        }
        let v = self.ready.take();
        if input.get("notify").is_none()
            && let Some(v) = v
        {
            input["notify"] = v;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_effects() {
        let c = |v: Value| check(&v, "Farm");
        assert_eq!(
            c(json!({"notify": "show", "id": "crops", "title": "Farm", "body": "Ready", "in": 60})),
            Ok(Op::Show { note: Note { id: "crops".into(), title: "Farm".into(), body: "Ready".into(), app: "Farm".into() }, in_secs: 60.0 })
        );
        assert!(matches!(c(json!({"notify": "show", "body": "x"})), Ok(Op::Show { note, in_secs }) if note.id == "notify" && in_secs == 0.0));
        assert_eq!(c(json!({"notify": "cancel"})), Ok(Op::Cancel { id: None }));
        assert_eq!(c(json!({"notify": "cancel", "id": "a"})), Ok(Op::Cancel { id: Some("a".into()) }));
        assert_eq!(c(json!({"notify": "ask"})), Ok(Op::Ask));
        for bad in [
            json!({"notify": "show"}),
            json!({"notify": "show", "title": "x", "in": -1}),
            json!({"notify": "show", "title": "x", "in": "soon"}),
            json!({"notify": "show", "title": "x", "in": MAX_IN + 1.0}),
            json!({"notify": "show", "title": 3}),
            json!({"notify": "show", "title": "x".repeat(MAX_TITLE + 1)}),
            json!({"notify": "show", "title": "x", "id": 4}),
            json!({"notify": "show", "title": "x", "id": "i".repeat(MAX_ID + 1)}),
            json!({"notify": "toast"}),
        ] {
            assert!(c(bad.clone()).is_err(), "{bad}");
        }
        assert!(is_effect(&json!({"notify": "ask"})));
        assert!(!is_effect(&json!({"notify": true})));
    }

    #[test]
    fn shot_answers_ask_at_once_and_quiet_leaves_it_to_the_input() {
        let mut n = Notify::new(Mode::Off);
        let rest = n.take(vec![json!({"notify": "ask"}), json!({"log": "x"})], "G");
        assert_eq!(rest, vec![json!({"log": "x"})]);
        let mut input = json!({});
        n.answer(&mut input);
        assert_eq!(input["notify"], json!({"allowed": false, "schedule": "none", "off": true}));

        let mut q = Notify::new(Mode::Quiet);
        q.take(vec![json!({"notify": "ask"})], "G");
        assert!(!q.waiting());
    }

    #[test]
    fn a_recorded_answer_wins() {
        let mut n = Notify::new(Mode::Off);
        n.take(vec![json!({"notify": "ask"})], "G");
        let mut input = json!({"notify": {"allowed": true, "schedule": "system"}});
        n.answer(&mut input);
        assert_eq!(input["notify"]["schedule"], "system");
        assert!(!n.waiting());
    }

    /// A backend that remembers what it showed.
    struct Fake(Sender<String>);
    impl Backend for Fake {
        fn status(&mut self) -> Status {
            Status { allowed: true, schedule: "running" }
        }
        fn show(&mut self, n: &Note) -> Result<(), String> {
            let _ = self.0.send(format!("show {}", n.id));
            Ok(())
        }
        fn close(&mut self, id: Option<&str>) {
            let _ = self.0.send(format!("close {}", id.unwrap_or("all")));
        }
    }

    #[test]
    fn the_thread_shows_waits_and_cancels() {
        let (seen_tx, seen) = channel();
        let (to, rx) = channel();
        let (tx, from) = channel();
        std::thread::spawn(move || worker(Box::new(Fake(seen_tx)), rx, tx));
        let note = |id: &str| Note { id: id.into(), title: "t".into(), body: String::new(), app: "G".into() };
        let wait = Duration::from_secs(5);
        to.send(Cmd::Show(note("now"), 0.0)).unwrap();
        assert_eq!(seen.recv_timeout(wait).unwrap(), "show now");
        to.send(Cmd::Show(note("later"), 0.05)).unwrap();
        to.send(Cmd::Show(note("never"), 0.2)).unwrap();
        to.send(Cmd::Cancel(Some("never".into()))).unwrap();
        assert_eq!(seen.recv_timeout(wait).unwrap(), "close never");
        assert_eq!(seen.recv_timeout(wait).unwrap(), "show later");
        assert!(seen.recv_timeout(Duration::from_millis(400)).is_err(), "a cancelled one was shown");
        to.send(Cmd::Ask(7)).unwrap();
        assert_eq!(from.recv_timeout(wait).unwrap(), (7, json!({"allowed": true, "schedule": "running"})));
    }

    /// A Notify whose thread runs [`Fake`] (what it shows goes nowhere).
    fn live() -> Notify {
        let mut n = Notify::new(Mode::Quiet);
        n.make = || Some(Box::new(Fake(channel().0)));
        n
    }

    /// Answers the next input gets, waiting up to a few seconds for one.
    fn next_answer(n: &mut Notify) -> Option<Value> {
        let until = Instant::now() + Duration::from_secs(5);
        while !n.waiting() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        let mut input = json!({});
        n.answer(&mut input);
        input.get("notify").cloned()
    }

    #[test]
    fn init_asks_before_the_run_turns_live_are_answered_once_it_does() {
        let mut n = live();
        n.take(vec![json!({"notify": "ask"})], "G"); // init, still quiet
        n.mode = Mode::Live;
        assert_eq!(next_answer(&mut n), Some(json!({"allowed": true, "schedule": "running"})));
        assert!(!n.waiting(), "answered once");

        // A replay never turns live: the first update drops init's ask.
        let mut q = live();
        q.take(vec![json!({"notify": "ask"})], "G");
        q.settle();
        q.mode = Mode::Live;
        assert!(!q.waiting());
    }

    #[test]
    fn a_restart_drops_the_answer_to_an_ask_from_before_it() {
        let mut n = live();
        n.mode = Mode::Live;
        n.take(vec![json!({"notify": "ask"})], "G");
        n.reset();
        std::thread::sleep(Duration::from_millis(200));
        assert!(!n.waiting(), "the restarted game never asked");
        n.take(vec![json!({"notify": "ask"})], "G");
        assert!(next_answer(&mut n).is_some());
    }

    #[test]
    fn a_shot_on_a_recording_leaves_ask_to_the_recording() {
        let mut n = Notify::new(Mode::Off);
        n.take(vec![json!({"notify": "ask"})], "G"); // init's ask, answered off
        n.replaying();
        assert!(!n.waiting());
        n.take(vec![json!({"notify": "ask"})], "G");
        assert!(!n.waiting());
    }
}
