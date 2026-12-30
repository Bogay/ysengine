//! Running the game: env, init, update and the steps of a tick.

use super::*;

impl Game {
    /// Game time in seconds for shaders. It comes from the tick count, not the
    /// clock, so headless shots and replays render the same pixels.
    pub fn time(&self) -> f32 {
        match self.config.tick_rate {
            0 => 0.0,
            r => (self.tick as f64 / r as f64) as f32,
        }
    }

    /// The env init gets (`gay dump` prints it).
    pub fn env(&self) -> Value {
        let mut env = json!({
            "seed": self.seed % 2147483648,
            "engine": crate::version::VERSION,
            // "desktop" for every run of the binary (run, shot, test, replay,
            // dump); "web" on a page (web/engine/src/game.rs, web/engine.js initEnv),
            // and where a recording from a page is played.
            "platform": super::played_on().unwrap_or(self.platform.name()),
            // run, replay, shot or test (#490): what kind of run this is.
            "mode": mode(),
            "width": self.config.width,
            "height": self.config.height,
            "saves": self.saves.slots,
            "data": self.data,
            "scenes": self.env_scenes("scenes"),
            "prefabs": self.env_scenes("prefabs"),
            "animations": self.env_scenes("animations"),
            "tilesets": self.env_scenes("tilesets"),
            "particles": self.env_scenes("particles"),
            "vfx": self.env_scenes("vfx"),
            "input": self.env_input(),
        });
        // config servers with --server overrides in place; left out when the
        // game lists none, so older games' env is as it was.
        if !self.config.servers.is_empty() {
            env["servers"] = Value::Object(self.config.servers.clone());
        }
        // Online, init sees the same env on every machine.
        if !self.params.is_empty() && self.net.is_null() {
            env["params"] = Value::Object(self.params.clone());
        }
        // dialogue/*.yarn as text, for the yarn plugin (docs/plugins/yarn.md);
        // left out when there is none, so older games' env is as it was.
        let dialogue = self.scenes.get(scenes::DIALOGUE);
        if !dialogue.is_empty() {
            env["dialogue"] = Value::Object(dialogue.clone());
        }
        // story/*.ir.json as text, for the avg plugin (docs/plugins/avg.md).
        let story = self.scenes.get(scenes::STORY);
        if !story.is_empty() {
            env["story"] = Value::Object(story.clone());
        }
        if !self.net.is_null() {
            env["net"] = self.net.clone();
        }
        if !self.lobby.is_null() {
            env["lobby"] = self.lobby.clone();
        }
        if !self.edit.is_null() {
            env["edit"] = self.edit.clone();
        } else if let Some(e @ Value::Object(_)) = self.scene_overrides.get("edit") {
            // A hosted game under the scene editor: the scene file it has open.
            env["edit"] = e.clone();
        }
        if self.net.is_null() {
            env.as_object_mut().into_iter().for_each(|o| o.extend(self.platform.env()));
        }
        env
    }

    /// Call init(env) with a fresh state.
    pub fn start(&mut self) {
        self.tick = 0;
        self.starts += 1;
        self.drop_all_frames();
        // init sees the files as they are now, so there is nothing to tell it.
        self.scene_edit = None;
        self.particle_edits = json!({});
        self.refresh_particles();
        self.physics.reset();
        self.picks.clear();
        if self.rate_override.take().is_some() {
            self.config.tick_rate = self.config_rate;
        }
        self.fs_requests.clear();
        self.load_requests.clear();
        self.fs_events.clear();
        self.recordings.clear();
        self.files.clear_watches();
        self.http.reset();
        self.sources.reset();
        self.notify.reset();
        self.videos.reset();
        self.videos_history.clear();
        let started = self.platform.now();
        let r = self.ys.call("engine-start-env", &[self.env()]);
        self.ys_time = self.platform.now().saturating_sub(started);
        self.finish_start(r);
    }

    /// init's answer: keep the effects it may have.
    pub(super) fn finish_start(&mut self, r: Result<Value, YsError>) {
        match self.take_step(r, "init") {
            // Every effect is honoured from init as from update. What the core
            // answers or keeps itself (fs, saves, physics, the locale, the
            // tick rate) is taken at once, a hosted game's, a wake-up's and
            // a page's own wait where the window or the page asks for them,
            // and the rest come out with the first update's effects. Picks
            // wait for the first update's input, as update's wait for the
            // next one.
            Ok(fx) => {
                let (picks, fx): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(crate::draw::is_pick);
                self.picks = picks;
                let fx = self.take_fs(fx);
                let fx = self.take_load(fx);
                let fx = self.take_http(fx, true);
                let fx = self.take_sources(fx);
                let fx = self.take_videos(fx);
                let fx = self.take_notify(fx);
                let fx = self.take_secrets(fx);
                let fx = self.apply_saves(fx);
                let fx = self.apply_tick_rate(fx);
                let fx = self.apply_locale(fx);
                self.apply_physics(&fx);
                let page = self.platform.page();
                (self.init_page, self.init_wake, self.init_games, self.init_late) = Default::default();
                for e in fx.into_iter().filter(|e| !Physics::is_effect(e)) {
                    let kept = if page && (crate::plugin_sources::is_effect(&e) || crate::videos::is_effect(&e) || crate::notify::is_effect(&e)) {
                        &mut self.init_page
                    } else if e.get("update-again").is_some() || e.get("wake-in").is_some() {
                        &mut self.init_wake
                    } else if e.get("game").is_some() {
                        &mut self.init_games
                    } else {
                        &mut self.init_late
                    };
                    kept.push(e);
                }
            }
            Err(e) => self.error = Some(e.0),
        }
    }

    /// Take init's `mesh-make`, `mesh-free` and `image-make` effects out of the ones waiting for the first
    /// update: a window applies them as soon as it has a renderer, so the first frame has them.
    pub fn take_init_meshes(&mut self) -> Vec<Value> {
        let made = |e: &Value| ["mesh-make", "mesh-free", "image-make"].iter().any(|k| e.get(k).is_some());
        let (meshes, rest) = std::mem::take(&mut self.init_late).into_iter().partition(made);
        self.init_late = rest;
        meshes
    }

    /// Take `tick-rate` effects out of fx and change the rate (0 is
    /// turn-based). The next update's dt follows it; recordings keep working
    /// because each input carries its dt.
    pub(super) fn apply_tick_rate(&mut self, fx: Vec<Value>) -> Vec<Value> {
        fx.into_iter()
            .filter(|e| match tick_rate_effect(e) {
                None => true,
                Some(Some(r)) => {
                    self.rate_override = Some(r);
                    self.config.tick_rate = r;
                    false
                }
                Some(None) => {
                    crate::note!("tick-rate wants a whole number from 0 to 1000: {e}");
                    false
                }
            })
            .collect()
    }

    /// Warnings for the game's own code (`texts`, its source files) and data
    /// files naming a package's internal file (crates/gay-formats/src/pack_exports.rs).
    pub(super) fn export_warnings(&self, texts: &[(String, String)]) -> Vec<String> {
        let manifests = package_manifests(&*self.platform, &self.dir, &self.packages).unwrap_or_default();
        let exports = package_exports(&manifests);
        if exports.is_empty() {
            return vec![];
        }
        let mut files: Vec<(String, String)> =
            texts.iter().filter(|(n, _)| !n.starts_with("plugins/")).cloned().collect();
        for kind in scenes::KINDS {
            for (name, v) in self.scenes.get(kind) {
                if !name.starts_with(crate::packs::SCHEME) {
                    files.push((format!("{kind}/{name}.yaml"), v.to_string()));
                }
            }
        }
        crate::pack_exports::warnings(&files, &exports)
    }

    /// env.scenes, env.prefabs, env.animations, env.tilesets or env.particles: the files, with `scene_overrides` in place
    /// of the ones of the same names.
    pub(super) fn env_scenes(&self, kind: &str) -> Value {
        let mut m = self.scenes.get(kind).clone();
        if let Some(o) = self.scene_overrides.get(kind).and_then(Value::as_object) {
            m.extend(o.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        // Package files the game's config replaces with its own.
        self.pack_overrides.data(&mut m);
        Value::Object(m)
    }

    /// env.input: input.yaml, or the `input` override an editor gave.
    pub(super) fn env_input(&self) -> Value {
        match self.scene_overrides.get(scenes::INPUT) {
            Some(v @ Value::Object(_)) => v.clone(),
            _ => self.scenes.input(),
        }
    }

    /// Run one update from a live [`Input`] without constructing `serde_json::Value`.
    pub fn update_input(&mut self, input: &Input, dt: f64) -> Vec<Value> {
        self.update_input_shown(input, dt, true)
    }

    /// [`Game::update_input`], with `shown` as in [`Game::update_shown`].
    pub fn update_input_shown(&mut self, input: &Input, dt: f64, shown: bool) -> Vec<Value> {
        if self.error.is_some() || self.debug_paused() {
            return Vec::new();
        }
        let map = input.to_ysc(dt, self.tick, &mut self.ysc_keys);
        self.update_step(YscValue::map(map), dt, shown)
    }

    /// Run one update. Returns the effects the game asked for.
    pub fn update(&mut self, input: &Value) -> Vec<Value> {
        self.update_shown(input, true)
    }

    /// [`Game::update`]; with `shown` false no frame will show this tick, so
    /// view doesn't run and `view` stays the last one made (`render` makes it).
    pub fn update_shown(&mut self, input: &Value, shown: bool) -> Vec<Value> {
        if self.error.is_some() || self.debug_paused() {
            return Vec::new();
        }
        let dt = input.get("dt").and_then(Value::as_f64).unwrap_or(0.0);
        self.note_particle_edit(input);
        let ysc_input = match input {
            Value::Object(o) => YscValue::map(from_json_object_interned(o, &mut self.ysc_keys)),
            other => from_json_interned(other, &mut self.ysc_keys),
        };
        self.update_step(ysc_input, dt, shown)
    }

    /// Make a step's call on this game's runtime.
    pub fn run(&self, call: &Call) -> Result<Value, YsError> {
        match call {
            Call::Eval(src) => self.ys.eval_step(src),
            Call::Fn(name, args) => self.ys.call(name, args),
        }
    }

    /// One update by the driver: `engine-tick`, or `engine-advance`, which makes no view.
    fn update_step(&mut self, mut input: YscValue, dt: f64, shown: bool) -> Vec<Value> {
        let keep = (self.history > 0).then_some(self.next_keep);
        if let Some(report) = self.physics.tick(dt)
            && let YscValue::Map(m) = &mut input
        {
            let phys_val = crate::load::trusted_json(&report)
                .map(|v| from_json_interned(&v, &mut self.ysc_keys))
                .unwrap_or(YscValue::Nil);
            std::rc::Rc::make_mut(m).insert(self.ysc_keys.physics.clone(), phys_val);
        }
        self.videos.tick(dt);
        if let Some(v) = self.videos.input()
            && let YscValue::Map(m) = &mut input
        {
            let v = from_json_interned(&v, &mut self.ysc_keys);
            std::rc::Rc::make_mut(m).insert(self.ysc_keys.videos.clone(), v);
        }
        let forget = self.forget_id().map_or(YscValue::Nil, |k| {
            i64::try_from(k).map(YscValue::Int).unwrap_or(YscValue::Float(k as f64))
        });
        let (name, args) = match keep {
            Some(id) => (
                if shown { "engine-tick-keep" } else { "engine-advance-keep" },
                vec![
                    input,
                    i64::try_from(id).map(YscValue::Int).unwrap_or(YscValue::Float(id as f64)),
                    forget,
                ],
            ),
            None => (if shown { "engine-tick" } else { "engine-advance" }, vec![input]),
        };
        self.picks.clear();
        self.fs_requests.clear();
        self.http.settle();
        self.sources.settle();
        self.notify.settle();
        let started = self.platform.now();
        let traced = self.trace_start();
        let r = self.ys.ysc().call_values(name, &args);
        self.ys_time = self.platform.now().saturating_sub(started);
        self.trace_tick(traced, "tick");
        let last = (!shown).then(|| self.view.clone());
        let res = self.take_step_ysc(r, "update");
        if let Some(view) = last {
            self.view = view;
        }
        self.finish_update(res, keep, dt)
    }

    pub(super) fn finish_update(&mut self, res: Result<Vec<Value>, YsError>, keep: Option<u64>, dt: f64) -> Vec<Value> {
        match res {
            Ok(fx) => {
                self.tick += 1;
                crate::memprof::sample(self, false);
                let (picks, fx): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(crate::draw::is_pick);
                self.picks = picks;
                let fx = self.take_fs(fx);
                let fx = self.take_load(fx);
                let fx = self.take_http(fx, true);
                let fx = self.take_sources(fx);
                let fx = self.take_videos(fx);
                let fx = self.take_notify(fx);
                let fx = self.take_secrets(fx);
                let fx = self.apply_saves(fx);
                let fx = self.apply_tick_rate(fx);
                let fx = self.apply_locale(fx);
                let pfx = self.apply_physics(&fx);
                let fx = if self.init_late.is_empty() {
                    fx
                } else {
                    std::mem::take(&mut self.init_late).into_iter().chain(fx).collect()
                };
                if let Some(id) = keep {
                    let t0 = self.platform.now();
                    self.kept_now(id);
                    self.physics_history.keep(id, &self.physics, Some((dt, pfx)));
                    self.videos_history.insert(id, self.videos.snapshot());
                    self.trim_history_to_bytes();
                    self.hist_time = self.platform.now().saturating_sub(t0);
                    self.hist_total += self.hist_time;
                    if let Some(&oldest) = self.kept.front() {
                        self.physics_history.trim(oldest);
                        self.videos_history.retain(|&k, _| k >= oldest);
                    }
                }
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
}

impl Game {
    pub(super) fn run_step(&mut self, src: &str, what: &str) -> Result<Vec<Value>, YsError> {
        self.run_call(&Call::Eval(src.to_string()), what)
    }

    pub(super) fn run_call(&mut self, call: &Call, what: &str) -> Result<Vec<Value>, YsError> {
        let started = self.platform.now();
        let r = self.run(call);
        self.ys_time = self.platform.now().saturating_sub(started);
        self.take_step(r, what)
    }

    pub(super) fn take_step(&mut self, r: Result<Value, YsError>, what: &str) -> Result<Vec<Value>, YsError> {
        let mut r = r.map_err(|e| {
            // ysc names the line of each function an error passed through,
            // as a line of the loaded source: name the game file and its own
            // line.
            YsError(format!("{what}(): {}", self.fix_error(&e.0)))
        })?;
        self.state_cache = None;
        self.has_state = true;
        self.view = View::Json(match r.get_mut("view").map(Value::take) {
            Some(Value::Array(a)) => a,
            Some(Value::Null) | None => Vec::new(),
            Some(other) => vec![other],
        });
        Ok(match r.get_mut("fx").map(Value::take) {
            Some(Value::Array(a)) => a,
            _ => Vec::new(),
        })
    }

    pub(super) fn take_step_ysc(&mut self, r: Result<YscValue, YsError>, what: &str) -> Result<Vec<Value>, YsError> {
        let r = r.map_err(|e| YsError(format!("{what}(): {}", self.fix_error(&e.0))))?;
        self.state_cache = None;
        self.has_state = true;
        let YscValue::Map(m) = &r else {
            self.view = View::default();
            return Ok(Vec::new());
        };
        // The renderer reads the view as it is (crates/gay-core/src/view.rs), no JSON.
        self.view = match m.get(&self.ysc_keys.view) {
            Some(v) => View::Ysc(v.clone()),
            None => View::default(),
        };
        Ok(match m.get(&self.ysc_keys.fx) {
            Some(v) => match ysc_to_json(v) {
                Value::Array(a) => a,
                _ => Vec::new(),
            },
            None => Vec::new(),
        })
    }
}
