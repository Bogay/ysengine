//! Hosted games end to end: `gay-engine shot games/studio` runs Studio,
//! which hosts Tumble, Sprites and Picking in `gay-engine host` processes.
//! Each runs on libys (skipped without it, see scripts/get-libys.sh) and on
//! ysc, the engine's own runtime (`GAY_ENGINE_RUNTIME`, which the hosted
//! processes inherit).

use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn have_libys() -> bool {
    // scripts/check.sh skips libys outside --full (see find_libys in src/ys.rs).
    if std::env::var_os("GAY_ENGINE_SKIP_LIBYS").is_some_and(|v| !v.is_empty()) {
        return false;
    }
    std::env::var("YS_LIBYS").is_ok()
        || std::fs::read_dir(root().join("lib"))
            .map(|d| d.flatten().any(|e| e.file_name().to_string_lossy().starts_with("libys")))
            .unwrap_or(false)
}

/// Run Studio on these inputs (after a header) and return its last state.
fn studio(rt: &str, name: &str, inputs: &[Value]) -> Value {
    let dir = std::env::temp_dir().join(format!("gay-host-{}-{name}-{rt}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut rec = json!({"seed": 1}).to_string() + "\n";
    for i in inputs {
        rec += &format!("{i}\n");
    }
    std::fs::write(dir.join("in.jsonl"), rec).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_gay-engine"))
        .current_dir(root())
        .env("GAY_ENGINE_RUNTIME", rt)
        .args(["shot", "games/studio", "--out"])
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
    if !have_libys() {
        eprintln!("libys not found; skipping");
        return;
    }
    play_keep_recall_and_pick("libys");
}

#[test]
fn play_keep_recall_and_pick_through_a_viewport_on_ysc() {
    play_keep_recall_and_pick("ysc");
}

fn play_keep_recall_and_pick(rt: &str) {
    // Keep at tick 0, play 30 updates, then stop: back to tick 0, paused.
    let mut inputs = vec![press("k"), press("p")];
    inputs.extend((0..30).map(|_| json!({})));
    let played = studio(rt, "play", &inputs);
    assert_eq!(played["status"]["status"], "playing");
    assert_eq!(played["status"]["tick"], 30);
    assert_eq!(played["status"]["config"]["title"], "Tumble");
    inputs.extend([press("r"), json!({})]);
    let stopped = studio(rt, "stop", &inputs);
    assert_eq!(stopped["status"]["status"], "paused");
    assert_eq!(stopped["status"]["tick"], 0);

    // Right-click on Tumble's crates (through the viewport, scaled 0.9375).
    let mut inputs = vec![press("p")];
    inputs.extend((0..10).map(|_| json!({})));
    inputs.push(press("p"));
    let at = json!({"x": 578, "y": 330});
    inputs.push(json!({"pressed": {"mouse-right": true}, "keys": {"mouse-right": true}, "mouse": at}));
    inputs.push(json!({"mouse": at}));
    let picked = studio(rt, "pick", &inputs);
    assert_eq!(picked["picked"], json!(["crate1"]));
}

/// `host-state(id paths)` answers only those parts of the hosted state (the
/// editor's live inspector reads one entity this way).
#[test]
fn state_paths_answer_only_those_parts() {
    if !have_libys() {
        eprintln!("libys not found; skipping");
        return;
    }
    state_paths("libys");
}

#[test]
fn state_paths_answer_only_those_parts_on_ysc() {
    state_paths("ysc");
}

fn state_paths(rt: &str) {
    let dir = std::env::temp_dir().join(format!("gay-host-{}-paths-{rt}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let game = r#"!ys-0
defn init(env):
  paths =: hash-map("id" ["entities" "crate1" "id"] "pos" ["entities" "crate1" "pos"] "nope" ["nothing" "here"])
  fx: hash-map("got" nil) host-open("g" "games/tumble") host-step("g") host-state("g" paths)
defn update(s in):
  st =: host-state-of(in "g")
  if st: assoc(s "got" st) s
defn view(s): vector()
"#;
    std::fs::write(dir.join("main.ys"), game).unwrap();
    std::fs::write(dir.join("in.jsonl"), "{\"seed\": 1}\n{}\n{}\n{}\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_gay-engine"))
        .current_dir(root())
        .env("GAY_ENGINE_RUNTIME", rt)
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
fn debug_and_profile(rt: &str) {
    let dir = std::env::temp_dir().join(format!("gay-host-debug-{}-{rt}", std::process::id()));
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
    let out = Command::new(env!("CARGO_BIN_EXE_gay-engine"))
        .current_dir(&dir)
        .env("GAY_ENGINE_RUNTIME", rt)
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
    // And each of its updates' times since p (src/frames.rs).
    let frames = &state["frames"];
    let ticks = frames["ticks"].as_array().expect("frames ticks");
    assert!(!ticks.is_empty(), "{frames}");
    assert!(ticks.iter().all(|t| t["tick-ms"].as_f64().is_some() && t["frame-ms"].is_null()), "{frames}");
    assert_eq!(frames["count"].as_u64(), Some(ticks.len() as u64));
    assert!(frames["summary"]["tick-ms"]["p95"].as_f64().is_some(), "{frames}");
    assert!(frames["spikes"].is_array());
}

#[test]
fn hosted_game_debugger_and_profiler_on_ysc() {
    debug_and_profile("ysc");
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
    let out = Command::new(env!("CARGO_BIN_EXE_gay-engine"))
        .current_dir(&dir)
        .env("GAY_ENGINE_RUNTIME", "ysc")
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
