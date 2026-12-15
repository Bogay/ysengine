//! A launched game's link to its launcher (crates/gay/src/window_link.rs) end to end:
//! `gay run` in a window under Xvfb, driven on its stdin as crates/gay/src/launch.rs
//! drives it. Skipped (with a note) where Xvfb isn't installed.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

const MARK: &str = "@gay-window ";

/// A game that echoes what its launcher sends and counts its ticks.
const GAME: &str = r##"!ys-0

defn config()::
  title: Linked
  width: 64
  height: 64
  tick-rate: 60

defn init(env):
  hash-map("n" 0)

defn echo(m):
  to-host(hash-map("echo" m))

defn update(s in):
  apply(fx assoc(s "n" (get(s "n") + 1)) map(echo get(in "from-host" [])))

defn view(s):
  vector:
    hash-map("rect" [0 0 8 8] "color" "#fff")
"##;

struct Xvfb(Child, String);

impl Drop for Xvfb {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn xvfb() -> Option<Xvfb> {
    let n = 150 + std::process::id() % 100;
    let child = Command::new("Xvfb").arg(format!(":{n}")).args(["-screen", "0", "320x240x24"]).stderr(Stdio::null()).spawn().ok()?;
    std::thread::sleep(Duration::from_millis(800));
    Some(Xvfb(child, format!(":{n}")))
}

struct Launched {
    child: Child,
    stdin: Option<ChildStdin>,
    replies: mpsc::Receiver<Value>,
}

impl Launched {
    fn start(display: &str, dir: &std::path::Path) -> Launched {
        let mut child = Command::new(env!("CARGO_BIN_EXE_gay"))
            .arg("run")
            .arg(dir)
            .env("DISPLAY", display)
            .env_remove("WAYLAND_DISPLAY")
            .env("GAY_LAUNCHED", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();
        let out = child.stdout.take().unwrap();
        let (tx, replies) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Some(r) = line.strip_prefix(MARK) {
                    #[allow(clippy::disallowed_methods)] // the engine's own replies, in a test
                    let _ = tx.send(serde_json::from_str(r).unwrap());
                }
            }
        });
        Launched { stdin: child.stdin.take(), child, replies }
    }

    fn ask(&mut self, req: Value) {
        writeln!(self.stdin.as_mut().unwrap(), "{req}").unwrap();
    }

    /// The next reply that has `key`.
    fn reply(&self, key: &str, secs: u64) -> Option<Value> {
        let end = Instant::now() + Duration::from_secs(secs);
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            match self.replies.recv_timeout(left) {
                Ok(r) if r.get(key).is_some() => return Some(r),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
        None
    }

    fn tick(&mut self) -> u64 {
        self.ask(json!({"op": "state"}));
        self.reply("state", 20).expect("a state reply")["tick"].as_u64().unwrap()
    }

    fn ended(&mut self, secs: u64) -> Option<std::process::ExitStatus> {
        let end = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < end {
            if let Some(s) = self.child.try_wait().unwrap() {
                return Some(s);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = self.child.kill();
        None
    }
}

#[test]
fn a_launched_game_answers_its_launcher_on_stdin() {
    let Some(x) = xvfb() else {
        eprintln!("skipped: no Xvfb");
        return;
    };
    let dir = std::env::temp_dir().join(format!("gay-window-link-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ys"), GAME).unwrap();

    let mut g = Launched::start(&x.1, &dir);
    // The window takes a while to open: ask until it answers.
    let mut first = None;
    for _ in 0..60 {
        g.ask(json!({"op": "state", "paths": {"n": ["n"]}}));
        if let Some(r) = g.reply("state", 1) {
            first = Some(r);
            break;
        }
    }
    let first = first.expect("the launched game answers");
    assert!(first["state"]["n"].is_number(), "{first}");

    g.ask(json!({"op": "send", "message": "ping"}));
    g.ask(json!({"op": "send", "message": {"n": 2}}));
    let mut got = Vec::new();
    while got.len() < 2 {
        let r = g.reply("messages", 20).expect("its to-host messages");
        got.extend(r["messages"].as_array().unwrap().iter().cloned());
    }
    assert_eq!(got, vec![json!({"echo": "ping"}), json!({"echo": {"n": 2}})]);

    // Paused, it stops updating; played, it goes on.
    g.ask(json!({"op": "pause"}));
    let t1 = g.tick();
    std::thread::sleep(Duration::from_millis(500));
    let t2 = g.tick();
    assert_eq!(t1, t2, "paused");
    g.ask(json!({"op": "play"}));
    std::thread::sleep(Duration::from_millis(500));
    assert!(g.tick() > t2, "playing again");

    g.ask(json!({"op": "bogus"}));
    assert!(g.reply("error", 20).unwrap()["error"].as_str().unwrap().contains("bogus"));

    g.ask(json!({"op": "close"}));
    let s = g.ended(20).expect("close ends it");
    assert!(s.success(), "{s}");

    // Its launcher gone (stdin closed): it ends too.
    let mut g = Launched::start(&x.1, &dir);
    g.ask(json!({"op": "state"}));
    g.reply("state", 60).expect("the second one answers");
    drop(g.stdin.take());
    assert!(g.ended(20).is_some_and(|s| s.success()), "stdin closed ends it");
    let _ = std::fs::remove_dir_all(&dir);
}
