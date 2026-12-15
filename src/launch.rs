//! `{"launch" hash "allow" [..]}`: a launcher runs a game package it
//! downloaded (`http` `"as" "pack" "game" true`, src/packages/runtime_packs.rs) in a
//! process of its own, `gay run <kept folder> --sandboxed --allow ..`
//! (src/sandbox.rs). The effect only starts it: what to allow is the
//! launcher's policy, the sandbox is the engine's.
//!
//! - Only a game package this game loaded (kept on this machine, with the
//!   engine's signature verdict, and mounted by this game), never a path.
//! - `"allow"` is a list of `--allow` words (`"net"`, `"notify"`,
//!   `"http=api.example.com"`, ...) or `"all"` (no limits; the storage stays
//!   the sandbox's, src/sandbox.rs `Storage`).
//! - One at a time per game (its signer and id, else its hash): launching
//!   one that runs answers `"already" true`.
//! - Each launched game ends with the launcher: it reads its stdin, which
//!   only the launcher holds, and leaves when that closes, on every system
//!   and however the launcher ended ([`watch_parent`]).
//! - `input.launched` = `{id {"state" "running"|"exited"|"failed" "code" n
//!   "why" text}}` when one starts or ends (`why`: the end of what it printed
//!   to stderr, when it failed).
//! - A sandboxed game can't launch others, an online game drops it (every
//!   machine runs the same update), and replays, `shot` and hosted games only
//!   print `[launch]`.

use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{BufRead, Read};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};

/// Set in a launched game's environment: it watches its stdin.
pub const ENV: &str = "GAY_LAUNCHED";

/// How many of a launched game's last stderr lines a failure reports.
const TAIL: usize = 12;

/// One launched game.
struct Running {
    /// The answer's key (the effect's `"id"`, else the hash).
    id: String,
    /// The kept package it runs from.
    dir: std::path::PathBuf,
    child: Child,
    /// Held so the game runs: dropping it closes its stdin.
    _stdin: Option<ChildStdin>,
    /// Its last stderr lines.
    tail: Arc<Mutex<Vec<String>>>,
}

/// The games this launcher started.
#[derive(Default)]
pub struct Launches {
    /// By who the game is (src/sandbox.rs `Storage` key).
    running: HashMap<String, Running>,
    /// Answers for the next input.
    ready: Map<String, Value>,
}

impl Launches {
    /// Handle a `launch` effect of the game in `game_dir`. `live`: an
    /// interactive run (not a replay); `online`: a game on the net.
    pub fn effect(&mut self, game_dir: &Path, e: &Value, live: bool, online: bool) {
        let hash = e.get("launch").and_then(Value::as_str).unwrap_or("");
        let id = e.get("id").and_then(Value::as_str).unwrap_or(hash).to_string();
        if !live {
            println!("[launch] {hash} (not launched: not a live run)");
            return;
        }
        match self.start(game_dir, hash, &id, e.get("allow"), online) {
            Ok(Some(state)) => {
                self.ready.insert(id, state);
            }
            Ok(None) => {}
            Err(why) => {
                eprintln!("[launch] {id}: {why}");
                self.ready.insert(id, json!({"state": "failed", "why": why}));
            }
        }
    }

    fn start(&mut self, game_dir: &Path, hash: &str, id: &str, allow: Option<&Value>, online: bool) -> Result<Option<Value>, String> {
        if online {
            return Err("an online game can't launch games (every machine runs the same update)".into());
        }
        if crate::sandbox::current().is_some_and(|a| !a.all) {
            return Err("a sandboxed game can't launch games".into());
        }
        if !hash.starts_with("sha256-") {
            return Err(format!("launch wants a game package's hash (sha256-...), not {hash:?}"));
        }
        let dir = crate::runtime_packs::kept_game(hash).ok_or_else(|| format!("{hash} is not a game package kept here: load it with http \"as\" \"pack\" \"game\" true first"))?;
        if !crate::packs::uses_dir(game_dir, &dir) {
            return Err(format!("{hash} is not one of this game's packs: load it with http \"as\" \"pack\" \"game\" true first"));
        }
        let mut a = crate::sandbox::Allow::default();
        match allow {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) if s == "all" => a.all = true,
            Some(Value::Array(items)) => {
                let words: Vec<&str> = items.iter().map(|i| i.as_str().ok_or_else(|| format!("allow wants words like \"net\" or \"http=HOST\", not {i}"))).collect::<Result<_, _>>()?;
                a.add(&words.join(",")).map_err(|e| e.to_string())?;
            }
            Some(other) => return Err(format!("allow wants a list of words or \"all\", not {other}")),
        }
        let who = crate::sandbox::Storage::key_of(&dir);
        if let Some(r) = self.running.get(&who) {
            return Ok(Some(json!({"state": "running", "already": true, "as": r.id})));
        }
        let exe = std::env::current_exe().map_err(|e| format!("the engine's own path: {e}"))?;
        let mut cmd = Command::new(exe);
        cmd.arg("run").arg(&dir).arg("--sandboxed");
        let arg = a.to_arg();
        if !arg.is_empty() {
            cmd.arg("--allow").arg(arg);
        }
        cmd.env(ENV, "1").stdin(Stdio::piped()).stdout(Stdio::inherit()).stderr(Stdio::piped());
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
        println!("[launch] {id}: started ({})", if a.all { "not sandboxed".to_string() } else { format!("sandboxed, allow [{}]", a.to_arg()) });
        let stdin = child.stdin.take();
        self.running.insert(who, Running { id: id.to_string(), dir, child, _stdin: stdin, tail });
        Ok(Some(json!({"state": "running"})))
    }

    /// Does a game this launcher started still run from the kept package
    /// with this hash? (`pack-forget` keeps it until it ends.)
    pub fn runs_from(&mut self, hash: &str) -> bool {
        self.poll();
        let Some(dir) = crate::runtime_packs::kept_game(hash) else { return false };
        self.running.values().any(|r| r.dir == dir)
    }

    /// Notice games that ended. True when one did (an answer waits).
    pub fn poll(&mut self) -> bool {
        let mut ended = Vec::new();
        for (who, r) in &mut self.running {
            match r.child.try_wait() {
                Ok(Some(status)) => ended.push((who.clone(), status.code())),
                Ok(None) => {}
                Err(e) => {
                    eprintln!("[launch] {}: {e}", r.id);
                    ended.push((who.clone(), None));
                }
            }
        }
        for (who, code) in ended {
            let Some(r) = self.running.remove(&who) else { continue };
            let answer = match code {
                Some(0) => json!({"state": "exited", "code": 0}),
                _ => {
                    let why = r.tail.lock().unwrap_or_else(|e| e.into_inner()).join("\n");
                    json!({"state": "failed", "code": code, "why": why})
                }
            };
            println!("[launch] {}: {}", r.id, answer["state"].as_str().unwrap_or(""));
            self.ready.insert(r.id, answer);
        }
        !self.ready.is_empty()
    }

    /// Put the answers into input.launched (a replay keeps its recorded ones).
    pub fn answer(&mut self, input: &mut Value) {
        if self.ready.is_empty() || !input.is_object() {
            return;
        }
        let all = std::mem::take(&mut self.ready);
        if input.get("launched").is_none() {
            input["launched"] = Value::Object(all);
        }
    }
}

/// In a launched game ([`ENV`] set): leave when the launcher's end of stdin
/// closes, which happens however the launcher ended (it quit, crashed or
/// was killed), on every system.
pub fn watch_parent() {
    if std::env::var_os(ENV).is_none() {
        return;
    }
    std::thread::spawn(|| {
        let mut buf = [0u8; 64];
        let mut stdin = std::io::stdin();
        while matches!(stdin.read(&mut buf), Ok(n) if n > 0) {}
        eprintln!("[launch] the launcher is gone: closing");
        std::process::exit(0);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launches_are_refused_until_the_game_loaded_the_package() {
        let mut l = Launches::default();
        let dir = std::env::temp_dir().join(format!("gay-launch-{}", std::process::id()));
        l.effect(&dir, &json!({"launch": "sha256-nope", "id": "farm"}), true, false);
        let mut i = json!({});
        assert!(l.poll());
        l.answer(&mut i);
        assert_eq!(i["launched"]["farm"]["state"], "failed");
        assert!(i["launched"]["farm"]["why"].as_str().unwrap().contains("not a game package kept here"), "{i}");
        l.effect(&dir, &json!({"launch": "farm.gay"}), true, false);
        l.effect(&dir, &json!({"launch": "sha256-x", "id": "net"}), true, true);
        let mut i = json!({});
        l.answer(&mut i);
        assert!(i["launched"]["farm.gay"]["why"].as_str().unwrap().contains("hash"), "{i}");
        assert!(i["launched"]["net"]["why"].as_str().unwrap().contains("online"), "{i}");
        // A replay starts nothing and answers nothing.
        l.effect(&dir, &json!({"launch": "sha256-x"}), false, false);
        assert!(!l.poll());
    }
}
