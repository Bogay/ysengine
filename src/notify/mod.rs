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
//! On the desktop one thread shows them and keeps the waiting ones, started
//! the first time the game notifies. Linux talks to the freedesktop
//! notification service over D-Bus ([`linux`]) and keeps `in` in a file that
//! a small daemon of the same program reads ([`later`]), Windows shows toasts and
//! keeps `in` itself ([`win`]), and macOS uses the notification center from
//! a game's `.app`, or `osascript` outside one ([`mac`]); other systems
//! answer `allowed: false`.

use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

#[cfg(all(feature = "notify", any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
mod linux;
#[cfg(all(feature = "notify", any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
mod later;
#[cfg(all(feature = "notify", windows))]
mod win;
#[cfg(all(feature = "notify", target_os = "macos"))]
mod mac;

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

fn valid_app_id(s: &str) -> bool {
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

    fn answer(self) -> Value {
        json!({"allowed": self.allowed, "schedule": self.schedule})
    }
}

/// A system's notifications. Its methods run on the notify thread.
pub trait Backend: Send {
    /// What it allows. May ask the player (the first time, on some systems).
    fn status(&mut self, app: &App) -> Status;
    /// Show `note` now, replacing one shown or scheduled with its id.
    fn show(&mut self, note: &Note) -> Result<(), String>;
    /// Have the system show `note` after `secs`, even if the game has closed
    /// by then, replacing one shown or scheduled with its id: None where the
    /// system can't, and the notify thread waits instead.
    fn schedule(&mut self, note: &Note, secs: f64) -> Option<Result<(), String>> {
        let _ = (note, secs);
        None
    }
    /// Take back the one shown or scheduled with this id (or all, for
    /// None), where the system lets a program do that.
    fn close(&mut self, id: Option<&str>, app: &App);
    /// Let ones the system keeps show from the next login after a restart
    /// (where that takes the engine's doing), or stop that.
    fn login(&mut self, on: bool, app: &App) {
        let _ = (on, app);
    }
}

/// The backend for this system, if it has one.
fn backend() -> Option<Box<dyn Backend>> {
    #[cfg(all(feature = "notify", any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
    return Some(Box::new(linux::DBus::default()));
    #[cfg(all(feature = "notify", windows))]
    return Some(Box::new(win::Toasts::default()));
    #[cfg(all(feature = "notify", target_os = "macos"))]
    return Some(Box::new(mac::Notes::default()));
    #[allow(unreachable_code)]
    None
}

/// `gay notify-daemon <app-id>`: on Linux and the BSDs, the process that
/// shows a game's notifications after it has closed ([`later`]). The game
/// starts it; nothing else needs to.
pub fn daemon(args: impl Iterator<Item = String>) -> anyhow::Result<()> {
    #[cfg(all(feature = "notify", any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
    return later::daemon(args);
    #[allow(unreachable_code)]
    {
        let _ = args;
        anyhow::bail!("notify-daemon is for Linux and the BSDs, built with the notify feature")
    }
}

enum Cmd {
    Show(Note, f64),
    Cancel(Option<String>, App),
    /// Ask, for the answer numbered this ([`Notify::asking`]).
    Ask(App, u64),
    Login(bool, App),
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
                waiting.remove(&n.id);
                match b.schedule(&n, secs) {
                    Some(Ok(())) => continue,
                    // The system wouldn't keep it: wait here instead, so it
                    // still shows while the game runs.
                    Some(Err(e)) => eprintln!("[notify] {e}: it waits while the game runs"),
                    None => {}
                }
                if waiting.len() >= MAX_WAITING {
                    eprintln!("[notify] {} already wait: {} refused", MAX_WAITING, n.id);
                } else {
                    let at = std::time::SystemTime::now() + Duration::from_secs_f64(secs);
                    waiting.insert(n.id.clone(), (n, at));
                }
            }
            Ok(Cmd::Cancel(id, app)) => {
                match &id {
                    Some(id) => {
                        waiting.remove(id);
                    }
                    None => waiting.clear(),
                }
                b.close(id.as_deref(), &app);
            }
            Ok(Cmd::Ask(app, n)) => {
                let _ = answers.send((n, b.status(&app).answer()));
            }
            Ok(Cmd::Login(on, app)) => b.login(on, &app),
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
    pending: Vec<(Op, App)>,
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
    pub fn take(&mut self, fx: Vec<Value>, app: &str, app_id: &str) -> Vec<Value> {
        let (asks, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(is_effect);
        for e in asks {
            match check(&e, app, app_id) {
                Err(m) => eprintln!("{m}"),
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
        let Some(to) = self.thread() else {
            match a {
                Op::Ask => self.ready = Some(Status::NONE.answer()),
                Op::Show { note, .. } => eprintln!("[notify] notifications aren't supported here yet: {} not shown", note.id),
                Op::Cancel { .. } | Op::Login { .. } => {}
            }
            return;
        };
        let cmd = match a {
            Op::Show { note, in_secs } => Cmd::Show(note, in_secs),
            Op::Cancel { id } => Cmd::Cancel(id, app),
            Op::Ask => Cmd::Ask(app, asking),
            Op::Login { on } => Cmd::Login(on, app),
        };
        let is_ask = matches!(cmd, Cmd::Ask(..));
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
            for (a, app) in std::mem::take(&mut self.pending) {
                self.carry_out(a, app);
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
        let mut n = Notify::new(Mode::Off);
        let rest = n.take(vec![json!({"notify": "ask"}), json!({"log": "x"})], "G", "g.g");
        assert_eq!(rest, vec![json!({"log": "x"})]);
        let mut input = json!({});
        n.answer(&mut input);
        assert_eq!(input["notify"], json!({"allowed": false, "schedule": "none", "off": true}));

        let mut q = Notify::new(Mode::Quiet);
        q.take(vec![json!({"notify": "ask"})], "G", "g.g");
        assert!(!q.waiting());
    }

    #[test]
    fn a_recorded_answer_wins() {
        let mut n = Notify::new(Mode::Off);
        n.take(vec![json!({"notify": "ask"})], "G", "g.g");
        let mut input = json!({"notify": {"allowed": true, "schedule": "system"}});
        n.answer(&mut input);
        assert_eq!(input["notify"]["schedule"], "system");
        assert!(!n.waiting());
    }

    /// A backend that remembers what it showed.
    struct Fake(Sender<String>);
    impl Backend for Fake {
        fn status(&mut self, _: &App) -> Status {
            Status { allowed: true, schedule: "running" }
        }
        fn show(&mut self, n: &Note) -> Result<(), String> {
            let _ = self.0.send(format!("show {}", n.id));
            Ok(())
        }
        fn close(&mut self, id: Option<&str>, _: &App) {
            let _ = self.0.send(format!("close {}", id.unwrap_or("all")));
        }
    }

    /// A backend whose system keeps the time for `in` of a second or more,
    /// and refuses ids that start with `bad`.
    struct Keeps(Sender<String>);
    impl Backend for Keeps {
        fn status(&mut self, _: &App) -> Status {
            Status { allowed: true, schedule: "system" }
        }
        fn show(&mut self, n: &Note) -> Result<(), String> {
            let _ = self.0.send(format!("show {}", n.id));
            Ok(())
        }
        fn schedule(&mut self, n: &Note, secs: f64) -> Option<Result<(), String>> {
            if secs < 1.0 {
                return None;
            }
            let _ = self.0.send(format!("schedule {}", n.id));
            Some(if n.id.starts_with("bad") { Err("refused".into()) } else { Ok(()) })
        }
        fn close(&mut self, _: Option<&str>, _: &App) {}
    }

    #[test]
    fn the_system_keeps_what_it_can_and_the_thread_the_rest() {
        let (seen_tx, seen) = channel();
        let (to, rx) = channel();
        std::thread::spawn(move || worker(Box::new(Keeps(seen_tx)), rx, channel().0));
        let note = |id: &str| Note { id: id.into(), title: "t".into(), body: String::new(), app: App { name: "G".into(), id: "g.g".into() } };
        let wait = Duration::from_secs(5);
        to.send(Cmd::Show(note("kept"), 3600.0)).unwrap();
        assert_eq!(seen.recv_timeout(wait).unwrap(), "schedule kept");
        to.send(Cmd::Show(note("soon"), 0.05)).unwrap();
        assert_eq!(seen.recv_timeout(wait).unwrap(), "show soon", "a short one waits in the thread");
        to.send(Cmd::Show(note("bad"), 1.1)).unwrap();
        assert_eq!(seen.recv_timeout(wait).unwrap(), "schedule bad");
        assert_eq!(seen.recv_timeout(wait).unwrap(), "show bad", "one the system refused still shows while the game runs");
        assert!(seen.recv_timeout(Duration::from_millis(300)).is_err(), "the kept one is the system's");
    }

    #[test]
    fn the_thread_shows_waits_and_cancels() {
        let (seen_tx, seen) = channel();
        let (to, rx) = channel();
        let (tx, from) = channel();
        std::thread::spawn(move || worker(Box::new(Fake(seen_tx)), rx, tx));
        let note = |id: &str| Note { id: id.into(), title: "t".into(), body: String::new(), app: App { name: "G".into(), id: "g.g".into() } };
        let wait = Duration::from_secs(5);
        to.send(Cmd::Show(note("now"), 0.0)).unwrap();
        assert_eq!(seen.recv_timeout(wait).unwrap(), "show now");
        to.send(Cmd::Show(note("later"), 0.05)).unwrap();
        to.send(Cmd::Show(note("never"), 0.2)).unwrap();
        to.send(Cmd::Cancel(Some("never".into()), App { name: "G".into(), id: "g.g".into() })).unwrap();
        assert_eq!(seen.recv_timeout(wait).unwrap(), "close never");
        assert_eq!(seen.recv_timeout(wait).unwrap(), "show later");
        assert!(seen.recv_timeout(Duration::from_millis(400)).is_err(), "a cancelled one was shown");
        to.send(Cmd::Ask(App { name: "G".into(), id: "g.g".into() }, 7)).unwrap();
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
        std::thread::sleep(Duration::from_millis(200));
        assert!(!n.waiting(), "the restarted game never asked");
        n.take(vec![json!({"notify": "ask"})], "G", "g.g");
        assert!(next_answer(&mut n).is_some());
    }

    #[test]
    fn a_shot_on_a_recording_leaves_ask_to_the_recording() {
        let mut n = Notify::new(Mode::Off);
        n.take(vec![json!({"notify": "ask"})], "G", "g.g"); // init's ask, answered off
        n.replaying();
        assert!(!n.waiting());
        n.take(vec![json!({"notify": "ask"})], "G", "g.g");
        assert!(!n.waiting());
    }
}
