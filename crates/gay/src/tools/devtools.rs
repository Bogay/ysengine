//! Desktop dev tools for `gay run` / `replay`.
//!
//!   F1  toggles an overlay: FPS, tick time, YS call time, GPU time per
//!       frame (where the GPU has timestamp queries), draw-command
//!       count, memory (state, heap and history bytes, crates/gay-core/src/memprof.rs), a
//!       graph of the last HISTORY ticks' times (crates/gay-ys-host/src/frames.rs: budget line,
//!       spikes in red), and the current state pretty-printed (PgUp/PgDn
//!       scroll it).
//!   F2  pauses. The engine keeps the last HISTORY states; while paused,
//!       Left/Right step through them (Shift: 10 at a time, Home/End: oldest
//!       and newest, [ and ]: the previous and next spike) and Up/Down
//!       scroll the state view. F2 again resumes from the state on screen
//!       and forgets the states after it.
//!
//! Time travel keeps recordings honest: when `--record` is on, resuming from
//! an earlier state cuts the recording back to that state, and in `replay`
//! the inputs after it are queued again, so the file still replays the run
//! you see. Save slots are not rewound.

use gay_ys_host::frames::FrameHistory;
use crate::App;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{Seek, SeekFrom};
use std::time::{Duration, Instant};
use winit::event::ElementState;
use winit::keyboard::KeyCode;

/// States kept for time travel (10 seconds at 60 ticks per second).
pub const HISTORY: usize = 600;
// The frame history keeps a sample for each state F2 can show.
const _: () = assert!(HISTORY == gay_ys_host::frames::KEEP);
/// Maximum retained bytes for kept states on ysc (64 MiB).
pub const HISTORY_BYTES: usize = 64 << 20;

/// The state after one update, and what produced it.
pub struct Snapshot {
    /// Id of the state kept inside YS (see `Game::keep`); the state itself
    /// never crosses the boundary unless the overlay shows it.
    pub kept: u64,
    pub tick: u64,
    /// The input that led to this state (None for the state from init).
    pub input: Option<Value>,
    /// Length of the recording file once this state's input was written.
    pub rec_len: Option<u64>,
}

#[derive(Default)]
pub struct Devtools {
    pub overlay: bool,
    pub paused: bool,
    pub history: VecDeque<Snapshot>,
    /// Index into `history` of the state on screen while paused.
    pub cursor: usize,
    scroll: usize,
    shift: bool,
    // Stats, as moving averages in seconds.
    frame_time: f64,
    tick_time: f64,
    ys_time: f64,
    hist_time: f64,
    /// GPU ms per frame (timestamp queries): None before the first frame,
    /// Some(None) when the GPU can't time frames.
    gpu_time: Option<Option<f64>>,
    last_frame: Option<Instant>,
    /// Updates counted since `ups_since`, and the last full second's count.
    ups_count: u32,
    ups_since: Option<Instant>,
    ups: u32,
    /// Pretty-printed state, cached by (tick, restores so far).
    lines: Vec<String>,
    lines_key: Option<(u64, u64)>,
    lines_at: Option<Instant>,
    restores: u64,
    /// A line about online play (rollback's numbers), shown under the stats.
    pub net: Option<String>,
    /// The memory profiler's lines (crates/gay-core/src/memprof.rs `overlay`).
    pub mem: Vec<String>,
    /// Each kept tick's times, for the graph, spike jumps and the report.
    pub frames: FrameHistory,
}

fn ema(avg: &mut f64, x: f64) {
    *avg = if *avg == 0.0 { x } else { *avg * 0.9 + x * 0.1 };
}

/// What resuming from an earlier state threw away.
pub struct Resumed {
    /// The snapshots after the one resumed from, oldest first.
    pub dropped: Vec<Snapshot>,
    /// Recording length at the resumed state.
    pub rec_len: Option<u64>,
}

impl Devtools {
    /// Remember the state after an update (or after init, with no input).
    pub fn push(&mut self, snap: Snapshot) {
        if self.history.len() >= HISTORY {
            self.history.pop_front();
        }
        self.history.push_back(snap);
    }

    /// An update that left the game at `tick` took `total`, `ys` of it in YS
    /// and `hist` keeping its state for time travel.
    pub fn timed_tick(&mut self, total: Duration, ys: Duration, hist: Duration, tick: u64) {
        ema(&mut self.hist_time, hist.as_secs_f64());
        ema(&mut self.tick_time, total.as_secs_f64());
        ema(&mut self.ys_time, ys.as_secs_f64());
        self.ups_count += 1;
        self.frames.tick(tick, total.as_secs_f64() * 1000.0, ys.as_secs_f64() * 1000.0);
    }

    pub fn frame(&mut self) {
        let now = Instant::now();
        if let Some(t) = self.last_frame {
            ema(&mut self.frame_time, (now - t).as_secs_f64());
            if !self.paused {
                self.frames.frame((now - t).as_secs_f64() * 1000.0);
            }
        }
        self.last_frame = Some(now);
        let since = *self.ups_since.get_or_insert(now);
        if now - since >= Duration::from_secs(1) {
            self.ups = std::mem::take(&mut self.ups_count);
            self.ups_since = Some(now);
        }
    }

    /// The GPU's latest frame time (`Gpu::gpu_ms`); `timing` is false when
    /// the GPU has no timestamp queries.
    pub fn gpu_frame(&mut self, timing: bool, ms: Option<f64>) {
        if !timing {
            self.gpu_time = Some(None);
        } else if let Some(x) = ms {
            if !self.paused {
                self.frames.gpu(x);
            }
            let mut avg = self.gpu_time.flatten().unwrap_or(0.0);
            ema(&mut avg, x / 1000.0);
            self.gpu_time = Some(Some(avg));
        }
    }

    pub fn pause(&mut self) {
        self.paused = true;
        self.cursor = self.history.len().saturating_sub(1);
    }

    /// Unpause. Snapshots after the cursor are dropped and returned.
    pub fn resume(&mut self) -> Resumed {
        self.paused = false;
        let keep = (self.cursor + 1).min(self.history.len());
        let dropped: Vec<Snapshot> = self.history.drain(keep..).collect();
        let rec_len = self.history.back().and_then(|s| s.rec_len);
        if let Some(s) = self.history.back() {
            self.frames.truncate_after(s.tick);
        }
        Resumed { dropped, rec_len }
    }

    /// Move the cursor by `delta` snapshots; returns the snapshot to show
    /// when it moved.
    pub fn scrub(&mut self, delta: i64) -> Option<&Snapshot> {
        if self.history.is_empty() {
            return None;
        }
        let to = (self.cursor as i64 + delta).clamp(0, self.history.len() as i64 - 1) as usize;
        if to == self.cursor {
            return None;
        }
        self.cursor = to;
        self.restores += 1;
        self.history.get(to)
    }

    /// While paused: move the cursor to the previous (`back`) or next
    /// spike's state; returns the snapshot to show when it moved.
    pub fn jump_spike(&mut self, back: bool) -> Option<&Snapshot> {
        let at = self.history.get(self.cursor)?.tick;
        let spikes = self.frames.spikes();
        let tick = if back {
            spikes.iter().rev().map(|s| s.0).find(|&t| t < at)
        } else {
            spikes.iter().map(|s| s.0).find(|&t| t > at)
        }?;
        let i = self.history.partition_point(|s| s.tick < tick).min(self.history.len() - 1);
        self.scrub(i as i64 - self.cursor as i64)
    }

    /// Whether the overlay's state view is out of date. Fetching the state
    /// costs a JSON round trip, so while running it refreshes 4 times a
    /// second at most; while paused it follows every step.
    pub fn wants_state(&self, tick: u64) -> bool {
        self.overlay
            && self.lines_key != Some((tick, self.restores))
            && (self.paused || self.lines_at.is_none_or(|t| t.elapsed() >= Duration::from_millis(250)))
    }

    /// Draw commands for the overlay and pause bar, in logical pixels.
    /// `scale` is physical pixels per logical pixel, and `ui` the size of
    /// one font pixel in physical pixels.
    pub fn hud<'v, N: gay_render::node::Node<'v>>(
        &mut self,
        state: Option<&Value>,
        tick: u64,
        view: impl IntoIterator<Item = N>,
        logical: (u32, u32), scale: f32, ui: f32) -> Vec<Value> {
        let mut out = Vec::new();
        if !self.overlay && !self.paused {
            return out;
        }
        let px = ui / scale.max(0.01); // one font pixel, in logical pixels
        let (lw, lh) = (logical.0 as f32, logical.1 as f32);
        let line_h = 10.0 * px;
        let text = |out: &mut Vec<Value>, s: &str, x: f32, y: f32, color: &str| {
            out.push(json!({"text": s, "x": x, "y": y, "size": px, "color": color}));
        };
        let bar_h = if self.paused { 3.0 * line_h + 8.0 * px } else { 0.0 };
        if self.overlay {
            let fps = if self.frame_time > 0.0 { 1.0 / self.frame_time } else { 0.0 };
            let mut stats = vec![
                format!("FPS {fps:5.1}   frame {:6.2} ms", self.frame_time * 1000.0),
                format!("tick {:6.2} ms  ys {:6.2} ms", self.tick_time * 1000.0, self.ys_time * 1000.0),
                match self.gpu_time {
                    Some(Some(t)) => format!("gpu  {:6.2} ms", t * 1000.0),
                    Some(None) => "gpu  not timed (no timestamps)".into(),
                    None => "gpu  ...".into(),
                },
                format!("updates/s {:3}   tick #{tick}", if self.paused { 0 } else { self.ups }),
                format!("draw {} cmds   history {} ({:.2} ms)", count_commands(view), self.history.len(), self.hist_time * 1000.0),
            ];
            stats.extend(self.mem.iter().cloned());
            stats.extend(self.net.clone());
            let widest = stats.iter().map(|l| l.chars().count()).max().unwrap_or(0).max(34);
            let w = widest as f32 * 8.0 * px;
            out.push(json!({"rect": [0, 0, w + 8.0 * px, stats.len() as f32 * line_h + 8.0 * px], "color": "#000000c0"}));
            for (i, l) in stats.iter().enumerate() {
                text(&mut out, l, 4.0 * px, 4.0 * px + i as f32 * line_h, "#9effa0");
            }
            // The frame-time graph under the numbers, and a line about it.
            let gy = stats.len() as f32 * line_h + 8.0 * px;
            let gh = (40.0 * px).min((lh - bar_h - gy - line_h - 8.0 * px).max(0.0));
            if gh >= 8.0 * px {
                let cursor = self.paused.then(|| self.history.get(self.cursor).map(|s| s.tick)).flatten();
                out.extend(self.frames.graph(0.0, gy, w + 8.0 * px, gh, px, cursor));
                let spikes = self.frames.spikes().len();
                let max = self.frames.samples.iter().map(|s| s.tick_ms).fold(0.0, f64::max);
                let about = format!("tick max {max:.1} ms  spikes {spikes}  budget {:.1} ms", self.frames.budget_ms());
                out.push(json!({"rect": [0, gy + gh, w + 8.0 * px, line_h + 2.0 * px], "color": "#000000c0"}));
                text(&mut out, &about, 4.0 * px, gy + gh + px, if spikes > 0 { "#ff9090" } else { "#9effa0" });
            }

            // State view on the right half.
            if let Some(state) = state {
                self.lines = pretty(state, 4000);
                self.lines_key = Some((tick, self.restores));
                self.lines_at = Some(Instant::now());
            }
            // As wide as the longest line, up to 60 columns or half the canvas.
            let widest = self.lines.iter().map(|l| l.chars().count()).max().unwrap_or(0).max(28);
            let x0 = (lw * 0.5).max(lw - (widest.min(60) + 1) as f32 * 8.0 * px);
            let cols = (((lw - x0) / (8.0 * px)) as usize).saturating_sub(1).max(4);
            let rows = (((lh - bar_h) / line_h) as usize).saturating_sub(2).max(1);
            self.scroll = self.scroll.min(self.lines.len().saturating_sub(rows));
            let shown = self.lines.len().min(rows) + 1;
            out.push(json!({"rect": [x0, 0, lw - x0, shown as f32 * line_h + 8.0 * px], "color": "#000000b0"}));
            let more = if self.lines.len() > rows {
                format!(" {}-{}/{} PgUp/PgDn", self.scroll + 1, (self.scroll + rows).min(self.lines.len()), self.lines.len())
            } else {
                String::new()
            };
            text(&mut out, &clip(&format!("state{more}"), cols), x0 + 4.0 * px, 4.0 * px, "#ffd479");
            for (i, l) in self.lines.iter().skip(self.scroll).take(rows).enumerate() {
                text(&mut out, &clip(l, cols), x0 + 4.0 * px, 4.0 * px + (i + 1) as f32 * line_h, "#e8e8f0");
            }
        }
        if self.paused {
            let y = lh - bar_h;
            out.push(json!({"rect": [0, y, lw, bar_h], "color": "#000000d0"}));
            let n = self.history.len();
            let back = n.saturating_sub(1).saturating_sub(self.cursor);
            let cols = ((lw / (8.0 * px)) as usize).saturating_sub(1);
            let mut head = format!("PAUSED  tick #{tick}  ({} of {n}, {back} back)", self.cursor + 1);
            let spike = self.history.get(self.cursor).and_then(|s| self.frames.spike_at(s.tick));
            if let Some((s, why)) = spike {
                head += &format!("  SPIKE ({}) tick {:.1} ms", why.name(), s.tick_ms);
                if let Some(f) = s.frame_ms {
                    head += &format!(" frame {f:.1} ms");
                }
            }
            text(&mut out, &clip(&head, cols), 4.0 * px, y + 4.0 * px, if spike.is_some() { "#ff9090" } else { "#ffd479" });
            let help = "<-/-> step  shift x10  Home/End  [/] spike  F2 resume  F1 overlay";
            text(&mut out, &clip(help, cols), 4.0 * px, y + 4.0 * px + line_h, "#c0c0d0");
            // Timeline: the history as a bar, the cursor as a tick mark.
            let (tx, tw, ty) = (4.0 * px, lw - 8.0 * px, y + 4.0 * px + 2.0 * line_h + 2.0 * px);
            out.push(json!({"rect": [tx, ty, tw, 3.0 * px], "color": "#40465a"}));
            if n > 1 {
                // Spikes as red marks above the bar.
                for (t, _) in self.frames.spikes() {
                    let i = self.history.partition_point(|s| s.tick < t);
                    if self.history.get(i).is_some_and(|s| s.tick == t) {
                        let f = i as f32 / (n - 1) as f32;
                        out.push(json!({"rect": [tx + tw * f - px * 0.5, ty - 3.0 * px, px, 3.0 * px], "color": "#ff6060"}));
                    }
                }
                let f = self.cursor as f32 / (n - 1) as f32;
                out.push(json!({"rect": [tx, ty, tw * f, 3.0 * px], "color": "#7aa2ff"}));
                out.push(json!({"rect": [tx + tw * f - px, ty - 2.0 * px, 2.0 * px, 7.0 * px], "color": "#ffffff"}));
            }
        }
        out
    }
}

/// Draw commands in a view, counting the ones inside groups.
pub fn count_commands<'v, N: gay_render::node::Node<'v>>(view: impl IntoIterator<Item = N>) -> usize {
    view.into_iter()
        .map(|c| match c.get("group").and_then(N::items) {
            Some(g) => 1 + count_commands(g),
            None => 1,
        })
        .sum()
}

fn clip(s: &str, cols: usize) -> String {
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
    match v {
        Value::String(s) => serde_json::to_string(s).unwrap_or_default(),
        Value::Array(a) => format!("[{}]", a.iter().map(inline).collect::<Vec<_>>().join(" ")),
        Value::Object(m) => format!("{{{}}}", m.iter().map(|(k, v)| format!("{k}: {}", inline(v))).collect::<Vec<_>>().join(", ")),
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() => {
                let s = format!("{f:.3}");
                s.trim_end_matches('0').trim_end_matches('.').to_string()
            }
            _ => n.to_string(),
        },
        other => other.to_string(),
    }
}

/// Inline form when it is short, None when the value needs its own lines.
fn short(v: &Value) -> Option<String> {
    match v {
        Value::Object(m) if !m.is_empty() => Some(inline(v)).filter(|s| s.len() <= INLINE_MAX && m.len() <= 4),
        Value::Array(a) if !a.is_empty() => Some(inline(v)).filter(|s| s.len() <= INLINE_MAX),
        _ => Some(inline(v)),
    }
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

impl App {
    /// Snapshot the state after init or an update.
    pub(crate) fn dev_snapshot(&mut self, input: Option<Value>) {
        let kept = match input {
            // update() kept the new state as part of its call.
            Some(_) => self.game.last_kept,
            None => self.game.keep(),
        };
        self.dev_snapshot_kept(kept, input);
    }

    /// Snapshot an update that already kept its state, without the input as
    /// JSON (the fast tick: only a replay needs the input again, and a
    /// replay never takes the fast tick).
    pub(crate) fn dev_snapshot_updated(&mut self) {
        let kept = self.game.last_kept;
        self.dev_snapshot_kept(kept, None);
    }

    fn dev_snapshot_kept(&mut self, kept: Option<u64>, input: Option<Value>) {
        let rec_len = self.record.as_mut().and_then(|f| f.stream_position().ok());
        let Some(kept) = kept else { return };
        self.dev.push(Snapshot { kept, tick: self.game.tick, input, rec_len });
        if let Some(oldest) = self.game.oldest_kept() {
            while self.dev.history.front().is_some_and(|s| s.kept < oldest) {
                self.dev.history.pop_front();
            }
        }
    }

    /// Handle a key for the dev tools. Returns true when the game must not
    /// see it.
    pub(crate) fn dev_key(&mut self, code: KeyCode, state: ElementState, repeat: bool) -> bool {
        if matches!(code, KeyCode::ShiftLeft | KeyCode::ShiftRight) {
            self.dev.shift = state == ElementState::Pressed;
        }
        let down = state == ElementState::Pressed;
        match code {
            KeyCode::F1 => {
                if down && !repeat {
                    self.dev.overlay = !self.dev.overlay;
                    // The overlay's memory line samples while it shows.
                    let on = self.dev.overlay || self.game.profiling();
                    gay_core::memprof::set(&mut self.game.mem, on);
                }
                return true;
            }
            KeyCode::F2 => {
                if down && !repeat {
                    if self.dev.paused {
                        self.dev_resume();
                    } else {
                        self.dev.pause();
                    }
                }
                return true;
            }
            _ => {}
        }
        let rows = 10;
        match code {
            KeyCode::PageUp | KeyCode::PageDown if self.dev.overlay => {
                if down {
                    self.dev.scroll = if code == KeyCode::PageUp {
                        self.dev.scroll.saturating_sub(rows)
                    } else {
                        self.dev.scroll + rows
                    };
                }
                return true;
            }
            _ => {}
        }
        if !self.dev.paused {
            return false;
        }
        if down {
            let step = if self.dev.shift { 10 } else { 1 };
            let delta = match code {
                KeyCode::ArrowLeft => -step,
                KeyCode::ArrowRight => step,
                KeyCode::BracketLeft | KeyCode::BracketRight => {
                    if let Some(s) = self.dev.jump_spike(code == KeyCode::BracketLeft) {
                        let (kept, tick) = (s.kept, s.tick);
                        self.game.restore(kept, tick);
                    }
                    0
                }
                KeyCode::Home => -(HISTORY as i64),
                KeyCode::End => HISTORY as i64,
                KeyCode::ArrowUp => {
                    self.dev.scroll = self.dev.scroll.saturating_sub(1);
                    0
                }
                KeyCode::ArrowDown => {
                    self.dev.scroll += 1;
                    0
                }
                _ => 0,
            };
            if let Some(s) = self.dev.scrub(delta) {
                let (kept, tick) = (s.kept, s.tick);
                self.game.restore(kept, tick);
            }
        }
        true // the game sees no keys while paused
    }

    fn dev_resume(&mut self) {
        let r = self.dev.resume();
        if let Some(s) = self.dev.history.back() {
            self.game.forget_after(s.kept);
        }
        if !r.dropped.is_empty() {
            if let Some(q) = &mut self.replay {
                // Feed the skipped inputs again, so the replay goes on as recorded.
                for s in r.dropped.into_iter().rev() {
                    if let Some(i) = s.input {
                        q.push_front(i);
                    }
                }
            } else if let (Some(f), Some(len)) = (&mut self.record, r.rec_len) {
                // The recording continues from the state we resumed from.
                let _ = f.set_len(len).and_then(|_| f.seek(SeekFrom::Start(len)));
            }
            println!("[devtools] resumed from tick {}", self.game.tick);
        }
        // Keys pressed or released while paused do not leak into the game.
        self.input.reset_after_pause();
        self.acc = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(tick: u64) -> Snapshot {
        Snapshot { kept: tick, tick, input: Some(json!({"tick": tick})), rec_len: Some(tick * 10) }
    }

    #[test]
    fn history_is_a_ring() {
        let mut d = Devtools::default();
        for t in 0..(HISTORY as u64 + 5) {
            d.push(snap(t));
        }
        assert_eq!(d.history.len(), HISTORY);
        assert_eq!(d.history.front().unwrap().tick, 5);
    }

    #[test]
    fn scrub_and_resume() {
        let mut d = Devtools::default();
        for t in 0..10 {
            d.push(snap(t));
        }
        d.pause();
        assert_eq!(d.cursor, 9);
        assert!(d.scrub(1).is_none(), "already at the newest state");
        assert_eq!(d.scrub(-3).unwrap().tick, 6);
        assert_eq!(d.scrub(-100).unwrap().tick, 0);
        assert_eq!(d.scrub(4).unwrap().tick, 4);
        let r = d.resume();
        assert!(!d.paused);
        assert_eq!(r.dropped.iter().map(|s| s.tick).collect::<Vec<_>>(), vec![5, 6, 7, 8, 9]);
        assert_eq!(r.rec_len, Some(40));
        assert_eq!(d.history.back().unwrap().tick, 4);
        // Resuming at the newest state drops nothing.
        d.pause();
        assert!(d.resume().dropped.is_empty());
    }

    #[test]
    fn jumps_between_spikes() {
        let mut d = Devtools::default();
        for t in 0..30 {
            d.push(snap(t));
            if t > 0 {
                let ms = if t == 8 || t == 20 { 40.0 } else { 1.0 };
                d.timed_tick(Duration::from_secs_f64(ms / 1000.0), Duration::ZERO, Duration::ZERO, t);
            }
        }
        d.pause();
        assert_eq!(d.jump_spike(true).unwrap().tick, 20);
        assert_eq!(d.jump_spike(true).unwrap().tick, 8);
        assert!(d.jump_spike(true).is_none(), "no spike before 8");
        assert_eq!(d.jump_spike(false).unwrap().tick, 20);
        assert!(d.jump_spike(false).is_none());
        // Resuming from tick 8 forgets the times after it too.
        d.jump_spike(true);
        d.resume();
        assert_eq!(d.frames.samples.back().unwrap().tick, 8);
        // The overlay draws the graph, and the pause bar marks the spikes.
        d.overlay = true;
        d.pause();
        let hud = d.hud(None, 8, Vec::<Value>::new().iter(), (640, 360), 1.0, 1.0);
        assert!(hud.iter().any(|c| c["color"] == "#ff6060"), "a red spike");
        assert!(hud.iter().any(|c| c["text"].as_str().is_some_and(|t| t.contains("SPIKE (tick)"))));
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
    }

    #[test]
    fn counts_grouped_commands() {
        let v = vec![json!({"rect": [0, 0, 1, 1]}), json!({"group": [{"text": "a"}, {"group": [{"rect": [0, 0, 1, 1]}]}]})];
        assert_eq!(count_commands(&v), 5);
    }
}
