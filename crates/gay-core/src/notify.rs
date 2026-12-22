//! The `notify` effect: the system's notifications ("toasts"), now or after
//! some seconds, for a game that wants to tell the player something while
//! they look at another window ("your crops are ready", "your turn").
//!
//! ```yaml
//! - {notify: show, id: crops, title: Farm, body: "Your crops are ready"}
//! - {notify: show, id: crops, title: Farm, body: "...", in: 3600} # an hour from now
//! - {notify: cancel, id: crops}  # a waiting one, and the one shown; no id: all of them
//! - {notify: ask}                # a later input.notify = {allowed: true, schedule: running}
//! - {notify: login, on: true}     # Linux: ones waiting at a restart show from the next login
//! ```
//!
//! - `id` names a notification: showing or scheduling the same id again
//!   replaces it. It defaults to `notify`.
//! - `in` (seconds, at most [`MAX_IN`]) waits before showing it.
//! - `ask` answers in a later input's `notify`: `allowed` (the system shows
//!   them) and `schedule`, how `in` works here: `system` (the system shows it
//!   even after the game closes), `running` (only while the game runs; one
//!   still waiting when it closes is dropped) or `none`.
//! - `login` (`on`: true or false, off at first in each run) lets ones that
//!   still wait when the computer restarts show from the player's next login,
//!   where only an entry the engine adds can do that (Linux and the BSDs);
//!   elsewhere it changes nothing.
//!
//! Determinism: games never read the clock, and only the `ask` answer comes
//! back, as input, so `--record` writes it and `replay` and `test` play it
//! back. Only an interactive `run` (or a desktop bundle) shows anything
//! ([`Mode`]); `shot`, replays and tests print `[notify] ...` instead, and
//! online games drop the effect, since every machine runs every player's
//! update.
//!
//! This file is the core's half: the checks and the queue of one game. The
//! platform shows them ([`crate::platform::Platform::notifier`]): on the
//! desktop, crates/gay-desktop/src/notify_os/ (D-Bus on Linux, toasts on Windows, the
//! notification center on macOS); a platform with none answers
//! `allowed: false`.

use serde_json::{Value, json};
use std::time::{Duration, Instant};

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

/// The longest `app-id`: a Windows AppUserModelID is at most 129 characters.
pub const MAX_APP_ID: usize = 128;

/// The game's `app-id`; without one, the one its `id` gives
/// (`bogay.dev/farm`: `dev.bogay.farm`, see [`from_id`]); without either,
/// one made from its title (`gay-engine.game.farm` for "Farm"). A good one
/// is a reverse-DNS name: letters, digits, `-` and dots between them, like
/// `dev.example.farm`; a bad one is warned about and replaced by the made one.
pub fn app_id(given: Option<&Value>, id: Option<&str>, title: &str, warn: &mut dyn FnMut(String)) -> String {
    let made = || {
        if let Some(a) = id.and_then(from_id) {
            return a;
        }
        let mut slug = String::new();
        for c in title.chars() {
            if c.is_ascii_alphanumeric() {
                slug.push(c.to_ascii_lowercase());
            } else if !slug.is_empty() && !slug.ends_with('-') {
                slug.push('-');
            }
        }
        let slug = slug.trim_end_matches('-');
        // A title with no ASCII letters or digits (農場) gets a hash of it,
        // so two such games don't share one name.
        let slug: String = if slug.is_empty() { format!("g{:08x}", fnv(title) as u32) } else { slug.chars().take(MAX_APP_ID - 16).collect() };
        format!("gay-engine.game.{slug}")
    };
    match given {
        None | Some(Value::Null) => made(),
        Some(Value::String(s)) if valid_app_id(s) => s.clone(),
        Some(v) => {
            warn(format!("app-id wants a reverse-DNS name like dev.example.farm (letters, digits, - and dots, at most {MAX_APP_ID}), not {v}: using {}", made()));
            made()
        }
    }
}

/// FNV-1a: a short hash that is the same in every run.
pub fn fnv(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// The `app-id` a game's `id` (`<domain>/<name>`) gives: the domain's
/// labels backwards, then the name, with `_` and `.` in it as `-`:
/// `bogay.github.io/my_farm` is `io.github.bogay.my-farm`. None for an id
/// that isn't one, or a result too long.
pub fn from_id(id: &str) -> Option<String> {
    let (domain, name) = crate::plugin_manifest::parse_id(id).ok()?;
    let mut parts: Vec<String> = domain.split('.').rev().map(str::to_string).collect();
    parts.push(name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect());
    let a = parts.join(".");
    valid_app_id(&a).then_some(a)
}

pub fn valid_app_id(s: &str) -> bool {
    s.len() <= MAX_APP_ID
        && s.contains('.')
        && s.split('.').all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

/// Is `e` a `notify` effect?
pub fn is_effect(e: &Value) -> bool {
    e.get("notify").is_some_and(Value::is_string)
}

/// The game a notification comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    /// Its title, which the system shows as the sender.
    pub name: String,
    /// Its `app-id` (see [`app_id`]).
    pub id: String,
}

/// A notification to show.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub id: String,
    pub title: String,
    pub body: String,
    pub app: App,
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
    /// Let waiting ones show from the next login, or stop that.
    Login { on: bool },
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

/// Check a `notify` effect from a game titled `app`, named `app_id`.
pub fn check(e: &Value, app: &str, app_id: &str) -> Result<Op, String> {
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
            Ok(Op::Show { note: Note { id, title, body, app: App { name: app.to_string(), id: app_id.to_string() } }, in_secs })
        }
        "cancel" => Ok(Op::Cancel { id: id_of(e)? }),
        "ask" => Ok(Op::Ask),
        "login" => match e.get("on") {
            Some(Value::Bool(on)) => Ok(Op::Login { on: *on }),
            v => Err(format!("notify: login wants on: true or false, not {}", v.unwrap_or(&Value::Null))),
        },
        _ => Err(format!("notify: {op:?} is not show, cancel, ask or login")),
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

    pub fn answer(self) -> Value {
        json!({"allowed": self.allowed, "schedule": self.schedule})
    }
}

/// What the core asks of the platform's notifications.
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    Show(Note, f64),
    Cancel(Option<String>, App),
    /// Ask, for the answer numbered this ([`Notify::asking`]).
    Ask(App, u64),
    Login(bool, App),
}

/// Why a [`Notifier`] took no command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gone {
    /// This system has no notifications the engine can show.
    None,
    /// The platform's notifications stopped.
    Stopped,
}

/// The platform's notifications, as one game sees them (given out by
/// [`crate::platform::Platform::notifier`]): commands go in, `ask`'s
/// answers come back, numbered as the [`Cmd::Ask`] was. The desktop's runs
/// a thread, started on the first command.
pub trait Notifier: Send {
    fn send(&mut self, cmd: Cmd) -> Result<(), Gone>;
    /// The answers that came since the last call.
    fn answers(&mut self) -> Vec<(u64, Value)>;
}

/// A game's notifications: takes its `notify` effects and answers `ask` in
/// input.notify.
pub struct Notify {
    pub mode: Mode,
    /// The platform's notifications; None once they stopped, or where
    /// the platform has none.
    to: Option<Box<dyn Notifier>>,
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
    pending: Vec<(Op, App)>,
}

impl Notify {
    /// Notifications that go to `to`, the platform's (None: it has none).
    pub fn new(mode: Mode, to: Option<Box<dyn Notifier>>) -> Notify {
        Notify { mode, to, asked: 0, ready: None, asked_at: None, asking: 0, pending: Vec::new() }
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

    /// Take the `notify` effects among fx; returns the rest.
    pub fn take(&mut self, fx: Vec<Value>, app: &str, app_id: &str) -> Vec<Value> {
        let (asks, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(is_effect);
        for e in asks {
            match check(&e, app, app_id) {
                Err(m) => crate::note!("{m}"),
                Ok(a) => self.carry_out(a, App { name: app.to_string(), id: app_id.to_string() }),
            }
        }
        rest
    }

    fn carry_out(&mut self, a: Op, app: App) {
        if self.mode == Mode::Quiet {
            self.pending.push((a.clone(), app.clone()));
        }
        if self.mode != Mode::Live {
            match &a {
                Op::Show { note, in_secs } if *in_secs > 0.0 => println!("[notify] {} in {in_secs}s: {} | {}", note.id, note.title, note.body),
                Op::Show { note, .. } => println!("[notify] {}: {} | {}", note.id, note.title, note.body),
                Op::Cancel { id } => println!("[notify] cancel {}", id.as_deref().unwrap_or("all")),
                Op::Login { on } => println!("[notify] login {}", if *on { "on" } else { "off" }),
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
        let shown = match &a {
            Op::Show { note, .. } => Some(note.id.clone()),
            _ => None,
        };
        let cmd = match a {
            Op::Show { note, in_secs } => Cmd::Show(note, in_secs),
            Op::Cancel { id } => Cmd::Cancel(id, app),
            Op::Ask => Cmd::Ask(app, asking),
            Op::Login { on } => Cmd::Login(on, app),
        };
        let is_ask = matches!(cmd, Cmd::Ask(..));
        let sent = match &mut self.to {
            Some(to) => to.send(cmd),
            None => Err(Gone::None),
        };
        if let Err(gone) = sent {
            match (gone, shown) {
                (Gone::Stopped, _) => crate::note!("[notify] the notify thread stopped"),
                (Gone::None, Some(id)) => crate::note!("[notify] notifications aren't supported here yet: {id} not shown"),
                (Gone::None, None) => {}
            }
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
            for (a, app) in std::mem::take(&mut self.pending) {
                self.carry_out(a, app);
            }
        }
        if let Some(to) = &mut self.to {
            for (n, v) in to.answers() {
                if n == self.asking {
                    self.asked = self.asked.saturating_sub(1);
                    self.ready = Some(v);
                }
            }
        }
        // A backend that hangs is given up on; its late answer is dropped.
        if self.asked > 0 && self.asked_at.is_some_and(|t| t.elapsed() > ASK_TIMEOUT) {
            crate::note!("[notify] no answer from the system's notifications");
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
        let c = |v: Value| check(&v, "Farm", "dev.example.farm");
        assert_eq!(
            c(json!({"notify": "show", "id": "crops", "title": "Farm", "body": "Ready", "in": 60})),
            Ok(Op::Show { note: Note { id: "crops".into(), title: "Farm".into(), body: "Ready".into(), app: App { name: "Farm".into(), id: "dev.example.farm".into() } }, in_secs: 60.0 })
        );
        assert!(matches!(c(json!({"notify": "show", "body": "x"})), Ok(Op::Show { note, in_secs }) if note.id == "notify" && in_secs == 0.0));
        assert_eq!(c(json!({"notify": "cancel"})), Ok(Op::Cancel { id: None }));
        assert_eq!(c(json!({"notify": "cancel", "id": "a"})), Ok(Op::Cancel { id: Some("a".into()) }));
        assert_eq!(c(json!({"notify": "ask"})), Ok(Op::Ask));
        assert_eq!(c(json!({"notify": "login", "on": true})), Ok(Op::Login { on: true }));
        assert_eq!(c(json!({"notify": "login", "on": false})), Ok(Op::Login { on: false }));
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
            json!({"notify": "login"}),
            json!({"notify": "login", "on": "yes"}),
        ] {
            assert!(c(bad.clone()).is_err(), "{bad}");
        }
        assert!(is_effect(&json!({"notify": "ask"})));
        assert!(!is_effect(&json!({"notify": true})));
    }

    #[test]
    fn app_ids() {
        let mut warned = Vec::new();
        let mut id = |v: Value, title: &str| app_id(Some(&v), None, title, &mut |w| warned.push(w));
        assert_eq!(id(Value::Null, "Farm Days!"), "gay-engine.game.farm-days");
        let farm = id(Value::Null, "農場");
        assert!(farm.starts_with("gay-engine.game.g") && farm.len() == "gay-engine.game.g".len() + 8 && valid_app_id(&farm), "{farm}");
        assert_ne!(farm, id(Value::Null, "牧場"));
        assert_eq!(id(json!("dev.example.farm"), "Farm"), "dev.example.farm");
        for bad in [json!("farm"), json!("dev..farm"), json!("dev.farm."), json!("dev.fa rm"), json!(3), json!(format!("a.{}", "b".repeat(MAX_APP_ID)))] {
            assert_eq!(id(bad, "Farm"), "gay-engine.game.farm");
        }
        assert_eq!(warned.len(), 6);
    }

    /// Without `app-id`, a game's `id` gives one; `app-id` still wins, and
    /// an id that isn't one falls back to the title.
    #[test]
    fn app_ids_from_ids() {
        let mut warned = Vec::new();
        let mut w = |w: String| warned.push(w);
        assert_eq!(app_id(None, Some("bogay.dev/farm"), "Farm", &mut w), "dev.bogay.farm");
        assert_eq!(app_id(None, Some("bogay.github.io/my_farm.v2"), "Farm", &mut w), "io.github.bogay.my-farm-v2");
        assert_eq!(app_id(Some(&json!("dev.example.farm")), Some("bogay.dev/farm"), "Farm", &mut w), "dev.example.farm");
        assert_eq!(app_id(None, Some("farm"), "Farm", &mut w), "gay-engine.game.farm");
        assert_eq!(app_id(Some(&json!("bad")), Some("bogay.dev/farm"), "Farm", &mut w), "dev.bogay.farm");
        assert_eq!(warned.len(), 1);
        assert_eq!(from_id("my-studio.dev/1945").as_deref(), Some("dev.my-studio.1945"));
    }

    #[test]
    fn shot_answers_ask_at_once_and_quiet_leaves_it_to_the_input() {
        let mut n = Notify::new(Mode::Off, None);
        let rest = n.take(vec![json!({"notify": "ask"}), json!({"log": "x"})], "G", "g.g");
        assert_eq!(rest, vec![json!({"log": "x"})]);
        let mut input = json!({});
        n.answer(&mut input);
        assert_eq!(input["notify"], json!({"allowed": false, "schedule": "none", "off": true}));

        let mut q = Notify::new(Mode::Quiet, None);
        q.take(vec![json!({"notify": "ask"})], "G", "g.g");
        assert!(!q.waiting());
    }

    #[test]
    fn a_recorded_answer_wins() {
        let mut n = Notify::new(Mode::Off, None);
        n.take(vec![json!({"notify": "ask"})], "G", "g.g");
        let mut input = json!({"notify": {"allowed": true, "schedule": "system"}});
        n.answer(&mut input);
        assert_eq!(input["notify"]["schedule"], "system");
        assert!(!n.waiting());
    }

    /// The platform's notifications, answering every `ask` with "allowed,
    /// while the game runs" on the next look; what it was sent goes in `sent`.
    struct Fake {
        answers: Vec<(u64, Value)>,
        sent: Sent,
    }
    impl Notifier for Fake {
        fn send(&mut self, cmd: Cmd) -> Result<(), Gone> {
            if let Cmd::Ask(_, n) = &cmd {
                self.answers.push((*n, json!({"allowed": true, "schedule": "running"})));
            }
            self.sent.lock().unwrap().push(cmd);
            Ok(())
        }
        fn answers(&mut self) -> Vec<(u64, Value)> {
            std::mem::take(&mut self.answers)
        }
    }

    type Sent = std::sync::Arc<std::sync::Mutex<Vec<Cmd>>>;

    /// A Notify that sends to [`Fake`], and what it sent.
    fn live_sent() -> (Notify, Sent) {
        let sent = Sent::default();
        (Notify::new(Mode::Quiet, Some(Box::new(Fake { answers: Vec::new(), sent: sent.clone() }))), sent)
    }

    fn live() -> Notify {
        live_sent().0
    }

    /// The answer the next input gets.
    fn next_answer(n: &mut Notify) -> Option<Value> {
        let mut input = json!({});
        n.answer(&mut input);
        input.get("notify").cloned()
    }

    #[test]
    fn init_asks_before_the_run_turns_live_are_answered_once_it_does() {
        let mut n = live();
        n.take(vec![json!({"notify": "ask"})], "G", "g.g"); // init, still quiet
        n.mode = Mode::Live;
        assert_eq!(next_answer(&mut n), Some(json!({"allowed": true, "schedule": "running"})));
        assert!(!n.waiting(), "answered once");

        // A replay never turns live: the first update drops init's ask.
        let mut q = live();
        q.take(vec![json!({"notify": "ask"})], "G", "g.g");
        q.settle();
        q.mode = Mode::Live;
        assert!(!q.waiting());
    }

    #[test]
    fn a_restart_drops_the_answer_to_an_ask_from_before_it() {
        let mut n = live();
        n.mode = Mode::Live;
        n.take(vec![json!({"notify": "ask"})], "G", "g.g");
        n.reset();
        assert!(!n.waiting(), "the restarted game never asked");
        n.take(vec![json!({"notify": "ask"})], "G", "g.g");
        assert!(next_answer(&mut n).is_some());
    }

    #[test]
    fn a_shot_on_a_recording_leaves_ask_to_the_recording() {
        let mut n = Notify::new(Mode::Off, None);
        n.take(vec![json!({"notify": "ask"})], "G", "g.g"); // init's ask, answered off
        n.replaying();
        assert!(!n.waiting());
        n.take(vec![json!({"notify": "ask"})], "G", "g.g");
        assert!(!n.waiting());
    }

    #[test]
    fn a_live_run_sends_to_the_platform_and_one_without_notifications_answers_none() {
        let (mut n, sent) = live_sent();
        n.mode = Mode::Live;
        n.take(vec![json!({"notify": "show", "id": "crops", "body": "Ready", "in": 60}), json!({"notify": "cancel"})], "Farm", "dev.example.farm");
        let app = App { name: "Farm".into(), id: "dev.example.farm".into() };
        let note = Note { id: "crops".into(), title: String::new(), body: "Ready".into(), app: app.clone() };
        assert_eq!(*sent.lock().unwrap(), vec![Cmd::Show(note, 60.0), Cmd::Cancel(None, app)]);

        let mut none = Notify::new(Mode::Live, None);
        none.take(vec![json!({"notify": "show", "body": "x"}), json!({"notify": "ask"})], "G", "g.g");
        assert_eq!(next_answer(&mut none), Some(json!({"allowed": false, "schedule": "none"})));
    }
}
