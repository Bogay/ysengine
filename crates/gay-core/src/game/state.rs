//! Evaluating YS, the game state and its hashes, and the time-travel history.

use super::*;

impl Game {
    /// Stop a step (init, an update) that runs longer than `ms` with an
    /// error, instead of after the default 5 s (ysc only; a hosted game's
    /// `time-limit`, crates/gay/src/host.rs).
    pub fn set_time_limit(&mut self, ms: f64) {
        self.time_limit = Some(ms);
        self.ys.set_step_limit(ms);
    }

    /// Evaluate extra YS against the loaded game (used by `gay test`).
    pub fn eval(&self, src: &str) -> Result<Value, YsError> {
        self.ys.eval(src)
    }

    /// Define a native function in the game's runtime (see
    /// `Ysc::define_native`).
    pub fn define_native(&self, name: &'static str, f: gay_ys_host::gay_ys::eval::NativeFn, min_args: u8) {
        self.ys.ysc().define_native(name, f, min_args);
    }

    /// `eval` of a whole program under its own file name (ysc only: its
    /// error places name it, and the game's own places stay as they are).
    pub fn eval_named(&self, name: &str, src: &str) -> Result<Value, YsError> {
        self.ys.eval_named(name, src)
    }

    /// `eval_named` with a time limit of `ms` (`gay test`'s files).
    pub fn eval_named_within(&self, name: &str, src: &str, ms: f64) -> Result<Value, YsError> {
        self.ys.eval_named_within(name, src, ms)
    }

    /// The editor's Console (a hosted game's `eval`, crates/gay/src/host.rs): run YS in
    /// the game's runtime with `S` bound to the state, as the browser REPL
    /// does. A definition stays, as a hot reload's would. `set`: code is an
    /// expression whose value becomes the state (nil comes back).
    pub fn console(&mut self, code: &str, set: bool) -> Result<Value, String> {
        let bind = if self.has_state { "S =: engine-get-state()\n" } else { "" };
        if set {
            let src = format!("!ys-0\n{bind}=>: engine-set-state({code})\n");
            self.run_step(&src, "view").map(|_| Value::Null).map_err(|e| e.0)
        } else {
            let src = format!("!ys-0\n{bind}{code}\n");
            self.ys.eval(&src).map_err(|e| self.fix_error(&e.0))
        }
    }

    /// A ysc error's places in the game's joined source, as its files and lines.
    /// It ends with a line for each game definition that replaced a prelude or clojure.core one the
    /// prelude called (shadow_hint.rs).
    pub fn fix_sites(&self, msg: &str) -> String {
        self.fix_error(msg)
    }

    /// The game file and its own line for line `n` of the program the game's files were joined
    /// into; None for the engine's lines around them.
    pub fn source_place(&self, n: i64) -> Option<(&str, i64)> {
        self.source_map.map_line(n)
    }

    /// The current game state. It lives in YS, so this costs a JSON round
    /// trip the first time after each tick; avoid calling it every frame.
    pub fn state(&mut self) -> &Value {
        if self.state_cache.is_none() {
            let v = if self.has_state {
                self.ys.call("engine-get-state", &[]).unwrap_or_else(|e| {
                    crate::note!("reading state: {e}");
                    Value::Null
                })
            } else {
                Value::Null
            };
            self.state_cache = Some(v);
        }
        self.state_cache.as_ref().unwrap()
    }

    /// Parts of the state, `{name path}` -> `{name value}` (driver.ys
    /// engine-get-paths): a hosting editor reads one entity often without
    /// the whole state crossing as JSON.
    pub fn state_paths(&mut self, paths: &Value) -> Value {
        if !self.has_state {
            return Value::Null;
        }
        self.ys.call("engine-get-paths", std::slice::from_ref(paths)).unwrap_or_else(|e| {
            crate::note!("reading state paths: {e}");
            Value::Null
        })
    }

    /// Replace the state (and redraw it with view()), e.g. to resume from a
    /// saved or earlier state.
    pub fn set_state(&mut self, state: &Value) -> Result<(), YsError> {
        // json/load reads a big state about 3x faster than a YS literal.
        let text = serde_json::to_string(&state.to_string()).expect("a string serializes");
        let src = format!("!ys-0\n=>: engine-set-state(ys::v0::json/load({text}))\n");
        self.run_step(&src, "view").map(|_| ())
    }

    /// The desync check: hash the current state (in YS, so it costs one
    /// small eval), keep it as `tick` and forget the one kept as `old`.
    pub fn state_hash(&mut self, tick: u64, old: Option<u64>) -> Option<i64> {
        if !self.has_state || self.error.is_some() {
            return None;
        }
        match self.ys.call("engine-hash", &[json!(tick), old.map_or(Value::Null, |t| json!(t))]) {
            Ok(v) => v.as_i64(),
            Err(e) => {
                crate::note!("hashing the state: {e}");
                None
            }
        }
    }

    /// Rollback: `state_hash` of the state kept as frame `id` (a tick that
    /// is settled while later ticks already ran on guesses).
    pub fn frame_hash(&mut self, id: u64, tick: u64, old: Option<u64>) -> Option<i64> {
        if !self.has_state || self.error.is_some() || !self.frames.contains_key(&id) {
            return None;
        }
        match self.ys.call("engine-hash-frame", &[json!(id), json!(tick), old.map_or(Value::Null, |t| json!(t))]) {
            Ok(v) => v.as_i64(),
            Err(e) => {
                crate::note!("hashing a rollback frame: {e}");
                None
            }
        }
    }

    /// A state hashed by `state_hash` (null once forgotten).
    pub fn hashed_state(&self, tick: u64) -> Value {
        self.ys.eval(&format!("!ys-0\n=>: engine-hashed-state({tick})\n")).unwrap_or(Value::Null)
    }

    /// Keep the current state inside YS for time travel, and return its id.
    /// Only the last `history` kept states are held. update() does this as
    /// part of its own call when `history` is not 0, so it costs nothing extra.
    pub fn keep(&mut self) -> Option<u64> {
        let id = self.next_keep;
        let src = format!("!ys-0\n=>: engine-keep({id} {} nil)\n", self.to_forget());
        match self.ys.eval(&src) {
            Ok(_) => {
                self.kept_now(id);
                self.physics_history.keep(id, &self.physics, None);
                self.videos_history.insert(id, self.videos.snapshot());
                Some(id)
            }
            Err(e) => {
                crate::note!("keeping state: {e}");
                None
            }
        }
    }

    /// The kept id that falls out (as a YS literal) when one more is kept.
    pub(super) fn to_forget(&self) -> String {
        self.forget_id().map_or("nil".into(), |k| k.to_string())
    }

    /// The kept id that falls out when one more is kept.
    pub(super) fn forget_id(&self) -> Option<u64> {
        match self.kept.front() {
            Some(&old) if self.kept.len() >= self.history.max(1) => Some(old),
            _ => None,
        }
    }

    pub(super) fn kept_now(&mut self, id: u64) {
        let growth = self.measure_growth(id);
        if self.kept.len() >= self.history.max(1) {
            self.kept.pop_front();
            self.kept_growth.pop_front();
        }
        self.kept.push_back(id);
        self.kept_growth.push_back(growth);
        self.next_keep = id + 1;
        self.last_kept = Some(id);
    }

    /// Forget the kept states after `id` (time travel resumed from it).
    pub fn forget_after(&mut self, id: u64) {
        let Some(pos) = self.kept.iter().position(|&k| k == id) else { return };
        let gone: Vec<String> = self.kept.drain(pos + 1..).map(|k| k.to_string()).collect();
        self.kept_growth.truncate(pos + 1);
        self.physics_history.forget_after(id);
        self.videos_history.retain(|&k, _| k <= id);
        if !gone.is_empty() {
            let src = format!("!ys-0\n=>: engine-forget([{}])\n", gone.join(" "));
            if let Err(e) = self.ys.eval(&src) {
                crate::note!("forgetting kept states: {e}");
            }
        }
    }

    /// Forget all time-travel kept states (e.g. after a hosted restart or recall).
    pub fn clear_history(&mut self) {
        let gone: Vec<String> = self.kept.drain(..).map(|k| k.to_string()).collect();
        self.kept_growth.clear();
        self.kept_base = 0;
        self.last_kept = None;
        self.physics_history = physics::History::default();
        self.videos_history.clear();
        if !gone.is_empty() {
            let src = format!("!ys-0\n=>: engine-forget([{}])\n", gone.join(" "));
            if let Err(e) = self.ys.eval(&src) {
                crate::note!("forgetting kept states: {e}");
            }
        }
    }

    /// Go back to a kept state (time travel): make it current, set the tick,
    /// and render it with view(). No effects run.
    pub fn restore(&mut self, kept: u64, tick: u64) {
        self.tick = tick;
        self.error = None;
        self.picks.clear();
        self.fs_requests.clear();
        self.http.settle();
        self.sources.settle();
        self.notify.reset();
        if let Some(p) = self.physics_history.restore(kept) {
            self.physics = p;
        }
        if let Some(v) = self.videos_history.get(&kept) {
            self.videos.restore(v.clone());
        }
        if let Err(e) = self.run_step(&format!("!ys-0\n=>: engine-recall({kept})\n"), "view") {
            self.error = Some(e.0);
        }
    }

    /// Keep the current state inside YS under `id`, outside the time-travel
    /// history (a hosted game's Play/Stop); `recall` goes back to it. The
    /// caller keeps the physics world and tick that go with it.
    pub fn keep_as(&mut self, id: u64) -> Result<(), YsError> {
        self.ys.eval(&format!("!ys-0\n=>: engine-keep({id} nil nil)\n"))?;
        self.videos_kept_as.insert(id, self.videos.snapshot());
        Ok(())
    }

    /// Make the state kept with `keep_as(id)` current again, with the
    /// physics world and tick kept with it, and render it with view().
    pub fn recall(&mut self, id: u64, tick: u64, physics: Physics) {
        self.tick = tick;
        self.picks.clear();
        self.physics = physics;
        if let Some(v) = self.videos_kept_as.get(&id) {
            self.videos.restore(v.clone());
        }
        if let Err(e) = self.run_step(&format!("!ys-0\n=>: engine-recall({id})\n"), "view") {
            self.error = Some(e.0);
        }
    }

    //------------------------------------------------------------ rollback

    /// Rollback: keep the current tick as frame `id` (the caller's choice,
    /// usually the network tick): the YS state (in driver.ys
    /// `engine-frames`, sharing structure with the states around it) and
    /// the engine-side state the next update depends on: the tick, the
    /// physics world, a `tick-rate` change, a `locale` choice and the videos. A frame
    /// kept under an id that is already taken replaces it.
    pub fn snap(&mut self, id: u64) -> Result<(), YsError> {
        self.call_id("engine-snap", id)?;
        self.frames.insert(
            id,
            Frame {
                tick: self.tick,
                physics: self.physics.clone(),
                rate_override: self.rate_override,
                tick_rate: self.config.tick_rate,
                locale_choice: self.locale_choice.clone(),
                videos: self.videos.snapshot(),
            },
        );
        Ok(())
    }

    /// Rollback: make frame `id` current again, without rendering it (the
    /// re-simulated ticks after it are not shown either; `render` draws
    /// the state once they are done). The frame stays kept.
    pub fn load(&mut self, id: u64) -> Result<(), YsError> {
        let Some(f) = self.frames.get(&id).cloned() else {
            return Err(YsError(format!("rollback frame {id} is not kept")));
        };
        self.call_id("engine-load", id)?;
        self.tick = f.tick;
        self.physics = f.physics;
        self.rate_override = f.rate_override;
        self.config.tick_rate = f.tick_rate;
        self.videos.restore(f.videos);
        if f.locale_choice != self.locale_choice {
            self.locale_choice = f.locale_choice;
            self.apply_lang();
        }
        self.state_cache = None;
        self.picks.clear();
        Ok(())
    }

    /// Rollback: forget frames (ticks every machine has confirmed).
    pub fn drop_frames(&mut self, ids: &[u64]) {
        let ids: Vec<u64> = ids.iter().copied().filter(|id| self.frames.remove(id).is_some()).collect();
        if ids.is_empty() {
            return;
        }
        if let Err(e) = self.ys.call("engine-drop-frames", &[json!(ids)]) {
            crate::note!("forgetting rollback frames: {e}");
        }
    }

    /// Forget every rollback frame (the game starts over).
    pub(super) fn drop_all_frames(&mut self) {
        let ids: Vec<u64> = self.frames.keys().copied().collect();
        self.drop_frames(&ids);
    }

    /// Call a driver function that takes one id and returns nothing.
    pub(super) fn call_id(&mut self, name: &str, id: u64) -> Result<(), YsError> {
        let id = i64::try_from(id).map(YscValue::Int).unwrap_or(YscValue::Float(id as f64));
        self.ys.ysc().call_values(name, &[id]).map(|_| ())
    }

    /// Rollback: one update without `view` (a predicted or re-simulated
    /// tick). As in `update`, the physics world steps first and the game
    /// sees its report as input.physics, the videos move on into
    /// input.videos, and `physics`, `tick-rate`, `locale` and `video`
    /// effects are applied, since they are part of a frame. Saves
    /// are not: they come back with the other effects, for the caller to
    /// apply once every machine has confirmed the tick (gay_shell::effects::fx_class).
    /// Nothing is kept for time travel, and the view stays the last one
    /// rendered.
    pub fn advance(&mut self, input: &Value) -> Vec<Value> {
        if self.error.is_some() || !self.has_state {
            return Vec::new();
        }
        let dt = input.get("dt").and_then(Value::as_f64).unwrap_or(0.0);
        let report = self.physics.tick(dt);
        let started = self.platform.now();
        let traced = self.trace_start();
        let res: Result<Vec<Value>, YsError> = {
            let mut yin = match input {
                Value::Object(o) => YscValue::map(from_json_object_interned(o, &mut self.ysc_keys)),
                other => from_json_interned(other, &mut self.ysc_keys),
            };
            if let Some(report) = &report
                && let YscValue::Map(m) = &mut yin
            {
                let v = crate::load::trusted_json(report)
                    .map(|v| from_json_interned(&v, &mut self.ysc_keys))
                    .unwrap_or(YscValue::Nil);
                std::rc::Rc::make_mut(m).insert(self.ysc_keys.physics.clone(), v);
            }
            self.videos.tick(dt);
            if let Some(v) = self.videos.input()
                && let YscValue::Map(m) = &mut yin
            {
                let v = from_json_interned(&v, &mut self.ysc_keys);
                std::rc::Rc::make_mut(m).insert(self.ysc_keys.videos.clone(), v);
            }
            self.ys.ysc().call_values("engine-advance", &[yin])
                .map_err(|e| YsError(format!("update(): {}", self.fix_error(&e.0))))
                .map(|r| match &r {
                    YscValue::Map(m) => match m.get(&self.ysc_keys.fx).map(ysc_to_json) {
                        Some(Value::Array(a)) => a,
                        _ => Vec::new(),
                    },
                    _ => Vec::new(),
                })
        };
        self.ys_time = self.platform.now().saturating_sub(started);
        self.trace_tick(traced, "advance");
        match res {
            Ok(fx) => {
                self.tick += 1;
                self.state_cache = None;
                crate::memprof::sample(self, false);
                let (picks, fx): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(crate::draw::is_pick);
                self.picks = picks;
                let fx = self.take_fs(fx);
                let fx = self.take_http(fx, false);
                let fx = self.take_sources(fx);
                let fx = self.take_videos(fx);
                self.notify.settle();
                let fx = self.take_notify(fx);
                let fx = self.take_secrets(fx);
                let fx = self.apply_tick_rate(fx);
                let fx = self.apply_locale(fx);
                self.apply_physics(&fx);
                let fx = if self.init_late.is_empty() {
                    fx
                } else {
                    std::mem::take(&mut self.init_late).into_iter().chain(fx).collect()
                };
                let mut fx: Vec<Value> = fx.into_iter().filter(|e| !Physics::is_effect(e)).collect();
                fx.extend(self.videos.take_out());
                fx
            }
            Err(e) => {
                self.error = Some(e.0);
                Vec::new()
            }
        }
    }

    /// Apply the `save` effects among fx and send the online `http` ones
    /// (rollback: once their tick is confirmed); returns the others.
    pub fn commit_saves(&mut self, fx: Vec<Value>) -> Vec<Value> {
        let fx = self.apply_saves(fx);
        if self.net.is_null() { fx } else { self.send_online_http(fx) }
    }

    /// Run `view` on the current state (after rollback's `load` and
    /// `advance`, which leave the view as it was).
    pub fn render(&mut self) {
        if !self.has_state || self.error.is_some() {
            return;
        }
        let r = self.ys.ysc().call_values("engine-redraw", &[]);
        let r = self.take_step_ysc(r, "view");
        if let Err(e) = r {
            self.error = Some(e.0);
        }
    }

    /// Approximate heap bytes retained by the time-travel history:
    /// one whole state plus what each later state adds on top of the one
    /// kept before it. Kept current tick by tick without walking the
    /// history; 0 without a byte cap (`history_bytes`).
    pub fn kept_bytes(&self) -> usize {
        if self.kept.is_empty() {
            return 0;
        }
        self.kept_base + self.kept_growth.iter().skip(1).sum::<usize>()
    }

    /// How many states the time-travel history holds.
    pub fn kept_count(&self) -> usize {
        self.kept.len()
    }

    /// Approximate heap bytes the current state retains (ysc's estimate,
    /// one walk of the state, no JSON; 0 before init).
    pub fn state_bytes(&self) -> usize {
        self.ys.ysc().global_retained_bytes("engine-current")
    }

    /// Counts of the current state's values and its `top` largest parts
    /// (crates/gay-core/src/memprof.rs).
    pub fn state_census(&self, top: usize, depth: usize) -> gay_ys_host::gay_ys::census::Census {
        self.ys.ysc().global_census("engine-current", top, depth).unwrap_or_default()
    }

    /// Bytes retained by everything in `engine-kept`, walked in full with
    /// shared maps counted once. Slow on big histories: for tests and
    /// checks of the `kept_bytes` estimate.
    #[cfg(test)]
    pub fn kept_bytes_walk(&self) -> usize {
        self.ys.ysc().global_retained_bytes("engine-kept")
    }

    /// What the state just kept as `id` adds on top of the newest one kept
    /// before it, and every `base_every` keeps the size of a whole state.
    ///
    /// Walking a big state costs most of a tick, so the growth is measured
    /// only every `measure_every` keeps: 1 while a measure is cheap, more
    /// (up to `MAX_EVERY`) as it gets dearer. The keeps in between take the
    /// last measured growth as their estimate; the next measure corrects the
    /// running total from then on (`kept_bytes` sums the per-state numbers).
    /// The walk of a whole state is dearer still (25 ms for a factory of 20
    /// MB, a frame lost each time), so a big state's comes round less often.
    pub(super) fn measure_growth(&mut self, id: u64) -> usize {
        const BASE_EVERY: u64 = 64;
        /// What the walks of whole states may cost a keep on average, past
        /// `BASE_EVERY`.
        const BASE_COST: Duration = Duration::from_micros(25);
        const MAX_EVERY: u64 = 16;
        /// A measure dearer than this makes the next ones rarer.
        const CHEAP: Duration = Duration::from_micros(300);
        if self.history_bytes == 0 {
            return 0;
        }
        let key = YscValue::Int(id as i64);
        let base_due = self.kept_base == 0 || self.kept.is_empty() || id >= self.base_due;
        let prev = self.kept.back().map(|&p| YscValue::Int(p as i64));
        if prev.is_some() && !base_due && self.measure_skipped + 1 < self.measure_every {
            self.measure_skipped += 1;
            return self.last_growth;
        }
        let y = self.ys.ysc();
        let t0 = self.platform.now();
        let base = base_due.then(|| y.global_entry_bytes("engine-kept", &key, None));
        let t1 = self.platform.now();
        let growth = match prev {
            Some(p) => y.global_entry_bytes("engine-kept", &key, Some(&p)),
            None => 0,
        };
        let cost = self.platform.now().saturating_sub(t1);
        if let Some(b) = base {
            self.kept_base = b;
            let every = t1.saturating_sub(t0).as_nanos().div_ceil(BASE_COST.as_nanos()) as u64;
            self.base_due = id + every.clamp(BASE_EVERY, 1024);
        }
        self.measure_skipped = 0;
        self.last_growth = growth;
        self.measure_every = (cost.as_nanos().div_ceil(CHEAP.as_nanos()) as u64).clamp(1, MAX_EVERY);
        growth
    }

    /// Oldest kept state id currently held for time travel.
    pub fn oldest_kept(&self) -> Option<u64> {
        self.kept.front().copied()
    }

    /// Drop oldest kept states until `kept_bytes() <= history_bytes` (keeping at least 1).
    pub fn trim_history_to_bytes(&mut self) {
        if self.history_bytes == 0 || self.kept.len() <= 1 {
            return;
        }
        let mut total = self.kept_bytes();
        let mut gone = Vec::new();
        while self.kept.len() > 1 && total > self.history_bytes {
            let Some(old) = self.kept.pop_front() else { break };
            self.kept_growth.pop_front();
            // The new oldest state now stands as the whole one (kept_base).
            total -= self.kept_growth.front().copied().unwrap_or(0);
            gone.push(old.to_string());
        }
        if gone.is_empty() {
            return;
        }
        let src = format!("!ys-0\n=>: engine-forget([{}])\n", gone.join(" "));
        if let Err(e) = self.ys.eval(&src) {
            crate::note!("forgetting kept states: {e}");
        }
        if let Some(&oldest) = self.kept.front() {
            self.physics_history.trim(oldest);
            self.videos_history.retain(|&k, _| k >= oldest);
        }
    }
}
