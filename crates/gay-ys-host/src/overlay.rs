//! The F1 overlay: the numbers it shows and its draw commands, shared by the
//! desktop (crates/gay/src/tools/devtools.rs) and the browser (web/perf.js
//! over web/engine/src/profiling.rs).
//!
//! A [`Meter`] is told of each update and frame, keeps their times
//! ([`FrameHistory`]) and moving averages, and draws them ([`Meter::draw`]):
//! the stats panel, the graph of the last ticks and the state, pretty-printed.
//! It reads no clock (`Instant` traps in the browser): the caller passes the
//! time in milliseconds, from any starting point.

use crate::frames::FrameHistory;
use serde_json::{json, Value};

/// The state view is made again at most this often while the game runs, as
/// fetching the state costs a JSON round trip.
const STATE_EVERY_MS: f64 = 250.0;
/// Lines of the state kept for scrolling.
const STATE_LINES: usize = 4000;

/// What the overlay knows of the running game. Times are in milliseconds,
/// as moving averages.
#[derive(Default)]
pub struct Meter {
    /// Each kept tick's times, for the graph, spikes and the report.
    pub frames: FrameHistory,
    frame_ms: f64,
    tick_ms: f64,
    ys_ms: f64,
    /// GPU time per frame: None before the first frame, Some(None) when the
    /// GPU can't time frames.
    gpu_ms: Option<Option<f64>>,
    /// Updates counted since `ups_since`, and the last full second's count.
    ups_count: u32,
    ups_since: Option<f64>,
    ups: u32,
    scroll: usize,
    /// The state, pretty-printed, for the caller's key at the time given.
    lines: Vec<String>,
    lines_key: Option<(u64, u64)>,
    lines_at: Option<f64>,
}

/// What one frame of the overlay shows besides the meter's own numbers.
pub struct Shown {
    pub tick: u64,
    /// Draw commands in the view (`gay_render::node::count_commands`).
    pub commands: usize,
    /// Kept states and the time keeping one takes (None: none are kept).
    pub history: Option<(usize, f64)>,
    /// More lines under the stats: memory, online play.
    pub extra: Vec<String>,
    /// The game stands still, so it makes no updates.
    pub paused: bool,
    /// The tick to mark on the graph.
    pub cursor: Option<u64>,
    /// The canvas in logical pixels, less the height kept free at its bottom.
    pub size: (f32, f32),
    /// One font pixel, in logical pixels.
    pub px: f32,
}

/// Move the average `avg` towards `x`.
pub fn ema(avg: &mut f64, x: f64) {
    *avg = if *avg == 0.0 { x } else { *avg * 0.9 + x * 0.1 };
}

/// A line of the overlay's text at (x, y).
pub fn text(out: &mut Vec<Value>, s: &str, x: f32, y: f32, px: f32, color: &str) {
    out.push(json!({"text": s, "x": x, "y": y, "size": px, "color": color}));
}

impl Meter {
    /// An update that left the game at `tick` took `total` ms, `ys` of it in YS.
    pub fn tick(&mut self, tick: u64, total: f64, ys: f64) {
        ema(&mut self.tick_ms, total);
        ema(&mut self.ys_ms, ys);
        self.ups_count += 1;
        self.frames.tick(tick, total, ys);
    }

    /// A frame came `ms` after the one before.
    pub fn frame(&mut self, ms: f64) {
        ema(&mut self.frame_ms, ms);
    }

    /// The time is `now`: once a second, the updates since are the new count.
    pub fn clock(&mut self, now: f64) {
        let since = *self.ups_since.get_or_insert(now);
        if now - since >= 1000.0 {
            self.ups = std::mem::take(&mut self.ups_count);
            self.ups_since = Some(now);
        }
    }

    /// The GPU's latest frame time; `timing` is false when the GPU has no
    /// timestamp queries.
    pub fn gpu(&mut self, timing: bool, ms: Option<f64>) {
        if !timing {
            self.gpu_ms = Some(None);
        } else if let Some(x) = ms {
            let mut avg = self.gpu_ms.flatten().unwrap_or(0.0);
            ema(&mut avg, x);
            self.gpu_ms = Some(Some(avg));
        }
    }

    /// The GPU time per frame: None before the first frame, Some(None) when
    /// the GPU can't time frames.
    pub fn gpu_ms(&self) -> Option<Option<f64>> {
        self.gpu_ms
    }

    /// Whether the state on show is not `key`'s, and it is time to fetch it:
    /// at most 4 times a second, or at once with `follow`.
    pub fn wants_state(&self, key: (u64, u64), now: f64, follow: bool) -> bool {
        self.lines_key != Some(key) && (follow || self.lines_at.is_none_or(|t| now - t >= STATE_EVERY_MS))
    }

    /// Show `state`, which is `key`'s (a tick, and what else tells it apart).
    pub fn set_state(&mut self, state: &Value, key: (u64, u64), now: f64) {
        self.lines = pretty(state, STATE_LINES);
        self.lines_key = Some(key);
        self.lines_at = Some(now);
    }

    /// Scroll the state view by `lines` (up when negative).
    pub fn scroll(&mut self, lines: i64) {
        self.scroll = self.scroll.saturating_add_signed(lines as isize);
    }

    /// Draw commands for the overlay, in logical pixels.
    pub fn draw(&mut self, s: &Shown) -> Vec<Value> {
        let mut out = Vec::new();
        let px = s.px;
        let (lw, lh) = s.size;
        let line_h = 10.0 * px;
        let fps = if self.frame_ms > 0.0 { 1000.0 / self.frame_ms } else { 0.0 };
        let mut draw = format!("draw {} cmds", s.commands);
        if let Some((kept, ms)) = s.history {
            draw += &format!("   history {kept} ({ms:.2} ms)");
        }
        let mut stats = vec![
            format!("FPS {fps:5.1}   frame {:6.2} ms", self.frame_ms),
            format!("tick {:6.2} ms  ys {:6.2} ms", self.tick_ms, self.ys_ms),
            match self.gpu_ms {
                Some(Some(t)) => format!("gpu  {t:6.2} ms"),
                Some(None) => "gpu  not timed (no timestamps)".into(),
                None => "gpu  ...".into(),
            },
            format!("updates/s {:3}   tick #{}", if s.paused { 0 } else { self.ups }, s.tick),
            draw,
        ];
        stats.extend(s.extra.iter().cloned());
        // The line under the graph.
        let spikes = self.frames.spikes().len();
        let max = self.frames.samples.iter().map(|s| s.tick_ms).fold(0.0, f64::max);
        let about = format!("tick max {max:.1} ms  spikes {spikes}  budget {:.1} ms", self.frames.budget_ms());
        let widest = stats.iter().chain([&about]).map(|l| l.chars().count()).max().unwrap_or(0);
        let w = widest as f32 * 8.0 * px;
        out.push(json!({"rect": [0, 0, w + 8.0 * px, stats.len() as f32 * line_h + 8.0 * px], "color": "#000000c0"}));
        for (i, l) in stats.iter().enumerate() {
            text(&mut out, l, 4.0 * px, 4.0 * px + i as f32 * line_h, px, "#9effa0");
        }
        // The frame-time graph under the numbers, and a line about it.
        let gy = stats.len() as f32 * line_h + 8.0 * px;
        let gh = (40.0 * px).min((lh - gy - line_h - 8.0 * px).max(0.0));
        if gh >= 8.0 * px {
            out.extend(self.frames.graph(0.0, gy, w + 8.0 * px, gh, px, s.cursor));
            out.push(json!({"rect": [0, gy + gh, w + 8.0 * px, line_h + 2.0 * px], "color": "#000000c0"}));
            text(&mut out, &about, 4.0 * px, gy + gh + px, px, if spikes > 0 { "#ff9090" } else { "#9effa0" });
        }

        // State view on the right half: as wide as the longest line, up to
        // 60 columns or half the canvas.
        let widest = self.lines.iter().map(|l| l.chars().count()).max().unwrap_or(0).max(28);
        let x0 = (lw * 0.5).max(lw - (widest.min(60) + 1) as f32 * 8.0 * px);
        let cols = (((lw - x0) / (8.0 * px)) as usize).saturating_sub(1).max(4);
        let rows = ((lh / line_h) as usize).saturating_sub(2).max(1);
        self.scroll = self.scroll.min(self.lines.len().saturating_sub(rows));
        let shown = self.lines.len().min(rows) + 1;
        out.push(json!({"rect": [x0, 0, lw - x0, shown as f32 * line_h + 8.0 * px], "color": "#000000b0"}));
        let more = if self.lines.len() > rows {
            format!(" {}-{}/{} PgUp/PgDn", self.scroll + 1, (self.scroll + rows).min(self.lines.len()), self.lines.len())
        } else {
            String::new()
        };
        text(&mut out, &clip(&format!("state{more}"), cols), x0 + 4.0 * px, 4.0 * px, px, "#ffd479");
        for (i, l) in self.lines.iter().skip(self.scroll).take(rows).enumerate() {
            text(&mut out, &clip(l, cols), x0 + 4.0 * px, 4.0 * px + (i + 1) as f32 * line_h, px, "#e8e8f0");
        }
        out
    }
}

/// `s` cut to `cols` columns, ending in `..` when it is longer.
pub fn clip(s: &str, cols: usize) -> String {
    if s.chars().count() <= cols {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(cols.saturating_sub(2)).collect();
        t.push_str("..");
        t
    }
}

/// A value printed as YAML-ish lines: short maps and lists stay on one line.
pub fn pretty(v: &Value, max_lines: usize) -> Vec<String> {
    let mut out = Vec::new();
    match v {
        Value::Object(_) | Value::Array(_) => pretty_into(v, 0, &mut out, max_lines),
        _ => out.push(inline(v)),
    }
    if out.len() >= max_lines {
        out.truncate(max_lines);
        out.push("...".into());
    }
    out
}

const INLINE_MAX: usize = 48;

fn inline(v: &Value) -> String {
    let mut s = String::new();
    inline_into(v, usize::MAX, &mut s);
    s
}

/// Write `v` on one line at the end of `out`; false, leaving off there, once
/// `out` is longer than `max` bytes, so a large map costs no more than its
/// first few values.
fn inline_into(v: &Value, max: usize, out: &mut String) -> bool {
    match v {
        Value::String(s) => out.push_str(&serde_json::to_string(s).unwrap_or_default()),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(' ');
                }
                if !inline_into(x, max, out) {
                    return false;
                }
            }
            out.push(']');
        }
        Value::Object(m) => {
            out.push('{');
            for (i, (k, x)) in m.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(k);
                out.push_str(": ");
                if !inline_into(x, max, out) {
                    return false;
                }
            }
            out.push('}');
        }
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() => {
                let s = format!("{f:.3}");
                out.push_str(s.trim_end_matches('0').trim_end_matches('.'));
            }
            _ => out.push_str(&n.to_string()),
        },
        other => out.push_str(&other.to_string()),
    }
    out.len() <= max
}

/// Inline form when it is short, None when the value needs its own lines.
fn short(v: &Value) -> Option<String> {
    let max = match v {
        Value::Object(m) if m.len() > 4 => return None,
        Value::Object(m) if !m.is_empty() => INLINE_MAX,
        Value::Array(a) if !a.is_empty() => INLINE_MAX,
        _ => usize::MAX,
    };
    let mut s = String::new();
    inline_into(v, max, &mut s).then_some(s)
}

fn pretty_into(v: &Value, indent: usize, out: &mut Vec<String>, max: usize) {
    let pad = " ".repeat(indent);
    match v {
        Value::Object(m) => {
            for (k, x) in m {
                if out.len() >= max {
                    return;
                }
                match short(x) {
                    Some(s) => out.push(format!("{pad}{k}: {s}")),
                    None => {
                        let n = match x {
                            Value::Array(a) => format!("  # {}", a.len()),
                            _ => String::new(),
                        };
                        out.push(format!("{pad}{k}:{n}"));
                        pretty_into(x, indent + 2, out, max);
                    }
                }
            }
        }
        Value::Array(a) => {
            for x in a {
                if out.len() >= max {
                    return;
                }
                match short(x) {
                    Some(s) => out.push(format!("{pad}- {s}")),
                    None => {
                        out.push(format!("{pad}-"));
                        pretty_into(x, indent + 2, out, max);
                    }
                }
            }
        }
        other => out.push(format!("{pad}{}", inline(other))),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    fn texts(cmds: &[Value]) -> Vec<&str> {
        cmds.iter().filter_map(|c| c["text"].as_str()).collect()
    }

    fn shown(tick: u64) -> Shown {
        Shown { tick, commands: 7, history: None, extra: vec!["mem state 1 KB".into()], paused: false, cursor: None, size: (640.0, 360.0), px: 1.0 }
    }

    #[test]
    fn draws_the_numbers() {
        let mut m = Meter::default();
        for t in 1..=60 {
            m.clock(t as f64 * 20.0);
            m.tick(t, 2.0, 1.0);
            m.frame(20.0);
        }
        m.gpu(false, None);
        let out = m.draw(&shown(60));
        let lines = texts(&out);
        assert_eq!(
            lines[..6],
            [
                "FPS  50.0   frame  20.00 ms",
                "tick   2.00 ms  ys   1.00 ms",
                "gpu  not timed (no timestamps)",
                "updates/s  50   tick #60",
                "draw 7 cmds",
                "mem state 1 KB",
            ]
        );
        assert!(lines[6].starts_with("tick max 2.0 ms  spikes 0"), "{}", lines[6]);
        m.gpu(true, Some(3.0));
        let out = m.draw(&Shown { history: Some((600, 0.25)), paused: true, ..shown(60) });
        assert_eq!(texts(&out)[2..5], ["gpu    3.00 ms", "updates/s   0   tick #60", "draw 7 cmds   history 600 (0.25 ms)"]);
    }

    #[test]
    fn state_is_fetched_4_times_a_second_and_scrolls() {
        let mut m = Meter::default();
        assert!(m.wants_state((1, 0), 0.0, false));
        let state: Value = (0..100).map(|i| (format!("k{i:03}"), json!(i))).collect::<serde_json::Map<_, _>>().into();
        m.set_state(&state, (1, 0), 0.0);
        assert!(!m.wants_state((1, 0), 9999.0, true), "the same state");
        assert!(!m.wants_state((2, 0), 100.0, false), "too soon");
        assert!(m.wants_state((2, 0), 250.0, false));
        assert!(m.wants_state((2, 0), 100.0, true));
        // 360 pixels: 34 rows of the 100.
        assert!(texts(&m.draw(&shown(1))).contains(&"state 1-34/100 PgUp/PgDn"));
        m.scroll(10);
        assert!(texts(&m.draw(&shown(1))).contains(&"k010: 10"));
        m.scroll(1000);
        assert!(texts(&m.draw(&shown(1))).contains(&"state 67-100/100 PgUp/PgDn"));
        m.scroll(-1000);
        assert!(texts(&m.draw(&shown(1))).contains(&"state 1-34/100 PgUp/PgDn"));
    }

    #[test]
    fn pretty_state() {
        // Keys in sorted order, so the lines are the same with serde_json's preserve_order
        // (a workspace-wide `cargo test` turns it on through gay-server).
        let v = json!({"items": [{"id": 1, "kind": "sword", "tags": ["sharp", "shiny", "old", "cursed", "heavy"]}], "n": 0.1 + 0.2, "name": "hero", "pos": [1.5, 2]});
        let lines = pretty(&v, 100);
        assert_eq!(
            lines,
            vec![
                "items:  # 1",
                "  -",
                "    id: 1",
                "    kind: \"sword\"",
                "    tags: [\"sharp\" \"shiny\" \"old\" \"cursed\" \"heavy\"]",
                "n: 0.3",
                "name: \"hero\"",
                "pos: [1.5 2]",
            ]
        );
        assert_eq!(pretty(&json!(3), 10), vec!["3"]);
        let long = json!((0..100).collect::<Vec<_>>().iter().map(|i| json!({"i": i, "s": "x".repeat(50)})).collect::<Vec<_>>());
        assert_eq!(pretty(&long, 20).len(), 21);
        // 48 bytes fit on a line, 49 don't, and neither do 5 keys.
        let fits = |n: usize| pretty(&json!([["x".repeat(n - 4)]]), 9);
        assert_eq!((fits(48).len(), fits(49).len()), (1, 2));
        assert_eq!(pretty(&json!([{"a": 1, "b": 2, "c": 3, "d": 4}]), 9), vec!["- {a: 1, b: 2, c: 3, d: 4}"]);
        assert_eq!(pretty(&json!([{"a": 1, "b": 2, "c": 3, "d": 4, "e": 5}]), 9).len(), 6);
    }
}
