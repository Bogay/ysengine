//! The game memory profiler: how big the game's state is, how much memory
//! the program holds (ysc's counting allocator, crates/ysc/src/mem.rs), how
//! much the time-travel history keeps, which parts of the state are the
//! biggest, and whether the state keeps growing.
//!
//! While it is on (`--profile`, the F1 overlay, a hosted game's profiler),
//! [`Watch`] takes a sample once a game second (every `tick-rate` ticks,
//! every tick for turn-based games): one walk of the state, no JSON. The
//! largest parts are found only when a report asks ([`section`]).
//!
//! The report section `memory` ([`section`]) is JSON with the units in the
//! key names; [`text`] prints the same numbers for people (stderr).

use crate::game::Game;
use serde_json::{json, Value};
use std::collections::VecDeque;

/// Samples kept (10 minutes at one a second).
pub const SAMPLES: usize = 600;
/// Largest parts of the state the report lists, and how deep it looks.
pub const LARGEST: usize = 20;
pub const DEPTH: usize = 8;
/// The growth warning looks at this many samples (10 game seconds).
pub const WINDOW: usize = 10;

/// One look at the game's memory.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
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
    pub history_states: usize,
}

impl Sample {
    pub fn to_json(&self) -> Value {
        json!({
            "tick": self.tick, "state-bytes": self.state_bytes,
            "heap-bytes": self.heap_bytes, "history-bytes": self.history_bytes,
        })
    }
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
    pub fn set(&mut self, on: bool) {
        if on && !self.on {
            self.samples.clear();
            ysc_host::ysc::mem::reset_peak();
        }
        self.on = on;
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

/// While the profiler is on, take a sample when it is time (every
/// `tick-rate` ticks); with `now`, take one anyway.
pub fn sample(game: &mut Game, now: bool) {
    if !now && !game.mem.on() {
        return;
    }
    let every = game.config.tick_rate.max(1) as u64;
    if !now && game.tick % every != 0 {
        return;
    }
    let s = Sample {
        tick: game.tick,
        state_bytes: game.state_bytes(),
        heap_bytes: ysc_host::ysc::mem::live(),
        history_bytes: game.kept_bytes(),
        history_states: game.kept_count(),
    };
    game.mem.push(s);
}

/// The report's `memory` section: a sample taken now, the samples so far,
/// the state's largest parts and the growth check.
pub fn section(game: &mut Game) -> Value {
    sample(game, true);
    let s = game.mem.last().copied().unwrap_or_default();
    let census = game.state_census(LARGEST, DEPTH);
    let rate = game.config.tick_rate;
    let g = game.mem.growth();
    let samples: Vec<Value> = game.mem.samples.iter().map(Sample::to_json).collect();
    let mem = ysc_host::ysc::mem::limit();
    let (counts, largest) = match &census {
        Some(c) => {
            let k = &c.counts;
            let counts = json!({
                "total": k.total(), "maps": k.maps, "vectors": k.vectors, "lists": k.lists, "sets": k.sets,
                "strings": k.strings, "keywords": k.keywords, "numbers": k.numbers, "other": k.other,
            });
            let whole = s.state_bytes.max(1) as f64;
            let largest: Vec<Value> = c
                .largest
                .iter()
                .map(|p| {
                    let path: Vec<Value> = p.path.iter().map(ysc_host::ysc::value::to_json).collect();
                    json!({
                        "path": path, "at": at(&path), "bytes": p.bytes,
                        "share": (p.bytes as f64 / whole * 1000.0).round() / 1000.0,
                        "kind": p.kind, "items": p.items, "of": p.of,
                    })
                })
                .collect();
            (counts, largest)
        }
        None => (Value::Null, Vec::new()),
    };
    let warning = g.growing.then(|| {
        format!(
            "the state grew from {} to {} over the last {} ticks ({}/tick) and is still growing: something keeps adding to it (see largest)",
            size(g.from), size(g.to), g.ticks, size(g.per_tick.max(0.0) as usize)
        )
    });
    json!({
        "runtime": if census.is_some() { "ysc" } else { "libys" },
        "tick": s.tick,
        "state-bytes": s.state_bytes,
        "state-values": counts,
        "heap-bytes": s.heap_bytes,
        "heap-peak-bytes": ysc_host::ysc::mem::peak(),
        "heap-limit-bytes": mem,
        "history-bytes": s.history_bytes,
        "history-states": s.history_states,
        "sample-every-ticks": rate.max(1),
        "samples": samples,
        "largest": largest,
        "growth": {
            "window-ticks": g.ticks,
            "state-bytes-per-tick": (g.per_tick * 10.0).round() / 10.0,
            "state-bytes-per-second": if rate > 0 { json!((g.per_tick * rate as f64).round()) } else { Value::Null },
            "growing": g.growing,
            "warning": warning,
        },
    })
}

/// A path as people write it: `enemies[3].pos`.
pub fn at(path: &[Value]) -> String {
    let mut out = String::new();
    for k in path {
        match k {
            Value::Number(n) => out.push_str(&format!("[{n}]")),
            Value::String(s) if !s.is_empty() && !s.contains(['.', '[', ']', ' ']) => {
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

/// The F1 overlay's memory line (and a warning line while the state grows).
pub fn overlay(w: &Watch) -> Vec<String> {
    let Some(s) = w.last() else { return Vec::new() };
    let mut out = vec![format!(
        "mem state {}  heap {}  history {}",
        size(s.state_bytes),
        size(s.heap_bytes),
        size(s.history_bytes)
    )];
    let g = w.growth();
    if g.growing {
        out.push(format!("mem state growing +{}/tick", size(g.per_tick.max(0.0) as usize)));
    }
    out
}

/// The `memory` section for people, as `--profile` prints it.
pub fn text(m: &Value) -> String {
    let n = |k: &str| m[k].as_u64().unwrap_or(0) as usize;
    let mut out = String::new();
    if m["runtime"] == "libys" {
        return "memory: needs the ysc runtime\n".into();
    }
    let values = m["state-values"]["total"].as_u64().unwrap_or(0);
    out.push_str(&format!("memory: state {} ({values} values)", size(n("state-bytes"))));
    out.push_str(&format!(", heap {} (peak {}", size(n("heap-bytes")), size(n("heap-peak-bytes"))));
    match m["heap-limit-bytes"].as_u64() {
        Some(l) => out.push_str(&format!(", limit {})", size(l as usize))),
        None => out.push(')'),
    }
    if n("history-states") > 0 {
        out.push_str(&format!(", history {} in {} states", size(n("history-bytes")), n("history-states")));
    }
    out.push('\n');
    if let Some(w) = m["growth"]["warning"].as_str() {
        out.push_str(&format!("memory warning: {w}\n"));
    }
    let largest = m["largest"].as_array().cloned().unwrap_or_default();
    if !largest.is_empty() {
        out.push_str(&format!("{:>10} {:>6} {:<8} {:>7}  {}\n", "bytes", "share", "kind", "items", "largest parts of the state"));
        for p in &largest {
            let items = p["items"].as_u64().map_or(String::new(), |i| i.to_string());
            out.push_str(&format!(
                "{:>10} {:>5.1}% {:<8} {:>7}  {}\n",
                size(p["bytes"].as_u64().unwrap_or(0) as usize),
                p["share"].as_f64().unwrap_or(0.0) * 100.0,
                p["kind"].as_str().unwrap_or(""),
                items,
                match p["of"].as_u64() {
                    Some(n) => format!("{}  (biggest of {n})", p["at"].as_str().unwrap_or("")),
                    None => p["at"].as_str().unwrap_or("").to_string(),
                }
            ));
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
        assert_eq!(at(&[json!("enemies"), json!(3), json!("pos")]), "enemies[3].pos");
        assert_eq!(at(&[json!("a b"), json!("c")]), "[\"a b\"].c");
        assert_eq!(size(812), "812 B");
        assert_eq!(size(14 * 1024 + 200), "14.2 KB");
        assert_eq!(size(1_258_291), "1.2 MB");
    }
}
