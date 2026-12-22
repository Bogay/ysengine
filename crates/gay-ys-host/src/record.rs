//! The performance record: how a game ran on the player's machine, as one
//! map a game reads (`engine://performance.json`, crates/gay-core/src/fs_check.rs)
//! once its config says `performance-record: true`, for the player to save
//! or send. It has times and sizes only: nothing of the state, the saves or
//! the player. The browser makes it with this code too (web/perf.js).

use crate::frames::FrameHistory;
use serde_json::{json, Value};

/// The record's shape. A key added keeps the number; one changed or taken out raises it.
const FORMAT: u32 = 1;

/// What the record says besides the times.
pub struct About<'a> {
    pub engine: &'a str,
    pub title: &'a str,
    /// The game's own version (config `version`).
    pub version: Option<&'a str>,
    /// As `env.platform`: desktop or web.
    pub platform: &'a str,
    pub tick_rate: u32,
    /// The GPU's time a frame in ms, a moving average: None when no frame
    /// was drawn, Some(None) when the GPU can't time them.
    pub gpu_ms: Option<Option<f64>>,
    pub state_bytes: usize,
    pub heap_bytes: usize,
}

pub fn record(a: &About, frames: &FrameHistory) -> Value {
    json!({
        "performance-record": FORMAT,
        "engine": a.engine,
        "game": {"title": a.title, "version": a.version},
        "platform": a.platform,
        "tick-rate": a.tick_rate,
        "gpu": a.gpu_ms.map(|ms| json!({"timed": ms.is_some(), "ms-per-frame": ms.map(|x| (x * 1000.0).round() / 1000.0)})),
        "memory": {"state-bytes": a.state_bytes, "heap-bytes": a.heap_bytes},
        "frames": frames.report(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_how_it_ran() {
        let mut f = FrameHistory::default();
        f.set_rate(60);
        for t in 1..=10 {
            f.tick(t, if t == 4 { 40.0 } else { 1.0 }, 0.5);
        }
        let about = About { engine: "9.9.9", title: "T", version: None, platform: "web", tick_rate: 60, gpu_ms: Some(None), state_bytes: 10, heap_bytes: 20 };
        let r = record(&about, &f);
        let keys: Vec<&String> = r.as_object().unwrap().keys().collect();
        assert_eq!(keys.len(), 8, "a new key is in docs/performance.md too: {keys:?}");
        assert_eq!(r["game"], json!({"title": "T", "version": null}));
        assert_eq!(r["gpu"], json!({"timed": false, "ms-per-frame": null}));
        assert_eq!((r["frames"]["count"].clone(), r["frames"]["spikes"][0]["tick"].clone()), (json!(10), json!(4)));
        let r = record(&About { gpu_ms: Some(Some(1.23456)), ..about }, &f);
        assert_eq!(r["gpu"], json!({"timed": true, "ms-per-frame": 1.235}));
    }
}
