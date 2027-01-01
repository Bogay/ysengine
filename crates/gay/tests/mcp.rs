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
    let dir = gay_test_tmp::dir().join(format!("gay-mcp-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    write(&dir, speed);
    dir
}

/// Write the game, `speed` pixels an update. [`put`] gives the file a time of its own: a file system can keep whole
/// seconds, and the reload goes by the time.
fn write(dir: &Path, speed: &str) {
    put(dir, &GAME.replace("SPEED", speed));
}

fn put(dir: &Path, text: &str) {
    static LATER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let path = dir.join("main.ys");
    std::fs::write(&path, text).unwrap();
    let after = std::time::Duration::from_secs(2 * LATER.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(std::time::SystemTime::now() + after).unwrap();
}

struct Client {
    child: Child,
    to: Option<ChildStdin>,
    from: BufReader<ChildStdout>,
    n: u64,
    /// The notifications that came.
    heard: Vec<Value>,
}

impl Client {
    fn start(dir: &Path, more: &[&str]) -> Client {
        let mut child = Command::new(env!("CARGO_BIN_EXE_gay")).arg("mcp").arg(dir).args(more).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        Client { to: child.stdin.take(), from: BufReader::new(child.stdout.take().unwrap()), child, n: 0, heard: Vec::new() }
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
            self.heard.push(v);
        }
    }

    /// Waits for a notification that nothing orders before an answer: asks on until it is heard.
    fn hear(&mut self, method: &str, meta: &Value) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !self.heard.iter().any(|n| n["method"] == method) {
            assert!(std::time::Instant::now() < until, "no {method}: {:?}", self.heard);
            std::thread::sleep(std::time::Duration::from_millis(5));
            self.ask("tools/list", json!({"_meta": meta}));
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
fn a_mistake_in_a_call_is_told() {
    let dir = game("mistakes", "2");
    let (mut c, said) = Client::greeted(&dir, &[]);
    assert!(said.contains("Keys its code names: b, l, q, right."), "{said}");

    // It would count both items.
    let e = c.refused("eval", json!({"code": "count(filter(fn([n] n == 1) vector(1 2)))"}));
    assert!(e.contains("not run") && e.contains("`==`"), "{e}");
    assert_eq!(c.call("eval", json!({"code": "count(filter(fn([n] (n == 1)) vector(1 2)))"}))["value"], 1);
    let e = c.refused("eval", json!({"code": "n =: 1\nn + 1"}));
    assert!(e.contains("the last starts with `=>:`"), "{e}");
    assert_eq!(c.call("eval", json!({"code": "n =: 1\n=>: n + 1"}))["value"], 2);

    let e = c.refused("step", json!({"keys": ["ArrowRight"]}));
    assert!(e.contains("did you mean \"right\"?"), "{e}");
    let r = c.call("step", json!({"paths": {"a": "pressed", "b": "rolls.3", "c": "seed", "d": "x.y"}}));
    assert_eq!(r["updates"], 1, "the refused step did not run");
    assert_eq!(r["notes"], json!(["pressed: the state has no \"pressed\"; did you mean \"presses\"?", "rolls.3: rolls is a list of 0", "x.y: x is 10"]), "{r}");

    // How far a long call is, for a client that asks; and a recording without its check.
    c.call("step", json!({"ticks": 90}));
    let r = c.ask("tools/call", json!({"name": "recording", "arguments": {"out": "a.jsonl"}, "_meta": {"progressToken": "p"}}));
    assert_eq!(r["result"]["structuredContent"]["same"], true);
    let far: Vec<&Value> = c.heard.iter().filter(|h| h["method"] == "notifications/progress").map(|h| &h["params"]).collect();
    assert!(far.last().is_some_and(|p| p["progress"] == 91.0 && p["total"] == 91.0 && p["progressToken"] == "p"), "{far:?}");
    let r = c.call("recording", json!({"out": "b.jsonl", "check": false}));
    assert_eq!(r["same"], Value::Null, "{r}");
    assert_eq!(std::fs::read(dir.join("a.jsonl")).unwrap(), std::fs::read(dir.join("b.jsonl")).unwrap());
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
    assert_eq!((&r["reloaded"], &r["updates"], &r["values"]), (&json!(true), &json!(6), &json!({"x": 23, "presses": 1})), "{r}");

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

/// A game with tools of its own (the `agent` plugin) and a skill.
const TOOLS: &str = "!ys-0
defn config()::
  title: Lift
  requires: [agent]
  plugins:
    agent:
      guide: The lift has nine floors.
      tools:
        ride: {about: Ride to a floor., params: {floor: {type: int, min: 0, max: 9}}, returns: int, ticks: 40}
        step: {about: A name that is taken.}

defn init(env): hash-map(\"floor\" 0 \"stops\" 0)

defn update(s in):
  call =: agent/call(in \"ride\") || s.call
  cond:
    nil?(call): s
    agent/stopped?(in call): merge(s {\"call\" nil \"stops\" (s.stops + 1)})
    call.args.floor == 9: assoc(s \"call\" call)
    call.args.floor == 0: fx(s agent/refuse(call \"it is closed\"))
    s.floor < call.args.floor: merge(s {\"call\" call \"floor\" (s.floor + 1)})
    else: fx(assoc(s \"call\" nil) agent/answer(call s.floor))

defn view(s): vector()
";

#[test]
fn a_game_brings_its_own_tools_and_skills() {
    let dir = game("tools", "2");
    put(&dir, TOOLS);
    std::fs::create_dir_all(dir.join("skills/top-floor")).unwrap();
    std::fs::write(dir.join("skills/top-floor/SKILL.md"), "---\nname: top-floor\ndescription: Look at the top.\n---\nRide to 8.\n").unwrap();
    let (mut c, said) = Client::greeted(&dir, &[]);
    for part in ["The lift has nine floors.", "Its own tool ride: Ride to a floor.", "tool step is left out: gay mcp has a tool of this name", "Skill top-floor (skill://top-floor/SKILL.md): Look at the top."] {
        assert!(said.contains(part), "{part}: {said}");
    }
    let ride = |c: &mut Client| c.ask("tools/list", json!({}))["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "ride").cloned();
    let t = ride(&mut c).unwrap();
    assert_eq!(t["inputSchema"]["properties"]["floor"], json!({"type": "integer", "minimum": 0, "maximum": 9}));
    assert_eq!(t["outputSchema"]["properties"]["value"], json!({"type": "integer"}));

    // It runs until the game answers, and what is held stays held.
    c.call("step", json!({"keys": ["a"]}));
    let r = c.call("ride", json!({"floor": 3}));
    assert_eq!((&r["value"], &r["ran"], &r["updates"]), (&json!(3), &json!(4), &json!(5)), "{r}");
    assert!(c.refused("ride", json!({"floor": 0})).contains("it is closed"));
    assert!(c.refused("ride", json!({"floor": 10})).contains("ride: floor"));
    let why = c.refused("ride", json!({"floor": 9}));
    assert!(why.contains("did not answer in 41 updates"), "{why}");
    assert_eq!(c.call("state", json!({"paths": {"stops": "stops", "call": "call"}}))["state"], json!({"stops": 1, "call": null}));
    let r = c.call("recording", json!({"out": "rides.jsonl"}));
    assert_eq!((&r["same"], &r["updates"]), (&json!(true), &json!(47)), "{r}");

    // A changed config changes the tools, which the agent hears of in the reply and by itself.
    put(&dir, &TOOLS.replace("Ride to a floor.", "Take the lift.").replace("ticks: 40", "ticks: 9"));
    let r = c.call("step", json!({}));
    assert!(r["notes"][0].as_str().unwrap().contains("own tools are now ride"), "{r}");
    assert_eq!(ride(&mut c).unwrap()["description"], "Take the lift.");
    assert!(c.heard.iter().any(|n| n["method"] == "notifications/tools/list_changed"), "{:?}", c.heard);

    // An empty list is a value too, and one given while the game quits arrives.
    put(&dir, &TOOLS.replace("agent/answer(call s.floor)", "agent/answer(call vector()) {\"quit\" true}").replace("returns: int, ", ""));
    let r = c.call("ride", json!({"floor": 1}));
    assert_eq!((&r["value"], &r["quit"], &r["reloaded"]), (&json!([]), &json!(true), &json!(true)), "{r}");

    // An error cuts a call short: once the game goes on, it is told to stop it.
    put(&dir, &TOOLS.replace("nil?(call): s\n", "nil?(call): s\n    (s.floor == 2): nth([] 1)\n"));
    c.call("restart", json!({}));
    let r = c.call("ride", json!({"floor": 5}));
    assert!(r["error"].as_str().unwrap().contains("out of bounds") && r["value"].is_null(), "{r}");
    assert_eq!(c.call("ride", json!({"floor": 5}))["ran"], 0);
    put(&dir, TOOLS);
    let r = c.call("step", json!({"ticks": 9, "paths": {"floor": "floor", "stops": "stops"}}));
    assert_eq!((&r["values"], &r["reloaded"]), (&json!({"floor": 2, "stops": 1}), &json!(true)), "{r}");
    assert_eq!(c.call("recording", json!({"out": "rides.jsonl"}))["same"], true);
    put(&dir, &TOOLS.replace("Ride to a floor.", "Take the lift."));

    let uri = json!({"uri": "skill://top-floor/SKILL.md"});
    let skills = c.ask("skills/list", json!({}))["result"]["skills"].clone();
    let names: Vec<&str> = skills.as_array().unwrap().iter().map(|k| k["frontmatter"]["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["play-testing", "top-floor"]);
    assert_eq!(c.ask("skills/get", uri.clone())["result"]["skill"], skills[1]);
    assert!(c.ask("resources/read", uri)["result"]["contents"][0]["text"].as_str().unwrap().ends_with("Ride to 8.\n"));
    assert!(c.ask("resources/read", json!({"uri": "skill://top-floor/../../main.ys"})).get("error").is_some());
    drop(c);

    // Without a handshake a client listens for changed tools.
    let mut c = Client::start(&dir, &[]);
    let meta = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientInfo": {"name": "test", "version": "1"}, "io.modelcontextprotocol/clientCapabilities": {}});
    c.send(&json!({"jsonrpc": "2.0", "id": "ear", "method": "subscriptions/listen", "params": {"notifications": {"toolsListChanged": true}, "_meta": meta}}));
    c.hear("notifications/subscriptions/acknowledged", &meta);
    put(&dir, TOOLS);
    c.ask("tools/call", json!({"name": "step", "arguments": {}, "_meta": meta}));
    let r = c.ask("tools/list", json!({"_meta": meta}));
    assert!(r["result"]["tools"].as_array().unwrap().iter().any(|t| t["description"] == "Ride to a floor."), "{r}");
    c.hear("notifications/tools/list_changed", &meta);
    assert_eq!(c.ask("skills/list", json!({"_meta": meta}))["result"]["ttlMs"], 0);
    drop(c);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_editor_takes_commands_and_shows_the_scene() {
    let dir = game("edit", "2");
    std::fs::create_dir_all(dir.join("scenes")).unwrap();
    std::fs::write(dir.join("scenes/main.yaml"), "entities:\n- {id: rock, pos: [40, 50]}\n").unwrap();
    let (mut c, said) = Client::greeted(&dir, &["--edit"]);
    assert!(said.contains("Open scene: main."), "{said}");
    let tools = c.ask("tools/list", json!({}))["result"]["tools"].clone();
    let names: Vec<&str> = tools.as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(names[..4], ["run", "commands", "picture", "restart"]);
    assert!(names.contains(&"path-add") && !names.contains(&"cart-publish"), "{names:?}");

    // It stops at the command that fails; the ones before it are done, and not written yet.
    let r = c.call("run", json!({"commands": [{"cmd": "add", "entity": {"id": "tree", "pos": [80, 50]}}, {"cmd": "set", "id": "bush", "path": "pos", "value": [1, 2]}, {"cmd": "save"}]}));
    assert_eq!((r["replies"].as_array().unwrap().len(), &r["dirty"]), (2, &json!(true)), "{r}");
    assert!(r["error"].as_str().unwrap().contains("no entity \"bush\""), "{r}");
    let r = c.call("path-add", json!({"id": "tree", "at": [90, 60]}));
    assert_eq!(r["reply"]["path"]["nodes"].as_array().unwrap().len(), 1, "{r}");
    assert!(c.refused("path-add", json!({"id": "tree", "at": [90]})).contains("path-add: at"));
    assert!(c.refused("path-close", json!({"id": "tree"})).contains("3 nodes or more"));
    let r = c.raw("picture", json!({"size": [640, 400]}));
    assert!(r["content"][1]["data"].as_str().unwrap().starts_with("iVBOR"), "a PNG");
    assert!(!std::fs::read_to_string(dir.join("scenes/main.yaml")).unwrap().contains("tree"));
    assert_eq!(c.call("run", json!({"commands": [{"cmd": "save"}]}))["dirty"], false);
    assert!(std::fs::read_to_string(dir.join("scenes/main.yaml")).unwrap().contains("tree"));

    // Every command is described, and the one that publishes is refused.
    let all = c.call("commands", json!({}))["commands"].clone();
    let bare: Vec<&String> = all.as_object().unwrap().iter().filter(|(_, v)| v.as_str().unwrap().is_empty()).map(|(k, _)| k).collect();
    assert!(bare.is_empty(), "docs/editor.md has no row for {bare:?}");
    assert!(c.call("commands", json!({"names": ["add"]}))["commands"]["add"].as_str().unwrap().contains("its id is made free"));
    let r = c.call("run", json!({"commands": [{"cmd": "cart-publish", "scene": "main", "server": "http://localhost:1"}]}));
    assert!(r["error"].as_str().unwrap().contains("--live"), "{r}");

    c.call("run", json!({"commands": [{"cmd": "delete", "id": "rock"}]}));
    assert_eq!(c.call("restart", json!({}))["dirty"], false);
    assert_eq!(c.call("run", json!({"commands": [{"cmd": "get", "id": "rock"}]}))["replies"][0]["ok"], true);
    drop(c);
    let _ = std::fs::remove_dir_all(&dir);
}
