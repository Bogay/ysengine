//! A sound's `from` (crates/gay-formats/src/audio_rules.rs) on the desktop
//! mixer, offline as `gay movie` mixes.

use super::Audio;
use serde_json::json;
use std::path::PathBuf;

/// `from` starts a sound that far in: a ramp made from samples is heard
/// from where it was, and a loop goes round to its start.
#[test]
fn offline_mix_starts_from_part_way() {
    let mut a = Audio::offline(PathBuf::from("/nonexistent"));
    let ramp: Vec<f32> = (0..48_000).map(|i| i as f32 / 48_000.0).collect();
    a.make(&json!({"sound-make": "ramp", "rate": 48000, "samples": ramp}));
    let mut buf = Vec::new();
    a.set_tick(Some(0.0));
    a.sound(&json!({"sound": "ramp", "from": 0.75}));
    a.pull(4_800, &mut buf);
    assert!((buf[0] - 0.75).abs() < 1e-3, "starts 0.75 s in: {}", buf[0]);
    let ramp: Vec<f32> = (0..48_000).map(|i| i as f32 / 48_000.0).collect();
    let mut a = Audio::offline(PathBuf::from("/nonexistent"));
    a.make(&json!({"sound-make": "ramp", "rate": 48000, "samples": ramp}));
    a.set_tick(Some(0.0));
    a.sound(&json!({"sound": "ramp", "id": "r", "loop": true, "from": 0.9}));
    buf.clear();
    a.pull(9_600, &mut buf);
    let at = |f: usize| buf[2 * f];
    assert!((at(0) - 0.9).abs() < 1e-3, "the voice starts 0.9 s in: {}", at(0));
    assert!(at(5_000) < 0.01, "and goes round to its start: {}", at(5_000));
}

/// The game's own assets folder holding `dir`'s files (examples/games/<dir>/assets).
fn assets(game: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/games").join(game).join("assets")
}

/// Seconds of `buf` (48 kHz stereo) before the first sound and after the last.
fn heard(buf: &[f32]) -> Option<(f64, f64)> {
    let first = buf.iter().position(|s| s.abs() > 1e-4)? / 2;
    let last = buf.iter().rposition(|s| s.abs() > 1e-4)? / 2;
    Some((first as f64 / 48_000.0, last as f64 / 48_000.0))
}

/// A file sound plays from `from` on, as a voice or a one-shot, in an Ogg
/// Vorbis file (the format a video's sound usually is) and a WAV: what is
/// left of it, not all of it, and none of a one-shot started past its end.
#[test]
fn files_play_from_part_way() {
    for (game, name, secs) in [("delve", "ambient", 8.0), ("snake", "eat", 0.09)] {
        let len = |e: serde_json::Value| {
            let mut a = Audio::offline(assets(game));
            a.set_tick(Some(0.0));
            a.sound(&e);
            let mut buf = Vec::new();
            a.pull(48_000 * 10, &mut buf);
            heard(&buf).map(|(_, last)| last)
        };
        let whole = len(json!({"sound": name, "id": "v"})).unwrap_or_else(|| panic!("{name}: the whole sound is heard"));
        assert!((whole - secs).abs() < 0.1, "{name}: {whole} s, want about {secs}");
        let rest = len(json!({"sound": name, "id": "v", "from": secs / 2.0})).unwrap();
        assert!((rest - secs / 2.0).abs() < 0.1, "{name}: from half way, {rest} s left, want about {}", secs / 2.0);
        let one = len(json!({"sound": name, "from": secs / 2.0})).unwrap();
        assert!((one - rest).abs() < 0.01, "{name}: a one-shot too");
        assert_eq!(len(json!({"sound": name, "from": secs + 1.0})), None, "{name}: past its end, nothing");
    }
}

/// A loop started a long way in goes round its length first, so it starts at
/// once (a skip sample by sample would take seconds), and a made sound too.
#[test]
fn a_loop_from_far_in_starts_at_once() {
    let t = std::time::Instant::now();
    let mut a = Audio::offline(assets("snake"));
    a.make(&json!({"sound-make": "hum", "rate": 48000, "samples": vec![0.5; 4800]}));
    a.set_tick(Some(0.0));
    a.sound(&json!({"sound": "eat", "id": "e", "loop": true, "from": 86_000}));
    a.sound(&json!({"sound": "hum", "id": "h", "loop": true, "from": 86_000}));
    let mut buf = Vec::new();
    a.pull(4_800, &mut buf);
    assert!(heard(&buf).is_some_and(|(first, _)| first == 0.0), "both play at once");
    assert!(t.elapsed().as_millis() < 500, "{:?}", t.elapsed());
}


