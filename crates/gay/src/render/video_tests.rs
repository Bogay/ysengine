//! The `video` effect drawn through the video plugin (#908): only in a build
//! with `--features video`.

use crate::Headless;
use std::collections::VecDeque;

/// tests/video/steps.webm plays from init and a sprite draws it: frame n
/// (at n / 10 s) is grey with luma 16 + 20n.
#[test]
fn a_video_draws_its_frame_at_its_tick_time() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-video-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets/clips")).unwrap();
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/video/steps.webm"), dir.join("assets/clips/steps.webm")).unwrap();
    let src = "!ys-0\ndefn config()::\n  width: 64\n  height: 48\n  tick-rate: 60\n  requires: [video]\n\
               defn init(env): fx({} {\"video\" \"steps\" \"file\" \"clips/steps.webm\"})\n\
               defn update(s in): assoc(s \"v\" get(in \"videos\"))\n\
               defn view(s)::\n- sprite: steps\n  w: 64\n  h: 48\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let Ok(mut h) = Headless::with_game(game, VecDeque::new(), 1.0) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let grey = |h: &mut Headless| h.render().unwrap().get_pixel(32, 24).0[0];
    let want = |n: i32| ((n * 20) as f32 * 255.0 / 219.0).round() as i32;
    let mut seen = Vec::new();
    for ticks in [1, 7, 31, 61] {
        while h.game.tick < ticks {
            assert!(h.step());
        }
        seen.push(i32::from(grey(&mut h)));
    }
    let wanted = [want(0), want(1), want(5), want(10)];
    for (got, want) in seen.iter().zip(wanted) {
        assert!((got - want).abs() <= 8, "frames {seen:?}, want about {wanted:?}");
    }
    let v = &h.game.state()["v"]["steps"];
    assert_eq!((v["length"].as_f64(), v["size"].clone()), (Some(2.0), serde_json::json!([64, 48])));
    std::fs::remove_dir_all(&dir).ok();
}

/// A replay (and so `movie`, which steps the same way) shows the same
/// frames as the run it came from: the game pauses, plays on and seeks on
/// key presses, and two runs on the same inputs agree tick by tick, with
/// the time standing still while paused.
#[test]
fn a_replay_shows_the_same_frames() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-video-replay-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/video/steps.webm"), dir.join("assets/steps.webm")).unwrap();
    let src = "!ys-0\ndefn config()::\n  width: 64\n  height: 48\n  tick-rate: 20\n  requires: [video]\n\
               defn init(env): fx(hash-map(\"paused\" false) play-video(\"steps\" \"loop\" true))\n\
               defn update(s in):\n  s2 =: assoc(s \"t\" video-time(in \"steps\"))\n  \
                 cond:\n    get-in(in [\"pressed\" \"p\"]): fx(assoc(s2 \"paused\" not(s2.paused)) pause-video(\"steps\" not(s2.paused)))\n    \
                 get-in(in [\"pressed\" \"s\"]): fx(s2 seek-video(\"steps\" 1.5))\n    else: s2\n\
               defn view(s): vector(video-fit(\"steps\" 64 48))\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let inputs: VecDeque<serde_json::Value> = (0..60)
        .map(|t| match t {
            10 | 25 => serde_json::json!({"pressed": {"p": true}}),
            40 => serde_json::json!({"pressed": {"s": true}}),
            _ => serde_json::json!({}),
        })
        .collect();
    let run = || -> Option<Vec<(f64, [u8; 4])>> {
        let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
        let mut h = Headless::with_game(game, inputs.clone(), 1.0).ok()?;
        let mut seen = Vec::new();
        while h.left() > 0 {
            assert!(h.step());
            let px = h.render().unwrap().get_pixel(32, 24).0;
            seen.push((h.game.state()["t"].as_f64().unwrap_or(-1.0), px));
        }
        Some(seen)
    };
    let Some(first) = run() else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let again = run().unwrap();
    assert_eq!(first, again, "a replay draws the same frames");
    // Paused from the press at tick 10 to the one at 25: the time stands.
    assert_eq!(first[12].0, first[24].0);
    assert_eq!(first[12].1, first[24].1);
    // The seek at tick 40 lands on 1.5 s (frame 15), seen in the next input.
    assert!((first[41].0 - 1.55).abs() < 1e-9, "{:?}", first[41]);
    std::fs::remove_dir_all(&dir).ok();
}

/// examples/video/cutscene: its intro draws, and when it ends (6 s) the
/// game moves on to its title.
#[test]
fn the_cutscene_example_plays_its_intro_then_its_title() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/video/cutscene"));
    let game = gay_core::game::Game::open(dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let Ok(mut h) = Headless::with_game(game, VecDeque::new(), 1.0) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    while h.game.tick < 120 {
        assert!(h.step());
    }
    let img = h.render().unwrap();
    let lit = img.pixels().filter(|p| p.0[0] > 180 && p.0[1] > 150 && p.0[2] < 140).count();
    assert!(lit > 500, "the intro's yellow cells are drawn: {lit} pixels");
    assert_eq!(h.game.state()["scene"], "intro");
    while h.game.tick < 400 {
        assert!(h.step());
    }
    assert_eq!(h.game.state()["scene"], "title", "the intro ended");
}
