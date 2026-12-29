//! A check that the faster update input path gives what the JSON one does, with timings.

use super::*;

#[test]
fn game_update_input_matches_update_json() {
    let _g = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/games/pong"));
    let mut g_ysc = Game::open_net(dir, 1, Saves::default(), Value::Null).unwrap();
    let mut g_json = Game::open_net(dir, 1, Saves::default(), Value::Null).unwrap();
    assert!(g_ysc.error.is_none(), "{:?}", g_ysc.error);
    assert!(g_json.error.is_none(), "{:?}", g_json.error);
    // `run` keeps states for time travel, and so takes this path with a history.
    g_ysc.history = 10;
    g_json.history = 10;

    let dt = 1.0 / 60.0;
    let mut inp = Input::default();
    for tick in 0..5u64 {
        if tick == 1 {
            inp.key("w".into(), true, std::time::Duration::ZERO);
            inp.move_mouse(100.0, 200.0);
        } else if tick == 2 {
            inp.clear_edges();
            inp.key("w".into(), false, std::time::Duration::ZERO);
        }
        let fx_ysc = g_ysc.update_input(&inp, dt);
        let json_inp = inp.to_json(dt, tick);
        let fx_json = g_json.update(&json_inp);
        assert_eq!(fx_ysc, fx_json);
        assert_eq!(g_ysc.view, g_json.view);
        assert_eq!(g_ysc.state(), g_json.state());
        assert!(g_ysc.last_kept.is_some());
    }
    // Time travel works from a state the fast path kept.
    let kept = g_ysc.kept.front().copied().unwrap();
    g_ysc.restore(kept, 1);
    assert!(g_ysc.error.is_none(), "{:?}", g_ysc.error);
}

#[test]
fn profile_names_game_and_prelude_places() {
    let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games/pong");
    let mut game = Game::open(&dir, 1, Saves::memory(Map::new())).unwrap();
    game.profile(true);
    for _ in 0..3 {
        game.update(&json!({"dt": 1.0 / 60.0}));
    }
    assert!(game.error.is_none(), "{:?}", game.error);
    let rows = game.profile_take();
    let row = |n: &str| rows.iter().find(|r| r.name == n).unwrap_or_else(|| panic!("no {n}: {rows:?}"));
    let src = std::fs::read_to_string(dir.join("main.ys")).unwrap();
    let line = src.lines().position(|l| l.starts_with("defn update(")).unwrap() as u32 + 1;
    assert_eq!((row("update").file.as_str(), row("update").line, row("update").calls), ("main.ys", line, 3));
    assert!(row("clamp").file.starts_with("prelude/"), "{:?}", row("clamp"));
    assert_eq!(row("engine-tick").file, "engine");
    assert!(game.profile_take().is_empty());
    // The call tree: update under the engine's tick, with its place.
    assert!(game.profile_trace(true));
    game.update(&json!({"dt": 1.0 / 60.0}));
    let p = game.profile_take_all();
    assert_eq!(p.ticks, 1);
    let i = p.stacks.iter().position(|n| n.name == "update").unwrap();
    let parent = p.stacks[i].parent.map(|q| p.stacks[q].name.as_str());
    assert_eq!((parent, p.stacks[i].line), (Some("engine-tick"), line));
    assert!(
        p.folded()
            .contains(&format!("engine-tick engine;update main.ys:{line}"))
    );
    assert_eq!(p.spans.len(), 1);
    assert!(p.calls.iter().any(|c| c.0 == i));
}
