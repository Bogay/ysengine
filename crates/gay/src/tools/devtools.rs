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
//!       and newest, `[` and `]`: the previous and next spike) and Up/Down
//!       scroll the state view. F2 again resumes from the state on screen
//!       and forgets the states after it.
//!
//! Time travel keeps recordings honest: when `--record` is on, resuming from
//! an earlier state cuts the recording back to that state, and in `replay`
//! the inputs after it are queued again, so the file still replays the run
//! you see. Save slots are not rewound.
//!
//! The overlay itself is crates/gay-ys-host/src/overlay.rs, which the browser draws too.

use gay_ys_host::overlay::{clip, ema, text, Meter, Shown};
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
    shift: bool,
    /// Time spent keeping a state, in ms (a moving average).
    hist_ms: f64,
    last_frame: Option<Instant>,
    /// The meter's clock starts here.
    started: Option<Instant>,
    restores: u64,
    /// A line about online play (rollback's numbers), shown under the stats.
    pub net: Option<String>,
    /// The memory profiler's lines (crates/gay-core/src/memprof.rs `overlay`).
    pub mem: Vec<String>,
    /// The overlay's numbers and state view, with each kept tick's times.
    pub meter: Meter,
}

fn ms(t: Duration) -> f64 {
    t.as_secs_f64() * 1000.0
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
        ema(&mut self.hist_ms, ms(hist));
        self.meter.tick(tick, ms(total), ms(ys));
    }

    pub fn frame(&mut self) {
        let now = Instant::now();
        if let Some(t) = self.last_frame {
            self.meter.frame(ms(now - t));
            if !self.paused {
                self.meter.frames.frame(ms(now - t));
            }
        }
        self.last_frame = Some(now);
        let clock = self.clock();
        self.meter.clock(clock);
    }

    /// Milliseconds since the first frame, for the meter.
    fn clock(&mut self) -> f64 {
        ms(self.started.get_or_insert_with(Instant::now).elapsed())
    }

    /// The GPU's latest frame time (`Gpu::gpu_ms`); `timing` is false when
    /// the GPU has no timestamp queries.
    pub fn gpu_frame(&mut self, timing: bool, ms: Option<f64>) {
        self.meter.gpu(timing, ms);
        if let (true, false, Some(x)) = (timing, self.paused, ms) {
            self.meter.frames.gpu(x);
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
            self.meter.frames.truncate_after(s.tick);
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
        let spikes = self.meter.frames.spikes();
        let tick = if back {
            spikes.iter().rev().map(|s| s.0).find(|&t| t < at)
        } else {
            spikes.iter().map(|s| s.0).find(|&t| t > at)
        }?;
        let i = self.history.partition_point(|s| s.tick < tick).min(self.history.len() - 1);
        self.scrub(i as i64 - self.cursor as i64)
    }

    /// Whether the overlay's state view is out of date. While running it
    /// refreshes 4 times a second at most; while paused it follows every step.
    pub fn wants_state(&mut self, tick: u64) -> bool {
        let now = self.clock();
        self.overlay && self.meter.wants_state((tick, self.restores), now, self.paused)
    }

    /// Show `state`, which is `tick`'s, in the overlay's state view.
    pub fn show_state(&mut self, state: &Value, tick: u64) {
        let now = self.clock();
        self.meter.set_state(state, (tick, self.restores), now);
    }

    /// Draw commands for the overlay and pause bar, in logical pixels.
    /// `scale` is physical pixels per logical pixel, and `ui` the size of
    /// one font pixel in physical pixels.
    pub fn hud<'v, N: gay_render::node::Node<'v>>(
        &mut self,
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
        let bar_h = if self.paused { 3.0 * line_h + 8.0 * px } else { 0.0 };
        if self.overlay {
            out = self.meter.draw(&Shown {
                tick,
                commands: gay_render::node::count_commands(view),
                history: Some((self.history.len(), self.hist_ms)),
                extra: self.mem.iter().chain(&self.net).cloned().collect(),
                paused: self.paused,
                cursor: self.paused.then(|| self.history.get(self.cursor).map(|s| s.tick)).flatten(),
                size: (lw, lh - bar_h),
                px,
            });
        }
        if self.paused {
            let y = lh - bar_h;
            out.push(json!({"rect": [0, y, lw, bar_h], "color": "#000000d0"}));
            let n = self.history.len();
            let back = n.saturating_sub(1).saturating_sub(self.cursor);
            let cols = ((lw / (8.0 * px)) as usize).saturating_sub(1);
            let mut head = format!("PAUSED  tick #{tick}  ({} of {n}, {back} back)", self.cursor + 1);
            let spike = self.history.get(self.cursor).and_then(|s| self.meter.frames.spike_at(s.tick));
            if let Some((s, why)) = spike {
                head += &format!("  SPIKE ({}) tick {:.1} ms", why.name(), s.tick_ms);
                if let Some(f) = s.frame_ms {
                    head += &format!(" frame {f:.1} ms");
                }
            }
            text(&mut out, &clip(&head, cols), 4.0 * px, y + 4.0 * px, px, if spike.is_some() { "#ff9090" } else { "#ffd479" });
            let help = "<-/-> step  shift x10  Home/End  [/] spike  F2 resume  F1 overlay";
            text(&mut out, &clip(help, cols), 4.0 * px, y + 4.0 * px + line_h, px, "#c0c0d0");
            // Timeline: the history as a bar, the cursor as a tick mark.
            let (tx, tw, ty) = (4.0 * px, lw - 8.0 * px, y + 4.0 * px + 2.0 * line_h + 2.0 * px);
            out.push(json!({"rect": [tx, ty, tw, 3.0 * px], "color": "#40465a"}));
            if n > 1 {
                // Spikes as red marks above the bar.
                for (t, _) in self.meter.frames.spikes() {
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
                    self.dev.meter.scroll(if code == KeyCode::PageUp { -rows } else { rows });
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
                    self.dev.meter.scroll(-1);
                    0
                }
                KeyCode::ArrowDown => {
                    self.dev.meter.scroll(1);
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
            if let Some(t) = &mut self.take {
                t.rewind(self.game.tick);
            }
            println!("[devtools] resumed from tick {}", self.game.tick);
        }
        // Keys pressed or released while paused do not leak into the game.
        self.input.reset_after_pause();
        self.clock.behind = 0.0;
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
        assert_eq!(d.meter.frames.samples.back().unwrap().tick, 8);
        // The overlay draws the graph, and the pause bar marks the spikes.
        d.overlay = true;
        d.pause();
        let hud = d.hud(8, Vec::<Value>::new().iter(), (640, 360), 1.0, 1.0);
        assert!(hud.iter().any(|c| c["color"] == "#ff6060"), "a red spike");
        assert!(hud.iter().any(|c| c["text"].as_str().is_some_and(|t| t.contains("SPIKE (tick)"))));
    }
}
