//! Notifications that wait after the game closes, on Linux and the BSDs.
//!
//! The freedesktop notification service has no schedule, so the engine keeps
//! one: a file per game, `<state>/gay-engine/notify/<app-id>.json`, where
//! `<state>` is `$XDG_STATE_HOME` (else `~/.local/state`), and a small
//! process, `gay notify-daemon <app-id>` (the game's own program, with no
//! window), that shows each note at its time and stops once none wait.
//!
//! - One daemon per game: it holds `<app-id>.lock` while it runs, and a second
//!   one finds it held and stops.
//! - Every change to the file happens while holding `<app-id>.edit`, and the
//!   daemon reads the file again just before it shows anything, so a cancel
//!   from the game wins.
//! - The daemon looks at the file every [`LOOK_EVERY`] and goes by the wall
//!   clock, so a note added while it runs is seen, and a computer that slept
//!   catches up when it wakes; a note more than [`STALE`] late (the computer
//!   was off) is dropped.
//! - It gives up its lock while it still holds the file's, then stops: a game
//!   that adds a note just then finds no daemon and starts a new one.
//! - The daemon stops when the player logs out or the computer restarts; the
//!   notes still waiting then show once the game has run again (which starts
//!   the daemon) and their time has come.
//!
//! The file also remembers what the daemon showed, with the notification
//! service's number for each and which service gave it (its name on the bus,
//! which a restarted service doesn't share), so a `cancel` from the game can
//! take those back too.

use super::Note;
use serde_json::{Value, json};
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How often the daemon looks for a changed file or a note that came due.
pub const LOOK_EVERY: Duration = Duration::from_secs(1);
/// A note this late (the computer was off, or asleep) is dropped.
pub const STALE: f64 = 24.0 * 3600.0;
/// The file remembers at most this many notes the daemon showed.
const MAX_SHOWN: usize = 256;

/// The wall clock, in seconds since 1970.
pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// A note waiting in the file.
#[derive(Debug, Clone, PartialEq)]
pub struct Waiting {
    pub id: String,
    pub title: String,
    pub body: String,
    /// When to show it, in seconds since 1970.
    pub at: f64,
    /// The service's number for the one shown with this id, to replace it
    /// (0: none).
    pub replaces: u32,
}

/// A note the daemon showed.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub id: String,
    pub num: u32,
    /// The notification service's name on the bus when it was shown.
    pub owner: String,
}

/// A game's schedule file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Schedule {
    /// The game's title, the sender the service shows.
    pub app_name: String,
    pub waiting: Vec<Waiting>,
    /// Oldest first.
    pub shown: Vec<Shown>,
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

fn num(v: &Value, key: &str) -> u32 {
    v.get(key).and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).unwrap_or(0)
}

impl Schedule {
    fn from_json(v: &Value) -> Schedule {
        let list = |key: &str| v.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
        Schedule {
            app_name: text(v, "app"),
            waiting: list("waiting")
                .iter()
                .filter_map(|w| {
                    let at = w.get("at").and_then(Value::as_f64).filter(|a| a.is_finite())?;
                    let id = text(w, "id");
                    (!id.is_empty()).then(|| Waiting { id, title: text(w, "title"), body: text(w, "body"), at, replaces: num(w, "replaces") })
                })
                .collect(),
            shown: list("shown")
                .iter()
                .filter_map(|s| {
                    let n = num(s, "num");
                    (n != 0).then(|| Shown { id: text(s, "id"), num: n, owner: text(s, "owner") })
                })
                .collect(),
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "version": 1,
            "app": self.app_name,
            "waiting": self.waiting.iter().map(|w| json!({"id": w.id, "title": w.title, "body": w.body, "at": w.at, "replaces": w.replaces})).collect::<Vec<_>>(),
            "shown": self.shown.iter().map(|s| json!({"id": s.id, "num": s.num, "owner": s.owner})).collect::<Vec<_>>(),
        })
    }

    /// Remember that the daemon showed `id` as the service's `num`.
    pub fn remember(&mut self, id: &str, num: u32, owner: String) {
        self.shown.retain(|s| s.id != id);
        self.shown.push(Shown { id: id.to_string(), num, owner });
        let over = self.shown.len().saturating_sub(MAX_SHOWN);
        self.shown.drain(..over);
    }
}

/// Shows a note now, replacing the service's notification with the number
/// given (0: none), and answers the service's number for it and the
/// service's name on the bus.
pub type Show<'a> = dyn FnMut(&Note, u32) -> Result<(u32, String), String> + 'a;

/// What a tick of the daemon did.
#[derive(Debug, PartialEq)]
pub enum Tick {
    /// Notes still wait.
    Wait,
    /// None wait: the daemon stops.
    Done,
}

/// Show the notes that came due at `now`, drop the stale ones, and keep the
/// rest; a note `show` fails to show waits for the next tick.
pub fn tick(s: &mut Schedule, now: f64, show: &mut Show) -> Tick {
    let app = super::App { name: s.app_name.clone(), id: String::new() };
    let mut keep = Vec::new();
    for w in std::mem::take(&mut s.waiting) {
        if w.at > now {
            keep.push(w);
        } else if now - w.at > STALE {
            eprintln!("[notify] {} came due {:.0}s ago: dropped", w.id, now - w.at);
        } else {
            let note = Note { id: w.id.clone(), title: w.title.clone(), body: w.body.clone(), app: app.clone() };
            let replaces = if w.replaces != 0 { w.replaces } else { s.shown.iter().find(|x| x.id == w.id).map_or(0, |x| x.num) };
            match show(&note, replaces) {
                Ok((num, owner)) => s.remember(&w.id, num, owner),
                Err(e) => {
                    eprintln!("[notify] {e}");
                    keep.push(w);
                }
            }
        }
    }
    s.waiting = keep;
    if s.waiting.is_empty() { Tick::Done } else { Tick::Wait }
}

/// Where the schedule files live: `$XDG_STATE_HOME/gay-engine/notify`, else
/// `~/.local/state/gay-engine/notify`; None without a `HOME`. A relative
/// `XDG_STATE_HOME` is ignored, as the XDG spec says.
pub fn dir() -> Option<PathBuf> {
    dir_from(|k| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from))
}

fn dir_from(env: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let base = env("XDG_STATE_HOME").filter(|p| p.is_absolute()).or_else(|| env("HOME").filter(|h| h.is_absolute()).map(|h| h.join(".local/state")))?;
    Some(base.join("gay-engine").join("notify"))
}

/// One game's schedule file and locks.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
    id: String,
    /// Starts the daemon (a no-op in tests).
    start: fn(&Store),
}

impl Store {
    /// The store for the game named `app_id` (a checked [`super::app_id`],
    /// so a safe file name), or None where there is no place for it.
    pub fn for_app(app_id: &str) -> Option<Store> {
        if !super::valid_app_id(app_id) {
            return None;
        }
        Some(Store { dir: dir()?, id: app_id.to_string(), start: spawn })
    }

    #[cfg(test)]
    pub fn in_dir(dir: &std::path::Path, app_id: &str) -> Store {
        Store { dir: dir.to_path_buf(), id: app_id.to_string(), start: |_| {} }
    }

    fn path(&self, ext: &str) -> PathBuf {
        self.dir.join(format!("{}.{ext}", self.id))
    }

    /// Is there a file (worth reading) at all?
    pub fn exists(&self) -> bool {
        self.path("json").exists()
    }

    fn lock_file(&self, ext: &str) -> io::Result<File> {
        std::fs::create_dir_all(&self.dir)?;
        OpenOptions::new().create(true).truncate(false).write(true).open(self.path(ext))
    }

    fn read(&self) -> Schedule {
        match std::fs::read_to_string(self.path("json")) {
            Ok(text) => match crate::load::trusted_json(&text) {
                Ok(v) => Schedule::from_json(&v),
                Err(e) => {
                    eprintln!("[notify] {} is not a schedule ({e}): starting a new one", self.path("json").display());
                    Schedule::default()
                }
            },
            Err(_) => Schedule::default(),
        }
    }

    fn write(&self, s: &Schedule) -> io::Result<()> {
        let path = self.path("json");
        if s.waiting.is_empty() && s.shown.is_empty() {
            return match std::fs::remove_file(&path) {
                Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        let tmp = self.path("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&s.to_json()).map_err(io::Error::other)?)?;
        std::fs::rename(&tmp, &path)
    }

    /// Read the file, change it with `f`, and write it back if `f` changed
    /// it, all while holding the file's lock.
    pub fn edit<R>(&self, f: impl FnOnce(&mut Schedule) -> R) -> io::Result<R> {
        let lock = self.lock_file("edit")?;
        lock.lock()?;
        let before = self.read();
        let mut s = before.clone();
        let r = f(&mut s);
        if s != before {
            self.write(&s)?;
        }
        Ok(r)
    }

    /// Add `w` (replacing a waiting note with its id) for the game titled
    /// `app_name`, and start the daemon if none runs.
    pub fn add(&self, w: Waiting, app_name: &str) -> Result<(), String> {
        self.edit(|s| {
            s.app_name = app_name.to_string();
            s.waiting.retain(|x| x.id != w.id);
            if s.waiting.len() >= super::MAX_WAITING {
                return Err(format!("{} already wait", super::MAX_WAITING));
            }
            s.waiting.push(w);
            self.start_if_stopped();
            Ok(())
        })
        .map_err(|e| e.to_string())?
    }

    /// Start the daemon if notes wait and none runs (the game ran again
    /// after a restart of the computer).
    pub fn resume(&self) {
        if self.exists()
            && let Err(e) = self.edit(|s| {
                if !s.waiting.is_empty() {
                    self.start_if_stopped();
                }
            })
        {
            eprintln!("[notify] {e}");
        }
    }

    /// Called holding the file's lock: a daemon that is stopping gives its
    /// own lock up first, so a free lock here means none will show what was
    /// just written.
    fn start_if_stopped(&self) {
        match self.lock_file("lock").map(|f| f.try_lock()) {
            Ok(Ok(())) => (self.start)(self),
            Ok(Err(_)) => {} // a daemon runs
            Err(e) => eprintln!("[notify] can't start the notification daemon: {e}"),
        }
    }

    /// The file's identity, which changes whenever it is written.
    fn stamp(&self) -> Option<(u64, SystemTime, u64)> {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(self.path("json")).ok()?;
        Some((m.ino(), m.modified().ok()?, m.len()))
    }
}

/// Start `gay notify-daemon <app-id>` from this program, in a process group
/// of its own so it outlasts the terminal and Ctrl+C. Its stderr goes to
/// `<app-id>.log` beside the file.
fn spawn(store: &Store) {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => return eprintln!("[notify] can't start the notification daemon: {e}"),
    };
    let log = File::create(store.path("log")).map(Stdio::from).unwrap_or_else(|_| Stdio::null());
    match Command::new(exe).arg("notify-daemon").arg(&store.id).stdin(Stdio::null()).stdout(Stdio::null()).stderr(log).process_group(0).spawn() {
        // Wait for it on a thread, so one that stops while the game runs
        // leaves no zombie.
        Ok(mut child) => {
            let _ = std::thread::Builder::new().name("notify-daemon".into()).spawn(move || child.wait());
        }
        Err(e) => eprintln!("[notify] can't start the notification daemon: {e}"),
    }
}

/// `gay notify-daemon <app-id>`: show the game's waiting notes at their
/// time, then stop.
pub fn daemon(mut args: impl Iterator<Item = String>) -> anyhow::Result<()> {
    let id = args.next().unwrap_or_default();
    let Some(store) = Store::for_app(&id) else {
        anyhow::bail!("usage: gay notify-daemon <app-id> (a reverse-DNS name, and a HOME to keep the schedule in)");
    };
    let lock = store.lock_file("lock")?;
    if lock.try_lock().is_err() {
        return Ok(()); // one runs already
    }
    let mut bus = super::linux::DBus::default();
    run(&store, &lock, &mut |n, replaces| {
        let r = bus.send(n, replaces);
        if r.is_err() {
            // The session bus or the service may come back: connect anew.
            bus = super::linux::DBus::default();
        }
        r
    });
    Ok(())
}

/// The daemon's loop: tick when the file changed or a note came due, until
/// none wait. `lock` is the daemon's own, given up before the file's.
fn run(store: &Store, lock: &File, show: &mut Show) {
    let mut seen = None;
    let mut next = f64::NEG_INFINITY;
    loop {
        let stamp = store.stamp();
        if stamp != seen || now() >= next {
            let r = store.edit(|s| {
                let t = tick(s, now(), show);
                if t == Tick::Done {
                    let _ = lock.unlock();
                }
                (t, s.waiting.iter().map(|w| w.at).fold(f64::INFINITY, f64::min))
            });
            match r {
                Ok((Tick::Done, _)) => return,
                Ok((Tick::Wait, at)) => next = at.max(now() + LOOK_EVERY.as_secs_f64()),
                Err(e) => eprintln!("[notify] {e}"),
            }
            seen = store.stamp();
        }
        std::thread::sleep(LOOK_EVERY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gay-notify-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn waiting(id: &str, at: f64) -> Waiting {
        Waiting { id: id.into(), title: "Farm".into(), body: "Ready".into(), at, replaces: 0 }
    }

    #[test]
    fn the_state_folder() {
        let env = |pairs: &'static [(&str, &str)]| move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| PathBuf::from(v));
        assert_eq!(dir_from(env(&[("XDG_STATE_HOME", "/s"), ("HOME", "/h")])), Some(PathBuf::from("/s/gay-engine/notify")));
        assert_eq!(dir_from(env(&[("XDG_STATE_HOME", "rel"), ("HOME", "/h")])), Some(PathBuf::from("/h/.local/state/gay-engine/notify")));
        assert_eq!(dir_from(env(&[])), None);
        assert!(Store::for_app("../x").is_none() && Store::for_app("..").is_none());
    }

    #[test]
    fn a_tick_shows_what_came_due_and_drops_the_stale() {
        let now = 1_000_000.0;
        let mut s = Schedule {
            app_name: "Farm".into(),
            // "old" came due more than a day ago (the computer was off).
            waiting: vec![waiting("due", now - 5.0), waiting("later", now + 60.0), waiting("old", now - STALE - 1.0), waiting("fails", now)],
            shown: vec![],
        };
        s.remember("due", 7, ":1.5".into());
        let mut shown = Vec::new();
        let mut show = |n: &Note, replaces: u32| {
            shown.push((n.id.clone(), replaces, n.app.name.clone()));
            if n.id == "fails" { Err("no service".into()) } else { Ok((9, ":1.6".to_string())) }
        };
        assert_eq!(tick(&mut s, now, &mut show), Tick::Wait);
        assert_eq!(shown, vec![("due".into(), 7, "Farm".into()), ("fails".into(), 0, "Farm".into())], "one shown before is replaced");
        assert_eq!(s.waiting.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["later", "fails"], "one that failed waits for the next tick");
        assert_eq!(s.shown, vec![Shown { id: "due".into(), num: 9, owner: ":1.6".into() }]);
        s.waiting.clear();
        assert_eq!(tick(&mut s, now, &mut |_, _| unreachable!()), Tick::Done);
    }

    #[test]
    fn the_file_keeps_notes_and_goes_once_empty() {
        let d = tmp("file");
        let store = Store::in_dir(&d, "dev.example.farm");
        assert!(!store.exists());
        store.add(waiting("crops", 10.0), "Farm").unwrap();
        store.add(Waiting { body: "Replaced".into(), ..waiting("crops", 20.0) }, "Farm").unwrap();
        let s = store.read();
        assert_eq!(s.app_name, "Farm");
        assert_eq!(s.waiting, vec![Waiting { body: "Replaced".into(), ..waiting("crops", 20.0) }]);
        assert_eq!(Schedule::from_json(&s.to_json()), s, "it reads back what it wrote");
        for i in 1..super::super::MAX_WAITING {
            store.add(waiting(&format!("n{i}"), 1.0), "Farm").unwrap();
        }
        assert!(store.add(waiting("one-too-many", 1.0), "Farm").is_err());
        store.add(waiting("crops", 30.0), "Farm").expect("replacing one isn't one more");
        store.edit(|s| s.waiting.clear()).unwrap();
        assert!(!store.exists(), "an empty schedule leaves no file");
        std::fs::write(d.join("dev.example.farm.json"), "not json").unwrap();
        assert_eq!(store.read(), Schedule::default());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn many_shown_are_forgotten_oldest_first() {
        let mut s = Schedule::default();
        for i in 0..MAX_SHOWN + 3 {
            s.remember(&format!("n{i}"), i as u32 + 1, String::new());
        }
        s.remember("n5", 99, String::new());
        assert_eq!(s.shown.len(), MAX_SHOWN);
        assert_eq!(s.shown[0].id, "n3");
        assert_eq!(s.shown.last().unwrap().num, 99);
    }

    #[test]
    fn the_daemon_starts_only_when_none_runs_and_stops_when_none_wait() {
        static STARTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = tmp("daemon");
        let mut store = Store::in_dir(&d, "dev.example.farm");
        store.start = |_| {
            STARTS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        };
        let lock = store.lock_file("lock").unwrap();
        lock.lock().unwrap(); // a daemon runs
        store.add(waiting("a", now() + 0.2), "Farm").unwrap();
        assert_eq!(STARTS.load(std::sync::atomic::Ordering::SeqCst), 0);

        // The daemon shows it, gives up its lock and stops.
        let mut shown = Vec::new();
        run(&store, &lock, &mut |n, _| {
            shown.push(n.id.clone());
            Ok((3, ":1.2".into()))
        });
        assert_eq!(shown, ["a"]);
        assert!(store.read().waiting.is_empty() && store.read().shown.len() == 1);

        // With no daemon, adding one starts it, and so does the game running again.
        store.add(waiting("b", now() + 60.0), "Farm").unwrap();
        assert_eq!(STARTS.load(std::sync::atomic::Ordering::SeqCst), 1);
        store.resume();
        assert_eq!(STARTS.load(std::sync::atomic::Ordering::SeqCst), 2);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_cancel_while_the_daemon_waits_wins() {
        let d = tmp("cancel");
        let store = Store::in_dir(&d, "dev.example.farm");
        store.add(waiting("a", now() + 1.5), "Farm").unwrap();
        store.add(waiting("b", now() + 1.5), "Farm").unwrap();
        let lock = store.lock_file("lock").unwrap();
        lock.lock().unwrap();
        let s2 = store.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            s2.edit(|s| s.waiting.retain(|w| w.id != "a")).unwrap();
        });
        let mut shown = Vec::new();
        run(&store, &lock, &mut |n, _| {
            shown.push(n.id.clone());
            Ok((1, String::new()))
        });
        t.join().unwrap();
        assert_eq!(shown, ["b"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
