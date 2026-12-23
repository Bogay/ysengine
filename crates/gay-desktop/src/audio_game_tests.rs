//! The game's side of `input.music` (crates/gay-core/src/input.rs `MusicState`, filled
//! from crates/gay-desktop/src/audio.rs `Audio::music_state`).

use crate::game::Game;
use crate::input::Input;
use crate::save::Saves;
use serde_json::{json, Value};

/// `input.music` reaches the game from a live `Input` (ysc's fast path)
/// and from recorded JSON, and a recording replays the same values.
#[test]
fn input_music_advances_and_replays() {
    let dir = std::env::temp_dir().join(format!("gay-input-music-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\n\
         defn config()::\n  tick-rate: 10\n\
         defn init(env): hash-map(\"m\" nil)\n\
         defn update(s in): assoc(s \"m\" get(in \"music\"))\n\
         defn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let open = || Game::open(&dir, 1, Saves::default()).unwrap();
    let (mut live, mut replay) = (open(), open());
    assert!(live.error.is_none(), "{:?}", live.error);
    let mut audio = super::Audio::silent();
    let mut input = Input::default();
    let mut recorded = Vec::new();
    let mut seen = Vec::new();
    for tick in 0..6u64 {
        if tick == 1 {
            audio.music(&json!({"music": "waltz"}));
        }
        if tick == 4 {
            audio.music(&json!({"music": "boss"}));
        }
        input.music = audio.music_state(0.5);
        recorded.push(input.to_json(0.5, live.tick));
        live.update_input(&input, 0.5);
        seen.push(live.state()["m"].clone());
    }
    // No audio device: the position is the update time since the music was set.
    assert_eq!(seen[0], Value::Null, "no music, no field");
    assert_eq!(seen[1]["name"], "waltz");
    assert_eq!(seen[1]["pos"], 0.5);
    assert_eq!(seen[2]["pos"], 1.0);
    assert_eq!(seen[3]["pos"], 1.5);
    assert_eq!((seen[4]["name"].clone(), seen[4]["pos"].clone()), (json!("boss"), json!(0.5)), "a new track starts over");
    assert_eq!(seen[5]["playing"], true);
    // The recording is what the game saw; replaying it, with no audio at all, gives the same values.
    for (i, inp) in recorded.iter().enumerate() {
        replay.update(inp);
        assert_eq!(replay.state()["m"], seen[i], "update {i}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
