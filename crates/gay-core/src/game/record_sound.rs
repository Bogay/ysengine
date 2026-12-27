//! `fs` writes of a bus's sound (`"sound" {"bus" "master" "secs" 16}`): the
//! game's half. The shell has the audio ([`Recorder`]): it records the bus as
//! it plays, and what it got is written when it is done. The answers come in
//! a later input's `fs`, as a dialog's do: `{"recording" true}` once it
//! records, then `{"ok" true "secs" 16.0}` once the file is there, or
//! `{"error" ...}`.

use super::Game;
use crate::fs_check::Op;
use serde_json::{json, Value};

/// A finished recording: a WAV file's bytes, and how long it plays.
pub struct Recorded {
    pub wav: Vec<u8>,
    pub secs: f64,
}

/// Records what a bus plays, under the request's id.
pub trait Recorder {
    /// Record bus `bus` from now, for `secs` seconds at most. One of that
    /// id still going is dropped.
    fn record(&mut self, id: &str, bus: &str, secs: f64) -> Result<(), String>;
    /// End a recording now; what it has so far comes from `recorded`.
    fn stop_recording(&mut self, id: &str);
    /// The recordings that ended since the last call.
    fn recorded(&mut self) -> Vec<(String, Recorded)>;
}

impl Game {
    /// Start and stop the recordings the last update asked for. Call it
    /// before `answer_fs`, which puts the answers into the same input and
    /// refuses these requests where no shell takes them out first. A recorded
    /// input has its answers already.
    pub fn start_sounds(&mut self, recorder: &mut dyn Recorder, input: &Value) {
        if input.get("fs").is_some() || !self.fs_requests.iter().any(crate::fs_check::is_sound) {
            return;
        }
        let (asks, rest): (Vec<Value>, Vec<Value>) = std::mem::take(&mut self.fs_requests).into_iter().partition(crate::fs_check::is_sound);
        self.fs_requests = rest;
        for r in asks {
            let id = crate::files::request_id(&r);
            let answer = match self.sound_ask(recorder, &id, &r) {
                Ok(None) => continue,
                Ok(Some(a)) => a,
                Err(e) => json!({ "error": e }),
            };
            self.fs_events.insert(id, answer);
        }
    }

    fn sound_ask(&mut self, recorder: &mut dyn Recorder, id: &str, r: &Value) -> Result<Option<Value>, String> {
        let req = self.files.check(r)?;
        match req.op {
            Op::StopSound if self.recordings.contains_key(id) => {
                recorder.stop_recording(id);
                Ok(None)
            }
            Op::StopSound => Err(format!("stop-sound: nothing records as {id:?}")),
            Op::WriteSound { bus, secs } => {
                if self.recordings.contains_key(id) {
                    return Err(format!("write {}: {id:?} is still recording", req.shown));
                }
                recorder.record(id, &bus, secs).map_err(|e| format!("write {}: {e}", req.shown))?;
                self.recordings.insert(id.to_string(), req.path);
                Ok(Some(json!({ "recording": true })))
            }
            _ => Err("not a sound".into()),
        }
    }

    /// Write the recordings that ended. Their answers wait for the next
    /// input's fs. Cheap: call it every frame; true when one ended.
    pub fn finish_sounds(&mut self, recorder: &mut dyn Recorder) -> bool {
        if self.recordings.is_empty() {
            return false;
        }
        let mut any = false;
        for (id, got) in recorder.recorded() {
            let Some(path) = self.recordings.remove(&id) else { continue };
            let answer = match self.files.write_made(&path, &got.wav) {
                Ok(()) => json!({ "ok": true, "secs": got.secs }),
                Err(e) => json!({ "error": e }),
            };
            self.fs_events.insert(id, answer);
            any = true;
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::save::Saves;

    /// Records nothing: `recorded` gives what was stopped.
    #[derive(Default)]
    struct Fake {
        on: Vec<(String, String, f64)>,
        ended: Vec<String>,
    }

    impl Recorder for Fake {
        fn record(&mut self, id: &str, bus: &str, secs: f64) -> Result<(), String> {
            if bus == "ghost" {
                return Err("no bus".into());
            }
            self.on.push((id.into(), bus.into(), secs));
            Ok(())
        }
        fn stop_recording(&mut self, id: &str) {
            self.ended.push(id.into());
        }
        fn recorded(&mut self) -> Vec<(String, Recorded)> {
            self.ended.drain(..).map(|id| (id, Recorded { wav: b"RIFF".to_vec(), secs: 1.5 })).collect()
        }
    }

    #[test]
    fn a_recording_answers_when_it_starts_and_when_its_file_is_there() {
        let dir = std::env::temp_dir().join(format!("gay-record-sound-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.ys"), "!ys-0\ndefn init(env): hash-map()\ndefn update(s in): s\ndefn view(s): vector()\n").unwrap();
        let mut g = Game::open(&dir, 1, Saves::default()).unwrap();
        assert!(g.error.is_none(), "{:?}", g.error);
        let mut rec = Fake::default();
        let ask = json!({"fs": "write", "id": "b", "path": "user://b.wav", "sound": {"secs": 4}});
        let step = |g: &mut Game, rec: &mut Fake, reqs: &[Value]| {
            g.fs_requests = reqs.to_vec();
            let mut input = json!({});
            g.start_sounds(rec, &input);
            g.answer_fs(&mut input);
            input["fs"].clone()
        };
        // `Game::open` reads only, as shot and test do; a run writes.
        assert!(step(&mut g, &mut rec, &[ask.clone()])["b"]["error"].as_str().unwrap().contains("read-only"));
        g.files.access = crate::files::Access::Write;
        assert_eq!(step(&mut g, &mut rec, &[ask.clone()]), json!({"b": {"recording": true}}));
        assert_eq!(rec.on, [("b".to_string(), "master".to_string(), 4.0)]);
        assert!(step(&mut g, &mut rec, &[ask.clone()])["b"]["error"].as_str().unwrap().contains("still recording"));
        assert!(!g.finish_sounds(&mut rec));
        let stop = json!({"fs": "stop-sound", "id": "b"});
        assert_eq!(step(&mut g, &mut rec, &[stop.clone()]), Value::Null, "no answer until the file is there");
        assert!(g.finish_sounds(&mut rec));
        assert_eq!(step(&mut g, &mut rec, &[]), json!({"b": {"ok": true, "secs": 1.5}}));
        assert_eq!(std::fs::read(dir.join("user/b.wav")).unwrap(), b"RIFF");
        assert!(step(&mut g, &mut rec, &[stop])["b"]["error"].as_str().unwrap().contains("nothing records"));
        let ghost = json!({"fs": "write", "id": "g", "path": "user://g.wav", "sound": {"bus": "ghost", "secs": 1}});
        assert_eq!(step(&mut g, &mut rec, &[ghost])["g"]["error"], "write user://g.wav: no bus");
        // Where no shell records, the files say so.
        g.fs_requests = vec![ask];
        let mut input = json!({});
        g.answer_fs(&mut input);
        assert!(input["fs"]["b"]["error"].as_str().unwrap().contains("no sound"), "{input}");
        // A replay's inputs have the answers; a stop had none, and gets none.
        g.files.access = crate::files::Access::Read;
        g.recorded = true;
        g.fs_requests = vec![json!({"fs": "stop-sound", "id": "b"})];
        let mut input = json!({});
        g.answer_fs(&mut input);
        assert_eq!(input, json!({}));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
