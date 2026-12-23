//! `gay mcp` end to end: an MCP client on its stdin and stdout plays a game, looks at it, goes back
//! to a checkpoint and saves a recording that `gay shot --input` plays to the same state.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

const GAME: &str = "!ys-0
defn config()::
  title: Walker
  width: 320
  height: 180

defn init(env):
  =>: hash-map(\"x\" 10 \"presses\" 0 \"rolls\" [] \"seed\" env.seed)

defn update(s in):
  s =: if(in.pressed.right assoc(s \"presses\" (s.presses + 1)) s)
  cond:
    in.pressed.l: fx(s {\"log\" \"hello\"})
    in.pressed.q: fx(s {\"quit\" true})
    in.pressed.b: assoc(s \"got\" nth(s.rolls 7))
    in.keys.right: assoc(s \"x\" (s.x + SPEED))
    else: s

defn view(s)::
- rect:: vector(s.x 80 10 10)
  color: '#ff0000'
";

fn game(name: &str, speed: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gay-mcp-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    write(&dir, speed);
    dir
}

/// Write the game, `speed` pixels an update, with a time of its own: a file system can keep whole
/// seconds, and the reload goes by the time.
fn write(dir: &Path, speed: &str) {
    static LATER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let path = dir.join("main.ys");
    std::fs::write(&path, GAME.replace("SPEED", speed)).unwrap();
    let after = std::time::Duration::from_secs(2 * LATER.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(std::time::SystemTime::now() + after).unwrap();
}

struct Client {
    child: Child,
    to: Option<ChildStdin>,
    from: BufReader<ChildStdout>,
    n: u64,
}

impl Client {
    fn start(dir: &Path, more: &[&str]) -> Client {
        let mut child = Command::new(env!("CARGO_BIN_EXE_gay")).arg("mcp").arg(dir).args(more).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        Client { to: child.stdin.take(), from: BufReader::new(child.stdout.take().unwrap()), child, n: 0 }
    }

    /// A client of the revision before 2026-07-28, which begins with a handshake.
    fn greeted(dir: &Path, more: &[&str]) -> (Client, String) {
        let mut c = Client::start(dir, more);
        let hello = c.ask("initialize", json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}));
        c.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        let said = hello["result"]["instructions"].as_str().unwrap().to_string();
        (c, said)
    }

    fn send(&mut self, v: &Value) {
        let to = self.to.as_mut().unwrap();
        writeln!(to, "{v}").unwrap();
        to.flush().unwrap();
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.n += 1;
        self.send(&json!({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params}));
        loop {
            let mut line = String::new();
            assert!(self.from.read_line(&mut line).unwrap() > 0, "the server closed its stdout");
            let v: Value = serde_json::from_str(&line).unwrap_or_else(|e| panic!("not JSON ({e}): {line}"));
            if v["id"] == self.n {
                return v;
            }
        }
    }

    fn raw(&mut self, tool: &str, args: Value) -> Value {
        self.ask("tools/call", json!({"name": tool, "arguments": args}))["result"].clone()
    }

    /// A call that works: its structured result.
    fn call(&mut self, tool: &str, args: Value) -> Value {
        let r = self.raw(tool, args);
        assert_ne!(r["isError"], true, "{tool}: {r}");
        let text: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text, r["structuredContent"], "the text says the same");
        text
    }

    /// A call that is refused: why.
    fn refused(&mut self, tool: &str, args: Value) -> String {
        let r = self.raw(tool, args);
        assert_eq!(r["isError"], true, "{tool}: {r}");
        r["content"][0]["text"].as_str().unwrap().to_string()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // Closing stdin ends the server, and the server the game.
        self.to = None;
        if !std::thread::panicking() {
            assert!(self.child.wait().unwrap().success());
        }
        let _ = self.child.kill();
    }
}

#[test]
fn a_session_plays_looks_goes_back_and_plays_back() {
    let dir = game("session", "2");
    let (mut c, said) = Client::greeted(&dir, &[]);
    assert!(said.contains("Walker, 320 x 180 pixels; 60 updates are a second"), "{said}");
    assert!(said.contains("right"), "its keys: {said}");
    let tools = c.ask("tools/list", json!({}))["result"]["tools"].clone();
    let names: Vec<&str> = tools.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["step", "picture", "state", "eval", "checkpoint", "recording", "restart"]);
    assert!(tools.as_array().unwrap().iter().all(|t| t["outputSchema"]["type"] == "object"), "every tool says what it gives");

    // A key stays held into the next step that names it, and counts as pressed once.
    c.call("step", json!({"ticks": 40, "keys": ["right"]}));
    let r = c.call("step", json!({"ticks": 5, "keys": ["right"], "paths": {"x": "x", "presses": "presses"}}));
    assert_eq!(r, json!({"tick": 45, "updates": 45, "ran": 5, "values": {"x": 100, "presses": 1}}));
    let r = c.call("step", json!({"keys": ["l"]}));
    assert_eq!(r["logs"], json!(["hello"]));

    let r = c.raw("picture", json!({"width": 160}));
    assert_eq!((&r["structuredContent"]["width"], &r["structuredContent"]["height"]), (&json!(160), &json!(90)));
    assert_eq!(r["content"][1]["mimeType"], "image/png");
    assert!(r["content"][1]["data"].as_str().unwrap().starts_with("iVBOR"), "a PNG");
    assert_eq!(c.call("eval", json!({"code": "S.x + 1"}))["value"], 101);

    // Back at the checkpoint, the other way is not in the recording.
    c.call("checkpoint", json!({"save": "here"}));
    c.call("step", json!({"ticks": 9, "keys": ["right"]}));
    let r = c.call("checkpoint", json!({"load": "here"}));
    assert_eq!((&r["updates"], &r["checkpoints"]), (&json!(46), &json!({"here": 46})));
    c.call("step", json!({"ticks": 3, "keys": ["right"]}));
    let r = c.call("recording", json!({"out": "tests/walk.jsonl"}));
    assert_eq!((&r["same"], &r["updates"]), (&json!(true), &json!(49)), "{r}");
    let state = c.call("state", json!({"depth": 100}))["state"].clone();
    let end = dir.join("end.json");
    let shot = Command::new(env!("CARGO_BIN_EXE_gay")).arg("shot").arg(&dir).arg("--input").arg(dir.join("tests/walk.jsonl")).arg("--state").arg(&end).arg("--out").arg(dir.join("end.png")).output().unwrap();
    assert!(shot.status.success(), "{}", String::from_utf8_lossy(&shot.stderr));
    let played: Value = serde_json::from_str(&std::fs::read_to_string(&end).unwrap()).unwrap();
    assert_eq!(played.get("state").unwrap_or(&played), &state);

    // A state that eval changed is not what the inputs make, and the recording says so.
    c.call("eval", json!({"code": "assoc(S \"x\" 0)", "set": true}));
    let r = c.call("recording", json!({"out": "tests/walk.jsonl"}));
    assert_eq!(r["same"], false);
    assert!(r["differs"].as_str().unwrap().contains("eval"), "{r}");
    let r = c.call("restart", json!({"seed": 7}));
    assert_eq!((&r["updates"], &r["seed"]), (&json!(0), &json!(7)));
    assert_eq!(c.call("state", json!({}))["state"]["seed"], 7);
    drop(c);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn it_goes_on_after_errors_edits_and_a_crash() {
    // The game does not even load yet.
    let dir = game("errors", "(");
    let (mut c, said) = Client::greeted(&dir, &[]);
    assert!(said.contains("does not start yet"), "{said}");
    let r = c.call("step", json!({"ticks": 5}));
    assert!(r["ran"] == 0 && r["error"].as_str().unwrap().contains("main.ys:"), "{r}");
    write(&dir, "2");
    let r = c.call("step", json!({"ticks": 5, "keys": ["right"], "paths": {"x": "x"}}));
    assert_eq!((&r["restarted"], &r["values"]["x"]), (&json!(true), &json!(20)), "{r}");

    // Its own error stops it; the recording ends in the same one.
    let r = c.call("step", json!({"ticks": 5, "keys": ["b"]}));
    assert!(r["ran"] == 1 && r["error"].as_str().unwrap().contains("index 7 out of bounds"), "{r}");
    assert_eq!(c.call("step", json!({}))["ran"], 0);
    let r = c.call("recording", json!({"out": "bug.jsonl"}));
    assert_eq!((&r["same"], &r["updates"]), (&json!(true), &json!(6)), "{r}");
    // A checkpoint saved on the error is from before the update that failed.
    assert_eq!(c.call("checkpoint", json!({"save": "bug"}))["checkpoints"], json!({"bug": 5}));
    assert_eq!(c.call("checkpoint", json!({"load": "bug"}))["updates"], 5);
    let r = c.call("recording", json!({"out": "before.jsonl"}));
    assert_eq!((&r["same"], &r["error"]), (&json!(true), &Value::Null), "{r}");
    assert!(c.call("step", json!({"keys": ["b"]}))["error"].is_string());
    // Changed files let it go on from before the update that failed, with the state it had.
    write(&dir, "3");
    let r = c.call("step", json!({"keys": ["right"], "paths": {"x": "x", "presses": "presses"}}));
    assert_eq!((&r["reloaded"], &r["updates"], &r["values"]), (&Value::Null, &json!(6), &json!({"x": 23, "presses": 1})), "{r}");

    // A recording made first thing after the fix has no trace of the error.
    c.call("restart", json!({}));
    c.call("step", json!({"ticks": 5}));
    assert!(c.call("step", json!({"keys": ["b"]}))["error"].is_string());
    write(&dir, "4");
    let r = c.call("recording", json!({"out": "fixed.jsonl"}));
    assert_eq!((&r["same"], &r["updates"], &r["error"]), (&json!(true), &json!(5), &Value::Null), "{r}");
    c.call("step", json!({}));

    c.call("checkpoint", json!({"save": "a"}));
    assert_eq!(c.call("step", json!({"ticks": 9, "keys": ["q"]}))["quit"], true);
    assert!(c.refused("step", json!({})).contains("has quit"));
    c.call("checkpoint", json!({"load": "a"}));
    assert_eq!(c.call("step", json!({"ticks": 2}))["updates"], 8);

    // Mistakes in a call are refused, with what would do.
    assert!(c.refused("step", json!({"tick": 3})).contains("takes no \"tick\", only"));
    assert!(c.refused("step", json!({"ticks": 601})).contains("1 to 600"));
    assert!(c.refused("checkpoint", json!({"load": "b"})).contains("only a"));
    assert!(c.refused("recording", json!({"out": "../up.jsonl"})).contains("inside the game's folder"));
    assert!(c.refused("eval", json!({"code": "nth([1] 9)"})).contains("out of bounds"));

    #[cfg(target_os = "linux")]
    {
        let killed = Command::new("pkill").args(["-9", "-P", &c.child.id().to_string()]).status();
        if killed.is_ok_and(|s| s.success()) {
            assert!(c.refused("step", json!({})).contains("process ended"));
            assert!(c.call("recording", json!({"out": "crash.jsonl"}))["updates"].as_u64().unwrap() >= 8);
            c.call("restart", json!({}));
            assert_eq!(c.call("step", json!({"ticks": 3}))["updates"], 3);
        }
    }
    drop(c);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The update a turn-based game asked for itself fails: the one before it saw the key go down.
#[test]
fn a_key_is_pressed_once_when_the_update_after_it_fails() {
    let dir = game("again", "2");
    let turns = "!ys-0
defn config(): hash-map(\"title\" \"Turns\" \"tick-rate\" 0)
defn init(env): hash-map(\"presses\" 0)
defn update(s in):
  bad =: if((in.woke == \"again\") nth([1] BAD) nil)
  n =: if(in.pressed.right (s.presses + 1) s.presses)
  =>: fx(hash-map(\"presses\" n) hash-map(\"update-again\" (in.woke != \"again\")))
defn view(s): vector()
";
    let main = dir.join("main.ys");
    std::fs::write(&main, turns.replace("BAD", "9")).unwrap();
    let (mut c, _) = Client::greeted(&dir, &[]);
    let r = c.call("step", json!({"keys": ["right"]}));
    assert!(r["updates"] == 2 && r["error"].as_str().unwrap().contains("out of bounds"), "{r}");
    std::fs::write(&main, turns.replace("BAD", "0")).unwrap();
    let after = std::time::SystemTime::now() + std::time::Duration::from_secs(9);
    std::fs::File::options().write(true).open(&main).unwrap().set_modified(after).unwrap();
    let r = c.call("step", json!({"keys": ["right"], "paths": {"presses": "presses"}}));
    assert_eq!((&r["values"]["presses"], &r["error"]), (&json!(1), &Value::Null), "{r}");
    drop(c);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The 2026-07-28 revision has no handshake: each request says what it speaks.
#[test]
fn a_client_without_a_handshake_reads_only() {
    let dir = game("new", "2");
    let mut c = Client::start(&dir, &["--read-only"]);
    let meta = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"}, "io.modelcontextprotocol/clientCapabilities": {}});
    let r = c.ask("server/discover", json!({"_meta": meta}));
    assert!(r["result"]["supportedVersions"].as_array().is_some_and(|v| v.contains(&json!("2026-07-28"))), "{r}");
    let r = c.ask("tools/list", json!({"_meta": meta}));
    assert!(!r["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "eval"), "{r}");
    let r = c.ask("tools/call", json!({"name": "step", "arguments": {"ticks": 2}, "_meta": meta}));
    assert_eq!(r["result"]["structuredContent"]["updates"], 2, "{r}");
    drop(c);
    let _ = std::fs::remove_dir_all(&dir);
}
