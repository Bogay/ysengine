use super::{Assets, Videos};
use gay_ys_host::plugins::picture::{Opened, Picture, PictureBackend};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

/// Files under assets/: a 2-second video, with and without a sound beside it.
struct Files;

impl Assets for Files {
    fn read(&self, name: &str) -> std::io::Result<Vec<u8>> {
        match name {
            "intro.webm" | "videos/quiet.webm" => Ok(b"2".to_vec()),
            // Its own sound track inside.
            "videos/talk.webm" => Ok(b"3 sound".to_vec()),
            _ => Err(std::io::Error::new(std::io::ErrorKind::NotFound, "no such file")),
        }
    }
    fn has(&self, name: &str) -> bool {
        name == "intro.ogg"
    }
}

/// A plugin whose videos are as many seconds long as their file says; it
/// notes what it was asked.
#[derive(Clone, Default)]
struct Fake(Arc<Mutex<Vec<String>>>);

impl PictureBackend for Fake {
    fn open(&mut self, id: &str, bytes: Vec<u8>) -> Result<Opened, String> {
        self.0.lock().unwrap().push(format!("open {id}"));
        let text = std::str::from_utf8(&bytes).unwrap();
        let length = text.split(' ').next().unwrap().parse().unwrap();
        Ok(Opened { width: 64, height: 48, length, sound: text.ends_with(" sound") })
    }
    fn close(&mut self, id: &str) {
        self.0.lock().unwrap().push(format!("close {id}"));
    }
    fn picture(&mut self, id: &str, time: f64, exact: bool) -> Option<Picture> {
        self.0.lock().unwrap().push(format!("picture {id} {time} {exact}"));
        Some(Picture { width: 1, height: 1, rgba: vec![0; 4] })
    }
}

fn videos() -> (Videos, Fake) {
    let fake = Fake::default();
    let v = Videos { backend: Some(Box::new(fake.clone())), ..Videos::default() };
    (v, fake)
}

fn state(v: &Videos, id: &str) -> Value {
    v.input().unwrap()[id].clone()
}

#[test]
fn a_video_plays_on_the_tick_clock_and_stops_at_its_end() {
    let (mut v, fake) = videos();
    let rest = v.take(vec![json!({"video": "intro"}), json!({"sound": "hit"})], &Files);
    assert_eq!(rest, vec![json!({"sound": "hit"})], "other effects stay");
    assert_eq!(state(&v, "intro"), json!({"time": 0.0, "length": 2.0, "playing": true, "paused": false, "ended": false, "loop": false, "size": [64, 48]}));
    // Its sound starts with it, as its own voice.
    assert_eq!(v.take_out(), vec![json!({"sound-stop": "video:intro"}), json!({"sound": "intro", "id": "video:intro", "volume": 1.0})]);
    for _ in 0..90 {
        v.tick(1.0 / 60.0);
    }
    assert!((state(&v, "intro")["time"].as_f64().unwrap() - 1.5).abs() < 1e-9);
    assert_eq!(v.pictures(true).len(), 1);
    assert_eq!(fake.0.lock().unwrap().last().unwrap(), &format!("picture intro {} true", v.clips["intro"].time));
    for _ in 0..60 {
        v.tick(1.0 / 60.0);
    }
    assert_eq!(state(&v, "intro")["time"], json!(2.0));
    assert_eq!((state(&v, "intro")["ended"].clone(), state(&v, "intro")["playing"].clone()), (json!(true), json!(false)));
}

#[test]
fn pause_seek_loop_and_stop() {
    let (mut v, fake) = videos();
    v.take(vec![json!({"video": "q", "file": "videos/quiet.webm", "loop": true})], &Files);
    assert_eq!(v.take_out(), Vec::<Value>::new(), "no sound beside it");
    v.tick(0.5);
    v.take(vec![json!({"video": "q", "pause": true})], &Files);
    v.tick(0.5);
    assert_eq!(state(&v, "q")["time"], json!(0.5));
    assert_eq!(state(&v, "q")["playing"], json!(false));
    v.take(vec![json!({"video": "q", "pause": false}), json!({"video": "q", "seek": 1.75})], &Files);
    v.tick(0.5);
    assert!((state(&v, "q")["time"].as_f64().unwrap() - 0.25).abs() < 1e-9, "looped: {}", state(&v, "q"));
    v.take(vec![json!({"video": "q", "stop": true})], &Files);
    assert_eq!(v.input(), None);
    assert_eq!(v.take_out(), vec![json!({"sound-stop": "video:q"})]);
    assert_eq!(v.take_dropped(), vec!["q".to_string()]);
    assert!(fake.0.lock().unwrap().contains(&"close q".to_string()));
}

#[test]
fn the_sound_restarts_when_the_video_does() {
    let (mut v, _) = videos();
    v.take(vec![json!({"video": "intro", "loop": true, "volume": 0.5})], &Files);
    v.take_out();
    v.tick(1.0);
    v.take(vec![json!({"video": "intro", "pause": true})], &Files);
    assert_eq!(v.take_out(), vec![json!({"sound-stop": "video:intro"})]);
    // Resumed, it starts again from the video's time; sought, from there.
    v.take(vec![json!({"video": "intro", "pause": false})], &Files);
    assert_eq!(v.take_out(), vec![json!({"sound-stop": "video:intro"}), json!({"sound": "intro", "id": "video:intro", "volume": 0.5, "from": 1.0})]);
    v.take(vec![json!({"video": "intro", "seek": 0.25})], &Files);
    assert_eq!(v.take_out(), vec![json!({"sound-stop": "video:intro"}), json!({"sound": "intro", "id": "video:intro", "volume": 0.5, "from": 0.25})]);
    v.take(vec![json!({"video": "intro", "seek": 0})], &Files);
    assert_eq!(v.take_out(), vec![json!({"sound-stop": "video:intro"}), json!({"sound": "intro", "id": "video:intro", "volume": 0.5})]);
    // A loop starts it again where the time came round to.
    v.tick(2.5);
    assert_eq!(v.take_out(), vec![json!({"sound-stop": "video:intro"}), json!({"sound": "intro", "id": "video:intro", "volume": 0.5, "from": 0.5})]);
    // Sought while paused: quiet until it plays on; resumed without a
    // change, nothing new.
    v.take(vec![json!({"video": "intro", "pause": true, "seek": 1.5})], &Files);
    assert_eq!(v.take_out(), vec![json!({"sound-stop": "video:intro"})]);
    v.take(vec![json!({"video": "intro", "pause": false})], &Files);
    assert_eq!(v.take_out(), vec![json!({"sound-stop": "video:intro"}), json!({"sound": "intro", "id": "video:intro", "volume": 0.5, "from": 1.5})]);
    v.take(vec![json!({"video": "intro", "pause": false})], &Files);
    assert_eq!(v.take_out(), Vec::<Value>::new());
}

#[test]
fn a_mistake_in_a_control_changes_nothing() {
    let (mut v, _) = videos();
    v.take(vec![json!({"video": "intro"})], &Files);
    v.take_out();
    v.tick(0.5);
    v.take(vec![json!({"video": "intro", "pause": true, "seek": -1})], &Files);
    assert_eq!((state(&v, "intro")["paused"].clone(), state(&v, "intro")["time"].clone()), (json!(false), json!(0.5)));
    assert_eq!(v.take_out(), Vec::<Value>::new(), "its sound plays on");
}

#[test]
fn the_sound_plays_on_the_bus_the_video_names() {
    let (mut v, _) = videos();
    v.take(vec![json!({"video": "intro", "bus": "cutscene"})], &Files);
    assert_eq!(v.take_out(), vec![json!({"sound-stop": "video:intro"}), json!({"sound": "intro", "id": "video:intro", "volume": 1.0, "bus": "cutscene"})]);
}

#[test]
fn mistakes_are_said_and_change_nothing() {
    let (mut v, _) = videos();
    v.take(vec![json!({"video": "x", "file": "../secret.webm"}), json!({"video": 3}), json!({"video": "x", "stop": false})], &Files);
    assert_eq!(v.input(), None);
    // A file that isn't there: the state runs, with no length or picture.
    v.take(vec![json!({"video": "gone"})], &Files);
    assert_eq!(state(&v, "gone")["length"], Value::Null);
    v.tick(100.0);
    assert_eq!(state(&v, "gone")["time"], json!(100.0));
}

#[test]
fn restoring_a_kept_state_brings_back_its_videos() {
    let (mut v, _) = videos();
    v.take(vec![json!({"video": "intro"})], &Files);
    v.tick(1.0);
    let kept = v.snapshot();
    v.take(vec![json!({"video": "q", "file": "videos/quiet.webm"}), json!({"video": "intro", "seek": 0.25})], &Files);
    v.take_out();
    v.restore(kept);
    assert_eq!(state(&v, "intro")["time"], json!(1.0));
    assert_eq!(v.input().unwrap().as_object().unwrap().len(), 1);
    assert_eq!(v.take_out(), vec![json!({"sound-stop": "video:q"})]);
    assert_eq!(v.take_dropped(), vec!["q".to_string()]);
}

#[test]
fn a_restored_video_that_stopped_since_is_opened_again() {
    let (mut v, fake) = videos();
    v.take(vec![json!({"video": "intro"})], &Files);
    let kept = v.snapshot();
    v.take(vec![json!({"video": "intro", "stop": true})], &Files);
    v.restore(kept);
    v.reopen(&Files);
    let log = fake.0.lock().unwrap().clone();
    assert_eq!(log, vec!["open intro", "close intro", "open intro"]);
}

#[test]
fn pause_or_seek_with_no_video_playing_starts_one() {
    let (mut v, _) = videos();
    v.take(vec![json!({"video": "intro", "pause": true})], &Files);
    assert_eq!((state(&v, "intro")["paused"].clone(), state(&v, "intro")["length"].clone()), (json!(true), json!(2.0)));
    assert_eq!(v.take_out(), Vec::<Value>::new(), "no sound while paused");
    v.tick(1.0);
    assert_eq!(state(&v, "intro")["time"], json!(0.0));
    v.take(vec![json!({"video": "intro", "stop": true})], &Files);
    assert_eq!(v.take_dropped(), vec!["intro".to_string()]);
    v.take_out();
    v.take(vec![json!({"video": "intro", "seek": 1.5})], &Files);
    assert_eq!((state(&v, "intro")["time"].clone(), state(&v, "intro")["playing"].clone()), (json!(1.5), json!(true)));
    assert_eq!(v.take_out(), vec![json!({"sound-stop": "video:intro"}), json!({"sound": "intro", "id": "video:intro", "volume": 1.0, "from": 1.5})], "its sound from there");
}

#[test]
fn a_video_with_its_own_sound_track_plays_it() {
    let (mut v, _) = videos();
    v.take(vec![json!({"video": "t", "file": "videos/talk.webm", "bus": "voice"})], &Files);
    assert_eq!(v.take_out(), vec![json!({"sound-stop": "video:t"}), json!({"sound": "videos/talk.webm", "id": "video:t", "volume": 1.0, "bus": "voice"})]);
    v.tick(1.0);
    v.take(vec![json!({"video": "t", "seek": 2.5})], &Files);
    assert_eq!(v.take_out()[1]["from"], json!(2.5));
    // sound: false leaves it out; a video with none plays silent.
    v.take(vec![json!({"video": "t", "file": "videos/talk.webm", "sound": false}), json!({"video": "q", "file": "videos/quiet.webm"})], &Files);
    assert_eq!(v.take_out(), vec![json!({"sound-stop": "video:t"})]);
}
