use super::Player;
use gay_plugin::picture::{Picture, PictureBackend};

/// tests/video/steps.webm: 64x48, 2 s at 10 fps, a keyframe every 5
/// frames; frame n is grey with luma 16 + 20n (mod 220).
fn open() -> Player {
    let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/video/steps.webm")).unwrap();
    let mut p = Player::default();
    let o = p.open("steps", bytes).unwrap();
    assert_eq!((o.width, o.height), (64, 48));
    assert!((o.length - 2.0).abs() < 1e-6);
    p
}

/// Which frame a picture is, from its grey: frames n and n + 11 look the same.
fn frame(p: &Picture) -> usize {
    let g = i32::from(p.rgba[(24 * 64 + 32) * 4]);
    (0..11)
        .min_by_key(|n| {
            let luma = 16 + n * 20;
            ((luma - 16) as f32 * 255.0 / 219.0 - g as f32).abs() as i32
        })
        .unwrap() as usize
}

#[test]
fn exact_pictures_follow_the_time_both_ways() {
    let mut p = open();
    let mut at = |t: f64| p.picture("steps", t, true).map(|pic| frame(&pic));
    assert_eq!(at(0.0), Some(0));
    assert_eq!(at(0.05), None, "the same frame again");
    assert_eq!(at(0.1), Some(1));
    assert_eq!(at(0.75), Some(7), "past a keyframe: a seek");
    assert_eq!(at(0.3), Some(3), "backwards: a seek");
    assert_eq!(at(0.4), Some(4));
    assert_eq!(at(1.95), Some(19 - 11));
    assert_eq!(at(5.0), None, "past the end: the last frame stays");
    assert_eq!(at(0.0), Some(0), "a loop starts over");
}

#[test]
fn live_pictures_catch_up() {
    let mut p = open();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut last = None;
    while last != Some(12 - 11) && std::time::Instant::now() < deadline {
        if let Some(pic) = p.picture("steps", 1.25, false) {
            last = Some(frame(&pic));
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(last, Some(12 - 11));
}

#[test]
fn a_bad_file_or_a_closed_video_has_no_pictures() {
    let mut p = open();
    assert!(p.open("bad", b"not a video".to_vec()).is_err());
    assert!(p.picture("bad", 0.0, true).is_none());
    p.close("steps");
    assert!(p.picture("steps", 0.0, true).is_none());
}
