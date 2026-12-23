//! Games in windows of their own: `{"game" "open" "id" .. "pack" hash
//! "allow" [..] "display" "window"}` (the prelude's `launch`) runs a game
//! package the game downloaded (`http` `"as" "pack" "game" true`,
//! crates/gay-packages/src/runtime_packs.rs) in a process of its own, `gay run <kept
//! folder> --sandboxed --allow ..` (crates/gay-core/src/sandbox.rs). Hosted games in a
//! viewport are src/host.rs; [`crate::host::Hosts`] hands these on here, and
//! both report in `input.games`.
//!
//! - Only a game package this game loaded (kept on this machine, with the
//!   engine's signature verdict, and mounted by this game), never a path.
//! - `"allow"` is a list of `--allow` words (`"net"`, `"notify"`,
//!   `"http=api.example.com"`, ...) or `"all"` (no limits; the storage stays
//!   the sandbox's, crates/gay-packages/src/sandbox_storage.rs `Storage`).
//! - One at a time per game (its signer and id, else its hash): opening one
//!   that runs in another window answers `"already"` with that window's id.
//! - It keeps its own window, clock and input. The game that opened it
//!   talks to it over its stdin and stdout (src/window_link.rs): `send`,
//!   `pause`, `play`, `state` and `close` reach it, and its `to-host`
//!   messages come back.
//! - `input.games.<id>` = `{"display" "window" "status"
//!   "running"|"paused"|"exited"|"failed" "code" n "error" why "messages"
//!   [..] "state" s}` (`error`: the end of what it printed to stderr, when
//!   it failed).
//! - It ends with the game that opened it: it reads its stdin, which only
//!   that game holds, and leaves when that closes, on every system.
//! - A sandboxed game can't open windows, an online game drops it (every
//!   machine runs the same update), and replays, `shot` and hosted games only
//!   print `[launch]`.

use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

/// Set in a launched game's environment: it reads requests on its stdin
/// (src/window_link.rs).
pub const ENV: &str = crate::window_link::ENV;

/// How many of a launched game's last stderr lines a failure reports.
const TAIL: usize = 12;

/// Does this `game` effect open a window?
pub fn opens_window(e: &Value) -> bool {
    e.get("game").and_then(Value::as_str) == Some("open") && e.get("display").and_then(Value::as_str) == Some("window")
}

/// One game in a window, by its id.
struct Window {
    /// Who it is (crates/gay-packages/src/sandbox_storage.rs `Storage` key): one window per game.
    who: String,
    /// The kept package it runs from.
    dir: PathBuf,
    /// None once it ended (or never started).
    child: Option<Child>,
    /// Requests go here; dropping it ends the game.
    stdin: Option<ChildStdin>,
    /// Its last stderr lines.
    tail: Arc<Mutex<Vec<String>>>,
    /// Its replies on stdout (src/window_link.rs), not yet looked at.
    replies: Arc<Mutex<Vec<Value>>>,
    status: &'static str,
    code: Option<i32>,
    error: Option<String>,
    /// The id of the window it already runs in (one per game).
    already: Option<String>,
    messages: Vec<Value>,
    state: Option<Value>,
    /// Something changed since the last status.
    news: bool,
}

impl Window {
    fn failed(why: String) -> Window {
        eprintln!("[launch] {why}");
        Window {
            who: String::new(),
            dir: PathBuf::new(),
            child: None,
            stdin: None,
            tail: Default::default(),
            replies: Default::default(),
            status: "failed",
            code: None,
            error: Some(why),
            already: None,
            messages: Vec::new(),
            state: None,
            news: true,
        }
    }

    fn running(&self) -> bool {
        self.child.is_some()
    }

    fn ask(&mut self, req: Value) {
        if let Some(s) = &mut self.stdin
            && writeln!(s, "{req}").and_then(|_| s.flush()).is_err()
        {
            self.stdin = None;
        }
    }
}

/// The games this game opened in windows.
#[derive(Default)]
pub struct Launches {
    windows: BTreeMap<String, Window>,
}

impl Launches {
    /// Is this effect for a window: an open with `"display" "window"`, or
    /// another op on the id of one?
    pub fn takes(&self, id: &str, e: &Value) -> bool {
        opens_window(e) || (e.get("game").and_then(Value::as_str) != Some("open") && self.windows.contains_key(id))
    }

    /// Carry out a `game` effect for a window of the game in `game_dir`
    /// (None: under the editor). `live`: an interactive run (not a replay).
    pub fn effect(&mut self, game_dir: Option<&Path>, id: &str, e: &Value, live: bool) {
        let what = e.get("game").and_then(Value::as_str).unwrap_or("");
        if what == "open" {
            if !live {
                println!("[launch] {id} (not opened: not a live run)");
                return;
            }
            self.close(id);
            let w = self.start(game_dir, id, e).unwrap_or_else(Window::failed);
            self.windows.insert(id.to_string(), w);
            return;
        }
        let Some(w) = self.windows.get_mut(id) else { return };
        match what {
            "send" => w.ask(json!({"op": "send", "message": e.get("message").cloned().unwrap_or(Value::Null)})),
            "pause" | "play" if w.running() => {
                w.ask(json!({"op": what}));
                w.status = if what == "pause" { "paused" } else { "running" };
                w.news = true;
            }
            "state" => match e.get("paths").filter(|p| p.is_object()) {
                Some(p) => w.ask(json!({"op": "state", "paths": p})),
                None => w.ask(json!({"op": "state"})),
            },
            "close" => {
                w.ask(json!({"op": "close"}));
                // Its process ends on its own; the window's entry goes now.
                self.forget_soon(id);
            }
            "pause" | "play" => {}
            other => eprintln!("[launch] {id}: a game in a window answers send, pause, play, state and close, not {other:?}"),
        }
    }

    /// Drop a window's entry; its process, told to close (or its stdin
    /// gone), ends by itself.
    fn forget_soon(&mut self, id: &str) {
        if let Some(mut w) = self.windows.remove(id)
            && let Some(mut c) = w.child.take()
        {
            w.stdin = None;
            // Reaped on a thread, so no zombie is left behind.
            std::thread::spawn(move || {
                let _ = c.wait();
            });
        }
    }

    fn close(&mut self, id: &str) {
        if let Some(w) = self.windows.get_mut(id) {
            w.ask(json!({"op": "close"}));
        }
        self.forget_soon(id);
    }

    fn start(&mut self, game_dir: Option<&Path>, id: &str, e: &Value) -> Result<Window, String> {
        if gay_core::sandbox::current().is_some_and(|a| !a.all) {
            return Err("a sandboxed game can't open games in windows".into());
        }
        let hash = e.get("pack").and_then(Value::as_str).unwrap_or("");
        if !hash.starts_with("sha256-") {
            return Err(format!("a game in a window comes from a game package: \"pack\" wants its hash (sha256-...), not {:?}", e.get("pack").unwrap_or(&Value::Null)));
        }
        let dir = crate::runtime_packs::kept_game(hash).ok_or_else(|| format!("{hash} is not a game package kept here: load it with http \"as\" \"pack\" \"game\" true first"))?;
        if !game_dir.is_some_and(|g| gay_core::packs::uses_dir(g, &dir)) {
            return Err(format!("{hash} is not one of this game's packs: load it with http \"as\" \"pack\" \"game\" true first"));
        }
        let a = gay_core::sandbox::Allow::from_effect(e.get("allow"))?;
        let who = crate::sandbox_storage::Storage::key_of(&dir);
        if let Some((other, _)) = self.windows.iter().find(|(_, w)| w.running() && w.who == who) {
            let mut w = Window::failed(format!("{id}: it runs already, as {other:?}"));
            w.status = "running";
            w.error = None;
            w.already = Some(other.clone());
            return Ok(w);
        }
        let exe = std::env::current_exe().map_err(|e| format!("the engine's own path: {e}"))?;
        let mut cmd = Command::new(exe);
        cmd.arg("run").arg(&dir).arg("--sandboxed");
        let arg = a.to_arg();
        if !arg.is_empty() {
            cmd.arg("--allow").arg(arg);
        }
        cmd.env(ENV, "1").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn().map_err(|e| format!("starting it: {e}"))?;
        let tail = Arc::new(Mutex::new(Vec::new()));
        if let Some(err) = child.stderr.take() {
            let (tail, tag) = (tail.clone(), id.to_string());
            std::thread::spawn(move || {
                for line in std::io::BufReader::new(err).lines().map_while(Result::ok) {
                    eprintln!("[{tag}] {line}");
                    let mut t = tail.lock().unwrap_or_else(|e| e.into_inner());
                    t.push(line);
                    if t.len() > TAIL {
                        t.remove(0);
                    }
                }
            });
        }
        let replies = Arc::new(Mutex::new(Vec::new()));
        if let Some(out) = child.stdout.take() {
            let (replies, tag) = (replies.clone(), id.to_string());
            std::thread::spawn(move || {
                // Its replies (src/window_link.rs) are kept; its own output is shown.
                for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
                    match crate::window_link::read_reply(&line) {
                        Some(r) => replies.lock().unwrap_or_else(|e| e.into_inner()).push(r),
                        None => println!("[{tag}] {line}"),
                    }
                }
            });
        }
        println!("[launch] {id}: started ({})", if a.all { "not sandboxed".to_string() } else { format!("sandboxed, allow [{}]", a.to_arg()) });
        let stdin = child.stdin.take();
        Ok(Window {
            who,
            dir,
            child: Some(child),
            stdin,
            tail,
            replies,
            status: "running",
            code: None,
            error: None,
            already: None,
            messages: Vec::new(),
            state: None,
            news: true,
        })
    }

    /// Does a game in a window still run from this folder (a kept package,
    /// which `pack-forget` keeps until it ends)?
    pub fn runs_from(&mut self, dir: &Path) -> bool {
        self.poll();
        self.windows.values().any(|w| w.running() && w.dir == dir)
    }

    /// Take their replies and notice games that ended. True when something
    /// changed since the last status.
    pub fn poll(&mut self) -> bool {
        for (id, w) in &mut self.windows {
            for r in std::mem::take(&mut *w.replies.lock().unwrap_or_else(|e| e.into_inner())) {
                if let Some(Value::Array(m)) = r.get("messages") {
                    w.messages.extend(m.iter().cloned());
                } else if let Some(s) = r.get("state") {
                    w.state = Some(s.clone());
                } else if let Some(e) = r.get("error") {
                    eprintln!("[{id}] {}", e.as_str().unwrap_or_default());
                }
                w.news = true;
            }
            let Some(c) = &mut w.child else { continue };
            let code = match c.try_wait() {
                Ok(Some(status)) => status.code(),
                Ok(None) => continue,
                Err(e) => {
                    eprintln!("[launch] {id}: {e}");
                    None
                }
            };
            w.child = None;
            w.stdin = None;
            w.code = code;
            if code == Some(0) {
                w.status = "exited";
            } else {
                w.status = "failed";
                w.error = Some(w.tail.lock().unwrap_or_else(|e| e.into_inner()).join("\n"));
            }
            w.news = true;
            println!("[launch] {id}: {}", w.status);
        }
        self.windows.values().any(|w| w.news)
    }

    /// Their entries for `input.games`.
    pub fn status(&mut self) -> Map<String, Value> {
        self.poll();
        let mut out = Map::new();
        for (id, w) in &mut self.windows {
            w.news = false;
            let mut s = json!({"display": "window", "status": w.status});
            if let Some(c) = w.code {
                s["code"] = json!(c);
            }
            if let Some(e) = &w.error {
                s["error"] = json!(e);
            }
            if let Some(a) = &w.already {
                s["already"] = json!(a);
            }
            if !w.messages.is_empty() {
                s["messages"] = Value::Array(std::mem::take(&mut w.messages));
            }
            if let Some(st) = w.state.take() {
                s["state"] = st;
            }
            out.insert(id.clone(), s);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_are_refused_until_the_game_loaded_the_package() {
        let mut l = Launches::default();
        let dir = std::env::temp_dir().join(format!("gay-launch-{}", std::process::id()));
        let open = |pack: &str| json!({"game": "open", "id": "farm", "pack": pack, "display": "window"});
        assert!(l.takes("farm", &open("x")) && !l.takes("farm", &json!({"game": "send", "id": "farm"})));
        l.effect(Some(&dir), "farm", &open("sha256-nope"), true);
        assert!(l.takes("farm", &json!({"game": "send", "id": "farm"})), "its id is a window's now");
        let s = l.status();
        assert_eq!(s["farm"]["status"], "failed");
        assert_eq!(s["farm"]["display"], "window");
        assert!(s["farm"]["error"].as_str().unwrap().contains("not a game package kept here"), "{s:?}");
        l.effect(Some(&dir), "farm", &open("farm.gay"), true);
        assert!(l.status()["farm"]["error"].as_str().unwrap().contains("hash"));
        // A replay opens nothing; a closed window's entry goes.
        l.effect(Some(&dir), "other", &open("sha256-x"), false);
        assert!(!l.status().contains_key("other"));
        l.effect(Some(&dir), "farm", &json!({"game": "close", "id": "farm"}), true);
        assert!(l.status().is_empty());
    }
}
