//! Notifications on Linux and the BSDs: the freedesktop notification service
//! (`org.freedesktop.Notifications` on the session bus), which GNOME, KDE,
//! dunst, mako and the others carry out. Wayland has no notification
//! protocol of its own; this is the one desktops use there too.
//!
//! The service has no schedule, so `in` waits in the engine while the game
//! runs (`schedule: running`).
//! <https://specifications.freedesktop.org/notification-spec/latest/protocol.html>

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

#[derive(Default)]
pub struct DBus {
    conn: Option<Connection>,
    /// Said once: no session bus.
    failed: bool,
    /// The service's number for each id shown, to replace or close it.
    shown: HashMap<String, u32>,
    /// The order the ids in `shown` were last shown in, oldest first.
    order: std::collections::VecDeque<String>,
}

impl DBus {
    fn conn(&mut self) -> Option<&Connection> {
        if self.conn.is_none() && !self.failed {
            match Builder::session().map(|b| b.method_timeout(TIMEOUT)).and_then(|b| b.build()) {
                Ok(c) => self.conn = Some(c),
                Err(e) => {
                    eprintln!("[notify] no session bus: {e}");
                    self.failed = true;
                }
            }
        }
        self.conn.as_ref()
    }
}

impl Backend for DBus {
    fn status(&mut self, _: &App) -> Status {
        let Some(c) = self.conn() else { return Status::NONE };
        match c.call_method(Some(DEST), PATH, Some(DEST), "GetServerInformation", &()) {
            Ok(_) => Status { allowed: true, schedule: "running" },
            Err(e) => {
                eprintln!("[notify] no notification service: {e}");
                Status::NONE
            }
        }
    }

    fn show(&mut self, n: &Note) -> Result<(), String> {
        let replaces = self.shown.get(&n.id).copied().unwrap_or(0);
        let Some(c) = self.conn() else { return Err(format!("{} not shown: no session bus", n.id)) };
        let actions: Vec<&str> = Vec::new();
        let hints: HashMap<&str, Value> = HashMap::from([("urgency", Value::U8(1))]);
        let m = c
            .call_method(Some(DEST), PATH, Some(DEST), "Notify", &(n.app.name.as_str(), replaces, "", n.title.as_str(), n.body.as_str(), actions, hints, -1i32))
            .map_err(|e| format!("{} not shown: {e}", n.id))?;
        let num: u32 = m.body().deserialize().map_err(|e| format!("{}: {e}", n.id))?;
        self.order.retain(|i| i != &n.id);
        self.order.push_back(n.id.clone());
        self.shown.insert(n.id.clone(), num);
        while self.order.len() > MAX_SHOWN {
            if let Some(old) = self.order.pop_front() {
                self.shown.remove(&old);
            }
        }
        Ok(())
    }

    fn close(&mut self, id: Option<&str>, _: &App) {
        let nums: Vec<u32> = match id {
            Some(id) => {
                self.order.retain(|i| i != id);
                self.shown.remove(id).into_iter().collect()
            }
            None => {
                self.order.clear();
                self.shown.drain().map(|(_, n)| n).collect()
            }
        };
        let Some(c) = self.conn() else { return };
        for num in nums {
            // A notification the player already dismissed is no error worth
            // saying; a service that stopped answering is not asked again.
            let asked = std::time::Instant::now();
            if c.call_method(Some(DEST), PATH, Some(DEST), "CloseNotification", &(num,)).is_err() && asked.elapsed() >= TIMEOUT {
                eprintln!("[notify] the notification service doesn't answer");
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against the session's notification service, when there is one (none
    /// in CI): `dbus-run-session` with a notification daemon runs it.
    #[test]
    fn shows_replaces_and_closes_on_the_session_bus() {
        let mut b = DBus::default();
        let app = App { name: "Farm".into(), id: "dev.example.farm".into() };
        if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() || !b.status(&app).allowed {
            eprintln!("skip: no notification service");
            return;
        }
        let note = |body: &str| Note { id: "crops".into(), title: "Farm".into(), body: body.into(), app: app.clone() };
        b.show(&note("Ready")).unwrap();
        let first = b.shown["crops"];
        b.show(&note("Replaced")).unwrap();
        assert_eq!(b.shown["crops"], first, "the same id replaces the notification");
        b.close(Some("crops"), &app);
        assert!(b.shown.is_empty());
    }
}
