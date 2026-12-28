//! Tests of src/host.rs.

use super::*;
use super::child::Child_;
use super::ops::overrides;

/// A movie of the take renders the updates played, from the files in
/// memory (not the folder's), and a scrub back or a recall cuts or ends it.
#[test]
fn a_movie_renders_the_take() {
    let dir = gay_test_tmp::dir().join(format!("gay-host-movie-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // On disk: a game that only draws black. In memory: one that goes white each 30th update.
    std::fs::write(dir.join("main.ys"), "!ys-0\ndefn config():: {width: 32, height: 18, tick-rate: 60}\ndefn init(env):: {t: 0}\ndefn update(s in): s\ndefn view(s): []\n").unwrap();
    let code = "!ys-0\ndefn config():: {width: 32, height: 18, tick-rate: 60, background: '#000000'}\ndefn init(env):: {t: 0}\ndefn update(s in): assoc(s \"t\" (s.t + 1))\ndefn view(s)::\n- rect:: vector(0 0 if(((s.t % 30) == 0) 32 1) 18)\n  color: '#ffffff'\n";
    let mut c = Child_::new(dir.clone(), 1, true);
    c.handle(&json!({"op": "open", "files": {"main.ys": code}}));
    let r = c.handle(&json!({"op": "movie", "out": "movies/none"}));
    assert!(r["problem"].as_str().unwrap().contains("nothing to render"), "{r}");
    let inputs: Vec<Value> = (0..30).map(|_| json!({"dt": 1.0 / 60.0})).collect();
    c.handle(&json!({"op": "update", "inputs": inputs}));
    assert_eq!(c.take.as_ref().map(Vec::len), Some(30));
    let r = c.handle(&json!({"op": "movie", "out": "../out"}));
    assert!(r["problem"].as_str().unwrap().contains("inside the game's folder"), "{r}");
    let r = c.handle(&json!({"op": "movie", "out": "movies/take"}));
    assert_eq!(r["movie"]["status"], "rendering", "{r}");
    // A second one waits for the first, which keeps its progress.
    let r = c.handle(&json!({"op": "movie", "out": "movies/again"}));
    assert!(r["problem"].as_str().unwrap().contains("still rendering"), "{r}");
    let t = Instant::now();
    let done = loop {
        let r = c.handle(&json!({"op": "movie"}));
        if r["movie"]["status"] != "rendering" || t.elapsed() > Duration::from_secs(120) {
            break r["movie"].clone();
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!(done["frames"], 31);
    let px = |k: u32| *image::open(dir.join(format!("movies/take/frame-{k:05}.png"))).unwrap().to_rgba8().get_pixel(20, 9);
    assert_eq!(px(30), image::Rgba([255, 255, 255, 255]), "update 30 goes white, as in memory");
    assert_eq!(px(29), image::Rgba([0, 0, 0, 255]));
    // A second movie to the same name keeps the first.
    c.handle(&json!({"op": "movie", "out": "movies/take"}));
    let t = Instant::now();
    let again = loop {
        let r = c.handle(&json!({"op": "movie"}));
        if r["movie"]["status"] != "rendering" || t.elapsed() > Duration::from_secs(120) {
            break r["movie"].clone();
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(again["status"], "done", "{again}");
    assert_eq!(again["out"], "movies/take-2");
    assert!(dir.join("movies/take/frame-00030.png").exists() && dir.join("movies/take-2/frame-00030.png").exists());
    // A recall can't be replayed from the start.
    c.handle(&json!({"op": "keep", "as": "k"}));
    c.handle(&json!({"op": "recall", "as": "k"}));
    assert!(c.take.is_none());
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_process_that_ends_while_paused_is_reaped() {
    let child = Command::new("true").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut hosts = Hosts::new(1);
    let mut h = Host::new(PathBuf::from("."), false, json!({}));
    h.proc = Some(Proc::new(child).unwrap());
    for _ in 0..200 {
        if let Some(Some(c)) = h.proc.as_mut().map(|p| p.child.as_mut())
            && c.try_wait().ok().flatten().is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    hosts.games.insert("g".into(), h);
    let st = hosts.status();
    assert_eq!(st["g"]["status"], "error");
    assert!(hosts.games["g"].proc.is_none());
    assert!(hosts.views()["g"].error.is_some());
}

#[cfg(unix)]
#[test]
fn a_stuck_game_never_blocks_and_says_so() {
    // `sleep` reads nothing and answers nothing: a game stuck in a loop.
    let child = Command::new("sleep").arg("30").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut hosts = Hosts::new(1);
    let mut h = Host::new(PathBuf::from("."), false, json!({}));
    h.proc = Some(Proc::new(child).unwrap());
    h.playing = true;
    hosts.games.insert("g".into(), h);
    let t = Instant::now();
    hosts.effect(&json!({"game": "step", "id": "g", "ticks": 3}));
    hosts.advance(&json!({"pressed": {"a": true}}), 1.0 / 60.0, &[], &mut |_, _| json!([]));
    assert!(t.elapsed() < Duration::from_millis(500));
    assert_eq!(hosts.status()["g"]["busy"], true);
    // Its update waits, holding the input, until the step is answered.
    assert!(hosts.games["g"].held.is_some());
    hosts.games.get_mut("g").unwrap().sent[0].1 -= SLOW;
    hosts.status();
    let note = hosts.views()["g"].error.clone().unwrap_or_default();
    assert!(note.contains("not answering"), "{note}");
    let t = Instant::now();
    hosts.effect(&json!({"game": "close", "id": "g"}));
    assert!(t.elapsed() < Duration::from_millis(100));
}

#[cfg(unix)]
#[test]
fn an_answer_is_taken_while_another_is_pending() {
    // Answers the first request (by echoing it) and then nothing. It waits
    // a moment, so the first status below doesn't take the answer already.
    let child = Command::new("sh")
        .args(["-c", "read l; sleep 0.3; echo \"$l\"; sleep 30"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut hosts = Hosts::new(1);
    let mut h = Host::new(PathBuf::from("."), false, json!({}));
    h.proc = Some(Proc::new(child).unwrap());
    hosts.games.insert("g".into(), h);
    hosts.effect(&json!({"game": "state", "id": "g"}));
    hosts.effect(&json!({"game": "step", "id": "g"}));
    hosts.status();
    hosts.views();
    let t = Instant::now();
    while !hosts.answered() && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
    }
    // The state's answer came: a turn-based host updates to see it, and
    // the view is handed on even though the step is still pending.
    assert!(hosts.dirty);
    let st = hosts.status();
    assert_eq!(st["g"]["busy"], true);
    assert!(st["g"].get("state").is_some());
    assert!(!hosts.answered());
}

/// env.edit (the scene file the editor has open) is kept like input.yaml.
#[test]
fn edit_override_is_kept_until_replaced() {
    let with = overrides(&json!({"edit": {"scene": "scenes/level2.yaml"}}), &Value::Null);
    assert_eq!(with["edit"], json!({"scene": "scenes/level2.yaml"}));
    assert_eq!(overrides(&json!({"scenes": {}}), &with)["edit"], with["edit"]);
    assert_eq!(overrides(&json!({"edit": {"scene": "scenes/b.yaml"}}), &with)["edit"], json!({"scene": "scenes/b.yaml"}));
    assert!(overrides(&json!({}), &Value::Null).get("edit").is_none());
}

#[test]
fn scene_overrides() {
    let old = json!({"scenes": {"a": 1}, "prefabs": {"p": 2}});
    assert_eq!(overrides(&json!({"scenes": {"b": 3}}), &old), json!({"scenes": {"b": 3}, "prefabs": {"p": 2}, "animations": {}, "tilesets": {}, "particles": {}, "vfx": {}}));
    assert_eq!(overrides(&json!({}), &Value::Null), json!({"scenes": {}, "prefabs": {}, "animations": {}, "tilesets": {}, "particles": {}, "vfx": {}}));
    let with_input = overrides(&json!({"input": {"actions": {"jump": ["k"]}}}), &old);
    assert_eq!(with_input["input"]["actions"]["jump"], json!(["k"]));
    assert_eq!(overrides(&json!({"scenes": {}}), &with_input)["input"], with_input["input"]);
}

/// A remote game's picture (host/remote.rs): its viewport draws it as a
/// sprite under a new name each time, read from its mount.
#[test]
fn a_remote_picture_is_drawn_in_its_viewport() {
    use gay_render::gpu::Assets as _;
    use base64::Engine as _;
    let dir = std::env::temp_dir();
    let mut h = Host::new(dir.clone(), false, json!({}));
    let png = vec![137u8, 80, 78, 71];
    h.take_shot(&json!({"shot": {"png": base64::engine::general_purpose::STANDARD.encode(&png), "size": [320, 180], "tick": 9}}));
    assert_eq!(h.view.view, vec![json!({"sprite": "remote-shot-1", "x": 0, "y": 0, "w": 320, "h": 180})].into());
    assert_eq!(h.view.size, (320, 180));
    let mut assets = h.side.shot.assets(&dir);
    assert_eq!(assets.read("remote-shot-1.png"), Ok(Some(png)));
    assert!(assets.read("remote-shot-0.png").is_err(), "only the last picture");
    // A reply without one leaves it.
    h.take_shot(&json!({"tick": 10}));
    assert_eq!(h.view.view.len(), 1);
}

/// A hosted game's answer asks for one frame, and a host whose games send
/// nothing asks for none (the editor drew without pause while idle).
#[cfg(unix)]
#[test]
fn a_hosted_game_asks_for_a_frame_only_with_news() {
    let child = Command::new("sh")
        .args(["-c", "read l; sleep 0.2; echo \"$l\"; sleep 30"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut hosts = Hosts::new(1);
    let mut h = Host::new(PathBuf::from("."), false, json!({}));
    h.proc = Some(Proc::new(child).unwrap());
    hosts.games.insert("g".into(), h);
    hosts.effect(&json!({"game": "state", "id": "g"}));
    // Whatever opening it left to show is taken by the first look.
    hosts.take_fresh();
    assert!(!hosts.take_fresh(), "nothing came yet: no frame");
    let t = Instant::now();
    let mut fresh = false;
    while !fresh && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(5));
        fresh = hosts.take_fresh();
    }
    assert!(fresh, "the answer asks for a frame");
    // Idle after it: no more frames, however often the loop looks.
    assert!((0..50).all(|_| !hosts.take_fresh()));
}

/// A hosted game's process has no renderer: the meshes it makes in init and
/// in an update go back in its replies, once each, and the renderer takes
/// them under the game's scoped names.
#[test]
fn a_hosted_games_meshes_go_back_in_its_replies() {
    let dir = gay_test_tmp::dir().join(format!("gay-host-meshes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let tri = "\"positions\" vector(0 0 0 1 0 0 0 1 0)";
    let code = format!(
        "!ys-0\ndefn config():: {{width: 32, height: 18, tick-rate: 60}}\ndefn init(env): fx(hash-map(\"t\" 0) hash-map(\"mesh-make\" \"first\" {tri}))\ndefn update(s in): if((s.t == 0) fx(assoc(s \"t\" 1) hash-map(\"mesh-make\" \"second\" {tri}) hash-map(\"mesh-free\" \"first\")) s)\ndefn view(s): vector()\n"
    );
    std::fs::write(dir.join("main.ys"), code).unwrap();
    let mut c = Child_::new(dir.clone(), 1, true);
    // Opened and not yet updated (a paused game): init's mesh is there.
    let r = c.handle(&json!({"op": "open"}));
    assert_eq!(r["meshes"].as_array().map(Vec::len), Some(1), "{r}");
    assert_eq!(r["meshes"][0]["mesh-make"], "first");
    let r = c.handle(&json!({"op": "update", "inputs": [{"dt": 1.0 / 60.0}]}));
    let names: Vec<&Value> = r["meshes"].as_array().unwrap().iter().map(|e| e.get("mesh-make").or(e.get("mesh-free")).unwrap()).collect();
    assert_eq!(names, [&json!("second"), &json!("first")], "{r}");
    let r = c.handle(&json!({"op": "update", "inputs": [{"dt": 1.0 / 60.0}]}));
    assert!(r.get("meshes").is_none(), "{r}");
    let _ = std::fs::remove_dir_all(&dir);

}

/// The renderer gets the last effect for each mesh, under the game's scoped
/// name, and frees what a game made when it closes or another opens under its id.
#[test]
fn a_hosted_games_meshes_go_with_it() {
    let scoped = |id: &str, name: &str| format!("{}{name}", draw::scope_prefix(id));
    let game = |effects: &[Value]| {
        let mut h = Host::new(PathBuf::from("."), false, json!({}));
        h.take_meshes(effects);
        h
    };
    let mut hosts = Hosts::new(1);
    let first = [json!({"mesh-make": "hull", "positions": [0]}), json!({"mesh-make": "hull", "positions": [1]}), json!({"mesh-free": 5})];
    hosts.games.insert("g".into(), game(&first));
    assert_eq!(hosts.mesh_effects(), [json!({"mesh-make": scoped("g", "hull"), "positions": [1]})]);
    assert!(hosts.mesh_effects().is_empty());
    // Another game under the same id: the first one's mesh goes before its own come.
    hosts.games.insert("g".into(), game(&[json!({"mesh-make": "mast"})]));
    assert_eq!(hosts.mesh_effects(), [json!({"mesh-free": scoped("g", "hull")}), json!({"mesh-make": scoped("g", "mast")})]);
    hosts.games.remove("g");
    assert_eq!(hosts.mesh_effects(), [json!({"mesh-free": scoped("g", "mast")})]);
    assert!(hosts.mesh_effects().is_empty());
}

/// A mesh freed by an update stays until the next one: a viewport's `between`
/// still draws the view before, which has it. Made again, it isn't freed.
#[test]
fn a_freed_mesh_stays_for_the_view_before() {
    let scoped = |name: &str| format!("{}{name}", draw::scope_prefix("g"));
    let update = |hosts: &mut Hosts, effects: Value| {
        hosts.games.get_mut("g").unwrap().take(&json!({"before": true, "view": [], "meshes": effects}));
        hosts.mesh_effects()
    };
    let mut hosts = Hosts::new(1);
    hosts.games.insert("g".into(), Host::new(PathBuf::from("."), false, json!({})));
    assert_eq!(update(&mut hosts, json!([{"mesh-make": "hull"}])), [json!({"mesh-make": scoped("hull")})]);
    assert!(update(&mut hosts, json!([{"mesh-free": "hull"}])).is_empty());
    // A reply without an update (a keep) shows the same pair again.
    hosts.games.get_mut("g").unwrap().take(&json!({"view": []}));
    assert!(hosts.mesh_effects().is_empty());
    assert_eq!(update(&mut hosts, json!([])), [json!({"mesh-free": scoped("hull")})]);
    assert_eq!(update(&mut hosts, json!([{"mesh-make": "mast"}])), [json!({"mesh-make": scoped("mast")})]);
    assert!(update(&mut hosts, json!([{"mesh-free": "mast"}])).is_empty());
    assert_eq!(update(&mut hosts, json!([{"mesh-make": "mast"}])), [json!({"mesh-make": scoped("mast")})]);
    assert!(update(&mut hosts, json!([])).is_empty());
}

/// A viewport's `between` gets the views of the last two updates, however
/// many ran at once, and none across a restart, a recall or a new state.
#[test]
fn a_view_comes_with_the_one_before_it() {
    let dir = gay_test_tmp::dir().join(format!("gay-host-pair-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let code = "!ys-0\ndefn config():: {width: 32, height: 18}\ndefn init(env):: {t: 0}\ndefn update(s in): assoc(s \"t\" (s.t + 1))\ndefn view(s)::\n- rect:: vector(s.t 0 1 1)\n";
    let mut c = Child_::new(dir.clone(), 1, true);
    let mut h = Host::new(dir.clone(), true, json!({}));
    let mut ask = |req: Value| {
        h.take(&c.handle(&req));
        let x = |v: &Vec<Value>| v[0]["rect"][0].as_i64().unwrap();
        (h.view.before.as_deref().map(x), x(&h.view.view))
    };
    let steps = |n: usize| json!({"op": "update", "inputs": vec![json!({}); n]});
    assert_eq!(ask(json!({"op": "open", "files": {"main.ys": code}})), (None, 0));
    assert_eq!(ask(steps(1)), (Some(0), 1));
    assert_eq!(ask(steps(4)), (Some(4), 5));
    assert_eq!(ask(json!({"op": "keep"})), (Some(4), 5), "nothing moved: the same pair");
    assert_eq!(ask(json!({"op": "state"})), (Some(4), 5));
    assert_eq!(ask(steps(1)), (Some(5), 6));
    assert_eq!(ask(json!({"op": "recall"})), (None, 5));
    assert_eq!(ask(steps(1)), (Some(5), 6));
    assert_eq!(ask(json!({"op": "set-state", "state": {"t": 20}})), (None, 20));
    assert_eq!(ask(json!({"op": "restart"})), (None, 0));
    let _ = std::fs::remove_dir_all(&dir);
}

/// An open with a recording plays it: its seed, saves and params, its inputs
/// in place of the ones sent, back with a recall or a restart, and no
/// further than its end. `watch` tells the state after each update.
#[test]
fn a_hosted_game_plays_a_recording() {
    let dir = gay_test_tmp::dir().join(format!("gay-host-replay-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let code = "!ys-0\ndefn config():: {width: 32, height: 18}\ndefn init(env): hash-map(\"x\" 0 \"best\" get-in(env [\"saves\" \"main\" \"best\"]) \"way\" get-in(env [\"params\" \"way\"]))\ndefn update(s in): fx(assoc(s \"x\" (s.x + if(get(in.keys \"right\") 10 1))) hash-map(\"save\" hash-map(\"best\" 99)))\ndefn view(s)::\n- rect:: vector(s.x 0 1 1)\n";
    std::fs::write(dir.join("main.ys"), code).unwrap();
    let mut rec = json!({"format": 1, "seed": 5, "saves": {"main": {"best": 7}}, "params": {"way": "north"}}).to_string();
    for k in [json!({}), json!({"right": true}), json!({}), json!({}), json!({"right": true})] {
        rec += &format!("\n{}", json!({"keys": k}));
    }
    std::fs::write(dir.join("run.jsonl"), rec).unwrap();

    let mut c = Child_::new(dir.clone(), 1, true);
    let mut h = Host::new(dir.clone(), true, json!({}));
    let r = c.handle(&json!({"op": "open", "replay": dir.join("run.jsonl"), "live": true}));
    assert_eq!((r["error"].clone(), r["replay"].clone()), (Value::Null, json!(5)), "{r}");
    let g = c.game.as_ref().unwrap();
    assert_eq!((g.seed, g.recorded, g.http.live), (5, true, false));
    gay_core::game::set_start_params(Map::new()); // the process's: other tests open games too
    let state = |c: &mut Child_| c.handle(&json!({"op": "state"}))["state"].clone();
    assert_eq!(state(&mut c), json!({"x": 0, "best": 7, "way": "north"}));
    // The keys sent are not the ones it gets.
    let steps = |n: usize| json!({"op": "update", "inputs": vec![json!({"keys": {"right": true}}); n], "watch": {"x": ["x"], "none": ["y", "z"]}});
    let r = c.handle(&steps(3));
    assert_eq!(r["watch"], json!({"from": 1, "values": {"x": [1, 11, 12], "none": [null, null, null]}}), "{r}");
    assert_eq!((&r["view"][0]["rect"][0], &r["before"][0]["rect"][0]), (&json!(12), &json!(11)));
    c.handle(&json!({"op": "keep", "as": "k"}));
    h.playing = true;
    h.take(&r);
    assert!(h.playing);
    // Past the end: only the updates there are.
    let r = c.handle(&steps(9));
    assert_eq!((&r["tick"], &r["watch"]["values"]["x"]), (&json!(5), &json!([13, 23])));
    h.take(&r);
    assert!(!h.playing, "it pauses at the end");
    let s = h.status(None);
    assert_eq!(s["replay"], json!({"ticks": 5, "done": true}));
    assert_eq!(s["watch"][1], json!({"from": 4, "values": {"x": [13, 23], "none": [null, null]}}), "{s}");
    assert!(h.status(None).get("watch").is_none(), "told once");
    let r = c.handle(&steps(1));
    assert!(r.get("watch").is_none() && r["tick"] == 5, "{r}");
    // Back to the kept state, and on with the inputs that followed it.
    c.handle(&json!({"op": "recall", "as": "k"}));
    let r = c.handle(&steps(2));
    assert_eq!(r["watch"], json!({"from": 4, "values": {"x": [13, 23], "none": [null, null]}}));
    // A restart begins with the recording's saves, not what the game saved since.
    c.handle(&json!({"op": "restart"}));
    assert_eq!(state(&mut c), json!({"x": 0, "best": 7, "way": "north"}));
    assert_eq!(c.handle(&steps(2))["watch"]["values"]["x"], json!([1, 11]));
    // No history, and no movie of its own.
    assert!(c.timeline.is_empty() && c.take.is_none());
    let r = c.handle(&json!({"op": "movie", "out": "m"}));
    assert!(r["problem"].as_str().unwrap().contains("gay movie"), "{r}");
    // A file that is no recording is the game's error.
    let r = Child_::new(dir.clone(), 1, true).handle(&json!({"op": "open", "replay": dir.join("main.ys")}));
    assert!(r["error"].as_str().unwrap().contains("main.ys"), "{r}");
    std::fs::write(dir.join("online.jsonl"), json!({"format": 1, "seed": 5, "net": {"player": 0, "players": 2}}).to_string() + "\n").unwrap();
    let r = Child_::new(dir.clone(), 1, true).handle(&json!({"op": "open", "replay": dir.join("online.jsonl")}));
    assert!(r["error"].as_str().unwrap().contains("recorded online"), "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}
