//! The game memory profiler's samples and the profile report's `memory`
//! section, for the desktop (crates/gay-core/src/memprof.rs, which takes the
//! samples) and the browser (web/engine): [`Watch`] keeps a sample once a
//! game second while the profiler is on, [`section`] writes the section,
//! [`census_json`] the state's census in it (counts of each kind of value
//! and the largest parts, with their paths).

use serde_json::{json, Value as Json};
use gay_ys::census::Census;
use std::collections::VecDeque;

/// Samples kept (10 minutes at one a second).
pub const SAMPLES: usize = 600;
/// Largest parts of the state the report lists, and how deep it looks.
pub const LARGEST: usize = 20;
pub const DEPTH: usize = 8;
/// The growth warning looks at this many samples (10 game seconds).
pub const WINDOW: usize = 10;

/// One look at the game's memory; the report gives it as
/// `{"tick" "state-bytes" "heap-bytes" "history-bytes"}`.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Sample {
    pub tick: u64,
    /// What the current state retains (ysc's estimate, `Value::retained_bytes`).
    pub state_bytes: usize,
    /// Bytes allocated and not freed by the whole program (0 without ysc's
    /// counting allocator, as in cargo tests).
    pub heap_bytes: usize,
    /// What the time-travel history retains on top of the current state's
    /// shared parts (0 when it has no byte cap: `shot`, tests).
    pub history_bytes: usize,
    #[serde(skip)]
    pub history_states: usize,
}

/// Samples taken while the profiler is on.
#[derive(Default)]
pub struct Watch {
    on: bool,
    pub samples: VecDeque<Sample>,
}

impl Watch {
    pub fn on(&self) -> bool {
        self.on
    }

    /// Turn sampling on (from no samples) or off.
    /// True when it just turned on: the caller starts the heap's peak again.
    pub fn set(&mut self, on: bool) -> bool {
        let started = on && !self.on;
        if started {
            self.samples.clear();
        }
        self.on = on;
        started
    }

    /// Add a sample. Samples at or after its tick go first: the same tick
    /// taken again, or the game went back (time travel, a rollback) and
    /// those ticks no longer happened.
    pub fn push(&mut self, s: Sample) {
        while self.samples.back().is_some_and(|b| b.tick >= s.tick) {
            self.samples.pop_back();
        }
        if self.samples.len() >= SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(s);
    }

    pub fn last(&self) -> Option<&Sample> {
        self.samples.back()
    }

    /// Whether the state grew over the last [`WINDOW`] samples, and by how
    /// much per tick.
    pub fn growth(&self) -> Growth {
        let n = self.samples.len();
        if n < WINDOW + 1 {
            return Growth::default();
        }
        let w: Vec<&Sample> = self.samples.iter().skip(n - WINDOW - 1).collect();
        let (first, last) = (w[0], w[WINDOW]);
        let ticks = last.tick.saturating_sub(first.tick).max(1);
        let added = last.state_bytes as f64 - first.state_bytes as f64;
        let rises = w.windows(2).filter(|p| p[1].state_bytes > p[0].state_bytes).count();
        // Most steps rose, and by a real amount: a game that fills up and
        // then holds steady, or goes up and down, isn't "growing".
        let growing = rises * 10 >= WINDOW * 8
            && added >= 16384.0
            && added >= 0.1 * first.state_bytes as f64;
        Growth { per_tick: added / ticks as f64, from: first.state_bytes, to: last.state_bytes, ticks, growing }
    }
}

/// What [`Watch::growth`] found.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Growth {
    pub per_tick: f64,
    pub from: usize,
    pub to: usize,
    /// Ticks the window spans (0: not enough samples yet).
    pub ticks: u64,
    pub growing: bool,
}

/// The heap the section reports: `runtime` names it (`ysc`, `ysc (browser)`),
/// `peak` and `limit` in bytes (`limit` None: no limit).
pub struct Heap<'a> {
    pub runtime: &'a str,
    pub peak: usize,
    pub limit: Option<usize>,
}

/// The report's `memory` section from the samples (the newest taken just
/// now), the census's `(state-values, largest)` and the game's tick-rate.
pub fn section(w: &Watch, heap: Heap, counts: Json, largest: Json, rate: u32) -> Json {
    let s = w.last().copied().unwrap_or_default();
    let g = w.growth();
    let samples = json!(w.samples);
    let warning = g.growing.then(|| {
        format!(
            "the state grew from {} to {} over the last {} ticks ({}/tick) and is still growing: something keeps adding to it (see largest)",
            size(g.from), size(g.to), g.ticks, size(g.per_tick.max(0.0) as usize)
        )
    });
    json!({
        "runtime": heap.runtime,
        "tick": s.tick,
        "state-bytes": s.state_bytes,
        "state-values": counts,
        "heap-bytes": s.heap_bytes,
        "heap-peak-bytes": heap.peak.max(s.heap_bytes),
        "heap-limit-bytes": heap.limit,
        "history-bytes": s.history_bytes,
        "history-states": s.history_states,
        "sample-every-ticks": rate.max(1),
        "samples": samples,
        "largest": largest,
        "growth": {
            "window-ticks": g.ticks,
            "state-bytes-per-tick": (g.per_tick * 10.0).round() / 10.0,
            "state-bytes-per-second": if rate > 0 { json!((g.per_tick * rate as f64).round()) } else { Json::Null },
            "growing": g.growing,
            "warning": warning,
        },
    })
}

/// The F1 overlay's memory line (and a warning line while the state grows).
/// The browser keeps no time-travel history, so its line has none.
pub fn overlay(w: &Watch) -> Vec<String> {
    let Some(s) = w.last() else { return Vec::new() };
    let mut line = format!("mem state {}  heap {}", size(s.state_bytes), size(s.heap_bytes));
    if s.history_states > 0 {
        line += &format!("  history {}", size(s.history_bytes));
    }
    let mut out = vec![line];
    let g = w.growth();
    if g.growing {
        out.push(format!("mem state growing +{}/tick", size(g.per_tick.max(0.0) as usize)));
    }
    out
}

/// Bytes for people: `812 B`, `14.2 KB`, `1.2 MB`.
pub fn size(b: usize) -> String {
    let f = b as f64;
    if b < 1024 {
        format!("{b} B")
    } else if f < 1024.0 * 1024.0 {
        format!("{:.1} KB", f / 1024.0)
    } else if f < 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} MB", f / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", f / (1024.0 * 1024.0 * 1024.0))
    }
}


/// `(state-values, largest)` of the report's `memory` section; each part's
/// `share` is of `whole` bytes (the state's size).
pub fn census_json(c: &Census, whole: usize) -> (Json, Json) {
    let k = &c.counts;
    let counts = json!({
        "total": k.total(), "maps": k.maps, "vectors": k.vectors, "lists": k.lists, "sets": k.sets,
        "strings": k.strings, "keywords": k.keywords, "numbers": k.numbers, "other": k.other,
    });
    let whole = whole.max(1) as f64;
    let largest: Vec<Json> = c
        .largest
        .iter()
        .map(|p| {
            let path: Vec<Json> = p.path.iter().map(gay_ys::value::to_json).collect();
            json!({
                "path": path, "at": at(&path), "bytes": p.bytes,
                "share": (p.bytes as f64 / whole * 1000.0).round() / 1000.0,
                "kind": p.kind, "items": p.items, "of": p.of,
            })
        })
        .collect();
    (counts, Json::Array(largest))
}

/// A path as people write it: `enemies[3].pos`.
pub fn at(path: &[Json]) -> String {
    let mut out = String::new();
    for k in path {
        match k {
            Json::Number(n) => out.push_str(&format!("[{n}]")),
            Json::String(s) if !s.is_empty() && !s.contains(['.', '[', ']', ' ']) => {
                if !out.is_empty() {
                    out.push('.');
                }
                out.push_str(s);
            }
            other => out.push_str(&format!("[{other}]")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(tick: u64, state: usize) -> Sample {
        Sample { tick, state_bytes: state, ..Default::default() }
    }

    #[test]
    fn overlay_lines() {
        let mut w = Watch::default();
        assert!(overlay(&w).is_empty());
        w.push(s(1, 2048));
        assert_eq!(overlay(&w), ["mem state 2.0 KB  heap 0 B"]);
        w.push(Sample { history_bytes: 1024, history_states: 2, ..s(2, 2048) });
        assert_eq!(overlay(&w), ["mem state 2.0 KB  heap 0 B  history 1.0 KB"]);
    }

    #[test]
    fn growth_needs_a_steady_rise() {
        let mut w = Watch::default();
        w.set(true);
        for i in 0..=WINDOW as u64 {
            w.push(s(i * 60, 100_000 + i as usize * 20_000));
        }
        let g = w.growth();
        assert!(g.growing);
        assert_eq!(g.ticks, 600);
        assert!((g.per_tick - 20_000.0 / 60.0).abs() < 1e-6);

        // Filled up once and then steady: not growing.
        let mut w = Watch::default();
        for i in 0..=WINDOW as u64 {
            w.push(s(i * 60, if i < 2 { 10_000 } else { 500_000 }));
        }
        assert!(!w.growth().growing);

        // Up and down.
        let mut w = Watch::default();
        for i in 0..=WINDOW as u64 {
            w.push(s(i * 60, 100_000 + (i % 2) as usize * 50_000));
        }
        assert!(!w.growth().growing);

        // Too few samples.
        let mut w = Watch::default();
        w.push(s(0, 1));
        w.push(s(60, 10_000_000));
        assert_eq!(w.growth(), Growth::default());
    }

    #[test]
    fn samples_are_bounded_and_one_per_tick() {
        let mut w = Watch::default();
        for i in 0..SAMPLES as u64 + 10 {
            w.push(s(i, 1));
        }
        assert_eq!(w.samples.len(), SAMPLES);
        w.push(s(SAMPLES as u64 + 9, 2));
        assert_eq!(w.samples.len(), SAMPLES);
        assert_eq!(w.last().unwrap().state_bytes, 2);
        // Back in time: the later samples go.
        w.push(s(5, 3));
        assert_eq!(w.samples.back().map(|b| (b.tick, b.state_bytes)), Some((5, 3)));
        assert!(w.samples.iter().all(|b| b.tick <= 5));
    }

    #[test]
    fn paths_and_sizes_read_well() {
        assert_eq!(size(812), "812 B");
        assert_eq!(size(14 * 1024 + 200), "14.2 KB");
        assert_eq!(size(1_258_291), "1.2 MB");
    }

    #[test]
    fn section_warns_while_the_state_grows() {
        let mut w = Watch::default();
        for i in 0..=WINDOW as u64 {
            w.push(Sample { tick: i * 60, state_bytes: 100_000 + i as usize * 20_000, heap_bytes: 5, ..Default::default() });
        }
        let m = section(&w, Heap { runtime: "ysc", peak: 2, limit: None }, Json::Null, json!([]), 60);
        assert_eq!(m["heap-peak-bytes"], 5);
        assert_eq!(m["heap-limit-bytes"], Json::Null);
        assert_eq!(m["samples"].as_array().unwrap().len(), WINDOW + 1);
        assert_eq!(m["growth"]["state-bytes-per-second"], 20_000.0);
        assert!(m["growth"]["warning"].as_str().unwrap().contains("still growing"));
    }

    #[test]
    fn paths_read_well() {
        assert_eq!(at(&[json!("enemies"), json!(3), json!("pos")]), "enemies[3].pos");
        assert_eq!(at(&[json!("a b"), json!("c")]), "[\"a b\"].c");
    }
}
