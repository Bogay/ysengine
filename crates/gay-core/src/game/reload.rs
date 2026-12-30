//! Scene files and hot reload (incremental on ysc), and restarting the runtime.

use super::*;

impl Game {
    /// Read the scene and prefab files again. When they changed and the game
    /// has a state, the change waits for the next update as input.scene-edit.
    /// Returns false when a file is bad (then `error` says which).
    pub(super) fn refresh_scenes(&mut self) -> bool {
        self.scenes_stamp = scenes::stamp(&*self.platform, &self.dir);
        match Scenes::read(&*self.platform, &self.dir) {
            Ok(new) => {
                if self.scene_error {
                    self.scene_error = false;
                    self.error = None;
                }
                if let Some(edit) = self.scenes.diff(&new) {
                    // Online games share every input, so a local file
                    // change can't go in; they see it on the next start.
                    if self.has_state && self.net.is_null() {
                        self.add_scene_edit(edit);
                    }
                }
                self.scenes = new;
                true
            }
            Err(e) => {
                // The prefix gives the error overlay its own heading.
                self.error = Some(format!("[scene] {e:#}"));
                self.scene_error = true;
                false
            }
        }
    }

    /// A short hash of the files a replay needs unchanged besides the scenes
    /// and packages (recording headers): main.ys, `src/`, the plugins' and `data/`.
    /// Line ends don't count, so a checkout on Windows hashes the same.
    pub fn code_hash(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut files = watched(&*self.platform, &self.dir);
        files.extend(save::data_files(&*self.platform, &self.dir));
        files.sort();
        let mut h = Sha256::new();
        for p in files {
            let name = p.strip_prefix(&self.dir).unwrap_or(&p).to_string_lossy().replace('\\', "/");
            let bytes = self.platform.read(&p).unwrap_or_default();
            let text = String::from_utf8(bytes).map_or_else(|e| e.into_bytes(), |t| t.replace("\r\n", "\n").into_bytes());
            h.update(format!("{name}\n{}\n", text.len()));
            h.update(&text);
        }
        h.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect()
    }

    /// Hot reload of scene files: if any changed, read them again. Returns
    /// true when they did. The change reaches the game through
    /// `take_scene_edit`; a bad file pauses the game with an error.
    pub fn poll_scenes(&mut self) -> bool {
        if scenes::stamp(&*self.platform, &self.dir) == self.scenes_stamp {
            return false;
        }
        if self.scene_error {
            // The source never finished loading: let poll_reload do it all.
            self.stamp.clear();
            return false;
        }
        let lang = self.scenes.lang();
        if self.refresh_scenes() && self.scenes.lang() != lang && self.error.is_none() {
            // Strings aren't state: they change at once, online too.
            self.apply_lang();
        }
        if self.error.is_none() {
            // Nor are particles: only pixels change.
            self.refresh_particles();
        }
        true
    }

    /// Is a scene edit waiting for the next update?
    pub fn has_scene_edit(&self) -> bool {
        self.scene_edit.is_some()
    }

    /// Give the next update this scene edit too (an editor's, from another
    /// device: crates/gay/src/remote/), merged with any waiting.
    pub fn add_scene_edit(&mut self, edit: Value) {
        match &mut self.scene_edit {
            Some(old) => scenes::merge_edits(old, edit),
            None => self.scene_edit = Some(edit),
        }
    }

    /// The pending scene edit, for the next update's input.scene-edit.
    pub fn take_scene_edit(&mut self) -> Option<Value> {
        self.scene_edit.take()
    }

    /// The last load of the source failed (a YS or data error): a restart
    /// keeps that error rather than running the old code.
    pub fn load_failed(&self) -> bool {
        self.stamp != self.good_stamp
    }

    /// Attempt incremental per-file hot reload on `ysc` while keeping game state.
    /// Returns [`Incremental::Done`] if handled incrementally (including
    /// compile/runtime errors in a single file), [`Incremental::Reload`] when the
    /// whole game must be compiled again (a file added or removed, a removed
    /// definition still in use; the state is kept), or [`Incremental::Restart`]
    /// when a macro changed: code compiled with the old macro can't be trusted.
    pub(super) fn try_incremental_reload(
        &mut self,
        new_files: &[PathBuf],
        new_stamp: &[(PathBuf, Option<SystemTime>)],
    ) -> Incremental {
        if self.stamp.len() != new_stamp.len()
            || !self
                .stamp
                .iter()
                .zip(new_stamp.iter())
                .all(|((a, _), (b, _))| a == b)
            || self.file_defs.is_empty()
        {
            return Incremental::Reload;
        }
        let mut changed = Vec::new();
        for (i, p) in new_files.iter().enumerate() {
            if new_stamp[i] != self.stamp[i] {
                // A plugin manifest changes what the whole game sees; a
                // WebAssembly plugin's module loads again with the game.
                if p.file_name().is_some_and(|n| n == crate::plugin_manifest::FILE) || p.extension().is_some_and(|e| e == "wasm") {
                    return Incremental::Reload;
                }
                let name = p
                    .strip_prefix(&self.dir)
                    .unwrap_or(p)
                    .to_string_lossy()
                    .replace('\\', "/");
                let text = match self.platform.read_to_string(p) {
                    Ok(t) => t,
                    Err(e) => {
                        self.error = Some(format!("reading {}: {e}", p.display()));
                        self.stamp = new_stamp.to_vec();
                        return Incremental::Done(true);
                    }
                };
                changed.push((name, text));
            }
        }
        if changed.is_empty() {
            return Incremental::Done(false);
        }
        // A file without its `!ys-0` line is code only as part of the whole
        // game (`join_sources`): alone it is data, and would load as nothing.
        if changed.iter().any(|(_, text)| strip_header(text).len() == text.trim_start_matches('\u{feff}').len()) {
            return Incremental::Reload;
        }

        // First pass: inspect all changed files for syntax errors, init changes,
        // or macro changes before mutating the runtime.
        let mut inspected = Vec::with_capacity(changed.len());
        let mut merge_init = false;
        for (name, text) in &changed {
            let info = match file_defs(name, text) {
                Ok(info) => info,
                Err(_) => {
                    let err = match gay_ys_host::compile_spanned(text, name) {
                        Err(e) => e.to_string(),
                        Ok(_) => "compile error".to_string(),
                    };
                    self.error = Some(err);
                    self.stamp = new_stamp.to_vec();
                    return Incremental::Done(true);
                }
            };
            // A changed init keeps the state; its new keys are merged in below.
            if let Some(ref new_shape) = info.init_shape
                && self.init_shape.as_ref() != Some(new_shape)
            {
                merge_init = true;
            }
            if self.file_defs.get(name).map(|d| &d.macros) != Some(&info.macros) {
                crate::note!("[reload] full restart: macro changed in {name}");
                return Incremental::Restart;
            }
            // The plugin's other files may use a name that turned private or
            // public: they are compiled again too.
            if self.file_defs.get(name).map(|d| &d.private) != Some(&info.private) {
                return Incremental::Reload;
            }
            inspected.push((name.clone(), text.clone(), info));
        }

        // Second pass: check removed definitions against live references, evaluate each
        // changed file in place, and unbind unreferenced removed definitions.
        for (name, text, info) in inspected {
            let removed: Vec<String> = self
                .file_defs
                .get(&name)
                .map(|old| {
                    old.defs
                        .iter()
                        .filter(|d| {
                            !old.private.contains(*d)
                                && !info.defs.contains(*d)
                                && !self
                                    .file_defs
                                    .iter()
                                    .any(|(other, od)| other != &name && od.defs.contains(*d) && !od.private.contains(*d))
                        })
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();

            let ysc = self.ys.ysc();
            if !removed.is_empty() {
                let removed_refs: Vec<&str> = removed.iter().map(String::as_str).collect();
                let refs = ysc.find_var_references(&removed_refs);
                if let Some((caller, target)) = refs.first() {
                    crate::note!("[reload] full reload: removed {target} still referenced by {caller}");
                    return Incremental::Reload;
                }
            }
            if let Err(e) = ysc.eval_file(&name, &text) {
                self.error = Some(e.0);
                self.stamp = new_stamp.to_vec();
                return Incremental::Done(true);
            }
            if !removed.is_empty() {
                let removed_refs: Vec<&str> = removed.iter().map(String::as_str).collect();
                ysc.unbind_vars(&removed_refs);
            }
            if let Some(shape) = info.init_shape.clone() {
                self.init_shape = Some(shape);
            }
            self.file_defs.insert(name, info);
        }
        if let Err(e) = self.ys.ysc().check_kernels() {
            self.error = Some(e.0);
            self.stamp = new_stamp.to_vec();
            return Incremental::Done(true);
        }

        self.error = None;
        self.refresh_config_and_shaders();
        self.stamp = new_stamp.to_vec();
        self.good_stamp = self.stamp.clone();
        if self.error.is_none() {
            self.redraw_after_reload(merge_init);
        }
        Incremental::Done(true)
    }

    /// After a reload that kept the state: render it with the new view(), or,
    /// when init changed, first add the keys a fresh init(env) has that the
    /// state lacks (driver.ys `engine-merge-init`), so a new field gets its
    /// first value without losing the rest of the state.
    /// It does the same when the data files changed, as only init sees them.
    pub(super) fn redraw_after_reload(&mut self, merge_init: bool) {
        let data = std::mem::take(&mut self.data_changed);
        let r = if merge_init || data {
            self.run_call(&Call::Fn("engine-merge-init-env", vec![self.env()]), "init")
        } else {
            self.run_step("!ys-0\n=>: engine-redraw()\n", "view")
        };
        if let Err(e) = r {
            // Once the code is fixed, init still has to see the new data.
            self.data_changed = data;
            self.error = Some(e.0);
        }
    }

    /// The files `env.data` is read from, and when each last changed.
    pub(super) fn stamp_data(&self) -> Vec<(PathBuf, Option<SystemTime>)> {
        stamp(&*self.platform, &save::data_files(&*self.platform, &self.dir))
    }

    /// Hot reload: if main.ys, a `src/*.ys`, a plugin's file or a data file
    /// changed (or one was added or removed), take it in and keep the current
    /// state. Returns true when a reload happened.
    pub fn poll_reload(&mut self) -> bool {
        let data = self.poll_data();
        let code = self.poll_code();
        if self.error.is_none() {
            if let Some(e) = &self.data_error {
                self.error = Some(e.clone());
            } else if self.data_changed {
                // Only init sees env.data, so it runs again.
                self.redraw_after_reload(true);
            }
        }
        data || code
    }

    /// Read the data files again when one changed: true when they did. A bad
    /// one stops the game with an error until it is fixed.
    fn poll_data(&mut self) -> bool {
        let new = self.stamp_data();
        if new == self.data_stamp {
            return false;
        }
        self.data_stamp = new;
        if !self.has_state || self.load_failed() {
            // The game never got going: let poll_code load it all.
            self.stamp.clear();
            return false;
        }
        if !self.net.is_null() {
            // An online game's players share their data; a local change
            // waits for the next start.
            return false;
        }
        match save::read_data(&*self.platform, &self.dir) {
            Ok(d) => {
                self.data = d;
                self.data_error = None;
                self.data_changed = true;
                // A bad scene file still stops the game.
                if !self.scene_error {
                    self.error = None;
                }
            }
            Err(e) => {
                let e = format!("{e:#}");
                self.data_error = Some(e.clone());
                self.error = Some(e);
            }
        }
        true
    }

    fn poll_code(&mut self) -> bool {
        let new_files = watched(&*self.platform, &self.dir);
        let new_stamp = stamp(&*self.platform, &new_files);
        if new_stamp == self.stamp {
            return false;
        }
        let old_init = self.init_shape.clone();
        if self.has_state && !self.load_failed() {
            match self.try_incremental_reload(&new_files, &new_stamp) {
                Incremental::Done(changed) => return changed,
                // Compile the whole game again below, keeping the state.
                Incremental::Reload => {}
                Incremental::Restart => {
                    if !self.reset_runtime() {
                        return true;
                    }
                }
            }
        }
        let had_state = self.has_state;
        if let Err(e) = self.load_source() {
            self.error = Some(e.to_string());
            return true;
        }
        if self.error.is_none() {
            if had_state {
                // Re-render the kept state with the new view(), adding new
                // init keys when init changed.
                let merge = self.init_shape.is_some() && self.init_shape != old_init;
                self.redraw_after_reload(merge);
            } else {
                self.start();
            }
        }
        true
    }

    /// A new runtime for a full restart (a macro changed): the state and the
    /// kept states go with the old one.
    pub(super) fn reset_runtime(&mut self) -> bool {
        // The profile goes on in the new runtime, keeping what the old one counted.
        let tracing = self.profile_tracing();
        if self.profiling {
            let kept = self.profile_take_all();
            self.profile_kept = Some(kept);
            // The new runtime counts its ticks from 0.
            self.profile_tick = 0;
        }
        // So do the debugger's breakpoints.
        let debug = self.debug_state();
        let breakpoints = (debug["on"] == true).then(|| debug["breakpoints"].clone());
        self.ys = match Ys::open() {
            Ok(y) => y,
            Err(e) => {
                self.error = Some(e.to_string());
                return false;
            }
        };
        if let Some(ms) = self.time_limit {
            self.ys.set_step_limit(ms);
        }
        self.ysc_keys = YscKeyCache::default();
        self.has_state = false;
        self.frames.clear();
        self.kept.clear();
        self.kept_growth.clear();
        self.kept_base = 0;
        self.measure_skipped = 0;
        self.last_growth = 0;
        self.last_kept = None;
        self.state_cache = None;
        self.file_defs.clear();
        self.init_shape = None;
        if self.profiling {
            let y = self.ys.ysc();
            y.profile(true);
            if tracing {
                y.profile_trace(crate::profiler::TRACE_CALLS);
            }
        }
        if let Some(bps) = breakpoints {
            self.debug(&json!({"breakpoints": bps}));
        }
        true
    }
}
