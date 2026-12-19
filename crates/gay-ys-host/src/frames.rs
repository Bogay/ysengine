//! Per-tick timing history: what each of the last [`KEEP`] ticks cost, for
//! the F1 frame-time graph, F2's jump to the previous/next spike, the
//! hosted game's `{cmd: profile}`, the studio's Frames pane and the `frames`
//! section of the profile report (docs/performance.md, "For agents"). The
//! desktop and the browser (web/engine) keep the same history.
//!
//! A sample is one tick: its whole update (`tick-ms`), the YS part of it
//! (`ys-ms`), and, when a window showed it, the longest frame interval and
//! the GPU time read while it was the newest tick (`frame-ms`, `gpu-ms`;
//! GPU times come back a frame or two late, so they are close, not exact).

use serde_json::{json, Map, Value};
use std::collections::VecDeque;

/// Ticks kept: the desktop's time-travel window (crates/gay/src/tools/devtools.rs
/// HISTORY), so every state F2 can show has its numbers.
pub const KEEP: usize = 600;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub tick: u64,
    pub tick_ms: f64,
    pub ys_ms: f64,
    pub frame_ms: Option<f64>,
    pub gpu_ms: Option<f64>,
}

/// Why a tick counts as a spike.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// The update alone took longer than one tick's budget.
    Tick,
    /// A frame took more than 1.5 budgets and twice the usual (p50) frame.
    Frame,
}

impl Why {
    pub fn name(self) -> &'static str {
        match self {
            Why::Tick => "tick",
            Why::Frame => "frame",
        }
    }
}

#[derive(Default)]
pub struct FrameHistory {
    pub samples: VecDeque<Sample>,
    /// Ticks per second (the game's tick-rate); 0 counts as 60.
    rate: u32,
}

fn round3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// The value at percentile `p` (nearest rank) of sorted `v`.
fn pct(v: &[f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let rank = ((p / 100.0) * v.len() as f64).ceil() as usize;
    v[rank.clamp(1, v.len()) - 1]
}

impl FrameHistory {
    pub fn set_rate(&mut self, tick_rate: u32) {
        self.rate = tick_rate;
    }

    /// One tick's time budget in ms (16.7 at 60 ticks per second).
    pub fn budget_ms(&self) -> f64 {
        1000.0 / if self.rate == 0 { 60.0 } else { self.rate as f64 }
    }

    /// Tick `tick` (the game's tick after the update) took `tick_ms`, of
    /// which `ys_ms` in YS. A tick that runs again (a rollback, or time
    /// travel resumed from an earlier state) replaces it and what came after.
    pub fn tick(&mut self, tick: u64, tick_ms: f64, ys_ms: f64) {
        self.truncate_after(tick.saturating_sub(1));
        if tick == 0 {
            self.samples.clear();
        }
        if self.samples.len() >= KEEP {
            self.samples.pop_front();
        }
        self.samples.push_back(Sample { tick, tick_ms, ys_ms, frame_ms: None, gpu_ms: None });
    }

    /// A frame interval of `ms`, while the newest tick was on screen.
    pub fn frame(&mut self, ms: f64) {
        if let Some(s) = self.samples.back_mut() {
            s.frame_ms = Some(s.frame_ms.map_or(ms, |m| m.max(ms)));
        }
    }

    /// The GPU's latest frame time, read while the newest tick was on screen.
    pub fn gpu(&mut self, ms: f64) {
        if let Some(s) = self.samples.back_mut() {
            s.gpu_ms = Some(s.gpu_ms.map_or(ms, |m| m.max(ms)));
        }
    }

    /// Forget the ticks after `tick` (time travel resumed from it).
    pub fn truncate_after(&mut self, tick: u64) {
        while self.samples.back().is_some_and(|s| s.tick > tick) {
            self.samples.pop_back();
        }
    }

    pub fn clear(&mut self) {
        self.samples.clear();
    }

    fn sorted(&self, f: impl Fn(&Sample) -> Option<f64>) -> Vec<f64> {
        let mut v: Vec<f64> = self.samples.iter().filter_map(f).collect();
        v.sort_by(f64::total_cmp);
        v
    }

    /// The frame time above which a frame is a spike: 1.5 budgets, or twice
    /// the usual frame when frames are slower than that anyway (a 30 Hz screen).
    fn frame_limit(&self) -> f64 {
        let p50 = pct(&self.sorted(|s| s.frame_ms), 50.0);
        (1.5 * self.budget_ms()).max(2.0 * p50)
    }

    fn why(&self, s: &Sample, frame_limit: f64) -> Option<Why> {
        if s.tick_ms > self.budget_ms() {
            Some(Why::Tick)
        } else if s.frame_ms.is_some_and(|f| f > frame_limit) {
            Some(Why::Frame)
        } else {
            None
        }
    }

    /// The spikes, oldest first: (tick, why).
    pub fn spikes(&self) -> Vec<(u64, Why)> {
        let limit = self.frame_limit();
        self.samples.iter().filter_map(|s| self.why(s, limit).map(|w| (s.tick, w))).collect()
    }

    /// Whether `tick` is a spike, and why.
    pub fn spike_at(&self, tick: u64) -> Option<(Sample, Why)> {
        let i = self.samples.partition_point(|s| s.tick < tick);
        let s = *self.samples.get(i).filter(|s| s.tick == tick)?;
        self.why(&s, self.frame_limit()).map(|w| (s, w))
    }

    /// avg, p50, p95, p99, max and the tick of the max; null when nothing was measured.
    fn stat(&self, f: impl Fn(&Sample) -> Option<f64> + Copy) -> Value {
        let v = self.sorted(f);
        if v.is_empty() {
            return Value::Null;
        }
        let avg = v.iter().sum::<f64>() / v.len() as f64;
        let max = v[v.len() - 1];
        let at = self.samples.iter().find(|s| f(s) == Some(max)).map(|s| s.tick);
        json!({
            "avg": round3(avg),
            "p50": round3(pct(&v, 50.0)),
            "p95": round3(pct(&v, 95.0)),
            "p99": round3(pct(&v, 99.0)),
            "max": round3(max),
            "max-tick": at,
        })
    }

    /// The `frames` section of the profile report. Keys carry their units;
    /// `ticks` lists every kept tick, oldest first.
    pub fn report(&self) -> Value {
        let limit = self.frame_limit();
        let opt = |x: Option<f64>| x.map(round3);
        let spikes: Vec<Value> = self
            .samples
            .iter()
            .filter_map(|s| {
                self.why(s, limit).map(|w| {
                    json!({"tick": s.tick, "why": w.name(), "tick-ms": round3(s.tick_ms), "ys-ms": round3(s.ys_ms), "frame-ms": opt(s.frame_ms), "gpu-ms": opt(s.gpu_ms)})
                })
            })
            .collect();
        let ticks: Vec<Value> = self
            .samples
            .iter()
            .map(|s| json!({"tick": s.tick, "tick-ms": round3(s.tick_ms), "ys-ms": round3(s.ys_ms), "frame-ms": opt(s.frame_ms), "gpu-ms": opt(s.gpu_ms)}))
            .collect();
        let mut summary = Map::new();
        summary.insert("tick-ms".into(), self.stat(|s| Some(s.tick_ms)));
        summary.insert("ys-ms".into(), self.stat(|s| Some(s.ys_ms)));
        summary.insert("frame-ms".into(), self.stat(|s| s.frame_ms));
        summary.insert("gpu-ms".into(), self.stat(|s| s.gpu_ms));
        json!({
            "budget-ms": round3(self.budget_ms()),
            "spike-frame-ms": round3(limit),
            "count": self.samples.len(),
            "first-tick": self.samples.front().map(|s| s.tick),
            "last-tick": self.samples.back().map(|s| s.tick),
            "summary": summary,
            "spikes": spikes,
            "ticks": ticks,
        })
    }

    /// One line for `--profile`'s text output.
    pub fn line(&self) -> String {
        if self.samples.is_empty() {
            return "frames: no ticks timed".into();
        }
        let v = self.sorted(|s| Some(s.tick_ms));
        let max = self.samples.iter().max_by(|a, b| a.tick_ms.total_cmp(&b.tick_ms)).unwrap();
        let mut out = format!(
            "frames: last {} ticks  tick ms p50 {:.2}  p95 {:.2}  p99 {:.2}  max {:.2} (tick {})",
            v.len(),
            pct(&v, 50.0),
            pct(&v, 95.0),
            pct(&v, 99.0),
            max.tick_ms,
            max.tick
        );
        let f = self.sorted(|s| s.frame_ms);
        if !f.is_empty() {
            out += &format!("  frame ms p95 {:.2}", pct(&f, 95.0));
        }
        let spikes = self.spikes();
        out += &format!("  spikes {} (budget {:.1} ms)", spikes.len(), self.budget_ms());
        if !spikes.is_empty() {
            let list: Vec<String> = spikes.iter().take(8).map(|(t, _)| t.to_string()).collect();
            out += &format!(" at {}{}", list.join(","), if spikes.len() > 8 { ",.." } else { "" });
        }
        out
    }

    /// Draw commands for the frame-time graph in [x y w h], one bar per
    /// `px` wide column (the max of the ticks it covers): frame time behind,
    /// tick time in front, spikes red, the budget as a line. The top is
    /// two budgets; taller bars are cut there. `cursor`: a tick to mark.
    pub fn graph(&self, x: f32, y: f32, w: f32, h: f32, px: f32, cursor: Option<u64>) -> Vec<Value> {
        let mut out = vec![json!({"rect": [x, y, w, h], "color": "#000000c0"})];
        let n = self.samples.len();
        let budget = self.budget_ms();
        let top = 2.0 * budget;
        let bar = |ms: f64| (ms / top).min(1.0) as f32 * h;
        let cols = ((w / px.max(0.01)) as usize).max(1).min(n.max(1));
        let cw = w / cols as f32;
        let limit = self.frame_limit();
        if n > 0 {
            // Newest at the right edge; with fewer ticks than columns, one column each.
            let cols = cols.min(n);
            let x0 = x + w - cols as f32 * cw;
            for c in 0..cols {
                let (a, b) = (c * n / cols, ((c + 1) * n / cols).max(c * n / cols + 1));
                let mut tick = 0.0f64;
                let mut frame = 0.0f64;
                let mut spike = false;
                for s in self.samples.range(a..b.min(n)) {
                    tick = tick.max(s.tick_ms);
                    frame = frame.max(s.frame_ms.unwrap_or(0.0));
                    spike |= self.why(s, limit).is_some();
                }
                let cx = x0 + c as f32 * cw;
                if frame > 0.0 {
                    let fh = bar(frame);
                    out.push(json!({"rect": [cx, y + h - fh, cw, fh], "color": if spike { "#ff606080" } else { "#5a6a9a" }}));
                }
                let th = bar(tick).max(px * 0.5);
                out.push(json!({"rect": [cx, y + h - th, cw, th], "color": if spike { "#ff6060" } else { "#9effa0" }}));
            }
            if let Some(t) = cursor {
                let i = self.samples.partition_point(|s| s.tick < t);
                if i < n {
                    let c = (i * cols / n).min(cols - 1);
                    out.push(json!({"rect": [x0 + c as f32 * cw + cw * 0.5 - px * 0.5, y, px, h], "color": "#ffffff"}));
                }
            }
        }
        let by = y + h - bar(budget);
        out.push(json!({"rect": [x, by - px * 0.5, w, px], "color": "#ffd479"}));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(ms: impl Fn(u64) -> f64) -> FrameHistory {
        let mut f = FrameHistory::default();
        for t in 1..=100 {
            f.tick(t, ms(t), ms(t) / 2.0);
            f.frame(16.7);
        }
        f
    }

    #[test]
    fn keeps_the_window_and_replaces_ticks_run_again() {
        let mut f = FrameHistory::default();
        for t in 1..=(KEEP as u64 + 10) {
            f.tick(t, 1.0, 0.5);
        }
        assert_eq!(f.samples.len(), KEEP);
        assert_eq!(f.samples.front().unwrap().tick, 11);
        // A rollback runs tick 600 again: 600.. are replaced.
        f.tick(600, 2.0, 1.0);
        assert_eq!(f.samples.back().unwrap().tick, 600);
        assert_eq!(f.samples.back().unwrap().tick_ms, 2.0);
        f.truncate_after(500);
        assert_eq!(f.samples.back().unwrap().tick, 500);
    }

    #[test]
    fn frames_and_gpu_go_to_the_newest_tick() {
        let mut f = FrameHistory::default();
        f.tick(1, 1.0, 0.5);
        f.frame(10.0);
        f.frame(20.0);
        f.gpu(3.0);
        assert_eq!(f.samples[0].frame_ms, Some(20.0));
        assert_eq!(f.samples[0].gpu_ms, Some(3.0));
        f.tick(2, 1.0, 0.5);
        assert_eq!(f.samples[1].frame_ms, None);
    }

    #[test]
    fn spikes_and_report() {
        let mut f = filled(|t| if t == 40 { 30.0 } else { 1.0 });
        // A long frame on tick 70 (a hitch outside the update).
        f.samples[69].frame_ms = Some(50.0);
        assert_eq!(f.spikes(), vec![(40, Why::Tick), (70, Why::Frame)]);
        assert_eq!(f.spike_at(40).unwrap().1, Why::Tick);
        assert!(f.spike_at(41).is_none());
        let r = f.report();
        assert_eq!(r["count"], 100);
        assert_eq!(r["budget-ms"], 16.667);
        assert_eq!(r["summary"]["tick-ms"]["max"], 30.0);
        assert_eq!(r["summary"]["tick-ms"]["max-tick"], 40);
        assert_eq!(r["summary"]["tick-ms"]["p50"], 1.0);
        assert_eq!(r["summary"]["gpu-ms"], Value::Null);
        assert_eq!(r["spikes"][0]["tick"], 40);
        assert_eq!(r["spikes"][1]["why"], "frame");
        assert_eq!(r["ticks"].as_array().unwrap().len(), 100);
        assert_eq!(r["ticks"][0]["tick"], 1);
        assert!(f.line().contains("spikes 2"), "{}", f.line());
    }

    #[test]
    fn a_slow_screen_is_not_all_spikes() {
        // 30 Hz frames at 60 ticks per second: every frame is 33 ms.
        let mut f = FrameHistory::default();
        for t in 1..=60 {
            f.tick(t, 1.0, 0.5);
            f.frame(33.3);
        }
        assert!(f.spikes().is_empty());
        f.set_rate(30);
        assert!((f.budget_ms() - 33.333).abs() < 0.01);
    }

    #[test]
    fn percentiles() {
        let v: Vec<f64> = (1..=100).map(f64::from).collect();
        assert_eq!(pct(&v, 50.0), 50.0);
        assert_eq!(pct(&v, 95.0), 95.0);
        assert_eq!(pct(&v, 99.0), 99.0);
        assert_eq!(pct(&v, 100.0), 100.0);
        assert_eq!(pct(&[3.0], 50.0), 3.0);
    }

    #[test]
    fn graph_marks_spikes_and_cursor() {
        let f = filled(|t| if t == 50 { 40.0 } else { 1.0 });
        let g = f.graph(0.0, 0.0, 100.0, 20.0, 1.0, Some(50));
        assert!(g.iter().any(|c| c["color"] == "#ff6060"), "a red spike bar");
        assert!(g.iter().any(|c| c["color"] == "#ffffff"), "the cursor");
        // 100 columns: background, 2 bars each, cursor, budget line.
        assert_eq!(g.len(), 1 + 200 + 1 + 1);
        // More ticks than columns: the bars share columns.
        assert_eq!(f.graph(0.0, 0.0, 10.0, 20.0, 1.0, None).len(), 1 + 20 + 1);
        assert_eq!(FrameHistory::default().graph(0.0, 0.0, 10.0, 20.0, 1.0, None).len(), 2);
    }
}
