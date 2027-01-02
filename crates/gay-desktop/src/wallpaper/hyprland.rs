//! Which windows are on a screen, from Hyprland's IPC: one socket answers questions, the other says
//! that something happened (<https://wiki.hypr.land/IPC/>).

use crate::load::{Json, load};
use serde_json::Value;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A compositor that takes longer to answer is stuck, and the game goes on without the answer.
const ANSWER: Duration = Duration::from_millis(500);

pub(super) struct Hyprland {
    dir: PathBuf,
    events: UnixStream,
}

impl Hyprland {
    /// The Hyprland this program runs in, if it does.
    pub fn open() -> Option<Hyprland> {
        let sig = std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?;
        Self::at(Path::new(&std::env::var_os("XDG_RUNTIME_DIR")?).join("hypr").join(sig))
    }

    fn at(dir: PathBuf) -> Option<Hyprland> {
        let events = UnixStream::connect(dir.join(".socket2.sock")).ok()?;
        events.set_nonblocking(true).ok()?;
        Some(Hyprland { dir, events })
    }

    /// Readable when something happened.
    pub fn fd(&self) -> BorrowedFd<'_> {
        self.events.as_fd()
    }

    /// Whether something happened since the last call; None when the socket closed.
    pub fn changed(&mut self) -> Option<bool> {
        let (mut any, mut buf) = (false, [0; 4096]);
        loop {
            match self.events.read(&mut buf) {
                Ok(0) => return None,
                Ok(_) => any = true,
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Some(any),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
    }

    fn ask(&self, what: &str) -> Option<Value> {
        let mut s = UnixStream::connect(self.dir.join(".socket.sock")).ok()?;
        s.set_read_timeout(Some(ANSWER)).ok()?;
        s.set_write_timeout(Some(ANSWER)).ok()?;
        s.write_all(what.as_bytes()).ok()?;
        let mut answer = vec![];
        s.read_to_end(&mut answer).ok()?;
        Some(load::<Json>(&answer).ok()?.0)
    }

    /// Whether a window is on the screen named `screen`. No answer counts as no window.
    pub fn has_window(&self, screen: &str) -> bool {
        match (self.ask("j/monitors"), self.ask("j/workspaces")) {
            (Some(m), Some(w)) => has_window(&m, &w, screen),
            _ => false,
        }
    }
}

/// A screen shows its active workspace, and over it a special one (named "" when there is none).
/// Since Hyprland 0.57 only numbered workspaces have an id, so two without one are told apart by name.
fn has_window(monitors: &Value, workspaces: &Value, screen: &str) -> bool {
    let all = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let Some(m) = all(monitors).into_iter().find(|m| m["name"] == screen) else { return false };
    let shown = [&m["activeWorkspace"], &m["specialWorkspace"]].map(|s| (&s["name"], &s["id"]));
    all(workspaces).iter().any(|w| {
        let named = w["name"].as_str().is_some_and(|n| !n.is_empty());
        named && shown.contains(&(&w["name"], &w["id"])) && w["windows"].as_u64().unwrap_or(0) > 0
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn monitors(active: Value, special: Value) -> Value {
        json!([{"name": "DP-1", "activeWorkspace": active, "specialWorkspace": special},
               {"name": "DP-2", "activeWorkspace": {"id": 7, "name": "7"}, "specialWorkspace": {"name": ""}}])
    }

    #[test]
    fn a_window_counts_on_the_screen_that_shows_it() {
        let space = |id: i64| json!({"id": id, "name": id.to_string()});
        let none = || json!({"address": "", "type": "", "name": ""});
        let w = json!([{"id": 1, "name": "1", "windows": 0}, {"id": 2, "name": "2", "windows": 3}, {"id": 7, "name": "7", "windows": 1},
                       {"name": "special:magic", "windows": 1}, {"name": "notes", "windows": 1}, {"name": "empty", "windows": 0}]);
        assert!(!has_window(&monitors(space(1), none()), &w, "DP-1"), "an empty workspace");
        assert!(has_window(&monitors(space(2), none()), &w, "DP-1"));
        assert!(has_window(&monitors(space(1), json!({"name": "special:magic"})), &w, "DP-1"), "a special workspace over an empty one");
        assert!(has_window(&monitors(json!({"name": "notes"}), none()), &w, "DP-1"), "a named workspace");
        assert!(!has_window(&monitors(json!({"name": "empty"}), none()), &w, "DP-1"));
        assert!(has_window(&monitors(space(1), none()), &w, "DP-2"));
        assert!(!has_window(&monitors(space(2), none()), &w, "DP-3"), "an unknown screen");
        assert!(!has_window(&json!("?"), &json!(null), "DP-1"));
    }

    #[test]
    fn the_ids_of_hyprland_before_0_57_work_too() {
        let w = json!([{"id": 1, "name": "1", "windows": 0}, {"id": -98, "name": "special:magic", "windows": 1}]);
        let m = |special: Value| monitors(json!({"id": 1, "name": "1"}), special);
        assert!(has_window(&m(json!({"id": -98, "name": "special:magic"})), &w, "DP-1"));
        assert!(!has_window(&m(json!({"id": 0, "name": ""})), &w, "DP-1"));
    }

    #[test]
    fn asks_over_the_sockets_and_notices_events() {
        use std::os::unix::net::UnixListener;
        // A socket's path has to be short.
        let dir = gay_test_tmp::dir().join(format!("hy{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (asks, events) = (UnixListener::bind(dir.join(".socket.sock")).unwrap(), UnixListener::bind(dir.join(".socket2.sock")).unwrap());
        let mut h = Hyprland::at(dir.clone()).unwrap();
        let (mut out, _) = events.accept().unwrap();
        assert_eq!(h.changed(), Some(false));
        out.write_all(b"workspace>>2\n").unwrap();
        assert_eq!(h.changed(), Some(true));
        let answers = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut s, _) = asks.accept().unwrap();
                let mut b = [0; 64];
                let n = s.read(&mut b).unwrap();
                let a = if &b[..n] == b"j/monitors" { monitors(json!({"id": 2, "name": "2"}), json!({"name": ""})) } else { json!([{"id": 2, "name": "2", "windows": 1}]) };
                s.write_all(a.to_string().as_bytes()).unwrap();
            }
        });
        assert!(h.has_window("DP-1"));
        answers.join().unwrap();
        assert!(!h.has_window("DP-1"), "nobody answers any more");
        drop(out);
        assert_eq!(h.changed(), None);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
