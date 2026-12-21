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
        eprintln!("no GPU adapter; skipping");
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
