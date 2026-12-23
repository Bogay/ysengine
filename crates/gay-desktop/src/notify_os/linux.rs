//! Notifications on Linux and the BSDs: the freedesktop notification service
//! (`org.freedesktop.Notifications` on the session bus), which GNOME, KDE,
//! dunst, mako and the others carry out. Wayland has no notification
//! protocol of its own; this is the one desktops use there too.
//!
//! The service has no schedule, so an `in` of a second or more goes to the
//! game's schedule file and its daemon ([`super::later`]), which show it
//! even after the game has closed (`schedule: system`); without a place for
//! that file it waits in the engine while the game runs (`running`).
//! <https://specifications.freedesktop.org/notification-spec/latest/protocol.html>

use super::later::{self, Store, Waiting};
use super::{App, Backend, Note, Status};
use std::collections::HashMap;
use std::time::Duration;
use zbus::blocking::Connection;
use zbus::blocking::connection::Builder;
use zbus::zvariant::Value;

const DEST: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
/// A service that takes longer than this to answer is given up on, so one
/// that hangs doesn't hold up every later notification.
const TIMEOUT: Duration = Duration::from_secs(5);
/// Remember at most this many ids shown (to replace or close them); past it
/// the oldest are forgotten, and showing one of those again shows a new one.
const MAX_SHOWN: usize = 256;
/// A shorter `in` waits in the engine: the daemon looks at its file only
/// every [`later::LOOK_EVERY`].
const SOONEST: f64 = 1.0;

#[derive(Default)]
pub struct DBus {
    conn: Option<Connection>,
    /// Said once: no session bus.
    failed: bool,
    /// The service's number for each id shown, to replace or close it, and
    /// the service that gave it ([`DBus::service`]).
    shown: HashMap<String, (u32, String)>,
    /// The order the ids in `shown` were last shown in, oldest first.
    order: std::collections::VecDeque<String>,
    /// The game's schedule file, looked up the first time it's needed
    /// (None inside: no place for it).
    store: Option<Option<Store>>,
    /// The session bus's id, asked once per connection.
    bus_id: Option<String>,
    /// The game turned `login` on in this run.
    login: bool,
}

impl DBus {
    fn conn(&mut self) -> Option<&Connection> {
        if self.conn.is_none() && !self.failed {
            match Builder::session().map(|b| b.method_timeout(TIMEOUT)).and_then(|b| b.build()) {
                Ok(c) => self.conn = Some(c),
                Err(e) => {
                    gay_formats::note!("[notify] no session bus: {e}");
                    self.failed = true;
                }
            }
        }
        self.conn.as_ref()
    }

    /// The session bus's id (a new one for each login), or None without one.
    pub fn bus_id(&mut self) -> Option<String> {
        if self.bus_id.is_none() {
            let c = self.conn()?;
            let m = c.call_method(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"), "GetId", &()).ok()?;
            self.bus_id = m.body().deserialize::<String>().ok();
        }
        self.bus_id.clone()
    }

    /// The notification service running now, as [`later::Shown::owner`]
    /// names it: the bus's id and the service's unique name on it, which no
    /// other service on that bus gets.
    pub fn service(&mut self) -> Option<String> {
        let bus = self.bus_id()?;
        let c = self.conn()?;
        let m = c.call_method(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"), "GetNameOwner", &(DEST,)).ok()?;
        Some(format!("{bus} {}", m.body().deserialize::<String>().ok()?))
    }

    /// [`DBus::send`], replacing the notification `replaces` names only if
    /// the service that numbered it is the one running now: another's
    /// number may name another program's notification.
    pub fn send_to(&mut self, n: &Note, replaces: Option<(u32, &str)>) -> Result<(u32, String), String> {
        let num = match replaces {
            Some((num, owner)) if self.service().as_deref() == Some(owner) => num,
            _ => 0,
        };
        self.send(n, num)
    }

    /// Show `n` now, replacing the service's notification numbered
    /// `replaces` (0: none): the service's number for it, and the service
    /// ([`DBus::service`]).
    pub fn send(&mut self, n: &Note, replaces: u32) -> Result<(u32, String), String> {
        let Some(c) = self.conn() else { return Err(format!("{} not shown: no session bus", n.id)) };
        let actions: Vec<&str> = Vec::new();
        let hints: HashMap<&str, Value> = HashMap::from([("urgency", Value::U8(1))]);
        let m = c
            .call_method(Some(DEST), PATH, Some(DEST), "Notify", &(n.app.name.as_str(), replaces, "", n.title.as_str(), n.body.as_str(), actions, hints, -1i32))
            .map_err(|e| format!("{} not shown: {e}", n.id))?;
        let num: u32 = m.body().deserialize().map_err(|e| format!("{}: {e}", n.id))?;
        let sender = m.header().sender().map(|s| s.to_string()).unwrap_or_default();
        let owner = format!("{} {sender}", self.bus_id().unwrap_or_default());
        Ok((num, owner))
    }

    /// The game's schedule file; the first time, start its daemon if notes
    /// wait from an earlier run.
    fn store(&mut self, app: &App) -> Option<&Store> {
        if self.store.is_none() {
            let s = Store::for_app(&app.id);
            if let Some(s) = &s {
                s.resume();
            }
            self.store = Some(s);
        }
        self.store.as_ref().and_then(Option::as_ref)
    }

    /// Take `id`'s note (or all, for None) out of the schedule file: the
    /// service's numbers for the ones the daemon showed, from the service
    /// running now.
    fn unschedule(&mut self, id: Option<&str>, app: &App) -> Vec<u32> {
        let Some(store) = self.store(app).filter(|s| s.exists()).cloned() else { return Vec::new() };
        let edited = store.edit(|s| {
            let ours = |x: &str| id.is_none_or(|id| id == x);
            s.waiting.retain(|w| !ours(&w.id));
            let (gone, kept) = std::mem::take(&mut s.shown).into_iter().partition(|x| ours(&x.id));
            s.shown = kept;
            gone
        });
        let gone: Vec<later::Shown> = match edited {
            Ok(g) => g,
            Err(e) => {
                gay_formats::note!("[notify] {e}");
                return Vec::new();
            }
        };
        if gone.is_empty() {
            return Vec::new();
        }
        let service = self.service();
        gone.into_iter().filter(|x| service.as_deref() == Some(x.owner.as_str())).map(|x| x.num).collect()
    }
}

impl DBus {
    fn remember(&mut self, id: &str, num: u32, owner: String) {
        self.order.retain(|i| i != id);
        self.order.push_back(id.to_string());
        self.shown.insert(id.to_string(), (num, owner));
        while self.order.len() > MAX_SHOWN {
            if let Some(old) = self.order.pop_front() {
                self.shown.remove(&old);
            }
        }
    }
}

impl Backend for DBus {
    fn login(&mut self, on: bool, app: &App) {
        self.login = on;
        if let Some(store) = self.store(app)
            && let Err(e) = store.set_login(on)
        {
            gay_formats::note!("[notify] {e}");
        }
    }

    fn status(&mut self, app: &App) -> Status {
        let Some(c) = self.conn() else { return Status::NONE };
        match c.call_method(Some(DEST), PATH, Some(DEST), "GetServerInformation", &()) {
            Ok(_) => Status { allowed: true, schedule: if self.store(app).is_some() { "system" } else { "running" } },
            Err(e) => {
                gay_formats::note!("[notify] no notification service: {e}");
                Status::NONE
            }
        }
    }

    fn show(&mut self, n: &Note) -> Result<(), String> {
        // One the daemon showed, or still waiting there, is replaced too.
        let from_daemon = self.unschedule(Some(&n.id), &n.app).pop().unwrap_or(0);
        let replaces = if from_daemon != 0 { from_daemon } else { self.shown.get(&n.id).map_or(0, |s| s.0) };
        let (num, owner) = self.send(n, replaces)?;
        self.remember(&n.id, num, owner);
        Ok(())
    }

    fn schedule(&mut self, n: &Note, secs: f64) -> Option<Result<(), String>> {
        if secs < SOONEST {
            // It waits in the engine: one with its id waiting in the file
            // mustn't show after it.
            if let Some(store) = self.store(&n.app).filter(|s| s.exists())
                && let Err(e) = store.edit(|s| s.waiting.retain(|w| w.id != n.id))
            {
                gay_formats::note!("[notify] {e}");
            }
            return None;
        }
        let (replaces, owner) = self.shown.get(&n.id).cloned().unwrap_or_default();
        let w = Waiting { id: n.id.clone(), title: n.title.clone(), body: n.body.clone(), at: later::now() + secs, replaces, owner };
        let login = self.login;
        let store = self.store(&n.app)?;
        Some(store.add(w, &n.app.name, login).map_err(|e| format!("{} not scheduled: {e}", n.id)))
    }

    fn close(&mut self, id: Option<&str>, app: &App) {
        let mut nums: Vec<u32> = match id {
            Some(id) => {
                self.order.retain(|i| i != id);
                self.shown.remove(id).into_iter().map(|s| s.0).collect()
            }
            None => {
                self.order.clear();
                self.shown.drain().map(|(_, s)| s.0).collect()
            }
        };
        for n in self.unschedule(id, app) {
            if !nums.contains(&n) {
                nums.push(n);
            }
        }
        let Some(c) = self.conn() else { return };
        for num in nums {
            // A notification the player already dismissed is no error worth
            // saying; a service that stopped answering is not asked again.
            let asked = std::time::Instant::now();
            if c.call_method(Some(DEST), PATH, Some(DEST), "CloseNotification", &(num,)).is_err() && asked.elapsed() >= TIMEOUT {
                gay_formats::note!("[notify] the notification service doesn't answer");
                break;
            }
        }
    }
}

/// Where the portal answers a request with `token` from the connection
/// named `unique` (`:1.42` asks at `.../request/1_42/<token>`).
fn request_path(unique: &str, token: &str) -> String {
    format!("/org/freedesktop/portal/desktop/request/{}/{token}", unique.trim_start_matches(':').replace('.', "_"))
}

/// The portal's answer to [`request_background`]: 0 when it was granted
/// (1 the player said no, 2 another failure), and whether autostart is on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Answer {
    pub code: u32,
    pub autostart: bool,
}

/// Ask the Background portal (inside Flatpak) to let this app run in the
/// background, and to start `commandline` at the player's next login
/// (`autostart`) or not. The portal may ask the player first, and drops the
/// question if the asker leaves the bus, so a thread keeps this connection
/// and waits for the answer; it ends with the answer (None if the bus went
/// away first).
/// <https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Background.html>
pub fn request_background(reason: &str, autostart: bool, commandline: &[String]) -> Result<std::thread::JoinHandle<Option<Answer>>, String> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let e = |e: zbus::Error| e.to_string();
    let c = Builder::session().map(|b| b.method_timeout(TIMEOUT)).and_then(|b| b.build()).map_err(e)?;
    let token = format!("gay{}_{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    // Where the answer comes from, listened to before asking so it can't be
    // missed.
    let path = request_path(c.unique_name().ok_or("no name on the session bus")?, &token);
    let rule = zbus::MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface("org.freedesktop.portal.Request")
        .and_then(|b| b.member("Response"))
        .and_then(|b| b.path(path))
        .map_err(e)?
        .build();
    let answers = zbus::blocking::MessageIterator::for_match_rule(rule, &c, Some(1)).map_err(e)?;
    let options: HashMap<&str, Value> = HashMap::from([
        ("handle_token", Value::from(token.as_str())),
        ("reason", Value::from(reason)),
        ("autostart", Value::from(autostart)),
        ("commandline", Value::from(commandline.to_vec())),
        ("dbus-activatable", Value::from(false)),
    ]);
    c.call_method(Some("org.freedesktop.portal.Desktop"), "/org/freedesktop/portal/desktop", Some("org.freedesktop.portal.Background"), "RequestBackground", &("", options))
        .map_err(e)?;
    std::thread::Builder::new()
        .name("notify-portal".into())
        .spawn(move || {
            let _keep = c;
            answers.filter_map(Result::ok).find_map(|m| {
                let (code, results) = m.body().deserialize::<(u32, HashMap<String, zbus::zvariant::OwnedValue>)>().ok()?;
                let autostart = results.get("autostart").and_then(|v| v.downcast_ref::<bool>().ok()).unwrap_or(false);
                Some(Answer { code, autostart })
            })
        })
        .map_err(|e| e.to_string())
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Against the session's notification service, when there is one (none
    /// in CI): `dbus-run-session` with a notification daemon runs it.
    #[test]
    fn shows_replaces_and_closes_on_the_session_bus() {
        let dir = std::env::temp_dir().join(format!("gay-notify-bus-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::in_dir(&dir, "dev.example.farm");
        let mut b = DBus { store: Some(Some(store.clone())), ..DBus::default() };
        let app = App { name: "Farm".into(), id: "dev.example.farm".into() };
        if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() || !b.status(&app).allowed {
            gay_test_skip::skip("notify-service", "no notification service on the session bus");
            return;
        }
        assert_eq!(b.status(&app).schedule, "system");
        let note = |body: &str| Note { id: "crops".into(), title: "Farm".into(), body: body.into(), app: app.clone() };
        b.show(&note("Ready")).unwrap();
        let first = b.shown["crops"].0;
        b.show(&note("Replaced")).unwrap();
        assert_eq!(b.shown["crops"].0, first, "the same id replaces the notification");
        b.close(Some("crops"), &app);
        assert!(b.shown.is_empty());

        // An `in` goes to the file; what the daemon shows from it, a cancel
        // from the game takes back.
        assert!(b.schedule(&note("Later"), 0.5).is_none(), "a short one waits in the engine");
        b.schedule(&note("Later"), 3600.0).unwrap().unwrap();
        assert_eq!(store.edit(|s| s.waiting.len()).unwrap(), 1);
        let mut daemon = DBus::default();
        store
            .edit(|s| {
                s.waiting[0].at = later::now();
                later::tick(s, later::now(), &mut |n, r| daemon.send_to(n, r))
            })
            .unwrap();
        let shown = store.edit(|s| s.shown.clone()).unwrap();
        assert_eq!(shown.len(), 1);
        assert_eq!(Some(shown[0].owner.clone()), b.service(), "the bus's id and the service's name");
        let (again, _) = b.send_to(&note("Again"), Some((shown[0].num, "another-bus :1.0"))).unwrap();
        assert_ne!(again, shown[0].num, "a number from another service replaces nothing");
        b.close(Some("crops"), &app);
        b.schedule(&note("Later"), 3600.0).unwrap().unwrap();
        store.edit(|s| later::tick(s, s.waiting[0].at, &mut |n, r| daemon.send_to(n, r))).unwrap();
        let shown = store.edit(|s| s.shown.clone()).unwrap();
        assert_eq!(b.unschedule(Some("crops"), &app), vec![shown[0].num], "the service that showed it is the one running");
        assert!(!store.exists(), "nothing left in the file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A stand-in Background portal on the session bus, which keeps what it
    /// was asked and answers as the real one does. None when the bus has no
    /// room for it (no bus, or a real portal: never asked from a test).
    pub(in super::super) type Asked = std::sync::Arc<std::sync::Mutex<Vec<HashMap<String, String>>>>;

    struct FakePortal {
        asked: Asked,
        answer: u32,
    }

    #[zbus::interface(name = "org.freedesktop.portal.Background")]
    impl FakePortal {
        async fn request_background(
            &self,
            #[zbus(header)] header: zbus::message::Header<'_>,
            #[zbus(connection)] conn: &zbus::Connection,
            _parent: String,
            options: HashMap<String, zbus::zvariant::OwnedValue>,
        ) -> zbus::zvariant::OwnedObjectPath {
            let shown = options.iter().map(|(k, v)| (k.clone(), format!("{:?}", **v))).collect();
            self.asked.lock().unwrap().push(shown);
            let sender = header.sender().map(|s| s.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
            let token = options.get("handle_token").and_then(|v| v.downcast_ref::<String>().ok()).unwrap_or_default();
            let autostart = options.get("autostart").and_then(|v| v.downcast_ref::<bool>().ok()).unwrap_or(false);
            let path = format!("/org/freedesktop/portal/desktop/request/{sender}/{token}");
            let results: HashMap<&str, Value> = HashMap::from([("background", Value::from(self.answer == 0)), ("autostart", Value::from(self.answer == 0 && autostart))]);
            let _ = conn.emit_signal(header.sender().map(|s| s.as_str()), path.as_str(), "org.freedesktop.portal.Request", "Response", &(self.answer, results)).await;
            zbus::zvariant::OwnedObjectPath::try_from(path).unwrap()
        }
    }

    /// One stand-in at a time: tests run side by side.
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

    pub(in super::super) fn fake_portal(answer: u32) -> Option<(std::sync::MutexGuard<'static, ()>, Connection, Asked)> {
        use zbus::fdo::{RequestNameFlags, RequestNameReply};
        std::env::var_os("DBUS_SESSION_BUS_ADDRESS")?;
        let one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let asked = Asked::default();
        let c = Builder::session().ok()?.serve_at("/org/freedesktop/portal/desktop", FakePortal { asked: std::sync::Arc::clone(&asked), answer }).ok()?.build().ok()?;
        // A desktop's bus can start the real portal: leave it alone.
        let names = zbus::blocking::fdo::DBusProxy::new(&c).ok()?.list_activatable_names().ok()?;
        if names.iter().any(|n| n.as_str() == "org.freedesktop.portal.Desktop") {
            return None;
        }
        // The bus frees the name a moment after the last test's stand-in is
        // dropped, so a taken name is asked for again.
        let until = std::time::Instant::now() + TIMEOUT;
        loop {
            match c.request_name_with_flags("org.freedesktop.portal.Desktop", RequestNameFlags::DoNotQueue.into()) {
                Ok(RequestNameReply::PrimaryOwner) => return Some((one, c, asked)),
                Err(zbus::Error::NameTaken) if std::time::Instant::now() < until => std::thread::sleep(Duration::from_millis(5)),
                _ => return None,
            }
        }
    }

    #[test]
    fn the_portal_answers_where_the_spec_says() {
        assert_eq!(request_path(":1.42", "gay7_0"), "/org/freedesktop/portal/desktop/request/1_42/gay7_0");
    }

    /// Against a stand-in portal on a private bus (`dbus-run-session`); a
    /// desktop's real portal is left alone.
    #[test]
    fn asks_the_background_portal_and_hears_its_answer() {
        let Some((_one, portal, asked)) = fake_portal(0) else {
            gay_test_skip::skip("session-bus", "no private session bus");
            return;
        };
        let cmd = ["/app/bin/gay".to_string(), "notify-daemon".into(), "dev.example.farm".into()];
        let answer = request_background("Shows Farm's notifications", true, &cmd).unwrap().join().unwrap();
        assert_eq!(answer, Some(Answer { code: 0, autostart: true }));
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 1);
        assert!(asked[0]["autostart"].contains("true"), "{:?}", asked[0]);
        assert!(asked[0]["commandline"].contains("notify-daemon") && asked[0]["commandline"].contains("dev.example.farm"), "{:?}", asked[0]);
        assert!(asked[0]["reason"].contains("Farm"));
        assert!(asked[0].contains_key("handle_token"));
        drop(portal);
    }

}
