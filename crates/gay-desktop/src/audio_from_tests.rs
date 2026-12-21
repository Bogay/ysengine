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

/// A WAV file of `secs` seconds at 8 kHz, mono, whose samples ramp up by
/// 1/1000 a second (so a sample says when in the file it is), in a fresh
/// folder: `name`.wav there.
fn ramp_wav(name: &str, secs: u32) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gay-from-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let n = secs * 8000;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + n * 2).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&8000u32.to_le_bytes());
    b.extend_from_slice(&16000u32.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(n * 2).to_le_bytes());
    for i in 0..n {
        let v = (f64::from(i) / 8000.0 / 1000.0 * 32767.0) as i16;
        b.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(dir.join(format!("{name}.wav")), b).unwrap();
    dir
}

/// Where in a ramp_wav file the mix is at its first frame, in seconds.
fn ramp_at(dir: PathBuf, e: serde_json::Value) -> Option<f64> {
    let mut a = Audio::offline(dir);
    a.set_tick(Some(0.0));
    a.sound(&e);
    let mut buf = Vec::new();
    a.pull(4_800, &mut buf);
    heard(&buf).map(|_| f64::from(buf[0]) * 1000.0)
}

/// A long file (decoded as it plays) and a short one (kept whole) start
/// where `from` says, a loop round its length, and one past its end is
/// silent, at once however far in.
#[test]
fn long_and_short_files_start_where_from_says() {
    for (name, secs) in [("short", 8), ("long", 40)] {
        let dir = ramp_wav(name, secs);
        let len = f64::from(secs);
        let t = std::time::Instant::now();
        let at = |e: serde_json::Value| ramp_at(dir.clone(), e);
        let near = |got: Option<f64>, want: f64| got.is_some_and(|g| (g - want).abs() < 0.05);
        let got = at(json!({"sound": name, "id": "v", "from": 7.5}));
        assert!(near(got, 7.5), "{name}: from 7.5: {got:?}");
        assert!(near(at(json!({"sound": name, "from": 7.5})), 7.5), "{name}: a one-shot from 7.5");
        assert!(near(at(json!({"sound": name, "id": "l", "loop": true, "from": len + 2.5})), 2.5), "{name}: a loop goes round");
        assert!(near(at(json!({"sound": name, "id": "l", "loop": true, "from": 86_000.5})), 86_000.5 % len), "{name}: from far in");
        assert_eq!(at(json!({"sound": name, "from": len + 1.0})), None, "{name}: past its end");
        assert!(t.elapsed().as_millis() < 1000, "{name}: {:?}", t.elapsed());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// An Ogg file plays as the music too (rodio's empty first span).
#[test]
fn ogg_music_plays() {
    let mut a = Audio::offline(assets("delve"));
    a.set_tick(Some(0.0));
    a.music(&json!({"music": "ambient"}));
    let mut buf = Vec::new();
    a.pull(48_000, &mut buf);
    assert!(heard(&buf).is_some(), "the music is heard");
}

/// tests/sound: a VBR MP3 with no Xing header and a 12 s Ogg click track.
fn test_sounds() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/sound")
}

/// A VBR MP3 with no Xing header plays all 2 s of it, not the length its
/// first frame suggests (1.7 s).
#[test]
fn a_vbr_mp3_plays_whole() {
    let mut a = Audio::offline(test_sounds());
    a.set_tick(Some(0.0));
    a.sound(&json!({"sound": "vbr-no-xing", "id": "m"}));
    let mut buf = Vec::new();
    a.pull(48_000 * 3, &mut buf);
    let (_, last) = heard(&buf).expect("heard");
    assert!(last > 1.95, "it ends at {last} s");
}

/// A long Ogg file (decoded as it plays) started part-way lands within a
/// half block (about 21 ms) of where `from` says: its clicks come once a
/// second, so the first one comes 1 - (from mod 1) s in.
#[test]
fn a_long_ogg_starts_near_from() {
    for from in [3.25, 7.6] {
        let mut a = Audio::offline(test_sounds());
        a.set_tick(Some(0.0));
        a.sound(&json!({"sound": "clicks-12s", "id": "c", "from": from}));
        let mut buf = Vec::new();
        a.pull(48_000 * 2, &mut buf);
        let first = buf.iter().position(|s| s.abs() > 0.3).map(|i| (i / 2) as f64 / 48_000.0).expect("a click");
        let want = 1.0 - from % 1.0;
        assert!((first - want).abs() < 0.03, "from {from}: first click at {first} s, want {want}");
    }
}


/// A WebM file's Opus track plays as a sound (a video's own sound), from
/// part-way too: tests/sound/clicks-opus.webm clicks once a second.
#[cfg(feature = "video-sound")]
#[test]
fn a_webm_sound_track_plays_from_part_way() {
    let mut a = Audio::offline(test_sounds());
    a.set_tick(Some(0.0));
    a.sound(&json!({"sound": "clicks-opus.webm", "id": "video:c", "from": 1.25}));
    let mut buf = Vec::new();
    a.pull(48_000 * 2, &mut buf);
    let first = buf.iter().position(|s| s.abs() > 0.3).map(|i| (i / 2) as f64 / 48_000.0).expect("a click");
    assert!((first - 0.75).abs() < 0.005, "first click at {first} s");
}
