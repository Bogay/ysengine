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
