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
    // A display of its own per test: the tests run in parallel, and one
    // server's end would take the other test's windows with it. Xvfb picks a
    // free one and writes its number once a window can open there.
    let mut child = Command::new("Xvfb")
        .args(["-displayfd", "1", "-screen", "0", "320x240x24"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut n = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut n).unwrap();
    assert!(!n.trim().is_empty(), "Xvfb ended without opening a display");
    Some(Xvfb(child, format!(":{}", n.trim())))
}

struct Launched {
    child: Child,
    stdin: Option<ChildStdin>,
    replies: mpsc::Receiver<Value>,
}

impl Launched {
    fn start(display: &str, dir: &std::path::Path) -> Launched {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_gay"));
        cmd.arg("run").arg(dir);
        Launched::spawn(cmd, display)
    }

    fn spawn(mut cmd: Command, display: &str) -> Launched {
        let mut child = cmd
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
                    #[allow(clippy::disallowed_methods, reason = "the engine's own replies, in a test")]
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
        gay_test_skip::skip("xvfb", "no Xvfb");
        return;
    };
    let dir = gay_test_tmp::dir().join(format!("gay-window-link-{}", std::process::id()));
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

/// Serve `body` at every path on a free local port, for `n` requests.
fn serve(body: Vec<u8>, n: usize) -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().take(n) {
            let Ok(mut s) = s else { continue };
            let mut buf = [0u8; 4096];
            let _ = std::io::Read::read(&mut s, &mut buf);
            let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-type: application/octet-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
            let _ = s.write_all(&body);
        }
    });
    port
}

/// A hub that downloads the echo game as a package, opens it in a window
/// with `launch`, sends it a message and keeps what comes back.
fn hub(port: u16) -> String {
    format!(
        r##"!ys-0

defn config()::
  title: Hub
  width: 64
  height: 64
  tick-rate: 60
  http:
    hosts:
    - localhost:{port}

defn init(env):
  fx:
    hash-map("got" [] "sent" false "status" nil)
    hash-map("http" "get" "id" "w" "url" "http://localhost:{port}/world.gay" "as" "pack" "name" "world" "game" true)

defn update(s in):
  a =: get(get(in "http" hash-map()) "w")
  st =: host-status(in "w")
  s1 =: assoc(s "got" concat(get(s "got") host-messages-of(in "w")) "status" get(st "status") "display" get(st "display"))
  cond:
    (a && get(a "ok")): fx(s1 launch("w" get(a "hash")))
    a: assoc(s1 "error" get(a "error"))
    ((get(st "status") == "running") && not(get(s1 "sent"))): fx(assoc(s1 "sent" true) host-send("w" "ping"))
    else: s1

defn view(s):
  vector:
    hash-map("rect" [0 0 8 8] "color" "#fff")
"##
    )
}

#[test]
fn a_hub_launches_a_game_package_in_a_window_and_messages_it() {
    let Some(x) = xvfb() else {
        gay_test_skip::skip("xvfb", "no Xvfb");
        return;
    };
    let tmp = gay_test_tmp::dir().join(format!("gay-window-hub-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("world")).unwrap();
    std::fs::create_dir_all(tmp.join("hub")).unwrap();
    std::fs::write(tmp.join("world/main.ys"), GAME).unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_gay"))
        .arg("bundle")
        .arg(tmp.join("world"))
        .arg("--out")
        .arg(tmp.join("world.gay"))
        .output()
        .unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let port = serve(std::fs::read(tmp.join("world.gay")).unwrap(), 4);
    std::fs::write(tmp.join("hub/main.ys"), hub(port)).unwrap();

    // The hub is itself a launched game, so the test can read its state.
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_gay"));
    cmd.arg("run").arg(tmp.join("hub")).env("XDG_DATA_HOME", tmp.join("data")).env("HOME", &tmp);
    let mut h = Launched::spawn(cmd, &x.1);
    let mut last = Value::Null;
    for _ in 0..120 {
        h.ask(json!({"op": "state"}));
        if let Some(r) = h.reply("state", 2) {
            last = r["state"].clone();
            assert!(last.get("error").is_none(), "{last}");
            if last["got"].as_array().is_some_and(|g| !g.is_empty()) {
                break;
            }
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    assert_eq!(last["got"], json!([{"echo": "ping"}]), "{last}");
    assert_eq!((last["display"].as_str(), last["status"].as_str()), (Some("window"), Some("running")), "{last}");
    h.ask(json!({"op": "close"}));
    assert!(h.ended(20).is_some_and(|s| s.success()));
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A game that counts its runs in a save slot and tells its host.
const COUNTER: &str = r##"!ys-0

defn config()::
  title: Counter
  width: 64
  height: 64
  tick-rate: 60

defn init(env):
  runs =: get(get(env "saves" hash-map()) "runs" 0)
  =>: hash-map("runs" (runs + 1) "told" false)

defn update(s in):
  =>: if(get(s "told") s fx(assoc(s "told" true) to-host(get(s "runs")) hash-map("save" get(s "runs") "slot" "runs")))

defn view(s):
  vector:
    hash-map("rect" [0 0 8 8] "color" "#fff")
"##;

/// A hub that downloads the counter as a package and opens it in a viewport.
fn viewport_hub(port: u16) -> String {
    format!(
        r##"!ys-0

defn config()::
  title: Hub
  width: 64
  height: 64
  tick-rate: 60
  http:
    hosts:
    - localhost:{port}

defn init(env):
  fx:
    hash-map("got" [] "saves" [])
    hash-map("http" "get" "id" "w" "url" "http://localhost:{port}/counter.gay" "as" "pack" "name" "counter" "game" true)

defn update(s in):
  a =: get(get(in "http" hash-map()) "w")
  st =: host-status(in "w")
  s1 =: assoc(s "got" concat(get(s "got") host-messages-of(in "w")))
  s2 =: if(get(st "saves") assoc(s1 "saves" conj(get(s1 "saves") get(st "saves"))) s1)
  cond:
    (a && get(a "ok")): fx(s2 host-open-pack("w" get(a "hash")) host-play("w"))
    a: assoc(s2 "error" get(a "error"))
    else: s2

defn view(s):
  vector:
    host-viewport("w" [0 0 32 32])
"##
    )
}

#[test]
fn a_game_package_in_a_viewport_keeps_its_saves_across_runs() {
    let Some(x) = xvfb() else {
        gay_test_skip::skip("xvfb", "no Xvfb");
        return;
    };
    let tmp = gay_test_tmp::dir().join(format!("gay-viewport-saves-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(tmp.join("counter")).unwrap();
    std::fs::create_dir_all(tmp.join("hub")).unwrap();
    std::fs::write(tmp.join("counter/main.ys"), COUNTER).unwrap();
    let st = Command::new(env!("CARGO_BIN_EXE_gay"))
        .arg("bundle")
        .arg(tmp.join("counter"))
        .arg("--out")
        .arg(tmp.join("counter.gay"))
        .output()
        .unwrap();
    assert!(st.status.success(), "{}", String::from_utf8_lossy(&st.stderr));
    let port = serve(std::fs::read(tmp.join("counter.gay")).unwrap(), 8);
    std::fs::write(tmp.join("hub/main.ys"), viewport_hub(port)).unwrap();

    // Run the hub twice: the second run's counter starts from the first's slot.
    for want in [1, 2] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_gay"));
        cmd.arg("run").arg(tmp.join("hub")).env("XDG_DATA_HOME", tmp.join("data")).env("HOME", &tmp);
        let mut h = Launched::spawn(cmd, &x.1);
        let mut last = Value::Null;
        for _ in 0..120 {
            h.ask(json!({"op": "state"}));
            if let Some(r) = h.reply("state", 2) {
                last = r["state"].clone();
                assert!(last.get("error").is_none(), "{last}");
                if last["got"].as_array().is_some_and(|g| !g.is_empty()) {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        assert_eq!(last["got"], json!([want]), "run {want}: {last}");
        // The slots it started from came through the hub's input (once).
        let started = if want == 1 { json!([{}]) } else { json!([{"runs": 1}]) };
        assert_eq!(last["saves"], started, "run {want}: {last}");
        // Give its save a moment to reach the disk before closing.
        std::thread::sleep(Duration::from_millis(500));
        h.ask(json!({"op": "close"}));
        assert!(h.ended(20).is_some_and(|s| s.success()));
    }
    let _ = std::fs::remove_dir_all(&tmp);
}
