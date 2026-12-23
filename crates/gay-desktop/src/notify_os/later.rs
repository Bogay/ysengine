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
//!   was off) is dropped. One the service fails to show is tried again every
//!   [`WAKE_EVERY`].
//! - It gives up its lock while it still holds the file's, and only once the
//!   file is written, then stops: a game that adds a note just then finds no
//!   daemon and starts a new one. A daemon that can't write the file stops
//!   too, rather than show the same notes again.
//! - The daemon stops when the session bus it started on is gone (the player
//!   logged out) or the computer restarts; the notes still waiting then show
//!   once the game has run again and used notifications (which starts the
//!   daemon) and their time has come.
//! - It shows notes while holding the file's lock, so the game's notify
//!   thread may wait for a service that is slow to answer (at most its
//!   timeout per note).
//!
//! A game that turned `login` on also gets an entry that starts the daemon at
//! the player's next login while notes wait, so the ones still waiting when
//! the computer restarts show then ([`Login`]): an XDG autostart file,
//! `$XDG_CONFIG_HOME/autostart/gay-engine-notify-<app-id>.desktop`, or inside
//! Flatpak, where that folder isn't the player's, the Background portal's
//! autostart. It goes once none wait or the game turns `login` off.
//!
//! The file also remembers what the daemon showed, with the notification
//! service's number for each and which service gave it (the bus's id and the
//! service's name on it, which a restarted service or a new login doesn't
//! share), so a `cancel` from the game can take those back too; a number from
//! another service is never used, since it may now name another program's
//! notification.

use super::Note;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// How often the daemon looks for a changed file or a note that came due.
pub const LOOK_EVERY: Duration = Duration::from_secs(1);
/// The daemon reads the file at least this often, and tries a note the
/// service failed to show again after this long.
pub const WAKE_EVERY: f64 = 30.0;
/// A note this late (the computer was off, or asleep) is dropped.
pub const STALE: f64 = 24.0 * 3600.0;
/// The file remembers at most this many notes the daemon showed.
const MAX_SHOWN: usize = 256;

/// The wall clock, in seconds since 1970.
pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// A note waiting in the file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Waiting {
    pub id: String,
    pub title: String,
    pub body: String,
    /// When to show it, in seconds since 1970.
    pub at: f64,
    /// The service's number for the one shown with this id, to replace it
    /// (0: none), and the service that gave it ([`Shown::owner`]).
    pub replaces: u32,
    pub owner: String,
}

impl Default for Waiting {
    fn default() -> Waiting {
        Waiting { id: String::new(), title: String::new(), body: String::new(), at: f64::NAN, replaces: 0, owner: String::new() }
    }
}

/// A note the daemon showed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shown {
    pub id: String,
    pub num: u32,
    /// The service that showed it: the bus's id and the service's name on
    /// it, as [`super::linux::DBus::service`] gives them.
    pub owner: String,
}

/// A game's schedule file: `{"version" 1 "app" "login" "waiting" [..]
/// "shown" [..]}`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Schedule {
    /// The game's title, the sender the service shows.
    #[serde(rename = "app")]
    pub app_name: String,
    pub waiting: Vec<Waiting>,
    /// Oldest first.
    pub shown: Vec<Shown>,
    /// The game turned `login` on: notes waiting at a restart show from the
    /// next login.
    pub login: bool,
}

impl Schedule {
    /// Does the daemon need starting at the next login?
    fn at_login(&self) -> bool {
        self.login && !self.waiting.is_empty()
    }
}

impl Schedule {
    /// Read the file's JSON: missing keys take their defaults, and notes
    /// without an id or a time, or shown ones without a number, are left out.
    fn from_json(v: &Value) -> Result<Schedule, String> {
        let mut s: Schedule = gay_formats::serde_read::read("notify schedule", "", v)?;
        s.waiting.retain(|w| !w.id.is_empty() && w.at.is_finite());
        s.shown.retain(|s| s.num != 0);
        Ok(s)
    }

    fn to_json(&self) -> Value {
        let mut v = json!(self);
        v["version"] = json!(1);
        v
    }

    /// Remember that the daemon showed `id` as the service's `num`.
    pub fn remember(&mut self, id: &str, num: u32, owner: String) {
        self.shown.retain(|s| s.id != id);
        self.shown.push(Shown { id: id.to_string(), num, owner });
        let over = self.shown.len().saturating_sub(MAX_SHOWN);
        self.shown.drain(..over);
    }
}

/// Shows a note now, replacing the notification numbered so by the service
/// named so, if that is the service running now, and answers the service's
/// number for it and the service ([`Shown::owner`]).
pub type Show<'a> = dyn FnMut(&Note, Option<(u32, &str)>) -> Result<(u32, String), String> + 'a;

/// What a tick of the daemon did.
#[derive(Debug, PartialEq)]
pub enum Tick {
    /// Notes still wait; the earliest of them that isn't due yet comes due
    /// then (seconds since 1970; infinity for none).
    Wait(f64),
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
            gay_formats::note!("[notify] {} came due {:.0}s ago: dropped", w.id, now - w.at);
        } else {
            let note = Note { id: w.id.clone(), title: w.title.clone(), body: w.body.clone(), app: app.clone() };
            let replaces = if w.replaces != 0 { Some((w.replaces, w.owner.clone())) } else { s.shown.iter().find(|x| x.id == w.id).map(|x| (x.num, x.owner.clone())) };
            match show(&note, replaces.as_ref().map(|(n, o)| (*n, o.as_str()))) {
                Ok((num, owner)) => s.remember(&w.id, num, owner),
                Err(e) => {
                    gay_formats::note!("[notify] {e}");
                    keep.push(w);
                }
            }
        }
    }
    s.waiting = keep;
    if s.waiting.is_empty() {
        Tick::Done
    } else {
        Tick::Wait(s.waiting.iter().map(|w| w.at).filter(|at| *at > now).fold(f64::INFINITY, f64::min))
    }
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

/// How the daemon starts at the next login.
#[derive(Debug, Clone, PartialEq)]
pub enum Login {
    /// An XDG autostart file in this folder (`$XDG_CONFIG_HOME/autostart`,
    /// else `~/.config/autostart`).
    Autostart(PathBuf),
    /// The Background portal (inside Flatpak).
    Portal,
    /// Neither: no home folder.
    None,
}

impl Login {
    fn here() -> Login {
        if std::path::Path::new("/.flatpak-info").exists() {
            return Login::Portal;
        }
        let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from).filter(|p| p.is_absolute());
        match env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config"))) {
            Some(c) => Login::Autostart(c.join("autostart")),
            None => Login::None,
        }
    }
}

/// One game's schedule file and locks.
#[derive(Debug, Clone)]
pub struct Store {
    dir: PathBuf,
    id: String,
    /// Starts the daemon (a no-op in tests).
    start: fn(&Store) -> Result<(), String>,
    login: Login,
}

impl Store {
    /// The store for the game named `app_id` (a checked [`crate::notify::app_id`],
    /// so a safe file name), or None where there is no place for it.
    pub fn for_app(app_id: &str) -> Option<Store> {
        if !super::valid_app_id(app_id) {
            return None;
        }
        Some(Store { dir: dir()?, id: app_id.to_string(), start: spawn, login: Login::here() })
    }

    #[cfg(test)]
    pub fn in_dir(dir: &std::path::Path, app_id: &str) -> Store {
        Store { dir: dir.to_path_buf(), id: app_id.to_string(), start: |_| Ok(()), login: Login::Autostart(dir.join("autostart")) }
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

    /// The file (none yet: an empty schedule). One that can't be read is an
    /// error, so it isn't written over; one that isn't a schedule is.
    fn read(&self) -> io::Result<Schedule> {
        match std::fs::read_to_string(self.path("json")) {
            Ok(text) => Ok(match crate::load::trusted_json(&text).map_err(|e| e.to_string()).and_then(|v| Schedule::from_json(&v)) {
                Ok(s) => s,
                Err(e) => {
                    gay_formats::note!("[notify] {} is not a schedule ({e}): starting a new one", self.path("json").display());
                    Schedule::default()
                }
            }),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(Schedule::default()),
            Err(e) => Err(e),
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
        self.edit_then(f, |_| {})
    }

    /// [`Store::edit`], then `then` once the file is written, still holding
    /// its lock.
    fn edit_then<R>(&self, f: impl FnOnce(&mut Schedule) -> R, then: impl FnOnce(&R)) -> io::Result<R> {
        let lock = self.lock_file("edit")?;
        lock.lock()?;
        let before = self.read()?;
        let mut s = before.clone();
        let r = f(&mut s);
        if s != before {
            self.write(&s)?;
        }
        // Also when the file was lost or spoiled under an entry that is
        // still there.
        if s.at_login() != before.at_login() || (!s.at_login() && self.autostart().is_some_and(|p| p.exists())) {
            self.at_login(&s);
        }
        then(&r);
        Ok(r)
    }

    /// The autostart file's path.
    fn autostart(&self) -> Option<PathBuf> {
        match &self.login {
            Login::Autostart(dir) => Some(dir.join(format!("gay-engine-notify-{}.desktop", self.id))),
            _ => None,
        }
    }

    /// Add or take away what starts the daemon at the next login, as `s`
    /// needs. A failure is said and otherwise changes nothing: the notes
    /// still show while the player stays logged in.
    fn at_login(&self, s: &Schedule) {
        let on = s.at_login();
        let r = match (&self.login, self.autostart()) {
            (Login::Autostart(dir), Some(path)) if on => program().and_then(|exe| {
                std::fs::create_dir_all(dir)?;
                let tmp = path.with_extension("desktop.tmp");
                std::fs::write(&tmp, desktop_entry(&exe, &self.id, &s.app_name))?;
                std::fs::rename(&tmp, &path)
            }),
            (Login::Autostart(_), Some(path)) => match std::fs::remove_file(path) {
                Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
            // The daemon asks the portal, one question at a time ([`Portal`]).
            (Login::Portal, _) => Ok(()),
            _ => Ok(()),
        };
        if let Err(e) = r {
            gay_formats::note!("[notify] can't {} the notifications at login: {e}", if on { "turn on" } else { "turn off" });
        }
    }

    /// Ask the Background portal to start the daemon at login, or not. The
    /// portal may ask the player; the thread returned waits for the answer
    /// and says a refusal.
    fn ask_portal(&self, app_name: &str, on: bool) -> io::Result<std::thread::JoinHandle<()>> {
        // Off needs no program: a path that can't be used must not keep an
        // old entry on.
        let exe = if on { program()? } else { std::env::current_exe().map(|p| p.to_string_lossy().into_owned())? };
        let title = if app_name.trim().is_empty() { self.id.as_str() } else { app_name };
        let reason = format!("Shows {title}'s notifications that wait after a restart");
        // `--login` tells the daemon the portal started it.
        let cmd = [exe, "notify-daemon".into(), self.id.clone(), "--login".into()];
        let asked = super::linux::request_background(&reason, on, &cmd).map_err(io::Error::other)?;
        Ok(std::thread::spawn(move || match asked.join().ok().flatten() {
            Some(a) if a.code != 0 => gay_formats::note!("[notify] the notifications at login were not allowed (the portal answered {})", a.code),
            Some(a) if on && !a.autostart => gay_formats::note!("[notify] the notifications at login were not allowed"),
            _ => {}
        }))
    }

    /// Turn `login` on or off for this game.
    pub fn set_login(&self, on: bool) -> Result<(), String> {
        if !self.exists() && on {
            return Ok(()); // nothing waits: the next add says it
        }
        self.edit(|s| s.login = on).map_err(|e| e.to_string())
    }

    /// Add `w` (replacing a waiting note with its id) for the game titled
    /// `app_name`, with `login` as the game has it, and start the daemon if
    /// none runs.
    pub fn add(&self, w: Waiting, app_name: &str, login: bool) -> Result<(), String> {
        self.edit(|s| {
            s.app_name = app_name.to_string();
            s.login = login;
            s.waiting.retain(|x| x.id != w.id);
            if s.waiting.len() >= super::MAX_WAITING {
                return Err(format!("{} already wait", super::MAX_WAITING));
            }
            let id = w.id.clone();
            s.waiting.push(w);
            // With no daemon to show it, it waits in the engine instead.
            self.start_if_stopped().inspect_err(|_| s.waiting.retain(|x| x.id != id))
        })
        .map_err(|e| e.to_string())?
    }

    /// Start the daemon if notes wait and none runs (the game ran again
    /// after a restart of the computer), and write the autostart file again
    /// (the game may have moved).
    pub fn resume(&self) {
        if self.exists()
            && let Err(e) = self.edit(|s| {
                if !s.waiting.is_empty()
                    && let Err(e) = self.start_if_stopped()
                {
                    gay_formats::note!("[notify] {e}");
                }
                if s.at_login() {
                    self.at_login(s);
                }
            })
        {
            gay_formats::note!("[notify] {e}");
        }
    }

    /// Called holding the file's lock: a daemon that is stopping gives its
    /// own lock up first, so a free lock here means none will show what was
    /// just written.
    fn start_if_stopped(&self) -> Result<(), String> {
        match self.lock_file("lock").map(|f| f.try_lock()) {
            Ok(Ok(())) => (self.start)(self),
            Ok(Err(std::fs::TryLockError::WouldBlock)) => Ok(()), // a daemon runs
            Ok(Err(std::fs::TryLockError::Error(e))) | Err(e) => Err(format!("can't start the notification daemon: {e}")),
        }
    }

    /// The file's identity, which changes whenever it is written.
    fn stamp(&self) -> Option<(u64, SystemTime, i64, i64, u64)> {
        use std::os::unix::fs::MetadataExt;
        let m = std::fs::metadata(self.path("json")).ok()?;
        Some((m.ino(), m.modified().ok()?, m.ctime(), m.ctime_nsec(), m.len()))
    }
}

/// Inside Flatpak, the daemon asks the Background portal for what the
/// schedule needs at login, one question at a time and only when that
/// changes, so answers can't cross and a player whose game never turned
/// `login` on is never asked. It runs whenever notes wait, which `login`
/// needs. It doesn't wait for an answer (the portal may be asking the
/// player): a change while a question is open is asked once it is answered.
struct Portal {
    on: bool,
    /// What it last asked (None: nothing yet).
    asked: Option<bool>,
    /// The portal started this daemon at login: its autostart is on.
    from_login: bool,
    /// What the schedule needs, not asked yet, with the game's title.
    wanted: Option<(bool, String)>,
    /// The question waiting for its answer, and when it was asked.
    open: Option<(std::thread::JoinHandle<()>, std::time::Instant)>,
}

/// How long a daemon with nothing left to show waits for the portal's
/// answer before it ends anyway.
const PORTAL_WAIT: Duration = Duration::from_secs(120);

impl Portal {
    fn new(store: &Store, from_login: bool) -> Portal {
        Portal { on: store.login == Login::Portal, asked: None, from_login, wanted: None, open: None }
    }

    /// Does the portal still have autostart on, as far as this daemon knows?
    fn to_take_back(&self) -> bool {
        self.on && (self.asked == Some(true) || (self.asked.is_none() && self.from_login))
    }

    /// With nothing left to show, should the daemon stay for the portal: to
    /// ask autostart off, or for an answer (for a while)?
    fn holds(&self) -> bool {
        match &self.open {
            Some((_, at)) => at.elapsed() < PORTAL_WAIT,
            None => self.to_take_back() || self.wanted.is_some(),
        }
    }

    /// The schedule needs `want` at login.
    fn want(&mut self, store: &Store, want: bool, app_name: &str) {
        if self.on {
            self.wanted = Some((want, app_name.to_string()));
            self.pump(store);
        }
    }

    /// Take in an answer that came, and ask what is wanted if no question is
    /// open.
    fn pump(&mut self, store: &Store) {
        self.pump_answer();
        if self.open.is_some() {
            return;
        }
        let Some((want, app_name)) = self.wanted.take() else { return };
        if self.asked == Some(want) || (!want && !self.to_take_back()) {
            return;
        }
        if want && self.asked.is_none() && self.from_login {
            // The portal's autostart started this: it is on already.
            self.asked = Some(true);
            return;
        }
        self.asked = Some(want);
        match store.ask_portal(&app_name, want) {
            Ok(t) => self.open = Some((t, std::time::Instant::now())),
            Err(e) => gay_formats::note!("[notify] can't {} the notifications at login: {e}", if want { "turn on" } else { "turn off" }),
        }
    }

    /// Wait up to `most` for an open question's answer, so a daemon that
    /// ends doesn't take it with it.
    fn settle(&mut self, most: Duration) {
        let deadline = std::time::Instant::now() + most;
        while self.open.as_ref().is_some_and(|(t, _)| !t.is_finished()) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        self.pump_answer();
    }

    /// Take in the open question's answer, if it came.
    fn pump_answer(&mut self) {
        if self.open.as_ref().is_some_and(|(t, _)| t.is_finished())
            && let Some((t, _)) = self.open.take()
        {
            let _ = t.join();
        }
    }
}

/// This program's path (an AppImage's own), as a login entry can start it: a program replaced
/// while it runs (an update) is named by its old path, which the new one
/// usually has; a path that isn't UTF-8 or has a `%` in it (which desktops
/// don't start, though the spec allows it) can't be used.
fn program() -> io::Result<String> {
    // An AppImage runs from a mount that is gone at the next login.
    let exe = std::env::var_os("APPIMAGE").map(PathBuf::from).filter(|p| p.is_absolute() && p.exists()).map_or_else(std::env::current_exe, Ok)?;
    let exe = exe.to_str().ok_or_else(|| io::Error::other("the game's path is not UTF-8"))?;
    let exe = exe.strip_suffix(" (deleted)").filter(|p| std::path::Path::new(p).exists()).unwrap_or(exe);
    if exe.contains('%') {
        return Err(io::Error::other("the game's path has a % in it, which desktops don't start"));
    }
    Ok(exe.to_string())
}

/// The autostart file that starts `exe notify-daemon <id>` at login, for the
/// game titled `title`.
/// <https://specifications.freedesktop.org/desktop-entry-spec/latest/exec-variables.html>
fn desktop_entry(exe: &str, id: &str, title: &str) -> String {
    // A value is one line; `\` and the line breaks are escaped.
    let value = |v: &str| v.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t");
    // Exec: the program's path quoted, with `"`, `` ` ``, `$` and `\`
    // escaped inside the quotes and `%` doubled; then escaped as a value.
    let mut quoted = String::from('"');
    for c in exe.chars() {
        match c {
            '"' | '`' | '$' | '\\' => {
                quoted.push('\\');
                quoted.push(c);
            }
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    let title = if title.trim().is_empty() { id } else { title };
    format!(
        "[Desktop Entry]\nType=Application\nName={}\nComment={}\nExec={} notify-daemon {id}\nTryExec={}\nNoDisplay=true\nTerminal=false\nX-GNOME-Autostart-enabled=true\n",
        value(&format!("{title} notifications")),
        value(&format!("Shows {title}'s notifications that wait after a restart")),
        value(&quoted),
        value(exe),
    )
}

/// Start `gay notify-daemon <app-id>` from this program, in a process group
/// of its own so it outlasts the terminal and Ctrl+C. Its stderr goes to
/// `<app-id>.log` beside the file; it runs in `/`, so it holds no folder of
/// the game's busy.
fn spawn(store: &Store) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let failed = |e: io::Error| format!("can't start the notification daemon: {e}");
    // A program replaced while the game runs (an update) can't be started
    // again from its old path.
    let exe = std::env::current_exe().map_err(failed)?;
    let log = File::create(store.path("log")).map(Stdio::from).unwrap_or_else(|_| Stdio::null());
    let mut child = Command::new(exe)
        .arg("notify-daemon")
        .arg(&store.id)
        .current_dir("/")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log)
        .process_group(0)
        .spawn()
        .map_err(failed)?;
    // Wait for it on a thread, so one that stops while the game runs leaves
    // no zombie.
    let _ = std::thread::Builder::new().name("notify-daemon".into()).spawn(move || child.wait());
    Ok(())
}

/// `gay notify-daemon <app-id>`: show the game's waiting notes at their
/// time, then stop.
pub fn daemon(mut args: impl Iterator<Item = String>) -> anyhow::Result<()> {
    let id = args.next().unwrap_or_default();
    let from_login = args.next().as_deref() == Some("--login");
    let Some(store) = Store::for_app(&id) else {
        anyhow::bail!("usage: gay notify-daemon <app-id> [--login] (a reverse-DNS name, and a HOME to keep the schedule in)");
    };
    let lock = store.lock_file("lock")?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(std::fs::TryLockError::WouldBlock) => return Ok(()), // one runs already
        Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
    }
    let mut bus = super::linux::DBus::default();
    let Some(started_on) = bus.bus_id() else {
        anyhow::bail!("no session bus");
    };
    let gone = std::cell::Cell::new(false);
    let mut portal = Portal::new(&store, from_login);
    run(
        &store,
        &lock,
        &mut |n, replaces| {
            let r = bus.send_to(n, replaces);
            if r.is_err() {
                // The service may come back (a desktop that restarts it);
                // the session bus doesn't once the player logged out.
                bus = super::linux::DBus::default();
                if bus.bus_id().as_ref() != Some(&started_on) {
                    gone.set(true);
                }
            }
            r
        },
        &|| gone.get(),
        &mut portal,
    );
    portal.settle(Duration::from_secs(10));
    Ok(())
}

/// The daemon's loop: tick when the file changed or a note came due, until
/// none wait, the file can't be written or `gone` says the session ended.
/// `lock` is the daemon's own, given up before the file's.
fn run(store: &Store, lock: &File, show: &mut Show, gone: &dyn Fn() -> bool, portal: &mut Portal) {
    let seen = std::cell::Cell::new(None);
    let mut next = f64::NEG_INFINITY;
    // Give the lock up holding the file's, so a game adding a note then
    // starts a new daemon.
    let give_up = || {
        if store.edit_then(|_| {}, |_| drop(lock.unlock())).is_err() {
            let _ = lock.unlock();
        }
    };
    loop {
        if gone() {
            gay_formats::note!("[notify] the session ended: the rest wait for the game to run again");
            give_up();
            return;
        }
        if store.stamp() != seen.get() || now() >= next {
            let r = store.edit_then(
                |s| {
                    // An answer that came counts in what follows.
                    portal.pump_answer();
                    let t = tick(s, now(), show);
                    // Nothing waits but the portal still starts this at
                    // login, or hasn't answered: ask it off (below) and wait
                    // for it, looking again each time.
                    let t = if t == Tick::Done && portal.holds() { Tick::Wait(now() + LOOK_EVERY.as_secs_f64()) } else { t };
                    (t, s.at_login(), s.app_name.clone())
                },
                |(t, ..)| {
                    // Still holding the file's lock: a change after this is seen.
                    seen.set(store.stamp());
                    if *t == Tick::Done {
                        let _ = lock.unlock();
                    }
                },
            );
            // Once Done the lock is given up: a new daemon asks from here.
            if let Ok((t, on, name)) = &r
                && *t != Tick::Done
            {
                portal.want(store, *on, name);
            }
            match r.map(|(t, ..)| t) {
                Ok(Tick::Done) => return,
                Ok(Tick::Wait(at)) => next = at.min(now() + WAKE_EVERY),
                Err(e) => {
                    gay_formats::note!("[notify] {e}: stopping");
                    give_up();
                    return;
                }
            }
        }
        portal.pump(store);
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
        Waiting { id: id.into(), title: "Farm".into(), body: "Ready".into(), at, replaces: 0, owner: String::new() }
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
            login: false,
        };
        s.remember("due", 7, "bus :1.5".into());
        s.waiting[1].replaces = 4;
        s.waiting[1].owner = "bus :1.4".into();
        let mut shown = Vec::new();
        let mut show = |n: &Note, replaces: Option<(u32, &str)>| {
            shown.push((n.id.clone(), replaces.map(|(n, o)| (n, o.to_string())), n.app.name.clone()));
            if n.id == "fails" { Err("no service".into()) } else { Ok((9, "bus :1.6".to_string())) }
        };
        assert_eq!(tick(&mut s, now, &mut show), Tick::Wait(now + 60.0));
        assert_eq!(shown, vec![("due".into(), Some((7, "bus :1.5".into())), "Farm".into()), ("fails".into(), None, "Farm".into())], "one shown before is replaced, by the service that showed it");
        assert_eq!(s.waiting.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["later", "fails"], "one that failed waits for the next tick");
        assert_eq!(s.shown, vec![Shown { id: "due".into(), num: 9, owner: "bus :1.6".into() }]);
        s.waiting.retain(|w| w.id == "later");
        s.waiting[0].at = now;
        let mut replaced = None;
        tick(&mut s, now, &mut |_, r| {
            replaced = r.map(|(n, o)| (n, o.to_string()));
            Ok((10, "bus :1.6".into()))
        });
        assert_eq!(replaced, Some((4, "bus :1.4".into())), "a waiting note's own number comes with its service");
        assert_eq!(tick(&mut s, now, &mut |_, _| unreachable!()), Tick::Done);
    }

    #[test]
    fn reading_leaves_out_notes_without_an_id_time_or_number() {
        let v = json!({"app": "Farm", "waiting": [{"id": "crops", "at": 10.0}, {"at": 5.0}, {"id": "no-time"}], "shown": [{"id": "a", "num": 3}, {"id": "b"}]});
        let s = Schedule::from_json(&v).unwrap();
        assert_eq!(s.waiting.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["crops"]);
        assert_eq!(s.shown, vec![Shown { id: "a".into(), num: 3, owner: String::new() }]);
        assert_eq!(s.to_json()["version"], 1);
    }

    #[test]
    fn the_file_keeps_notes_and_goes_once_empty() {
        let d = tmp("file");
        let store = Store::in_dir(&d, "dev.example.farm");
        assert!(!store.exists());
        store.add(waiting("crops", 10.0), "Farm", false).unwrap();
        store.add(Waiting { body: "Replaced".into(), ..waiting("crops", 20.0) }, "Farm", false).unwrap();
        let s = store.read().unwrap();
        assert_eq!(s.app_name, "Farm");
        assert_eq!(s.waiting, vec![Waiting { body: "Replaced".into(), ..waiting("crops", 20.0) }]);
        assert_eq!(Schedule::from_json(&s.to_json()), Ok(s.clone()), "it reads back what it wrote");
        for i in 1..super::super::MAX_WAITING {
            store.add(waiting(&format!("n{i}"), 1.0), "Farm", false).unwrap();
        }
        assert!(store.add(waiting("one-too-many", 1.0), "Farm", false).is_err());
        store.add(waiting("crops", 30.0), "Farm", false).expect("replacing one isn't one more");
        store.edit(|s| s.waiting.clear()).unwrap();
        assert!(!store.exists(), "an empty schedule leaves no file");
        std::fs::write(d.join("dev.example.farm.json"), "not json").unwrap();
        assert_eq!(store.read().unwrap(), Schedule::default());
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
            Ok(())
        };
        let lock = store.lock_file("lock").unwrap();
        lock.lock().unwrap(); // a daemon runs
        store.add(waiting("a", now() + 0.2), "Farm", false).unwrap();
        assert_eq!(STARTS.load(std::sync::atomic::Ordering::SeqCst), 0);

        // The daemon shows it, gives up its lock and stops.
        let mut shown = Vec::new();
        run(
            &store,
            &lock,
            &mut |n, _| {
                shown.push(n.id.clone());
                Ok((3, ":1.2".into()))
            },
            &|| false,
            &mut Portal::new(&store, false),
        );
        assert_eq!(shown, ["a"]);
        let s = store.read().unwrap();
        assert!(s.waiting.is_empty() && s.shown.len() == 1);

        // With no daemon, adding one starts it, and so does the game running again.
        store.add(waiting("b", now() + 60.0), "Farm", false).unwrap();
        assert_eq!(STARTS.load(std::sync::atomic::Ordering::SeqCst), 1);
        store.resume();
        assert_eq!(STARTS.load(std::sync::atomic::Ordering::SeqCst), 2);

        // One that can't start leaves the note to the engine.
        store.start = |_| Err("no program".into());
        assert!(store.add(waiting("c", now() + 60.0), "Farm", false).is_err());
        assert_eq!(store.read().unwrap().waiting.iter().map(|w| w.id.as_str()).collect::<Vec<_>>(), ["b"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_cancel_while_the_daemon_waits_wins() {
        let d = tmp("cancel");
        let store = Store::in_dir(&d, "dev.example.farm");
        store.add(waiting("a", now() + 1.5), "Farm", false).unwrap();
        store.add(waiting("b", now() + 1.5), "Farm", false).unwrap();
        let lock = store.lock_file("lock").unwrap();
        lock.lock().unwrap();
        let s2 = store.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            s2.edit(|s| s.waiting.retain(|w| w.id != "a")).unwrap();
        });
        let mut shown = Vec::new();
        run(
            &store,
            &lock,
            &mut |n, _| {
                shown.push(n.id.clone());
                Ok((1, String::new()))
            },
            &|| false,
            &mut Portal::new(&store, false),
        );
        t.join().unwrap();
        assert_eq!(shown, ["b"]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_daemon_that_cant_write_the_file_stops_instead_of_showing_again() {
        let d = tmp("unwritable");
        let store = Store::in_dir(&d, "dev.example.farm");
        store.add(waiting("a", now() - 1.0), "Farm", false).unwrap();
        std::fs::create_dir_all(d.join("dev.example.farm.json.tmp")).unwrap();
        let lock = store.lock_file("lock").unwrap();
        lock.lock().unwrap();
        let mut shown = 0;
        run(
            &store,
            &lock,
            &mut |_, _| {
                shown += 1;
                Ok((1, String::new()))
            },
            &|| false,
            &mut Portal::new(&store, false),
        );
        assert_eq!(shown, 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_daemon_whose_session_ended_stops_and_leaves_the_notes() {
        let d = tmp("gone");
        let store = Store::in_dir(&d, "dev.example.farm");
        store.add(waiting("a", now() + 600.0), "Farm", false).unwrap();
        let lock = store.lock_file("lock").unwrap();
        lock.lock().unwrap();
        run(&store, &lock, &mut |_, _| unreachable!(), &|| true, &mut Portal::new(&store, false));
        assert_eq!(store.read().unwrap().waiting.len(), 1);
        assert!(store.lock_file("lock").unwrap().try_lock().is_ok(), "its lock is free for the next one");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn login_adds_an_autostart_file_while_notes_wait() {
        let d = tmp("login");
        let store = Store::in_dir(&d, "dev.example.farm");
        let entry = d.join("autostart/gay-engine-notify-dev.example.farm.desktop");
        store.add(waiting("a", now() + 60.0), "Farm", false).unwrap();
        assert!(!entry.exists(), "off at first");
        store.set_login(true).unwrap();
        let text = std::fs::read_to_string(&entry).unwrap();
        assert!(text.starts_with("[Desktop Entry]\nType=Application\nName=Farm notifications\n"), "{text}");
        assert!(text.contains(" notify-daemon dev.example.farm\n") && text.contains("\nTryExec=/"), "{text}");
        store.add(waiting("b", now() + 60.0), "Farm", true).unwrap();
        store.edit(|s| s.waiting.retain(|w| w.id != "a")).unwrap();
        assert!(entry.exists(), "one still waits");
        store.set_login(false).unwrap();
        assert!(!entry.exists(), "turned off");
        store.add(waiting("c", now() + 60.0), "Farm", true).unwrap();
        assert!(entry.exists());
        // The daemon shows the last ones: the file goes with them.
        store.edit(|s| tick(s, now() + 61.0, &mut |_, _| Ok((1, String::new())))).unwrap();
        assert!(!entry.exists(), "none wait");
        // Turning it on with nothing waiting writes nothing.
        store.set_login(true).unwrap();
        assert!(!entry.exists());
        // A schedule file lost or spoiled under the entry: the next edit
        // (the daemon at login, or the game turning it off) takes it away.
        store.add(waiting("d", now() + 60.0), "Farm", true).unwrap();
        assert!(entry.exists());
        std::fs::write(store.path("json"), "not json").unwrap();
        store.edit(|s| tick(s, now(), &mut |_, _| unreachable!())).unwrap();
        assert!(!entry.exists(), "spoiled file");
        store.add(waiting("e", now() + 60.0), "Farm", true).unwrap();
        std::fs::remove_file(store.path("json")).unwrap();
        store.set_login(false).unwrap();
        assert!(!entry.exists(), "lost file");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Inside Flatpak the daemon asks the portal on while notes wait and off
    /// once none do, and never for a game that didn't turn `login` on.
    #[test]
    fn the_daemon_asks_the_portal_only_for_login() {
        let Some((_one, _portal, asked)) = super::super::linux::tests::fake_portal(0) else {
            gay_test_skip::skip("session-bus", "no private session bus");
            return;
        };
        let d = tmp("portal");
        let mut store = Store::in_dir(&d, "dev.example.farm");
        store.login = Login::Portal;
        let lock = store.lock_file("lock").unwrap();
        let ran = |login: bool, from_login: bool| {
            lock.try_lock().unwrap();
            if login {
                store.add(waiting("a", now() + 0.2), "Farm", true).unwrap();
            }
            run(&store, &lock, &mut |_, _| Ok((1, ":1.2".into())), &|| false, &mut Portal::new(&store, from_login));
            let said: Vec<String> = asked.lock().unwrap().drain(..).map(|o| o["autostart"].clone()).collect();
            said
        };
        let on_then_off = ran(true, false);
        assert_eq!(on_then_off.len(), 2, "{on_then_off:?}");
        assert!(on_then_off[0].contains("true") && on_then_off[1].contains("false"), "{on_then_off:?}");
        assert!(!d.join("autostart").exists(), "no autostart file inside Flatpak");
        store.add(waiting("b", now() + 0.2), "Farm", false).unwrap();
        assert_eq!(ran(false, false), Vec::<String>::new(), "login off: never asked");
        // Started at login with nothing left (a lost file): taken back.
        let taken_back = ran(false, true);
        assert!(taken_back.len() == 1 && taken_back[0].contains("false"), "{taken_back:?}");
        // Started at login with notes waiting: on already, so only off is
        // asked, once they have shown.
        let at_login = ran(true, true);
        assert!(at_login.len() == 1 && at_login[0].contains("false"), "{at_login:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A question the player hasn't answered doesn't hold up the notes, and
    /// off is asked once it is answered.
    #[test]
    fn an_open_portal_question_holds_nothing_up() {
        let Some((_one, _portal, asked)) = super::super::linux::tests::fake_portal(0) else {
            gay_test_skip::skip("session-bus", "no private session bus");
            return;
        };
        let d = tmp("portal-open");
        let mut store = Store::in_dir(&d, "dev.example.farm");
        store.login = Login::Portal;
        let lock = store.lock_file("lock").unwrap();
        lock.try_lock().unwrap();
        store.add(waiting("a", now() + 0.2), "Farm", true).unwrap();
        let mut portal = Portal::new(&store, false);
        // The on question, as if the player were still looking at it.
        portal.asked = Some(true);
        let answered_at = std::time::Instant::now() + Duration::from_secs(3);
        portal.open = Some((std::thread::spawn(move || std::thread::sleep(answered_at - std::time::Instant::now())), std::time::Instant::now()));
        let started = std::time::Instant::now();
        let mut shown_after = None;
        run(
            &store,
            &lock,
            &mut |_, _| {
                shown_after = Some(started.elapsed());
                Ok((1, ":1.2".into()))
            },
            &|| false,
            &mut portal,
        );
        assert!(shown_after.unwrap() < Duration::from_secs(2), "shown while the question was open: {shown_after:?}");
        assert!(started.elapsed() >= Duration::from_secs(3), "waited for the answer");
        let said: Vec<String> = asked.lock().unwrap().iter().map(|o| o["autostart"].clone()).collect();
        assert!(said.len() == 1 && said[0].contains("false"), "off once, after the answer: {said:?}");
        assert!(lock.try_lock().is_ok(), "the lock is given up");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn autostart_entries_quote_the_program() {
        let e = desktop_entry("/opt/My Game/50% \"off\"/$gay\\x", "dev.example.farm", "Farm\nDays");
        assert_eq!(
            e,
            "[Desktop Entry]\nType=Application\nName=Farm\\nDays notifications\nComment=Shows Farm\\nDays's notifications that wait after a restart\nExec=\"/opt/My Game/50%% \\\\\"off\\\\\"/\\\\$gay\\\\\\\\x\" notify-daemon dev.example.farm\nTryExec=/opt/My Game/50% \"off\"/$gay\\\\x\nNoDisplay=true\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
        );
        assert!(desktop_entry("/g", "dev.example.farm", " ").contains("Name=dev.example.farm notifications\n"));
    }
}
