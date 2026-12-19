//! The game memory profiler: how big the game's state is, how much memory
//! the program holds (ysc's counting allocator, crates/gay-ys/src/mem.rs), how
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
pub use gay_ys_host::memory::{size, Sample, Watch, DEPTH, LARGEST};
use serde_json::Value;

/// Turn sampling on (from no samples, the heap's peak started again) or off.
pub fn set(w: &mut Watch, on: bool) {
    if w.set(on) {
        gay_ys_host::gay_ys::mem::reset_peak();
    }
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
        heap_bytes: gay_ys_host::gay_ys::mem::live(),
        history_bytes: game.kept_bytes(),
        history_states: game.kept_count(),
    };
    game.mem.push(s);
}

/// The report's `memory` section: a sample taken now, the samples so far,
/// the state's largest parts and the growth check.
pub fn section(game: &mut Game) -> Value {
    sample(game, true);
    let census = game.state_census(LARGEST, DEPTH);
    let whole = game.mem.last().map_or(0, |s| s.state_bytes);
    let (counts, largest) = gay_ys_host::memory::census_json(&census, whole);
    gay_ys_host::memory::section(
        &game.mem,
        gay_ys_host::memory::Heap { runtime: "ysc", peak: gay_ys_host::gay_ys::mem::peak(), limit: gay_ys_host::gay_ys::mem::limit() },
        counts,
        largest,
        game.config.tick_rate,
    )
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

    #[test]
    fn overlay_lines() {
        let mut w = Watch::default();
        assert!(overlay(&w).is_empty());
        w.push(Sample { tick: 1, state_bytes: 2048, ..Default::default() });
        assert_eq!(overlay(&w), vec!["mem state 2.0 KB  heap 0 B  history 0 B".to_string()]);
    }
}
