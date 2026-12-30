//! The desktop's half of the `notify` effect (crates/gay-core/src/notify.rs checks the
//! effects and keeps a game's queue): one thread shows them and keeps the
//! waiting ones, started the first time the game notifies. Linux talks to
//! the freedesktop notification service over D-Bus (`linux`) and keeps `in`
//! in a file that a small daemon of the same program reads (`later`),
//! Windows shows toasts and keeps `in` itself (`win`), and macOS uses the
//! notification center from a game's `.app`, or `osascript` outside one
//! (`mac`); other systems answer `allowed: false`.

pub use crate::notify::{App, Cmd, Gone, MAX_WAITING, Note, Notifier, Status};
use crate::notify::valid_app_id;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::time::Duration;

#[cfg(all(feature = "notify", any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
mod linux;
#[cfg(all(feature = "notify", any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
mod later;
#[cfg(all(feature = "notify", windows))]
mod win;
#[cfg(all(feature = "notify", target_os = "macos"))]
mod mac;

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
    #[allow(unreachable_code, reason = "the platforms with notifications return above")]
    None
}

/// `gay notify-daemon <app-id>`: on Linux and the BSDs, the process that
/// shows a game's notifications after it has closed (`later`). The game
/// starts it; nothing else needs to.
pub fn daemon(args: impl Iterator<Item = String>) -> anyhow::Result<()> {
    #[cfg(all(feature = "notify", any(target_os = "linux", target_os = "freebsd", target_os = "openbsd", target_os = "netbsd")))]
    return later::daemon(args);
    #[allow(unreachable_code, reason = "Linux and the BSDs return above")]
    {
        let _ = args;
        anyhow::bail!("notify-daemon is for Linux and the BSDs, built with the notify feature")
    }
}

/// The desktop's [`Notifier`]: the notify thread, started on the first
/// command.
pub struct Thread {
    started: bool,
    /// None once it failed, stopped, or there is no backend.
    to: Option<Sender<Cmd>>,
    from: Option<Receiver<(u64, Value)>>,
    /// Makes the thread's backend: [`backend`], or a fake in tests.
    make: fn() -> Option<Box<dyn Backend>>,
}

impl Default for Thread {
    fn default() -> Self {
        Self::new()
    }
}

impl Thread {
    pub fn new() -> Thread {
        Thread { started: false, to: None, from: None, make: backend }
    }
}

impl Notifier for Thread {
    fn send(&mut self, cmd: Cmd) -> Result<(), Gone> {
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
            if self.to.is_none() {
                return Err(Gone::None);
            }
        }
        let Some(to) = &self.to else { return Err(Gone::Stopped) };
        to.send(cmd).map_err(|_| {
            self.to = None;
            Gone::Stopped
        })
    }

    fn answers(&mut self) -> Vec<(u64, Value)> {
        let mut out = Vec::new();
        if let Some(rx) = &self.from {
            loop {
                match rx.try_recv() {
                    Ok(a) => out.push(a),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        self.from = None;
                        break;
                    }
                }
            }
        }
        out
    }
}

/// The notify thread: shows notifications and keeps the waiting ones until
/// their time (by the wall clock's seconds, checked at least every
/// `WAKE_EVERY` so a sleeping computer catches up when it wakes).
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
                gay_formats::note!("[notify] {e}");
            }
        }
        let next = waiting.values().map(|(_, at)| at.duration_since(now).unwrap_or_default()).min();
        let wait = next.map_or(WAKE_EVERY, |d| d.min(WAKE_EVERY));
        match rx.recv_timeout(wait) {
            Ok(Cmd::Show(n, secs)) if secs <= 0.0 => {
                waiting.remove(&n.id);
                if let Err(e) = b.show(&n) {
                    gay_formats::note!("[notify] {e}");
                }
            }
            Ok(Cmd::Show(n, secs)) => {
                waiting.remove(&n.id);
                match b.schedule(&n, secs) {
                    Some(Ok(())) => continue,
                    // The system wouldn't keep it: wait here instead, so it
                    // still shows while the game runs.
                    Some(Err(e)) => gay_formats::note!("[notify] {e}: it waits while the game runs"),
                    None => {}
                }
                if waiting.len() >= MAX_WAITING {
                    gay_formats::note!("[notify] {} already wait: {} refused", MAX_WAITING, n.id);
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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

    #[test]
    fn the_thread_starts_on_the_first_command_and_answers_asks() {
        let app = || App { name: "G".into(), id: "g.g".into() };
        let mut t = Thread { make: || Some(Box::new(Fake(channel().0))), ..Thread::new() };
        assert!(t.answers().is_empty());
        t.send(Cmd::Ask(app(), 3)).unwrap();
        let until = std::time::Instant::now() + Duration::from_secs(5);
        let mut got = Vec::new();
        while got.is_empty() && std::time::Instant::now() < until {
            got = t.answers();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(got, vec![(3, json!({"allowed": true, "schedule": "running"}))]);

        let mut none = Thread { make: || None, ..Thread::new() };
        assert_eq!(none.send(Cmd::Ask(app(), 1)), Err(Gone::None));
    }
}
