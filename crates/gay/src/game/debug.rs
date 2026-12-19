//! Profiling, tracing and the debugger.

#[allow(unused_imports)]
use super::*;

impl Game {
    /// Is ysc's profiler on?
    pub fn profiling(&self) -> bool {
        self.profiling
    }

    /// `--profile`'s line on the time-travel history: its share of the
    /// updates (measuring the kept states' bytes and trimming them).
    pub fn history_line(&self) -> String {
        if self.history == 0 {
            return "history: off".into();
        }
        let ms = self.hist_total.as_secs_f64() * 1000.0 / self.tick.max(1) as f64;
        format!(
            "history: {ms:.3} ms per update (measuring and trimming), {} states kept, about {} KB",
            self.kept.len(),
            self.kept_bytes() / 1024
        )
    }

    /// Turn ysc's profiler on (from zero) or off.
    pub fn profile(&mut self, on: bool) {
        self.profile_kept = None;
        self.profile_tick = self.tick;
        self.hist_total = Duration::ZERO;
        self.ys.ysc().profile(on);
        self.profiling = on;
        crate::memprof::set(&mut self.mem, on);
    }

    /// Turn ysc's debugger on, change it, or turn it off, and answer its
    /// state (gay_ys_host::Instance::debug; breakpoints name the game's files).
    pub fn debug(&mut self, cfg: &Value) -> Value {
        let y = self.ys.ysc();
        let mut cfg = cfg.clone();
        if let Value::Object(m) = &mut cfg {
            m.insert("places".into(), self.debug_places());
        }
        y.debug(&cfg)
    }

    /// Where the game's files and the prelude's modules are in the
    /// runtime's programs, for the debugger.
    pub(super) fn debug_places(&self) -> Value {
        let mut out: Vec<Value> =
            self.source_map.0.iter().map(|(name, start, len, header)| json!(["ys", name, start, len, header])).collect();
        let mut start = 2;
        for (file, src, _) in PRELUDE_DOCS {
            let len = src.lines().count();
            out.push(json!(["prelude", format!("prelude/{file}"), start, len, 0]));
            start += len;
        }
        Value::Array(out)
    }

    /// Is the game paused in the debugger (updates do nothing until a step
    /// or continue resumes it)?
    pub fn debug_paused(&self) -> bool {
        self.ys.ysc().debug_paused()
    }

    pub fn debug_state(&self) -> Value {
        self.ys.ysc().debug_state()
    }

    /// Step through the recording ("into", "over", "out", "back",
    /// "continue"; "pause" when running stops at the next tick).
    pub fn debug_step(&mut self, how: &str) -> Value {
        self.ys.ysc().debug_step(how)
    }

    /// A local at the current stop, down `path`.
    pub fn debug_value(&self, name: &str, path: &Value) -> Option<Value> {
        self.ys.ysc().debug_value(name, path)
    }

    /// What the profiler counted since it was turned on or last taken (see
    /// `crate::profiler::Row`), with each place in the game's own files or
    /// the prelude's modules.
    #[cfg(test)]
    pub fn profile_take(&mut self) -> Vec<crate::profiler::Row> {
        self.profile_take_all().rows
    }

    /// Everything the profiler counted since it was turned on or last
    /// taken: the rows, the call tree and the timeline (see
    /// `crate::profiler::Profile`), with places in the game's files.
    pub fn profile_take_all(&mut self) -> crate::profiler::Profile {
        let all = self.ys.ysc().profile_take_all();
        let mut p = crate::profiler::Profile::from_json(&all, |file, line| match file {
            "ys" => self
                .source_map
                .map_line(line as i64)
                .map(|(f, l)| (f.to_string(), l as u32)),
            "prelude" => crate::profiler::prelude_place(line),
            _ => None,
        });
        // A full restart starts the ticks again from 0.
        p.ticks = self
            .tick
            .checked_sub(self.profile_tick)
            .unwrap_or(self.tick);
        self.profile_tick = self.tick;
        match self.profile_kept.take() {
            Some(kept) => kept.merge(p),
            None => p,
        }
    }

    /// While profiling, also record a timeline of the calls and ticks (the
    /// last `crate::profiler::TRACE_CALLS` calls), or stop. False when the
    /// profiler is off.
    pub fn profile_trace(&mut self, on: bool) -> bool {
        self.profiling && self.ys.ysc().profile_trace(if on { crate::profiler::TRACE_CALLS } else { 0 })
    }

    pub fn profile_tracing(&self) -> bool {
        self.profiling && self.ys.ysc().profile_tracing()
    }

    /// The profiler's clock while it records a timeline, for
    /// [`Game::trace_tick`].
    pub(super) fn trace_start(&self) -> Option<f64> {
        if !self.profiling {
            return None;
        }
        let y = self.ys.ysc();
        y.profile_tracing().then(|| y.profile_now())
    }

    /// Mark the tick that started at `start` on the timeline.
    pub(super) fn trace_tick(&self, start: Option<f64>, what: &str) {
        if let Some(t0) = start {
            self.ys.ysc().profile_span(format!("{what} {}", self.tick + 1), t0);
        }
    }

    /// "ysc <version>", for the start-up line and recordings (a recording
    /// made on 0.2's libys says "libys"; replaying it warns).
    pub fn runtime_version(&self) -> String {
        self.ys.version()
    }
}
