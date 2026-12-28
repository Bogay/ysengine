//! Effects that wait for an answer (fs, load, http, sources, notify, secrets), saves and physics.

use super::*;

impl Game {
    /// Keep the `fs` effects among fx for the next input; returns the rest.
    pub(super) fn take_fs(&mut self, fx: Vec<Value>) -> Vec<Value> {
        let (reqs, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(crate::files::is_effect);
        if !reqs.is_empty() && !self.net.is_null() {
            crate::note!("[fs] files are off in online games: {} request(s) dropped", reqs.len());
            return rest;
        }
        self.fs_requests = reqs;
        rest
    }

    /// Keep the `load` effects among fx (`{"load": "slot"}`) for the next
    /// input; returns the rest. Online they are dropped: every machine
    /// would have to hold the same slots, and rolled-back ticks must not
    /// read them.
    pub(super) fn take_load(&mut self, fx: Vec<Value>) -> Vec<Value> {
        let (reqs, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(|e| e.get("load").is_some());
        if reqs.is_empty() {
            return rest;
        }
        if !self.net.is_null() {
            crate::note!("[load] saves are off in online games: {} request(s) dropped", reqs.len());
            return rest;
        }
        for r in &reqs {
            match r.get("load").and_then(Value::as_str).filter(|s| crate::save_slot::valid_slot(s)) {
                // Once per slot: a hosted game's requests are never answered.
                Some(slot) => if !self.load_requests.iter().any(|s| s == slot) { self.load_requests.push(slot.to_string()) },
                None => crate::note!("load: wants a slot name (letters, digits, - and _), got {}", r["load"]),
            }
        }
        rest
    }

    /// Are `load` requests waiting for the next input?
    pub fn has_load_requests(&self) -> bool {
        !self.load_requests.is_empty()
    }

    /// Answer the waiting `load` requests as input.load, `{slot: data}`
    /// (nil for an empty slot). It reads the slots in memory, which every
    /// `save` has already changed, so a replay (which starts from the
    /// recording's slots and applies its saves in memory) gets the same
    /// answers; an input that already has load keeps it.
    pub fn answer_load(&mut self, input: &mut Value) {
        if self.load_requests.is_empty() || !input.is_object() {
            return;
        }
        let slots = std::mem::take(&mut self.load_requests);
        if input.get("load").is_none() {
            let m: Map<String, Value> = slots.into_iter().map(|s| (s.clone(), self.saves.slots.get(&s).cloned().unwrap_or(Value::Null))).collect();
            input["load"] = Value::Object(m);
        }
    }

    /// Take the `http` effects among fx (crates/gay-http); returns the rest.
    /// Online, `settled` says the tick can't run again (init, a lockstep
    /// update): its requests go out now. A rollback tick (`advance`) keeps
    /// them in the list, for `commit_saves` once the tick is confirmed.
    pub(super) fn take_http(&mut self, fx: Vec<Value>, settled: bool) -> Vec<Value> {
        if self.net.is_null() {
            return self.http.take(fx, &self.config.http);
        }
        if settled { self.send_online_http(fx) } else { fx }
    }

    /// Take the `source` effects among fx (crates/gay-core/src/plugin_sources.rs); returns
    /// the rest. Online games don't call sources (each machine would get its
    /// own answer at its own tick): they are dropped.
    pub(super) fn take_sources(&mut self, fx: Vec<Value>) -> Vec<Value> {
        if self.platform.page() {
            return fx;
        }
        if self.net.is_null() {
            return self.sources.take(fx);
        }
        let (asks, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(crate::plugin_sources::is_effect);
        if !asks.is_empty() {
            crate::note!("[source] sources are off in online games: {} dropped", asks.len());
        }
        rest
    }

    /// Take the `video` effects among fx (crates/gay-core/src/videos.rs) and play
    /// them; returns the rest. Every machine of an online game plays them
    /// alike, on the shared tick clock.
    pub(super) fn take_videos(&mut self, fx: Vec<Value>) -> Vec<Value> {
        if self.platform.page() || !fx.iter().any(crate::videos::is_effect) {
            return fx;
        }
        let assets = GameAssets { platform: self.platform.as_ref(), dir: &self.dir };
        self.videos.take(fx, &assets)
    }

    /// The pictures of the playing videos to draw now (their frames, when
    /// they changed), by video id: the renderer takes each as an image of
    /// that name. `exact`: wait for each frame (`shot`, `movie`); a window
    /// draws the newest one ready.
    pub fn video_pictures(&mut self, exact: bool) -> Vec<(String, gay_ys_host::plugins::picture::Picture)> {
        let assets = GameAssets { platform: self.platform.as_ref(), dir: &self.dir };
        self.videos.reopen(&assets);
        self.videos.pictures(exact)
    }

    /// The pictures of videos that stopped since the last call (a stop, a
    /// restart, time travel back to before they played): the renderer
    /// forgets them.
    pub fn video_drops(&mut self) -> Vec<String> {
        self.videos.take_dropped()
    }

    /// Take the `notify` effects among fx (src/notify.rs); returns the rest.
    /// Online games drop them: every machine runs every player's update.
    pub(super) fn take_notify(&mut self, fx: Vec<Value>) -> Vec<Value> {
        if self.platform.page() {
            return fx;
        }
        if self.net.is_null() {
            return self.notify.take(fx, &self.config.title, &self.config.app_id);
        }
        let (asks, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(crate::notify::is_effect);
        if !asks.is_empty() {
            crate::note!("[notify] notifications are off in online games: {} dropped", asks.len());
        }
        rest
    }

    /// Keep the secrets of the `secret` effects among fx (crates/gay-http,
    /// crates/gay-desktop/src/secrets.rs); returns the rest. Only an interactive run keeps them:
    /// a replay, `shot` or `test` runs the effects without touching the
    /// player's store, and online games have none.
    pub(super) fn take_secrets(&mut self, fx: Vec<Value>) -> Vec<Value> {
        let (sets, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(crate::http::is_secret_effect);
        if sets.is_empty() {
            return rest;
        }
        if !self.net.is_null() {
            crate::note!("[secret] secrets are off in online games: {} dropped", sets.len());
            return rest;
        }
        if !self.http.live {
            // init runs before a run turns live (use_secrets): keep its
            // secrets for then. Other runs never keep any.
            if self.tick == 0 {
                self.init_secrets.extend(sets);
            }
            return rest;
        }
        self.keep_secrets(&sets);
        rest
    }

    /// Keep the secrets of these `secret` effects (the store writes them out).
    pub(super) fn keep_secrets(&mut self, sets: &[Value]) {
        for e in sets {
            let kept = crate::http::secret_effect(e).and_then(|(name, change)| self.http.secrets.change(name, change));
            if let Err(err) = kept {
                crate::note!("[secret] {err}");
            }
        }
        if std::mem::take(&mut self.secrets_in_memory) {
            crate::note!("[secret] no user data folder: the secrets last until the game closes");
        }
    }

    /// An interactive run: the game's secrets are kept in `store`
    /// (crates/gay-desktop/src/secrets.rs; None: in memory, until the game closes).
    pub fn use_secrets(&mut self, store: Option<Box<dyn crate::http::SecretStore>>) {
        match store {
            Some(s) => self.http.secrets = s,
            None => self.secrets_in_memory = true,
        }
        let init = std::mem::take(&mut self.init_secrets);
        if !init.is_empty() {
            self.keep_secrets(&init);
        }
    }

    /// Online: send the `http` effects among fx, those whose `"from"` player
    /// (default 0) is this machine, and drop them on the others. The answer
    /// goes to nobody: it would reach one machine only and desync the game.
    pub(super) fn send_online_http(&mut self, fx: Vec<Value>) -> Vec<Value> {
        let (reqs, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(crate::http::is_effect);
        let me = self.net.get("me").and_then(Value::as_u64);
        for e in &reqs {
            let from = match e.get("from") {
                None | Some(Value::Null) => Some(0),
                Some(f) => f.as_u64().or_else(|| {
                    crate::note!("[http] {}: \"from\" wants a player number (0 is the first), got {f}", crate::http::request_id(e));
                    None
                }),
            };
            if from.is_some() && from == me && !self.catching_up {
                self.http.send_unanswered(e, &self.config.http);
            }
        }
        rest
    }

    /// Is an `http` answer waiting for the next input? (Sends queued
    /// requests first.)
    pub fn http_waiting(&mut self) -> bool {
        self.http.waiting()
    }

    /// Put the `http` answers that came back into input.http (a replayed
    /// input keeps its recorded ones).
    pub fn answer_http(&mut self, input: &mut Value) {
        self.http.answer(input);
    }

    /// Is a `source` answer or stream event waiting for the next input?
    pub fn sources_waiting(&mut self) -> bool {
        self.sources.waiting()
    }

    /// Put the `source` answers and events into input.sources (a replayed
    /// input keeps its recorded ones).
    pub fn answer_sources(&mut self, input: &mut Value) {
        self.sources.answer(input);
    }

    /// Is the `notify` effect's `ask` answer waiting for the next input?
    pub fn notify_waiting(&mut self) -> bool {
        self.notify.waiting()
    }

    /// Put the `notify` answer into input.notify (a replayed input keeps its
    /// recorded one).
    pub fn answer_notify(&mut self, input: &mut Value) {
        self.notify.answer(input);
    }

    /// Are `fs` requests waiting for the next input?
    pub fn has_fs_requests(&self) -> bool {
        !self.fs_requests.is_empty() || !self.fs_events.is_empty()
    }

    /// Did a watched file change (an fs `watch`)? The change waits for the
    /// next input's fs. Returns true when one did.
    pub fn poll_watches(&mut self) -> bool {
        match self.files.poll_watches() {
            Some(events) => {
                self.fs_events.extend(events);
                true
            }
            None => false,
        }
    }

    /// Did the player close a dialog (`fs` save-as, offer, open-file)? Its
    /// answer waits for the next input's fs. Cheap: call it every frame.
    pub fn poll_dialogs(&mut self) -> bool {
        let closed = self.dialogs.poll();
        let any = !closed.is_empty();
        self.fs_events.extend(closed);
        any
    }

    /// When the game asks for `engine://performance.json` and its config lets
    /// it, make the record from the times the shell keeps (`gpu_ms`:
    /// `Meter::gpu_ms`). Call it before `answer_fs`.
    pub fn performance_record(&mut self, frames: &gay_ys_host::frames::FrameHistory, gpu_ms: Option<Option<f64>>) {
        let asked = |r: &Value| r.get("path").and_then(Value::as_str) == Some(crate::fs_check::PERFORMANCE);
        if !self.config.performance_record || !self.fs_requests.iter().any(asked) {
            return;
        }
        let about = gay_ys_host::record::About {
            engine: crate::version::VERSION,
            title: &self.config.title,
            version: self.config.version.as_deref(),
            platform: self.platform.name(),
            tick_rate: self.config.tick_rate,
            gpu_ms,
            state_bytes: self.state_bytes(),
            heap_bytes: gay_ys_host::gay_ys::mem::live(),
        };
        self.files.performance = Some(gay_ys_host::record::record(&about, frames).to_string());
    }

    /// Answer the waiting `fs` requests as input.fs. An input that already
    /// has fs (a replay) keeps its recorded answers: replays never touch
    /// the files again.
    pub fn answer_fs(&mut self, input: &mut Value) {
        self.answer_fs_with(input, &mut crate::files::no_pictures)
    }

    /// Does answering the waiting `fs` requests into `input` save the whole
    /// picture (a `write` with `"screen" true`)?
    pub fn saves_screen(&self, input: &Value) -> bool {
        input.is_object() && input.get("fs").is_none() && self.fs_requests.iter().any(|r| self.files.writes_screen(r))
    }

    /// Does answering `input` save a canvas, that is, a `write` or `save-as` of one?
    pub fn saves_canvas(&self, input: &Value) -> bool {
        input.is_object() && input.get("fs").is_none() && self.fs_requests.iter().any(|r| r.get("canvas").is_some())
    }

    /// `answer_fs`, reading canvases and the screen back with `pictures` for
    /// a `write` or `save-as` of one.
    pub fn answer_fs_with(&mut self, input: &mut Value, pictures: &mut crate::files::Pictures<'_>) {
        if (self.fs_requests.is_empty() && self.fs_events.is_empty()) || !input.is_object() {
            return;
        }
        let reqs = std::mem::take(&mut self.fs_requests);
        let events = std::mem::take(&mut self.fs_events);
        if input.get("fs").is_none() {
            // Dialogs answer in a later input, once the player chose (a bad
            // request at once, with the error). Outside a live run nothing
            // answers them: a replay's recording brings the player's answer.
            let (dialogs, mut reqs): (Vec<Value>, Vec<Value>) = reqs.into_iter().partition(crate::fs_check::is_dialog);
            // So do the recordings of a bus: a stop had no answer of its own.
            if self.files.access == crate::files::Access::Read && (mode() == "replay" || self.recorded) {
                reqs.retain(|r| !crate::fs_check::is_sound(r));
            }
            let mut failed = Map::new();
            for r in dialogs {
                let id = crate::files::request_id(&r);
                if self.files.access == crate::files::Access::Read {
                    if mode() != "replay" && !self.recorded {
                        crate::note!("[fs] {}: only a live run asks the player; the request waits unanswered", r["fs"].as_str().unwrap_or("fs"));
                    }
                    continue;
                }
                match self.files.dialog_job(&r, pictures) {
                    Ok(job) => self.dialogs.start(id, job, &*self.platform),
                    Err(e) => {
                        failed.insert(id, json!({ "error": e }));
                    }
                }
            }
            let mut fs = match self.files.answer_with(&reqs, pictures) {
                Value::Object(m) => m,
                _ => Map::new(),
            };
            for r in &reqs {
                if fs.get(&crate::files::request_id(r)).is_some_and(|a| a.get("error").is_none()) {
                    self.assets_written.extend(crate::files::written_paths(r));
                }
            }
            self.files.performance = None;
            fs.extend(failed);
            // A change wins over the watch's own "ok" in the same input.
            fs.extend(events);
            if !fs.is_empty() {
                input["fs"] = Value::Object(fs);
            }
        }
    }

    /// Save effects are handled here, so restarts see the new slots. Returns
    /// the other effects.
    pub(super) fn apply_saves(&mut self, fx: Vec<Value>) -> Vec<Value> {
        let (saves, rest): (Vec<Value>, Vec<Value>) = fx.into_iter().partition(|e| e.get("save").is_some() || e.get("_save").is_some());
        for e in &saves {
            match self.saves.apply(e) {
                Ok(slot) => self.platform.saved(&slot, self.saves.slots.get(&slot)),
                Err(err) => crate::note!("{err:#}"),
            }
        }
        rest
    }

    /// Apply the physics effects among fx to the world, and return them.
    pub(super) fn apply_physics(&mut self, fx: &[Value]) -> Vec<Value> {
        let pfx: Vec<Value> = fx.iter().filter(|e| Physics::is_effect(e)).cloned().collect();
        for p in self.physics.apply(&pfx) {
            crate::note!("{p}");
        }
        pfx
    }
}

/// A game's assets/ folder, for the `video` effect.
struct GameAssets<'a> {
    platform: &'a dyn crate::platform::Platform,
    dir: &'a std::path::Path,
}

impl crate::videos::Assets for GameAssets<'_> {
    fn read(&self, name: &str) -> std::io::Result<Vec<u8>> {
        self.platform.read(&self.dir.join("assets").join(name))
    }
    fn has(&self, name: &str) -> bool {
        self.platform.is_file(&self.dir.join("assets").join(name))
    }
}
