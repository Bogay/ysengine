//! `video` effects in the browser (#908): crates/gay-core/src/videos.rs, compiled
//! unchanged, keeps each video's play state on the tick clock, as on the
//! desktop, for web/video.js, which plays each in a hidden `<video>`
//! element kept at that time and copies its frames into the renderer
//! (`Renderer.videoFrame`). The page reads the files, so a video's size and
//! length come once its element has read them (`opened`).
//!
//! Everything goes in and out as JSON text.

use gay_core::videos::{Assets, Clip, Videos};
use gay_ys_host::plugins::picture::Opened;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use wasm_bindgen::prelude::*;

/// The page reads no files here: a sound file beside a video is tried by
/// the page's mixer (web/audio.js), which says nothing when there is none.
struct Page;

impl Assets for Page {
    fn read(&self, _: &str) -> std::io::Result<Vec<u8>> {
        Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "the page reads video files itself"))
    }
    fn has(&self, _: &str) -> bool {
        true
    }
}

/// One game's videos.
#[wasm_bindgen]
pub struct VideoSet(Videos);

/// The videos as they were at a rollback frame.
#[wasm_bindgen]
pub struct VideoFrame(BTreeMap<String, Clip>);

#[wasm_bindgen]
impl VideoSet {
    #[wasm_bindgen(constructor)]
    pub fn new() -> VideoSet {
        let mut v = Videos::default();
        v.page = true;
        VideoSet(v)
    }

    /// Carry out one `video` effect (JSON text).
    pub fn take(&mut self, effect: &str) {
        let e: Value = crate::load::trusted_json(effect).unwrap_or(Value::Null);
        self.0.take(vec![e], &Page);
    }

    /// Move the playing videos on by an update's dt.
    pub fn tick(&mut self, dt: f64) {
        self.0.tick(dt);
    }

    /// The next input's `videos` as JSON text, or undefined with none.
    pub fn input(&self) -> Option<String> {
        self.0.input().map(|v| v.to_string())
    }

    /// The effects the videos made (their sounds), as a JSON list.
    #[wasm_bindgen(js_name = takeOut)]
    pub fn take_out(&mut self) -> String {
        Value::Array(self.0.take_out()).to_string()
    }

    /// The ids of the videos that stopped since the last call, as a JSON
    /// list: their pictures and elements go.
    #[wasm_bindgen(js_name = takeDropped)]
    pub fn take_dropped(&mut self) -> String {
        json!(self.0.take_dropped()).to_string()
    }

    /// Every video, as a JSON list of `{id, file, time, playing}`.
    pub fn clips(&self) -> String {
        let list: Vec<Value> = self.0.clips.iter().map(|(id, c)| json!({"id": id, "file": c.file, "time": c.time, "playing": !c.paused && !c.ended, "loop": c.looping, "known": c.length.is_some()})).collect();
        Value::Array(list).to_string()
    }

    /// The page read video `id`'s `file`: its size and length in seconds.
    pub fn opened(&mut self, id: &str, file: &str, width: u32, height: u32, length: f64) {
        self.0.opened(id, file, Opened { width, height, length, sound: false });
    }

    /// A restart: every video stops.
    pub fn reset(&mut self) {
        self.0.reset();
    }

    /// The videos now, for a rollback frame.
    pub fn snapshot(&self) -> VideoFrame {
        VideoFrame(self.0.snapshot())
    }

    /// Back to a rollback frame's videos.
    pub fn restore(&mut self, frame: &VideoFrame) {
        self.0.restore(frame.0.clone());
    }
}

impl Default for VideoSet {
    fn default() -> Self {
        VideoSet::new()
    }
}
