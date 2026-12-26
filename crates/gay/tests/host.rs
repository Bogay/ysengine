//! Hosted games end to end: `gay shot examples/games/studio` runs Studio,
//! which hosts Tumble, Sprites and Picking in `gay host` processes.

use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// Run Studio on these inputs (after a header) and return its last state.
fn studio(name: &str, inputs: &[Value]) -> Value {
    let dir = std::env::temp_dir().join(format!("gay-host-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut rec = json!({"seed": 1}).to_string() + "\n";
    for i in inputs {
        rec += &format!("{i}\n");
    }
    std::fs::write(dir.join("in.jsonl"), rec).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_gay"))
        .current_dir(root())
        .args(["shot", "examples/games/studio", "--out"])
        .arg(dir.join("shot.png"))
        .arg("--input")
        .arg(dir.join("in.jsonl"))
        .arg("--state")
        .arg(dir.join("state.json"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(!err.contains("update():"), "{err}");
    let state: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("state.json")).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    state
}

fn press(k: &str) -> Value {
    json!({"pressed": {k: true}, "keys": {k: true}})
}

#[test]
fn play_keep_recall_and_pick_through_a_viewport() {
    // Keep at tick 0, play 30 updates, then stop: back to tick 0, paused.
    let mut inputs = vec![press("k"), press("p")];
    inputs.extend((0..30).map(|_| json!({})));
    let played = studio("play", &inputs);
    assert_eq!(played["status"]["status"], "playing");
    assert_eq!(played["status"]["tick"], 30);
    assert_eq!(played["status"]["config"]["title"], "Tumble");
    inputs.extend([press("r"), json!({})]);
    let stopped = studio("stop", &inputs);
    assert_eq!(stopped["status"]["status"], "paused");
    assert_eq!(stopped["status"]["tick"], 0);

    // Right-click on Tumble's crates (through the viewport, scaled 0.9375).
    let mut inputs = vec![press("p")];
    inputs.extend((0..10).map(|_| json!({})));
    inputs.push(press("p"));
    let at = json!({"x": 578, "y": 330});
    inputs.push(json!({"pressed": {"mouse-right": true}, "keys": {"mouse-right": true}, "mouse": at}));
    inputs.push(json!({"mouse": at}));
    let picked = studio("pick", &inputs);
    assert_eq!(picked["picked"], json!(["crate1"]));
}

/// `host-state(id paths)` answers only those parts of the hosted state (the
/// editor's live inspector reads one entity this way).
#[test]
fn state_paths_answer_only_those_parts() {
    let dir = std::env::temp_dir().join(format!("gay-host-{}-paths", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let game = r#"!ys-0
defn init(env):
  paths =: hash-map("id" ["entities" "crate1" "id"] "pos" ["entities" "crate1" "pos"] "nope" ["nothing" "here"])
  fx: hash-map("got" nil) host-open("g" "examples/games/tumble") host-step("g") host-state("g" paths)
defn update(s in):
  st =: host-state-of(in "g")
  if st: assoc(s "got" st) s
defn view(s): vector()
"#;
    std::fs::write(dir.join("main.ys"), game).unwrap();
    std::fs::write(dir.join("in.jsonl"), "{\"seed\": 1}\n{}\n{}\n{}\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_gay"))
        .current_dir(root())
        .arg("shot")
        .arg(&dir)
        .arg("--out")
        .arg(dir.join("shot.png"))
        .arg("--input")
        .arg(dir.join("in.jsonl"))
        .arg("--state")
        .arg(dir.join("state.json"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    let state: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("state.json")).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let got = &state["got"];
    assert_eq!(got["id"], "crate1", "{state}");
    assert!(got["pos"].is_array(), "{state}");
    assert!(got["nope"].is_null(), "{state}");
    assert_eq!(got.as_object().unwrap().len(), 3, "{state}");
}

const DEBUG_CHILD: &str = "!ys-0
defn init(env): hash-map(\"n\" 0)
defn update(s in):
  n =: inc(get(s \"n\"))
  assoc: s \"n\" n
defn view(s): vector()
";

const DEBUG_HOST: &str = "!ys-0
defn init(env): fx(hash-map(\"debugs\" vector()) host-open(\"g\" \"child\"))
defn on(p k e): if(get(p k) vector(e) vector())
BP =: vector(hash-map(\"file\" \"main.ys\" \"line\" 4))
defn update(s in):
  p =: get(in \"pressed\" {})
  s2 =: assoc(s \"debugs\" conj(get(s \"debugs\") host-debug-of(in \"g\")) \"tick\" host-tick(in \"g\") \"value\" or(host-debug-value-of(in \"g\") get(s \"value\")) \"profile\" or(host-profile-of(in \"g\") get(s \"profile\")) \"frames\" or(host-frames-of(in \"g\") get(s \"frames\")))
  effects =:
    concat:
      on(p \"b\" host-debug(\"g\" hash-map(\"breakpoints\" BP)))
      on(p \"b\" host-play(\"g\"))
      on(p \"s\" host-debug-step(\"g\" \"over\"))
      on(p \"v\" host-debug(\"g\" hash-map(\"value\" hash-map(\"name\" \"n\"))))
      on(p \"c\" host-debug(\"g\" hash-map(\"breakpoints\" vector() \"step\" \"continue\")))
      on(p \"p\" host-profile(\"g\"))
      on(p \"t\" host-profile-take(\"g\"))
  apply: fx s2 effects
defn view(s): vector()
";

/// The hosted game's debugger and profiler, through host-debug and
/// host-profile (a game hosting a small counter).
#[test]
fn hosted_game_debugger_and_profiler() {
    let dir = std::env::temp_dir().join(format!("gay-host-debug-{}", std::process::id()));
    for (path, text) in [("host/main.ys", DEBUG_HOST), ("child/main.ys", DEBUG_CHILD)] {
        std::fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
        std::fs::write(dir.join(path), text).unwrap();
    }
    let none = json!({});
    let inputs = [press("p"), press("b"), none.clone(), none.clone(), press("v"), press("s"), none.clone(), press("t"),
        press("c"), none.clone(), none.clone(), none.clone()];
    let mut rec = json!({"seed": 1}).to_string() + "\n";
    for i in &inputs {
        rec += &format!("{i}\n");
    }
    std::fs::write(dir.join("in.jsonl"), rec).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_gay"))
        .current_dir(&dir)
        .args(["shot", "host", "--out", "shot.png", "--input", "in.jsonl", "--state", "state.json"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    let state: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("state.json")).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let debugs = state["debugs"].as_array().unwrap();
    // Input i's update sees the answers to input i-1's effects.
    assert!(debugs[1].is_null(), "off at first: {}", debugs[1]);
    // b: on, and playing; the first tick of the child hits line 4 and pauses.
    let paused = debugs.iter().position(|d| d["paused"] == true).expect("paused");
    let stop = &debugs[paused]["stop"];
    assert_eq!((stop["file"].as_str(), stop["line"].as_u64(), stop["hit"].as_bool()), (Some("main.ys"), Some(4), Some(true)), "{stop}");
    assert_eq!(stop["stack"][0]["name"], "update");
    // While paused the child doesn't tick.
    assert_eq!(debugs[4]["stop"]["line"], 4);
    // v asked for n's value (none yet on line 4: n is bound by it); s stepped over to line 5.
    assert_eq!(debugs[6]["stop"]["line"], 5, "{}", debugs[6]);
    assert_eq!(debugs[6]["stop"]["locals"].as_array().unwrap().iter().find(|l| l["name"] == "n").unwrap()["value"], "1");
    assert_eq!(state["value"]["name"], "n");
    // c: continue with no breakpoints: it plays on.
    let last = debugs.last().unwrap();
    assert_eq!(last["paused"], false, "{last}");
    assert!(state["tick"].as_u64().unwrap() > 1, "{}", state["tick"]);
    // p then t: the profile of the child's updates.
    let rows = state["profile"].as_array().expect("profile rows");
    let update = rows.iter().find(|r| r["name"] == "update").expect("update row");
    assert_eq!((update["file"].as_str(), update["line"].as_u64()), (Some("main.ys"), Some(3)), "{update}");
    // And each of its updates' times since p (crates/gay-ys-host/src/frames.rs).
    let frames = &state["frames"];
    let ticks = frames["ticks"].as_array().expect("frames ticks");
    assert!(!ticks.is_empty(), "{frames}");
    assert!(ticks.iter().all(|t| t["tick-ms"].as_f64().is_some() && t["frame-ms"].is_null()), "{frames}");
    assert_eq!(frames["count"].as_u64(), Some(ticks.len() as u64));
    assert!(frames["summary"]["tick-ms"]["p95"].as_f64().is_some(), "{frames}");
    assert!(frames["spikes"].is_array());
}

const EVAL_HOST: &str = "!ys-0
defn init(env): fx(hash-map(\"evals\" vector()) host-open(\"g\" \"child\"))
defn on(p k e): if(get(p k) vector(e) vector())
A =: \"=>: S.n + 40\"
B =: \"assoc(S \\\"n\\\" 7)\"
D =: \"=>: nope(1)\"
E =: \"defn twice(x): x * 2\\n=>: twice(S.n)\"
defn update(s in):
  p =: get(in \"pressed\" {})
  a =: host-eval-of(in \"g\")
  s2 =: assoc(s \"evals\" if(a conj(get(s \"evals\") a) get(s \"evals\")) \"st\" or(host-state-of(in \"g\") get(s \"st\")))
  s2 =: assoc(s2 \"logs\" concat(get(s \"logs\" []) host-logs-of(in \"g\")))
  effects =:
    concat:
      on(p \"p\" host-play(\"g\"))
      on(p \"a\" host-eval(\"g\" A {\"n\" 1}))
      on(p \"b\" host-eval(\"g\" B {\"set\" true \"n\" 2}))
      on(p \"c\" host-state(\"g\"))
      on(p \"d\" host-eval(\"g\" D {\"n\" 3}))
      on(p \"e\" host-eval(\"g\" E {\"n\" 4}))
  apply: fx s2 effects
defn view(s): vector()
";

/// The Console: host-eval runs YS in the hosted game with S bound to its
/// state, replaces the state with "set", and reports errors.
#[test]
fn hosted_game_eval_answers_and_sets_the_state() {
    let dir = std::env::temp_dir().join(format!("gay-host-eval-{}", std::process::id()));
    let child = "!ys-0\ndefn init(env): hash-map(\"n\" 2)\ndefn update(s in): fx(s hash-map(\"log\" \"hello\"))\ndefn view(s): vector()\n";
    for (path, text) in [("host/main.ys", EVAL_HOST), ("child/main.ys", child)] {
        std::fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
        std::fs::write(dir.join(path), text).unwrap();
    }
    let none = json!({});
    let inputs = [none.clone(), press("a"), none.clone(), press("b"), none.clone(), press("c"), none.clone(),
        press("d"), none.clone(), press("e"), none.clone(), press("p"), none.clone(), none];
    let mut rec = json!({"seed": 1}).to_string() + "\n";
    for i in &inputs {
        rec += &format!("{i}\n");
    }
    std::fs::write(dir.join("in.jsonl"), rec).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_gay"))
        .current_dir(&dir)
        .args(["shot", "host", "--out", "shot.png", "--input", "in.jsonl", "--state", "state.json"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    let state: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("state.json")).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let evals = state["evals"].as_array().unwrap();
    assert_eq!(evals[0], json!({"n": 1, "value": 42}), "{state}");
    assert_eq!(evals[1], json!({"n": 2, "value": null}), "{state}");
    assert_eq!(state["st"]["n"], 7, "{state}");
    assert_eq!(evals[2]["n"], 3);
    assert!(evals[2]["error"].as_str().unwrap().contains("nope"), "{}", evals[2]);
    assert_eq!(evals[3], json!({"n": 4, "value": 14}), "{state}");
    // Its log effects, once it plays.
    let logs = state["logs"].as_array().unwrap();
    assert!(!logs.is_empty(), "{state}");
    assert_eq!(logs[0]["text"], "hello");
    assert!(logs[0]["tick"].as_u64().is_some(), "{}", logs[0]);
}

/// A hosted game whose code fails to load: host-error has the real error and
/// the host does not try to keep a state that was never made.
#[test]
fn a_hosted_game_that_fails_to_load_is_quiet_and_reports_its_error() {
    let dir = std::env::temp_dir().join(format!("gay-host-broken-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("broken")).unwrap();
    std::fs::write(dir.join("broken/main.ys"), "defn init(env):\n  {\"a\": [1\n").unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "defn init(env):\n  fx({} host-open(\"b\" \"broken\") host-play(\"b\"))\n\n\
         defn update(s in):\n  assoc: s \"err\" host-error(in \"b\")\n\n\
         defn view(s):\n  vector:\n    hash-map(\"rect\" [0 0 10 10] \"color\" \"#fff\")\n",
    )
    .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_gay"))
        .current_dir(&dir)
        .args(["shot", ".", "--ticks", "30", "--out"])
        .arg(dir.join("shot.png"))
        .arg("--state")
        .arg(dir.join("state.json"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(!err.contains("keeping state"), "{err}");
    let state: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("state.json")).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(state["err"].as_str().unwrap_or("").contains("load error"), "{state}");
}

/// Run the game in `dir` (a folder with a main.ys) headless from `cwd` for
/// 20 ticks: its final state, and what it printed.
fn shot_in(cwd: &Path, dir: &Path) -> (Value, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_gay"))
        .current_dir(cwd)
        .arg("shot")
        .arg(dir)
        .args(["--ticks", "20", "--out"])
        .arg(dir.join("shot.png"))
        .arg("--state")
        .arg(dir.join("state.json"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(out.status.success(), "{err}");
    let state = serde_json::from_str(&std::fs::read_to_string(dir.join("state.json")).unwrap()).unwrap();
    (state, err)
}

/// A game that opens `open` (a host-open call) and plays it, keeping the
/// hosted game's error and tick in its state.
fn hosting_game(dir: &Path, open: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("main.ys"),
        format!(
            "defn init(env):\n  fx({{}} {open} host-play(\"b\"))\n\n\
             defn update(s in):\n  assoc(s \"err\" host-error(in \"b\") \"tick\" host-tick(in \"b\"))\n\n\
             defn view(s):\n  vector:\n    hash-map(\"rect\" [0 0 10 10] \"color\" \"#fff\")\n"
        ),
    )
    .unwrap();
}

/// (Texts here have no ": ": the call is one plain YAML scalar.)
/// `files` as a YS call: hash-map("path" "text" ...).
fn ys_files(files: &Value) -> String {
    let parts: Vec<String> = files.as_object().unwrap().iter().map(|(k, v)| format!("{} {}", json!(k), v)).collect();
    format!("hash-map({})", parts.join(" "))
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("gay-host-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const PLAYER_MAIN: &str = "defn init(env):\n  hash-map(\"n\" 0)\n\ndefn update(s in):\n  assoc(s \"n\" bump(get(s \"n\")))\n\n\
                           defn view(s):\n  vector:\n    hash-map(\"rect\" [0 0 4 4] \"color\" \"#fff\")\n";

#[test]
fn a_hosted_game_runs_from_files_in_memory() {
    // No folder "player" exists anywhere: main.ys and src/ come in the effect,
    // and its src file (bump) is loaded before main.ys.
    let dir = temp("memory");
    let files = json!({"main.ys": PLAYER_MAIN, "src/10-bump.ys": "defn bump(n):\n  n + 1\n"});
    hosting_game(&dir, &format!("host-open(\"b\" \"player\" hash-map(\"files\" {}))", ys_files(&files)));
    let (state, err) = shot_in(&dir, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(state["err"].is_null(), "{state} {err}");
    assert!(state["tick"].as_u64().unwrap() >= 10, "{state}");
}

#[test]
fn messages_go_to_the_hosted_game_and_back() {
    // The hosted game sends back each message it gets, as {"echo" m}.
    let dir = temp("messages");
    let echo = "defn init(env):\n  hash-map(\"n\" 0)\n\ndefn echo(m):\n  to-host(hash-map(\"echo\" m))\n\n\
                defn update(s in):\n  apply(fx s map(echo from-host(in)))\n\ndefn view(s):\n  vector()\n";
    let open = format!(
        "host-open(\"b\" \"echo\" hash-map(\"files\" {})) host-send(\"b\" \"ping\") host-send(\"b\" hash-map(\"n\" 2))",
        ys_files(&json!({"main.ys": echo}))
    );
    std::fs::write(
        dir.join("main.ys"),
        format!(
            "defn init(env):\n  fx({{}} {open} host-play(\"b\"))\n\n\
             defn update(s in):\n  assoc(s \"got\" concat(get(s \"got\" []) host-messages-of(in \"b\")))\n\n\
             defn view(s):\n  vector()\n"
        ),
    )
    .unwrap();
    let (state, err) = shot_in(&dir, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(state["got"], json!([{"echo": "ping"}, {"echo": {"n": 2}}]), "{err}");
}

#[test]
fn a_runaway_update_stops_with_an_error_the_host_sees_and_a_restart_fixes_it() {
    let dir = temp("runaway");
    let files = json!({"main.ys": PLAYER_MAIN, "src/10-bump.ys": "defn spin(n):\n  recur(n + 1)\n\ndefn bump(n):\n  spin(n)\n"});
    hosting_game(&dir, &format!("host-open(\"b\" \"player\" hash-map(\"files\" {} \"time-limit\" 100))", ys_files(&files)));
    let started = std::time::Instant::now();
    let (state, err) = shot_in(&dir, &dir);
    assert!(started.elapsed().as_secs() < 30, "took {:?}", started.elapsed());
    assert!(state["err"].as_str().unwrap_or("").contains("kept running"), "{state} {err}");
    // Fixed code in a restart clears the error and the game runs again.
    let good = ys_files(&json!({"main.ys": PLAYER_MAIN, "src/10-bump.ys": "defn bump(n):\n  n + 1\n"}));
    let bad = ys_files(&files);
    std::fs::write(
        dir.join("main.ys"),
        format!(
            "defn init(env):\n  fx({{}} host-open(\"b\" \"player\" hash-map(\"files\" {bad} \"time-limit\" 100)) host-play(\"b\"))\n\n\
             defn update(s in):\n  t =: get(s \"t\" 0)\n  s2 =: assoc(s \"t\" (t + 1) \"err\" host-error(in \"b\") \"tick\" host-tick(in \"b\"))\n  \
             =>: if((t == 5) fx(s2 host-restart(\"b\" hash-map(\"files\" {good}))) s2)\n\n\
             defn view(s):\n  vector:\n    hash-map(\"rect\" [0 0 10 10] \"color\" \"#fff\")\n"
        ),
    )
    .unwrap();
    let (state, err) = shot_in(&dir, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(state["err"].is_null(), "{state} {err}");
    assert!(state["tick"].as_u64().unwrap() >= 5, "{state}");
}

#[test]
fn a_hosted_games_folder_is_relative_to_the_hosting_game() {
    let work = temp("paths");
    let game = work.join("game");
    let cwd = work.join("cwd");
    std::fs::create_dir_all(&cwd).unwrap();
    // game/inner is next to the game's main.ys; cwd/legacy is only in the cwd.
    for d in [game.join("inner"), cwd.join("legacy")] {
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("main.ys"), PLAYER_MAIN.replace("bump(get(s \"n\"))", "(get(s \"n\") + 1)")).unwrap();
    }
    hosting_game(&game, "host-open(\"b\" \"inner\")");
    let (state, err) = shot_in(&cwd, &game);
    assert!(state["err"].is_null() && state["tick"].as_u64().unwrap() >= 10, "{state} {err}");
    assert!(!err.contains("warning: host-open"), "{err}");

    // Not there: the cwd's folder, with a warning that this ends in 0.3.
    hosting_game(&game, "host-open(\"b\" \"legacy\")");
    let (state, err) = shot_in(&cwd, &game);
    assert!(state["err"].is_null() && state["tick"].as_u64().unwrap() >= 10, "{state} {err}");
    assert!(err.contains("warning: host-open \"legacy\"") && err.contains("goes away in 0.3"), "{err}");

    // `..` reaches a game beside it, from a cwd above both: no warning.
    let sib = work.join("sib");
    std::fs::create_dir_all(&sib).unwrap();
    std::fs::write(sib.join("main.ys"), PLAYER_MAIN.replace("bump(get(s \"n\"))", "(get(s \"n\") + 1)")).unwrap();
    hosting_game(&game, "host-open(\"b\" \"../sib\")");
    let (state, err) = shot_in(&work, &game);
    assert!(state["err"].is_null() && state["tick"].as_u64().unwrap() >= 10, "{state} {err}");
    assert!(!err.contains("warning: host-open"), "{err}");
    // But not out of the root (the cwd) and the game's folder.
    let (state, _) = shot_in(&cwd, &game);
    assert!(state["err"].as_str().unwrap_or("").contains("leads out of the current directory"), "{state}");
    // root:// is no special name.
    hosting_game(&game, "host-open(\"b\" \"root://legacy\")");
    let (state, _) = shot_in(&cwd, &game);
    assert!(state["err"].as_str().unwrap_or("").contains("inside the root"), "{state}");

    // Neither: the error names the game's own folder.
    hosting_game(&game, "host-open(\"b\" \"nowhere\")");
    let (state, _) = shot_in(&cwd, &game);
    let _ = std::fs::remove_dir_all(&work);
    let e = state["err"].as_str().unwrap_or("");
    assert!(e.contains("no game at") && e.contains("game/nowhere"), "{state}");
}

/// An editor's restart gives the hosted game env.edit (the scene it has
/// open) and its unsaved input.yaml (env.input): #645.
#[test]
fn a_restart_gives_init_env_edit_and_input() {
    let dir = temp("env-edit");
    let player = dir.join("player");
    std::fs::create_dir_all(&player).unwrap();
    std::fs::write(
        player.join("main.ys"),
        "defn init(env):\n  hash-map(\"edit\" get(env \"edit\") \"input\" get(env \"input\"))\n\n\
         defn update(s in): s\n\n\
         defn view(s):\n  vector:\n    hash-map(\"rect\" [0 0 4 4] \"color\" \"#fff\")\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "defn init(env):\n  fx({} host-open(\"b\" \"player\"))\n\n\
         defn update(s in):\n  t =: get(s \"t\" 0)\n  s2 =: assoc(s \"t\" (t + 1) \"got\" host-state-of(in \"b\"))\n  \
         restart =: host-restart(\"b\" hash-map(\"edit\" hash-map(\"scene\" \"scenes/two.yaml\") \"input\" hash-map(\"jump\" [\"x\"])))\n  \
         =>: if((t == 3) fx(s2 restart host-step(\"b\")) if((t > 5) fx(s2 host-state(\"b\")) s2))\n\n\
         defn view(s):\n  vector:\n    hash-map(\"rect\" [0 0 10 10] \"color\" \"#fff\")\n",
    )
    .unwrap();
    let (state, err) = shot_in(&dir, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(state["got"]["edit"], json!({"scene": "scenes/two.yaml"}), "{state} {err}");
    assert_eq!(state["got"]["input"], json!({"jump": ["x"]}), "{state} {err}");
}

/// Waypost (examples/games/waypost) on these inputs: its last state.
fn waypost(name: &str, inputs: &[Value]) -> Value {
    let dir = temp(&format!("waypost-{name}"));
    let mut rec = json!({"seed": 1}).to_string() + "\n";
    for i in inputs {
        rec += &format!("{i}\n");
    }
    std::fs::write(dir.join("in.jsonl"), rec).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_gay"))
        .current_dir(root())
        .args(["shot", "examples/games/waypost", "--out"])
        .arg(dir.join("shot.png"))
        .arg("--input")
        .arg(dir.join("in.jsonl"))
        .arg("--state")
        .arg(dir.join("state.json"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    assert!(!err.contains("update():"), "{err}");
    let state: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("state.json")).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    state
}

#[test]
fn worlds_share_the_hubs_globals_through_messages() {
    let hold = |k: &str, n: usize| (0..n).map(move |_| json!({"keys": {k: true}})).collect::<Vec<_>>();
    // Into the Meadow, down and right onto the key, then on through the
    // door on the right, which asks the hub for the Cave.
    let mut inputs = vec![press("1"), json!({})];
    inputs.extend(hold("down", 12));
    inputs.extend(hold("right", 75));
    let got_key = waypost("key", &inputs);
    assert_eq!(got_key["world"], "meadow");
    assert_eq!(got_key["globals"]["items"], json!(["key"]));
    inputs.extend(hold("right", 110));
    inputs.extend([json!({}), json!({})]);
    let cave = waypost("cave", &inputs);
    assert_eq!(cave["world"], "cave");
    assert_eq!(cave["globals"]["visited"], json!(["meadow", "cave"]));
    assert_eq!(cave["open"], json!(["meadow", "cave"]));
    // Back to the hub: the Meadow and the Cave stay open, paused.
    inputs.extend([press("tab"), json!({})]);
    let hub = waypost("hub", &inputs);
    assert!(hub["world"].is_null());
    assert_eq!(hub["globals"]["items"], json!(["key"]));
}

#[test]
fn the_map_window_hears_of_the_world_and_moves_the_hub() {
    // M asks for the Map's package; its answer launches it in a window (a
    // replay only prints that); once it runs it is told the globals and the
    // world, and its {"go"} moves the hub like a world's door does.
    let map = |st: Value| json!({"games": {"map": st}});
    let inputs = vec![
        press("m"),
        json!({"http": {"map": {"ok": true, "status": 200, "hash": "sha256-map", "name": "waypost-map"}}}),
        map(json!({"display": "window", "status": "running"})),
        map(json!({"display": "window", "status": "running", "messages": [{"go": "cave"}]})),
        json!({}),
    ];
    let s = waypost("map", &inputs);
    assert_eq!(s["map"], "open", "{s}");
    assert_eq!(s["world"], "cave");
    assert_eq!(s["map-told"], json!([s["globals"], "cave"]), "the map heard of the move");
    let mut gone = inputs.clone();
    gone.push(map(json!({"display": "window", "status": "exited", "code": 0})));
    assert!(waypost("map-gone", &gone)["map"].is_null(), "a closed map can open again");
}

#[test]
fn a_hosted_games_answers_come_through_the_hosts_input() {
    // A replay (here a shot with input): the hosting game's recorded input
    // carries the hosted game's http answer, which reaches the hosted
    // game's next update; nothing is sent.
    let dir = temp("answers");
    std::fs::create_dir_all(dir.join("world")).unwrap();
    std::fs::write(
        dir.join("world/main.ys"),
        "!ys-0\ndefn config()::\n  http: {hosts: [api.example.org]}\n\n\
         defn init(env):\n  fx:\n    hash-map()\n    hash-map(\"http\" \"get\" \"id\" \"hi\" \"url\" \"https://api.example.org/hi\")\n\n\
         defn update(s in):\n  a =: http-answer(in \"hi\")\n  if a:\n    then: fx(s to-host(get(a \"text\")))\n    else: s\n\n\
         defn view(s): vector()\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefn init(env):\n  fx:\n    hash-map(\"got\" vector())\n    host-open(\"w\" \"world\")\n    host-play(\"w\")\n\n\
         defn update(s in):\n  assoc(s \"got\" concat(s.got host-messages-of(in \"w\")))\n\n\
         defn view(s):\n  vector:\n    host-viewport(\"w\" [0 0 10 10])\n",
    )
    .unwrap();
    let answer = json!({"games": {"w": {"status": "playing", "tick": 1, "config": {}, "answers": {"http": {"hi": {"ok": true, "status": 200, "text": "hello"}}}}}});
    let mut rec = json!({"seed": 1}).to_string() + "\n{}\n" + &answer.to_string() + "\n";
    for _ in 0..4 {
        rec += "{}\n";
    }
    std::fs::write(dir.join("in.jsonl"), rec).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_gay"))
        .current_dir(&dir)
        .arg("shot")
        .arg(&dir)
        .arg("--input")
        .arg(dir.join("in.jsonl"))
        .arg("--out")
        .arg(dir.join("shot.png"))
        .arg("--state")
        .arg(dir.join("state.json"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(out.status.success(), "{err}");
    let state: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("state.json")).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(state["got"], json!(["hello"]), "{err}");
}

#[test]
fn the_orchard_asks_before_its_update_writes_more() {
    // 3 downloads the Orchard (signed by someone else) and enters it; the
    // world-update plugin looks at its release statement at once. 2.0.0
    // wants the shared key apples, which the Orchard may not write yet: its
    // {"set"} is dropped, the hub asks, and Y downloads 2.0.0.
    let o1 = json!({"version": "1.0.0", "hash": "sha256-o1", "urls": ["orchard-1.0.0.gay"]});
    let o2 = json!({"version": "2.0.0", "hash": "sha256-o2", "urls": ["orchard-2.0.0.gay"],
                    "migrates-from": "1.0.0", "wants": {"shared": ["apples"]}});
    let did = "did:web:orchard.example";
    let statement = json!({"ok": true, "status": 200, "now": 1000, "signer": {"did": did},
                           "release": {"id": "orchard.example/orchard", "did": did, "releases": [o2, o1]}});
    let inputs = vec![
        press("3"),
        json!({"http": {"orchard": {"ok": true, "status": 200, "hash": "sha256-o1",
               "game": {"id": "orchard.example/orchard", "version": "1.0.0"},
               "signature": {"verified": true, "did": did}}}}),
        json!({"http": {"wu-release:orchard": statement},
               "games": {"orchard": {"status": "playing", "messages": [{"set": {"apples": 2}}, {"take": "apple"}]}}}),
        json!({}),
    ];
    let s = waypost("orchard", &inputs);
    assert_eq!(s["world"], "orchard", "{s}");
    assert_eq!(s["globals"]["items"], json!(["apple"]));
    assert!(s["globals"]["apples"].is_null(), "apples isn't the Orchard's to write yet");
    let w = &s["wu"]["worlds"]["orchard"];
    assert_eq!(w["ask"]["more"], json!(["shared apples"]), "{w}");
    let mut yes = inputs.clone();
    yes.extend([press("y"), json!({})]);
    let s = waypost("orchard-yes", &yes);
    let w = &s["wu"]["worlds"]["orchard"];
    assert_eq!(w["step"], "fetch", "{w}");
    assert_eq!(w["next-keys"], json!(["apples"]), "{w}");
}
