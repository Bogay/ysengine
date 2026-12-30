//! The game's state tests: hashes, history and time travel, replays, rollback, hot reload.

use super::*;

use super::tests::*;

/// The desync check's hash: the same for equal states however they were
/// built, different for a last-bit float change or 2 vs 2.0, and the
/// hashed state is kept for a while.
#[test]
fn state_hashes_for_the_desync_check() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("crates/gay/src/testdata/savegame");
    let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
    let mut hash = |state: Value, tick: u64| {
        game.set_state(&state).unwrap();
        game.state_hash(tick, None).unwrap()
    };
    let a = hash(json!({"seed": 1, "n": 2, "x": 0.1, "v": [1, 2]}), 60);
    let b = hash(json!({"v": [1, 2], "x": 0.1, "n": 2, "seed": 1}), 120);
    let c = hash(json!({"seed": 1, "n": 2, "x": 0.10000000000000002, "v": [1, 2]}), 180);
    let d = hash(json!({"seed": 1, "n": 2.0, "x": 0.1, "v": [1, 2]}), 240);
    assert_eq!(a, b, "key order does not matter");
    assert_ne!(a, c, "the last bit of a float does");
    assert_ne!(a, d, "and so does 2 vs 2.0");
    // Which flag is set matters: the entries' hashes are added up, and these two used to add up alike.
    let door = hash(json!({"door": 1, "key": 0, "n": 5}), 360);
    let key = hash(json!({"door": 0, "key": 1, "n": 5}), 420);
    assert_ne!(door, key, "the door open or the key taken");
    // The same on the desktop and in the browser.
    assert_eq!(a, 2851622638);
    assert_eq!(game.hashed_state(120)["v"], json!([1, 2]));
    game.state_hash(300, Some(60)).unwrap();
    assert!(game.hashed_state(60).is_null());
}

/// The state stays in YS between ticks: state() fetches it once per
/// tick, set_state() replaces it, and a failing update keeps the old one.
#[test]
fn state_stays_in_ys() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("crates/gay/src/testdata/savegame");
    let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
    let input = json!({"dt": 0, "tick": 0, "keys": {}, "pressed": {}, "released": {}});
    assert_eq!(game.state()["n"], 0);
    game.update(&input);
    game.update(&input);
    assert_eq!(game.state()["n"], 2);
    game.set_state(&json!({"seed": 1, "n": 40})).unwrap();
    game.update(&input);
    assert_eq!(game.state()["n"], 41);
    game.set_state(&json!({"seed": 1, "n": null})).unwrap();
    game.update(&input);
    assert!(game.error.is_some());
    assert_eq!(game.state()["n"], Value::Null);
}

#[test]
fn history_config_key_and_line() {
    assert_eq!(Config::from_json(&json!({})).history, None);
    assert_eq!(Config::from_json(&json!({"history": 0})).history, Some(0));
    assert_eq!(Config::from_json(&json!({"history": 120})).history, Some(120));
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("crates/gay/src/testdata/savegame");
    let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
    assert_eq!(game.history_line(), "history: off");
    game.history = 3;
    assert!(game.history_line().starts_with("history: "));
    assert!(game.history_line().contains("0 states kept"));
}

/// Time travel keeps states inside YS: update() keeps each new state,
/// restore() goes back to one, and forget_after() drops the later ones.
#[test]
fn kept_states_for_time_travel() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("crates/gay/src/testdata/savegame");
    let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
    game.history = 3;
    let input = json!({"dt": 0, "tick": 0, "keys": {}, "pressed": {}, "released": {}});
    let first = game.keep().unwrap();
    let mut ids = vec![first];
    for _ in 0..4 {
        game.update(&input);
        ids.push(game.last_kept.unwrap());
    }
    assert_eq!(game.state()["n"], 4);
    // Only the last 3 are kept.
    assert_eq!(game.kept, VecDeque::from(ids[2..].to_vec()));
    game.restore(ids[2], 2);
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.state()["n"], 2);
    game.forget_after(ids[2]);
    assert_eq!(game.kept, VecDeque::from(vec![ids[2]]));
    game.update(&input);
    assert_eq!(game.state()["n"], 3);
    game.restore(ids[3], 3); // forgotten
    assert!(game.error.as_deref().unwrap_or("").contains("no longer kept"), "{:?}", game.error);
    // Forgetting returns nil, not the kept map (it would be converted to
    // JSON on every update once the history is full).
    let kept = game.kept.front().copied().unwrap();
    let r = game.eval(&format!("!ys-0\n=>: engine-forget([{}])\n", kept + 1000)).unwrap();
    assert_eq!(r, Value::Null);
}

#[test]
fn kept_history_memory_at_5000_entities() {
    let dir = gay_test_tmp::dir().join(format!("gay_5k_history_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.ys"),
        r#"!ys-0
defn init(env):
  ents =: vec(map(\(hash-map("id" _ "x" _ "y" (_ * 2))) range(5000)))
  =>: hash-map("ents" ents "n" 0)
defn update(s in):
  n =: inc(s.n)
  ents =: reduce(\(update-in _1 [_2 "x"] inc) s.ents range(25))
  =>: hash-map("ents" ents "n" n)
defn view(s): vector()
"#,
    )
    .unwrap();
    let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    game.history = 600;
    game.history_bytes = 1 << 40; // measure, but never trim yet
    game.keep().unwrap();
    let one_bytes = game.kept_bytes();
    assert!(one_bytes > 5000 * 64, "one state at 5000 entities: {one_bytes} B");
    let input = json!({"dt": 0.016, "tick": 0, "keys": {}, "pressed": {}, "released": {}});
    let started = std::time::Instant::now();
    for _ in 0..60 {
        game.update(&input);
        assert!(game.error.is_none(), "{:?}", game.error);
    }
    let per_tick = started.elapsed() / 60;
    let sixty_bytes = game.kept_bytes();
    let started = std::time::Instant::now();
    let walked = game.kept_bytes_walk();
    let walk_time = started.elapsed();
    eprintln!(
        "5000 entities: one state {one_bytes} B, 61 states {sixty_bytes} B, {per_tick:?}/tick with growth measured; \
         full walk {walked} B in {walk_time:?}"
    );
    // Structural sharing: each tick changes 25 entities, so 61 kept
    // states cost far less than 61 whole ones.
    assert!(
        sixty_bytes < one_bytes * 15,
        "expected structural sharing at 5000 entities: one={one_bytes} B, 61={sixty_bytes} B"
    );
    assert!(sixty_bytes > one_bytes, "growth counted: one={one_bytes} B, 61={sixty_bytes} B");
    // The full walk counts each state's copy of the entity vector, so
    // it can only be bigger than the estimate.
    assert!(sixty_bytes <= walked, "estimate {sixty_bytes} B over the full walk {walked} B");
    // Capping by history_bytes drops older kept states while keeping at least 1.
    game.history_bytes = one_bytes + (sixty_bytes - one_bytes) / 2;
    game.trim_history_to_bytes();
    assert!(game.kept.len() < 61, "expected trim, kept={}", game.kept.len());
    assert!(!game.kept.is_empty());
    assert!(game.kept_bytes() <= game.history_bytes);
    // Trimming keeps the history in step with what YS still holds.
    let oldest = game.oldest_kept().unwrap();
    game.restore(oldest, 0);
    assert!(game.error.is_none(), "{:?}", game.error);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn kept_history_counts_a_shared_vector_once() {
    let dir = gay_test_tmp::dir().join(format!("gay_shared_vec_history_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // A big level vector that never changes, and a counter that does.
    std::fs::write(
        dir.join("main.ys"),
        r#"!ys-0
defn init(env):
  =>: hash-map("level" vec(range(20000)) "n" 0)
defn update(s in): assoc(s "n" inc(s.n))
defn view(s): vector()
"#,
    )
    .unwrap();
    let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    game.history = 600;
    game.history_bytes = 64 << 20;
    game.keep().unwrap();
    let one_bytes = game.kept_bytes();
    let input = json!({"dt": 0.016, "tick": 0, "keys": {}, "pressed": {}, "released": {}});
    for _ in 0..599 {
        game.update(&input);
    }
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.kept.len(), 600);
    // 600 states share the one level vector: about one state's worth,
    // not 600 (the old full walk counted it per state).
    let bytes = game.kept_bytes();
    assert!(bytes < one_bytes * 2, "one={one_bytes} B, 600 states={bytes} B");
    // A cap below that trims down to the newest state only.
    game.history_bytes = one_bytes / 2;
    game.trim_history_to_bytes();
    assert_eq!(game.kept.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Updates that catch up make no view, with time travel on too; the state is kept, and its view is
/// made when somebody goes back to it.
#[test]
fn a_tick_nobody_sees_is_kept_without_its_view() {
    let dir = gay_test_tmp::dir().join(format!("gay_unseen_tick_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefn init(env):: {n: 0}\ndefn update(s in): assoc(s \"n\" inc(s.n))\ndefn view(s): vector(hash-map(\"text\" str(s.n)))\n",
    )
    .unwrap();
    let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
    game.history = 10;
    game.keep().unwrap();
    let input = json!({"dt": 0.016, "tick": 0, "keys": {}, "pressed": {}, "released": {}});
    let text = |g: &Game| g.view.to_json()[0]["text"].clone();
    game.update_shown(&input, true);
    game.update_shown(&input, false);
    assert_eq!((game.state()["n"].clone(), text(&game)), (json!(2), json!("1")));
    let unseen = *game.kept.back().unwrap();
    game.render();
    assert_eq!(text(&game), json!("2"));
    game.update_shown(&input, true);
    game.recall(unseen, 2, Physics::default());
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!((game.state()["n"].clone(), text(&game)), (json!(2), json!("2")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn memory_profiler_finds_the_growing_part() {
    let dir = gay_test_tmp::dir().join(format!("gay_memprof_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // A trail that gains a point every tick, next to a small score.
    std::fs::write(
        dir.join("main.ys"),
        r#"!ys-0
defn config():: {tick-rate: 60}
defn init(env): hash-map("trail" vector() "score" 0)
defn update(s in): assoc(s "trail" conj(s.trail hash-map("x" s.score "y" 1)) "score" inc(s.score))
defn view(s): vector()
"#,
    )
    .unwrap();
    let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    game.profile(true);
    let input = json!({"dt": 0.016, "tick": 0, "keys": {}, "pressed": {}, "released": {}});
    for _ in 0..720 {
        game.update(&input);
    }
    assert!(game.error.is_none(), "{:?}", game.error);
    // One sample a game second.
    assert_eq!(game.mem.samples.len(), 12);
    let m = crate::memprof::section(&mut game);
    assert_eq!(m["runtime"], "ysc");
    assert_eq!(m["tick"], 720);
    assert!(m["state-bytes"].as_u64().unwrap() > 720 * 100, "{m}");
    assert_eq!(m["state-values"]["maps"], 721);
    assert_eq!(m["largest"][0]["path"], json!(["trail"]));
    assert_eq!(m["largest"][0]["items"], 720);
    assert_eq!(m["largest"][0]["kind"], "vector");
    assert!(m["largest"].as_array().unwrap().iter().any(|p| p["at"] == "trail[0]" && p["of"] == 720), "{m}");
    assert_eq!(m["growth"]["growing"], true, "{m}");
    assert!(m["growth"]["warning"].as_str().unwrap().contains("still growing"));
    let text = crate::memprof::text(&m);
    assert!(text.contains("memory warning:"), "{text}");
    assert!(text.contains("trail[0]  (biggest of 720)"), "{text}");
    // Off: no more samples, and the ones taken stay for the report.
    game.profile(false);
    for _ in 0..120 {
        game.update(&input);
    }
    assert_eq!(game.mem.samples.len(), 12);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Replays the Delve demo.
#[test]
fn delve_demo_replays_deterministically() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games/delve");
    let rec = std::fs::read_to_string(dir.join("demo.jsonl")).unwrap();
    let mut lines = rec.lines();
    let head: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let mut game = Game::open(&dir, head["seed"].as_u64().unwrap(), Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    for l in lines {
        game.update(&serde_json::from_str(l).unwrap());
    }
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.state()["mode"], "dead");
    assert_eq!(game.state()["level"], 2);
    assert_eq!(game.state()["gold"], 53);
    assert_eq!(game.state()["kills"], 8);
}

/// Physics (examples/games/tumble): the same recording gives the same world
/// twice, and time travel restores the world along with the state.
#[test]
fn tumble_physics_replays_and_restores() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games/tumble");
    let rec = std::fs::read_to_string(dir.join("demo.jsonl")).unwrap();
    let mut lines = rec.lines();
    let head: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let inputs: Vec<Value> = lines.map(|l| serde_json::from_str(l).unwrap()).collect();
    let seed = head["seed"].as_u64().unwrap();
    let mut game = Game::open(&dir, seed, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    game.history = 120;
    game.keep();
    let mut mid = None;
    for (i, inp) in inputs.iter().enumerate() {
        game.update(inp);
        if i == inputs.len() - 70 {
            mid = Some((game.last_kept.unwrap(), game.tick, i + 1));
        }
    }
    assert!(game.error.is_none(), "{:?}", game.error);
    let end = game.state().clone();
    assert_eq!(end["next"], 5, "four drops");
    let hero = &end["physics"]["bodies"]["hero"];
    assert!(hero["x"].as_f64().unwrap() > 300.0, "the hero crossed the bridge: {hero}");

    // A second run from scratch ends in exactly the same state.
    let mut again = Game::open(&dir, seed, Saves::default()).unwrap();
    for inp in &inputs {
        again.update(inp);
    }
    assert_eq!(*again.state(), end);

    // Back 70 ticks (past a full snapshot), then the same inputs again.
    let (kept, tick, next) = mid.unwrap();
    game.restore(kept, tick);
    game.forget_after(kept);
    for inp in &inputs[next..] {
        game.update(inp);
    }
    assert_eq!(*game.state(), end);
}

/// Time travel: restoring an earlier state and feeding the same inputs
/// again ends in the same state.
#[test]
fn restore_then_replay_matches() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games/delve");
    let rec = std::fs::read_to_string(dir.join("demo.jsonl")).unwrap();
    let mut lines = rec.lines();
    let head: Value = serde_json::from_str(lines.next().unwrap()).unwrap();
    let inputs: Vec<Value> = lines.map(|l| serde_json::from_str(l).unwrap()).collect();
    let mut game = Game::open(&dir, head["seed"].as_u64().unwrap(), Saves::default()).unwrap();
    let mid = inputs.len() / 2;
    game.history = inputs.len() + 1;
    let mut saved = None;
    for (i, inp) in inputs.iter().enumerate() {
        if i == mid {
            saved = Some((game.keep().unwrap(), game.tick, game.view.clone()));
        }
        game.update(inp);
    }
    let end = game.state().clone();
    let (kept, tick, view) = saved.unwrap();
    game.restore(kept, tick);
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.tick, tick);
    assert_eq!(game.view, view, "restore renders the restored state");
    for inp in &inputs[mid..] {
        game.update(inp);
    }
    assert_eq!(*game.state(), end);
}

/// Rollback frames (plan R1) keep the engine's side of a tick too: a
/// `tick-rate` change and a `locale` choice made after a frame are undone
/// by loading it; `advance` leaves the view alone and holds saves back;
/// a dropped frame can't be loaded; a restart forgets every frame.
#[test]
fn rollback_frames_keep_the_engine_side() {
    let dir = gay_test_tmp::dir().join(format!("gay-rollback-frames-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("lang")).unwrap();
    std::fs::write(dir.join("lang/en.yaml"), "hi: Hello\n").unwrap();
    std::fs::write(dir.join("lang/fr.yaml"), "hi: Bonjour\n").unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\n\
         defn config():: {default-locale: en}\n\
         defn init(env):: {n: 0}\n\
         defn update(s in):\n  s2 =: assoc(s \"n\" inc(s.n))\n  \
           cond:\n    (s2.n == 2): fx(s2 hash-map(\"tick-rate\" 30) hash-map(\"locale\" \"fr\") hash-map(\"save\" s2 \"slot\" \"slot\") hash-map(\"sound\" \"hit\"))\n    else: s2\n\
         defn view(s): vector(hash-map(\"text\" str(s.n \" \" tr(\"hi\"))))\n",
    )
    .unwrap();
    let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    let input = |t: u64| json!({"dt": 1.0 / 60.0, "tick": t});
    game.update(&input(0));
    let view1 = game.view.clone();
    game.snap(1).unwrap();
    let fx = game.advance(&input(1));
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.tick, 2);
    assert_eq!(game.config.tick_rate, 30, "tick-rate applies in advance");
    assert_eq!(game.eval("!ys-0\n=>: tr(\"hi\")\n").unwrap(), json!("Bonjour"), "and so does locale");
    assert_eq!(game.view, view1, "advance does not render");
    assert!(fx.iter().any(|e| e.get("save").is_some()), "saves come back for later: {fx:?}");
    assert!(fx.iter().any(|e| e.get("sound").is_some()), "{fx:?}");
    assert!(!fx.iter().any(|e| e.get("tick-rate").is_some() || e.get("locale").is_some()), "{fx:?}");
    assert!(game.saves.slots.get("slot").is_none(), "advance does not save");
    let fx = game.commit_saves(fx);
    assert!(game.saves.slots.get("slot").is_some());
    assert!(!fx.iter().any(|e| e.get("save").is_some()));
    game.render();
    assert_ne!(game.view, view1);

    game.load(1).unwrap();
    assert_eq!(game.tick, 1);
    assert_eq!(game.state()["n"], 1);
    assert_eq!(game.config.tick_rate, 60, "the frame's tick rate");
    assert_eq!(game.eval("!ys-0\n=>: tr(\"hi\")\n").unwrap(), json!("Hello"), "and its locale");
    game.render();
    assert_eq!(game.view, view1);

    game.drop_frames(&[1]);
    assert!(game.load(1).is_err());
    game.snap(5).unwrap();
    game.start();
    assert!(game.load(5).is_err(), "a restart forgets the frames");
    assert_eq!(game.eval("!ys-0\n=>: count(deref(engine-frames))\n").unwrap(), json!(0));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Time travel against a straight run: for any run of key and mouse
/// input on a grid game (delve) and a physics game (tumble), going back
/// to any kept tick gives exactly the state that tick had, and playing
/// the same input on from there ends in the same state and the same
/// desync hash; and so again after going back a second time.
mod snapshot_props {
    use super::*;
    use proptest::prelude::*;

    const KEYS: [&str; 6] = ["left", "right", "up", "down", "space", "z"];

    /// One tick's input per entry: keys held (bit set), mouse x, y, down.
    fn ticks() -> impl Strategy<Value = Vec<(u8, u16, u16, bool)>> {
        prop::collection::vec((0u8..64, 0u16..640, 0u16..480, any::<bool>()), 4..40)
    }

    /// The inputs as the engine's input maps, pressed and released from
    /// one tick to the next.
    fn inputs(t: &[(u8, u16, u16, bool)], dt: f64) -> Vec<Value> {
        let mut prev = (0u8, false);
        t.iter()
            .enumerate()
            .map(|(i, &(k, x, y, down))| {
                let set = |bits: u8| -> Value {
                    Value::Object(KEYS.iter().enumerate().filter(|(j, _)| bits & (1 << j) != 0).map(|(_, n)| (n.to_string(), json!(true))).collect())
                };
                let v = json!({"dt": dt, "tick": i, "keys": set(k), "pressed": set(k & !prev.0), "released": set(prev.0 & !k),
                    "mouse": {"x": x, "y": y, "down": down, "pressed": down && !prev.1, "released": !down && prev.1, "wheel": 0, "wheel-x": 0}});
                prev = (k, down);
                v
            })
            .collect()
    }

    /// Mirrors the debugger (devtools.rs): the state after init is kept
    /// with keep(), each update keeps its own (so physics is kept as
    /// steps from a full copy every 30 ids), and resuming from a past
    /// tick forgets the states after it before replaying.
    fn check(game_dir: &str, dt: f64, t: &[(u8, u16, u16, bool)], a: usize, b: usize) -> Result<(), TestCaseError> {
        let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join(game_dir);
        let inputs = inputs(t, dt);
        let mut game = Game::open(&dir, 7, Saves::default()).unwrap();
        prop_assert!(game.error.is_none(), "{:?}", game.error);
        game.history = 2 * inputs.len() + 4;
        // A straight run; kept[i] is the state before tick i.
        let mut kept = vec![(game.keep().unwrap(), game.tick, game.state().clone())];
        for inp in &inputs {
            game.update(inp);
            prop_assert!(game.error.is_none(), "{:?}", game.error);
            kept.push((game.last_kept.unwrap(), game.tick, game.state().clone()));
        }
        let end = game.state().clone();
        let end_hash = game.state_hash(u64::MAX - 1, None);
        prop_assert!(end_hash.is_some());
        // The second rewind goes back into history made by the first replay.
        for (n, at) in [a % inputs.len(), b % inputs.len()].into_iter().enumerate() {
            let (id, tick, state) = kept[at].clone();
            game.restore(id, tick);
            prop_assert!(game.error.is_none(), "{:?}", game.error);
            prop_assert_eq!(game.tick, tick);
            prop_assert_eq!(game.state(), &state, "the state kept before tick {}", at);
            game.forget_after(id);
            kept.truncate(at + 1);
            for inp in &inputs[at..] {
                game.update(inp);
                prop_assert!(game.error.is_none(), "{:?}", game.error);
                kept.push((game.last_kept.unwrap(), game.tick, game.state().clone()));
            }
            prop_assert_eq!(game.state(), &end, "replayed from tick {}", at);
            prop_assert_eq!(game.state_hash(u64::MAX - 2 - n as u64, None), end_hash);
        }
        Ok(())
    }

    /// Rollback against a straight run (plan R1): each tick keeps a
    /// frame and advances without view; from tick `a` on the inputs are
    /// a wrong guess (nothing pressed, the mouse still), until going
    /// back to frame `a` and running the real inputs again. That must
    /// end in the straight run's state and desync hash, and the view
    /// rendered then must be the straight run's view.
    fn check_rollback(game_dir: &str, dt: f64, t: &[(u8, u16, u16, bool)], a: usize) -> Result<(), TestCaseError> {
        let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join(game_dir);
        let inputs = inputs(t, dt);
        let mut straight = Game::open(&dir, 7, Saves::default()).unwrap();
        for inp in &inputs {
            straight.update(inp);
            prop_assert!(straight.error.is_none(), "{:?}", straight.error);
        }
        let end = straight.state().clone();
        let end_hash = straight.state_hash(u64::MAX - 1, None);

        let mut game = Game::open(&dir, 7, Saves::default()).unwrap();
        let at = a % inputs.len();
        let guess = |i: usize| json!({"dt": dt, "tick": i, "keys": {}, "pressed": {}, "released": {},
            "mouse": {"x": 0, "y": 0, "down": false, "pressed": false, "released": false, "wheel": 0, "wheel-x": 0}});
        for (i, inp) in inputs.iter().enumerate() {
            game.snap(i as u64).unwrap();
            game.advance(&if i < at { inp.clone() } else { guess(i) });
            prop_assert!(game.error.is_none(), "{:?}", game.error);
        }
        game.load(at as u64).unwrap();
        prop_assert_eq!(game.tick, at as u64);
        game.drop_frames(&(at as u64 + 1..inputs.len() as u64).collect::<Vec<_>>());
        for (i, inp) in inputs.iter().enumerate().skip(at) {
            game.snap(i as u64).unwrap();
            game.advance(inp);
            prop_assert!(game.error.is_none(), "{:?}", game.error);
        }
        game.render();
        prop_assert_eq!(game.tick, straight.tick);
        prop_assert_eq!(game.state(), &end, "rolled back to tick {}", at);
        prop_assert_eq!(game.state_hash(u64::MAX - 1, None), end_hash);
        prop_assert_eq!(&game.view, &straight.view);
        Ok(())
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(24))]
        #[test]
        fn going_back_and_replaying_matches_a_straight_run_on_delve(t in ticks(), a in any::<usize>(), b in any::<usize>()) {
            check("examples/games/delve", 0.0, &t, a, b)?;
        }

        #[test]
        fn going_back_and_replaying_matches_a_straight_run_with_physics(t in ticks(), a in any::<usize>(), b in any::<usize>()) {
            check("examples/games/tumble", 1.0 / 60.0, &t, a, b)?;
        }

        #[test]
        fn rolling_back_a_wrong_guess_matches_a_straight_run_on_delve(t in ticks(), a in any::<usize>()) {
            check_rollback("examples/games/delve", 0.0, &t, a)?;
        }

        #[test]
        fn rolling_back_a_wrong_guess_matches_a_straight_run_with_physics(t in ticks(), a in any::<usize>()) {
            check_rollback("examples/games/tumble", 1.0 / 60.0, &t, a)?;
        }

        #[test]
        fn rolling_back_a_wrong_guess_matches_a_straight_run_in_3d(t in ticks(), a in any::<usize>()) {
            check_rollback("examples/games/dominoes", 1.0 / 60.0, &t, a)?;
        }
    }
}

#[test]
fn ysc_incremental_reload_keeps_state_and_skips_unchanged_files() {
    let dir = gay_test_tmp::dir().join(format!("gay-inc-reload-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("src/a-base.ys"),
        "!ys-0\ndefonce a-evals: atom(0)\na-bump =: swap!(a-evals inc)\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/b-more.ys"),
        "!ys-0\ndefn b-val(): 10\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefn init(env):: {n: 0, count: 0}\ndefn update(s in): merge(s {\"n\" b-val() \"count\" (s.count + 1)})\ndefn view(s): vector()\n",
    )
    .unwrap();

    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.eval("!ys-0\n=>: deref(a-evals)\n").unwrap(), json!(1));
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.tick, 1);
    assert_eq!(game.state()["n"], 10);
    assert_eq!(game.state()["count"], 1);

    // Edit only src/b-more.ys: state is kept, new b-val() runs, and src/a-base.ys is NOT re-evaluated.
    write_and_bump_mtime(
        &dir.join("src/b-more.ys"),
        "!ys-0\ndefn b-val(): 20\n",
        2,
    );
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.tick, 1);
    assert_eq!(game.state()["count"], 1);
    assert_eq!(game.eval("!ys-0\n=>: deref(a-evals)\n").unwrap(), json!(1));

    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.tick, 2);
    assert_eq!(game.state()["n"], 20);
    assert_eq!(game.state()["count"], 2);
    let _ = std::fs::remove_dir_all(&dir);
}

/// An error inside a prelude function names the prelude's own line, even
/// when the game is longer than that line (it used to be read as a line
/// of the game, with a snippet of the game's text).
#[test]
fn ysc_prelude_errors_name_the_prelude() {
    let dir = gay_test_tmp::dir().join(format!("gay-prelude-err-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let filler: String = (0..400).map(|i| format!("# filler {i}\n")).collect();
    std::fs::write(
        dir.join("main.ys"),
        format!("!ys-0\n{filler}defn init(env):: {{x: 1}}\ndefn update(s in):\n  lerp(\"a\" 1 0.5)\ndefn view(s): vector()\n"),
    )
    .unwrap();
    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    let e = game.error.clone().unwrap_or_default();
    assert!(e.starts_with("update(): prelude:"), "{e}");
    assert!(!e.contains("filler"), "{e}");
    assert!(e.contains("(b - a)"), "{e}");
    assert!(e.contains("in update, calling lerp (main.ys:404:3)"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ysc_reload_keeps_state_on_removed_referenced_fn() {
    let dir = gay_test_tmp::dir().join(format!("gay-inc-ref-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("src/b-more.ys"),
        "!ys-0\ndefn helper(): 10\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefn init(env):: {n: 0}\ndefn update(s in): assoc(s \"n\" helper())\ndefn view(s): vector()\n",
    )
    .unwrap();

    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.tick, 1);
    assert_eq!(game.state()["n"], 10);

    // Remove helper() while main.ys still references it -> the whole game
    // compiles again and the state is kept.
    write_and_bump_mtime(
        &dir.join("src/b-more.ys"),
        "!ys-0\ndefn other(): 99\n",
        2,
    );
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.tick, 1);
    assert_eq!(game.state()["n"], 10);

    // A new file is a full reload too, and keeps the state.
    write_and_bump_mtime(&dir.join("src/c-new.ys"), "!ys-0\ndefn helper(): 30\n", 3);
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.tick, 1);
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state()["n"], 30);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Any state and any new init: a reload that changes init keeps every
/// key of the state as it is and adds only the keys it lacks, with
/// init's values (driver.ys engine-merge-init); a state that is not a
/// map stays as it is. The game then keeps running.
mod reload_props {
    use super::*;
    use proptest::prelude::*;

    fn leaf() -> impl Strategy<Value = Value> {
        prop_oneof![
            Just(Value::Null),
            any::<bool>().prop_map(Value::from),
            (-1000i64..1000).prop_map(Value::from),
            prop_oneof![Just(1.5), Just(-0.25), Just(1e6)].prop_map(Value::from),
            "[a-z]{0,6}".prop_map(Value::from),
        ]
    }

    fn value() -> impl Strategy<Value = Value> {
        leaf().prop_recursive(3, 16, 4, |inner| {
            prop_oneof![
                prop::collection::vec(inner.clone(), 0..4).prop_map(Value::from),
                prop::collection::btree_map("[a-d]", inner, 0..4).prop_map(|m| Value::Object(m.into_iter().collect())),
            ]
        })
    }

    fn top() -> impl Strategy<Value = Value> {
        // Mostly maps, with keys from a small set so state and init share
        // some; now and then a state that is no map at all.
        prop_oneof![
            6 => prop::collection::btree_map("[a-f]", value(), 0..6).prop_map(|m| Value::Object(m.into_iter().collect())),
            1 => value(),
        ]
    }

    fn main_ys(init: &Value) -> String {
        // init returns its value as data; update keeps the state.
        // JSON is YAML flow data, which `::` reads as it is.
        format!("!ys-0\ndefn init(env):: {init}\ndefn update(s in): s\ndefn view(s): vector()\n")
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(48))]
        #[test]
        fn a_reload_merges_init_without_losing_state(state in top(), init in top()) {
            let dir = gay_test_tmp::dir().join(format!("gay-reload-prop-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("main.ys"), main_ys(&state)).unwrap();
            let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
            prop_assert!(game.error.is_none(), "{:?}", game.error);
            game.update(&json!({"dt": 0.0}));
            prop_assert_eq!(game.state(), &state);

            write_and_bump_mtime(&dir.join("main.ys"), &main_ys(&init), 2);
            game.poll_reload();
            prop_assert!(game.error.is_none(), "{:?}", game.error);
            let want = match (&state, &init) {
                (Value::Object(s), Value::Object(i)) => {
                    let mut m = s.clone();
                    for (k, v) in i {
                        m.entry(k.clone()).or_insert(v.clone());
                    }
                    Value::Object(m)
                }
                _ => state.clone(),
            };
            prop_assert_eq!(game.state(), &want);
            game.update(&json!({"dt": 0.0}));
            prop_assert!(game.error.is_none(), "{:?}", game.error);
            prop_assert_eq!(game.state(), &want);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
}

#[test]
fn ysc_reload_merges_new_init_keys_into_the_state() {
    let dir = gay_test_tmp::dir().join(format!("gay-inc-init-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefn init(env):: {x: 1}\ndefn update(s in): assoc(s \"x\" (s.x + 1))\ndefn view(s): vector()\n",
    )
    .unwrap();

    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.tick, 2);
    assert_eq!(game.state()["x"], 3);

    // Add a key `y` to init: the state is kept and gets y from init.
    write_and_bump_mtime(
        &dir.join("main.ys"),
        "!ys-0\ndefn init(env):: {x: 1, y: 2}\ndefn update(s in): assoc(s \"x\" (s.x + 1))\ndefn view(s): vector()\n",
        2,
    );
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.tick, 2);
    assert_eq!(game.state(), &json!({"x": 3, "y": 2}));

    // An init that is no literal map is merged the same way.
    write_and_bump_mtime(
        &dir.join("main.ys"),
        "!ys-0\ndefn init(env): assoc({\"x\" 1 \"y\" 2} \"z\" env.seed)\ndefn update(s in): assoc(s \"x\" (s.x + 1))\ndefn view(s): vector()\n",
        3,
    );
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.tick, 2);
    assert_eq!(game.state(), &json!({"x": 3, "y": 2, "z": 1}));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_changed_data_file_runs_init_again_and_keeps_the_state() {
    let dir = gay_test_tmp::dir().join(format!("gay-inc-data-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    // The game keeps its table outside the state, as docs/game-api.md shows.
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\nTABLE =: atom({})\ndefn init(env):\n  reset!: TABLE env.data.items\n  =>: hash-map(\"n\" 0 \"kinds\" count(env.data))\ndefn update(s in): assoc(s \"n\" (s.n + 1) \"gold\" deref(TABLE).gold)\ndefn view(s): vector()\n",
    )
    .unwrap();
    std::fs::write(dir.join("data/items.yaml"), "gold: 5\n").unwrap();

    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state(), &json!({"n": 1, "kinds": 1, "gold": 5}));
    assert!(!game.poll_reload(), "nothing changed");

    write_and_bump_mtime(&dir.join("data/items.yaml"), "gold: 8\n", 2);
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state(), &json!({"n": 2, "kinds": 1, "gold": 8}));

    // A bad file stops the game, also over a good change to the code, and
    // the next good one goes on where it was.
    write_and_bump_mtime(&dir.join("data/items.yaml"), "gold: [\n", 4);
    assert!(game.poll_reload());
    assert!(game.error.as_deref().is_some_and(|e| e.contains("items.yaml")), "{:?}", game.error);
    let code = std::fs::read_to_string(dir.join("main.ys")).unwrap();
    write_and_bump_mtime(&dir.join("main.ys"), &code.replace("s.n + 1", "s.n + 10"), 4);
    assert!(game.poll_reload());
    assert!(game.error.as_deref().is_some_and(|e| e.contains("items.yaml")), "{:?}", game.error);
    write_and_bump_mtime(&dir.join("data/items.yaml"), "gold: 9\n", 6);
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state(), &json!({"n": 12, "kinds": 1, "gold": 9}));

    // Changed while the code didn't compile: init sees it once it does.
    let code = std::fs::read_to_string(dir.join("main.ys")).unwrap();
    write_and_bump_mtime(&dir.join("main.ys"), &code.replace("defn view(s): vector()", "defn view(s): vector("), 8);
    assert!(game.poll_reload());
    assert!(game.error.is_some());
    write_and_bump_mtime(&dir.join("data/items.yaml"), "gold: 11\n", 8);
    game.poll_reload();
    assert!(game.error.is_some(), "the code is still bad");
    write_and_bump_mtime(&dir.join("main.ys"), &code, 10);
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state(), &json!({"n": 22, "kinds": 1, "gold": 11}));

    // Good data doesn't hide a bad scene file.
    std::fs::create_dir_all(dir.join("scenes")).unwrap();
    std::fs::write(dir.join("scenes/one.yaml"), "entities: [\n").unwrap();
    assert!(game.poll_scenes());
    write_and_bump_mtime(&dir.join("data/items.yaml"), "gold: 12\n", 10);
    game.poll_reload();
    assert!(game.error.as_deref().is_some_and(|e| e.contains("[scene]")), "{:?}", game.error);
    std::fs::remove_file(dir.join("scenes/one.yaml")).unwrap();
    game.poll_scenes();
    game.poll_reload();
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state()["gold"], 12);

    // A new file counts too; other files in data/ don't.
    std::fs::write(dir.join("data/notes.txt"), "x").unwrap();
    assert!(!game.poll_reload());
    std::fs::write(dir.join("data/more.json"), "{}").unwrap();
    assert!(game.poll_reload());
    assert!(!game.poll_reload());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ysc_reload_keeps_state_when_init_is_removed() {
    let dir = gay_test_tmp::dir().join(format!("gay-inc-init-rm-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefn init(env):: {x: 1}\ndefn update(s in): assoc(s \"x\" (s.x + 1))\ndefn view(s): vector()\n",
    )
    .unwrap();

    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.tick, 1);
    assert_eq!(game.state()["x"], 2);

    // Remove init from main.ys: the running game keeps its state.
    write_and_bump_mtime(
        &dir.join("main.ys"),
        "!ys-0\ndefn update(s in): assoc(s \"x\" (s.x + 1))\ndefn view(s): vector()\n",
        2,
    );
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.tick, 1);
    assert_eq!(game.state()["x"], 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn ysc_reload_falls_back_to_full_restart_on_macro_change() {
    let dir = gay_test_tmp::dir().join(format!("gay-inc-macro-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefmacro bump [x]: list(symbol(\"add\") x 1)\ndefn init(env):: {x: 0}\ndefn update(s in): assoc(s \"x\" bump(s.x))\ndefn view(s): vector()\n",
    )
    .unwrap();

    let mut game = Game::open(&dir, 1, Saves::default()).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    game.profile(true);
    assert!(game.profile_trace(true));
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.tick, 1);
    assert_eq!(game.state()["x"], 1);
    // A breakpoint that can't stop (no code after it), to see it kept.
    game.debug(&json!({"breakpoints": [{"file": "main.ys", "line": 6}]}));

    // Change defmacro -> macro changed -> full restart (tick == 0, state reset to init).
    write_and_bump_mtime(
        &dir.join("main.ys"),
        "!ys-0\ndefmacro bump [x]: list(symbol(\"add\") x 10)\ndefn init(env):: {x: 0}\ndefn update(s in): assoc(s \"x\" bump(s.x))\ndefn view(s): vector()\n",
        2,
    );
    assert!(game.poll_reload());
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.tick, 0);
    assert_eq!(game.state()["x"], 0);
    // The debugger stays on with its breakpoints.
    let debug = game.debug_state();
    assert_eq!(debug["on"], true);
    assert_eq!(debug["breakpoints"], json!([{"file": "main.ys", "line": 6, "at": null}]));
    // --profile stays on in the new runtime and keeps the old one's calls.
    game.update(&json!({"dt": 0.0}));
    assert_eq!(game.state()["x"], 10);
    assert!(game.profile_tracing(), "the timeline goes on too");
    let p = game.profile_take_all();
    let update = p.rows.iter().find(|r| r.name == "update").unwrap();
    assert_eq!((update.file.as_str(), update.calls), ("main.ys", 2));
    // The call tree adds up across the restart: one update node.
    let nodes: Vec<_> = p.stacks.iter().filter(|n| n.name == "update").collect();
    assert_eq!(nodes.len(), 1, "{:?}", p.stacks);
    assert_eq!(nodes[0].calls, 2);
    assert_eq!(p.ticks, 2);
    assert_eq!(
        p.spans.iter().map(|s| s.0.as_str()).collect::<Vec<_>>(),
        ["tick 1", "tick 1"]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A platform with the game's files in memory, a clock that moves 3 ms
/// each time it is read, and a note of every save: the core needs
/// nothing else.
#[derive(Default)]
struct Memory {
    files: std::collections::BTreeMap<PathBuf, Vec<u8>>,
    clock: std::cell::Cell<Duration>,
    saved: std::rc::Rc<std::cell::RefCell<Vec<(String, Option<Value>)>>>,
}

impl crate::platform::Disk for Memory {
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        self.files.get(path).cloned().ok_or_else(|| std::io::ErrorKind::NotFound.into())
    }

    fn list(&self, dir: &Path) -> std::io::Result<Vec<PathBuf>> {
        let mut out: Vec<PathBuf> =
            self.files.keys().filter_map(|p| p.strip_prefix(dir).ok()?.components().next().map(|c| dir.join(c))).collect();
        out.dedup();
        if out.is_empty() { Err(std::io::ErrorKind::NotFound.into()) } else { Ok(out) }
    }

    fn meta(&self, path: &Path) -> Option<crate::platform::Meta> {
        let file = self.files.get(path);
        (file.is_some() || self.files.keys().any(|p| p.starts_with(path))).then(|| crate::platform::Meta {
            dir: file.is_none(),
            modified: None,
            len: file.map_or(0, |b| b.len() as u64),
        })
    }
}

impl Platform for Memory {
    fn now(&self) -> Duration {
        let t = self.clock.get() + Duration::from_millis(3);
        self.clock.set(t);
        t
    }

    fn http_transport(&self) -> Option<Box<dyn crate::http::Transport>> {
        None
    }

    fn saved(&self, slot: &str, data: Option<&Value>) {
        self.saved.borrow_mut().push((slot.to_string(), data.cloned()));
    }
}

/// config servers reach init as env.servers, and their hosts the http
/// allow-list; a game without them has no env.servers.
#[test]
fn config_servers_are_in_env_and_the_allow_list() {
    for (cfg, want) in [
        ("  http: {hosts: [api.example.com], servers: {hall: \"http://localhost:8787\"}}\n", json!({"hall": "http://localhost:8787"})),
        ("  http: {hosts: [api.example.com]}\n", Value::Null),
    ] {
        let dir = PathBuf::from("/nowhere/gay-engine-servers-game");
        let mut platform = Memory::default();
        let main = format!("!ys-0\ndefn config()::\n{cfg}\ndefn init(env)::\n  servers:: get(env \"servers\")\n\ndefn update(s in): s\n\ndefn view(s):: []\n");
        platform.files.insert(dir.join("main.ys"), main.into_bytes());
        let mut game = Game::open_on(Box::new(platform), &dir, 1, Saves::memory(Map::new()), Value::Null, Value::Null).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        assert_eq!(game.state()["servers"], want);
        let hosts: &[&str] = if want.is_null() { &["api.example.com"] } else { &["api.example.com", "localhost:8787"] };
        assert_eq!(game.config.http, hosts);
    }
}

/// Start parameters reach init as env.params; without any, or online, there is no env.params.
#[test]
fn start_params_are_in_env() {
    let dir = PathBuf::from("/nowhere/gay-engine-params-game");
    let open = |net: Value| {
        let mut platform = Memory::default();
        platform.files.insert(dir.join("main.ys"), b"!ys-0\ndefn init(env)::\n  params:: get(env \"params\" \"none\")\n\ndefn update(s in): s\n\ndefn view(s):: []\n".to_vec());
        Game::open_on(Box::new(platform), &dir, 1, Saves::memory(Map::new()), net, Value::Null).unwrap()
    };
    let mut game = open(Value::Null);
    assert_eq!(game.state()["params"], "none");
    game.params = params::from_head(&json!({"params": {"town": "K7QX2M9A"}}));
    game.start();
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.state()["params"], json!({"town": "K7QX2M9A"}));
    game.net = json!({"me": 0, "players": 2});
    game.start();
    assert_eq!(game.state()["params"], "none");
}

/// The core reads its game only through the platform: a game that
/// exists nowhere on disk loads, plays and saves (as the browser's will).
#[test]
fn the_core_runs_on_any_platform() {
    let dir = PathBuf::from("/nowhere/gay-engine-memory-game");
    let mut platform = Memory::default();
    for (name, text) in [
        (
            "main.ys",
            "!ys-0\ndefn init(env)::\n  n:: 0\n  items:: game-data(env \"items\")\n  level:: env.scenes.level.n\n  more:: more()\n  platform:: env.platform\n  mode:: env.mode\n\ndefn update(s in):\n  s2 =: assoc(s \"n\" (s.n + 1))\n  save-game: s2 {\"n\" s2.n}\n\ndefn view(s):: []\n",
        ),
        ("src/10-more.ys", "!ys-0\ndefn more(): 42\n"),
        ("data/items.json", "[\"sword\"]"),
        ("scenes/level.yaml", "n: 3\n"),
    ] {
        platform.files.insert(dir.join(name), text.as_bytes().to_vec());
    }
    let saved = platform.saved.clone();
    let mut game = Game::open_on(Box::new(platform), &dir, 1, Saves::memory(Map::new()), Value::Null, Value::Null).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    let state = game.state().clone();
    assert_eq!((&state["items"], &state["level"], &state["more"]), (&json!(["sword"]), &json!(3), &json!(42)), "{state}");
    assert_eq!(state["platform"], "desktop");
    // Unit tests set no command: "run", as a bundle runs.
    assert_eq!(state["mode"], "run");
    assert_eq!(["run", "edit", "replay", "shot", "movie", "vfx-strip", "dump", "test"].map(mode_of), ["run", "run", "replay", "shot", "shot", "shot", "shot", "test"]);
    game.update(&Input::default().to_json(1.0 / 60.0, 0));
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.state()["n"], 1);
    assert_eq!(*saved.borrow(), vec![("main".to_string(), Some(json!({"n": 1})))]);
    // Time is the platform's: the update's runtime call took 3 ms on this clock.
    assert_eq!(game.ys_time, Duration::from_millis(3));
    // Nothing changed, so nothing reloads.
    assert!(!game.poll_reload());
    assert!(!game.poll_scenes());
}

/// A transport that only records what it is asked to send.
struct Recorder(std::sync::Arc<std::sync::Mutex<Vec<crate::http::Request>>>);
impl crate::http::Transport for Recorder {
    fn send(&self, req: crate::http::Request, _reply: Box<dyn FnOnce(crate::http::Answer) + Send>) {
        self.0.lock().unwrap().push(req);
    }
}

/// Online, an `http` effect goes out once its tick is settled and from
/// one player only (`"from"`, default 0); the answer reaches nobody.
/// Offline games send and answer as before.
#[test]
fn online_http_is_sent_once_by_one_player_when_settled() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-online-http-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\n\
         defn config():: {http: {hosts: [api.example.com]}}\n\
         defn init(env):: {n: 0}\n\
         defn update(s in):\n  s2 =: assoc(s \"n\" inc(s.n))\n  \
           cond:\n    (s2.n == 2): fx(s2 hash-map(\"http\" \"post\" \"url\" \"https://api.example.com/run\" \"body\" s2))\n    else: s2\n\
         defn view(s): vector()\n",
    )
    .unwrap();
    let input = |t: u64| json!({"dt": 1.0 / 60.0, "tick": t});
    let open = |net: Value| {
        let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut game = Game::open_net(&dir, 1, Saves::memory(Map::new()), net).unwrap();
        assert!(game.error.is_none(), "{:?}", game.error);
        game.http.live = true;
        game.http.transport = Some(Box::new(Recorder(sent.clone())));
        (game, sent)
    };
    // Rollback: nothing goes out on a guess or a re-run, and only
    // player 0 sends the tick once it is confirmed.
    for me in [0, 1] {
        let (mut game, sent) = open(json!({"me": me, "players": 2}));
        game.update(&input(0));
        game.snap(1).unwrap();
        let fx = game.advance(&input(1));
        assert!(fx.iter().any(crate::http::is_effect), "the request waits for its tick: {fx:?}");
        game.load(1).unwrap();
        let fx = game.advance(&input(1)); // the re-simulation
        assert!(sent.lock().unwrap().is_empty(), "nothing on a guess");
        let rest = game.commit_saves(fx);
        assert!(!rest.iter().any(crate::http::is_effect));
        assert_eq!(sent.lock().unwrap().len(), usize::from(me == 0), "player {me}");
        if me == 0 {
            assert_eq!(sent.lock().unwrap()[0].url, "https://api.example.com/run");
        }
        assert!(!game.http_waiting(), "no answer is delivered");
    }
    // Lockstep: every tick is settled, so the update sends it.
    for (me, n) in [(0, 1), (1, 0)] {
        let (mut game, sent) = open(json!({"me": me, "players": 2}));
        game.update(&input(0));
        game.update(&input(1));
        assert_eq!(sent.lock().unwrap().len(), n, "lockstep player {me}");
        assert!(!game.http_waiting());
    }
    // While the relay's log replays after a rejoin, nothing is sent again.
    let (mut game, sent) = open(json!({"me": 0, "players": 2}));
    game.catching_up = true;
    game.update(&input(0));
    game.update(&input(1));
    assert!(sent.lock().unwrap().is_empty());
    // Offline: unchanged, the request is sent as before.
    let (mut game, sent) = open(Value::Null);
    game.update(&input(0));
    game.update(&input(1));
    game.http_waiting(); // pumps: offline requests go out from here
    assert_eq!(sent.lock().unwrap().len(), 1);
}

/// A rollback frame keeps the videos (#908): loading it puts back their
/// time, and undoes a video started after it.
#[test]
fn rollback_frames_keep_the_videos() {
    let dir = gay_test_tmp::dir().join(format!("gay-rollback-videos-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\n\
         defn init(env): fx(hash-map(\"n\" 0) hash-map(\"video\" \"a\"))\n\
         defn update(s in):\n  s2 =: assoc(s \"n\" inc(s.n) \"t\" get-in(in [\"videos\" \"a\" \"time\"]))\n  \
           if (s2.n == 2): fx(s2 hash-map(\"video\" \"b\")) s2\n\
         defn view(s): vector()\n",
    )
    .unwrap();
    let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
    assert!(game.error.is_none(), "{:?}", game.error);
    let input = |t: u64| json!({"dt": 0.5, "tick": t});
    game.update(&input(0));
    game.snap(1).unwrap();
    for t in 1..4 {
        game.advance(&input(t));
    }
    assert!(game.error.is_none(), "{:?}", game.error);
    assert_eq!(game.videos.clips["a"].time, 2.0);
    assert!(game.videos.clips.contains_key("b"));
    game.load(1).unwrap();
    assert_eq!(game.videos.clips["a"].time, 0.5);
    assert!(!game.videos.clips.contains_key("b"), "started after the frame");
    game.advance(&input(1));
    assert_eq!(game.state()["t"], json!(1.0), "the re-run tick sees the frame's time");
    let _ = std::fs::remove_dir_all(&dir);
}
