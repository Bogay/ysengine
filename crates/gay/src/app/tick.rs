//! The window app's ticks: input, local and fast ticks, lobby and restarts, redraws.

use gay_desktop::windowfx::WindowLooks;
use super::*;
use gay_core::sandbox;
use gay_shell::effects::{Effect, content_scale, last};

impl App {
    /// The logical canvas size: the configured one, or for a resizable game
    /// the size the last update saw.
    pub(crate) fn logical(&self) -> (u32, u32) {
        match self.screen {
            Some(s) if self.game.config.resizable => s,
            _ => (self.game.config.width, self.game.config.height),
        }
    }

    /// A window position (physical pixels) in logical canvas coordinates,
    /// for the mouse and touches.
    pub(crate) fn to_canvas(&self, p: winit::dpi::PhysicalPosition<f64>) -> Option<(f32, f32)> {
        let w = self.win.as_ref()?;
        let logical = self.logical();
        let size = (w.surface_config.width, w.surface_config.height);
        let [vx, vy, vw, vh] = gay_render::gpu::viewport(size, logical, self.game.config.scale);
        Some(((p.x as f32 - vx) / vw * logical.0 as f32, (p.y as f32 - vy) / vh * logical.1 as f32))
    }

    /// The `ime` effect: allow the IME while a text widget has the focus,
    /// with its candidate window by the caret (canvas pixels to the window's).
    pub(crate) fn apply_ime(&mut self, v: &Value) {
        let Some(w) = &self.win else { return };
        match gay_desktop::windowfx::parse_ime(v) {
            Ok(None) => gay_desktop::windowfx::ime_off(&*w.window),
            Ok(Some([x, y, cw, ch])) => {
                let logical = self.logical();
                let size = (w.surface_config.width, w.surface_config.height);
                let [vx, vy, vw, vh] = gay_render::gpu::viewport(size, logical, self.game.config.scale);
                let (kx, ky) = (f64::from(vw) / logical.0 as f64, f64::from(vh) / logical.1 as f64);
                gay_desktop::windowfx::ime_at(
                    &*w.window,
                    winit::dpi::PhysicalPosition::new(f64::from(vx) + x * kx, f64::from(vy) + y * ky),
                    winit::dpi::PhysicalSize::new((cw * kx).max(1.0), (ch * ky).max(1.0)),
                );
            }
            Err(m) => gay_formats::note!("{m}"),
        }
    }

    /// Recompute the window's logical size (resizable games), so the next
    /// update sees it.
    pub(crate) fn update_screen(&mut self) {
        let Some(w) = &self.win else { return };
        gay_core::system::set_window((w.surface_config.width, w.surface_config.height));
        let cfg = &self.game.config;
        let screen = cfg.resizable.then(|| {
            let size = (w.surface_config.width, w.surface_config.height);
            gay_render::gpu::resized_logical(size, (cfg.width, cfg.height), cfg.scale, w.window.scale_factor() * self.content_scale)
        });
        if screen != self.input.screen {
            self.input.screen = screen;
            self.input.resized = screen.is_some();
        }
    }

    /// Before an update: when the tick before it had no frame of its own, its
    /// `feedback` canvases are drawn all the same.
    fn feed_canvases(&mut self) {
        let logical = self.logical();
        if let Some(w) = self.win.as_mut().filter(|w| w.gpu.tick != self.game.tick && w.gpu.feeding()) {
            (w.gpu.tick, w.gpu.time) = (self.game.tick, self.game.time());
            w.gpu.advance_canvases(logical, self.game.view.nodes());
        }
    }

    pub(crate) fn tick_once(&mut self, mut input: Value) {
        // The game quit earlier in this step (a catch-up loop): no more updates.
        if self.over() {
            return;
        }
        self.feed_canvases();
        let logical = self.logical();
        let places = host_before(&mut self.hosts, &mut self.game, self.win.as_mut().map(|w| &mut w.gpu), &mut input);
        answer_picks(&self.game, self.win.as_mut().map(|w| &mut w.gpu), logical, &mut input, &mut self.hosts);
        self.game.performance_record(&self.dev.meter.frames, self.dev.meter.gpu_ms());
        // A game that starts may record at once: its buses are there first.
        self.audio.game_started(self.game.starts, &self.game.config.buses);
        self.game.start_sounds(&mut self.audio, &input);
        answer_fs(&mut self.game, self.win.as_mut().map(|w| &mut w.gpu), logical, &mut input);
        self.game.answer_load(&mut input);
        self.game.answer_http(&mut input);
        answer_images(&mut self.game, self.win.as_mut().map(|w| &mut w.gpu), &input);
        self.game.answer_sources(&mut input);
        self.game.answer_notify(&mut input);
        let written = std::mem::take(&mut self.game.assets_written);
        let written = if written.is_empty() { written } else { crate::app::effects::written_assets(&self.hosts, &self.game.files.root, &written) };
        if let Some(w) = self.win.as_mut().filter(|_| !written.is_empty()) {
            w.gpu.invalidate_assets(&written);
        }
        if let Some(t) = &mut self.take {
            if self.hosts.used {
                t.end("a game that hosts others keeps none");
            }
            t.input(&mut input);
        }
        if let Some(f) = &mut self.record {
            let _ = writeln!(f, "{input}");
        }
        if let Some(k) = &mut self.kept {
            k.input(&self.game, &input);
        }
        if let Some(s) = input_screen(&input) {
            self.screen = Some(s);
        }
        let started = Instant::now();
        let tick = self.game.tick;
        let fx = self.game.update(&input);
        host_after(&mut self.hosts, &self.game, self.win.as_mut().map(|w| &mut w.gpu), &input, &fx, &places);
        self.dev.timed_tick(started.elapsed(), self.game.ys_time, self.game.hist_time, self.game.tick);
        if self.game.tick != tick {
            self.dev_snapshot(Some(input));
        }
        self.finish_tick(fx);
    }

    /// `update-again` and `wake-in` effects (#477, #492): one more update
    /// of a turn-based game straight away, or after some seconds. Only for
    /// a live, offline, turn-based game: one that ticks updates anyway, a
    /// replay plays its recorded inputs, and online games run in turns.
    pub(crate) fn schedule(&mut self, fx: &[Value]) {
        if self.game.config.tick_rate != 0 || self.net.is_some() || self.replay.is_some() {
            return;
        }
        for e in fx {
            if let Err(m) = self.clock.schedule(e, native_now()) {
                gay_formats::note!("{m}");
            }
        }
    }

    pub(crate) fn finish_tick(&mut self, fx: Vec<Value>) {
        self.dirty = true;
        if let (Some(t), Some(e)) = (&self.take, &self.game.error) {
            t.report(&self.game, e);
        }
        if let Some(l) = &self.link {
            l.send_messages(&fx);
        }
        if let Some(r) = &mut self.remote {
            r.note(&fx, self.game.tick);
        }
        if let Some(k) = &mut self.kept {
            k.effects(&fx);
        }
        self.schedule(&fx);
        // apply_effects says what is wrong with one that asks for no such zoom.
        if let Some(k) = last(&fx, Effect::ContentScale).and_then(|v| content_scale(v).ok())
            && k != self.content_scale
        {
            self.content_scale = k;
            self.update_screen();
        }
        if let Some(v) = last(&fx, Effect::Ime) {
            self.apply_ime(v);
        }
        for e in fx.iter().filter(|e| matches!(Effect::of(e), Some(Effect::Window | Effect::WindowClose))) {
            self.desk.queue(e);
        }
        // A window-drag of another window: the one it names, or the one
        // under the mouse (`true`).
        let fx: Vec<Value> = fx
            .into_iter()
            .filter(|e| {
                if Effect::of(e) != Some(Effect::WindowDrag) {
                    return true;
                }
                let d = &e["window-drag"];
                let id = d.as_str().map(str::to_string).or_else(|| self.desk.mouse_in.clone());
                match id.as_deref().and_then(|i| self.desk.extras.get(i)) {
                    Some(x) => {
                        if self.replay.is_none() && let Err(err) = x.window.drag_window() {
                            gay_formats::note!("window-drag: {err}");
                        }
                        false
                    }
                    None => true,
                }
            })
            .collect();
        let (window, gpu) = match self.win.as_mut() {
            Some(w) => (Some(w.window.as_ref()), Some(&mut w.gpu)),
            None => (None, None),
        };
        // A game catching up after rejoining plays no one-shot sounds (or
        // rumbles) from the past; voices (an id, or a loop) still start, stop and change.
        let fx: Vec<Value> =
            if self.quiet { fx.into_iter().filter(|e| !gay_desktop::audio::is_one_shot(e) && Effect::of(e) != Some(Effect::Rumble)).collect() } else { fx };
        self.audio.game_started(self.game.starts, &self.game.config.buses);
        // Sounds with `at` are timed from the nominal time of the tick that made them.
        let rate = self.game.config.tick_rate;
        self.audio.set_tick((rate > 0).then(|| self.game.tick as f64 / f64::from(rate)));
        // A replay leaves the clipboard alone, and opens no addresses.
        let live = self.replay.is_none();
        let clip = if live { Some(&mut self.clipboard) } else { None };
        self.agent.effects(&fx);
        if let Some(a) = last(&fx, Effect::AskClose) {
            self.ask_close = a.as_bool().unwrap_or(false);
        }
        // Before a `quit` among the effects closes the game.
        if let Some(t) = &mut self.take {
            for e in fx.iter().filter(|e| Effect::of(e) == Some(Effect::Take)) {
                t.effect(e, &mut self.game);
            }
        }
        // A replay doesn't hold the viewer's mouse: its input comes from the file.
        let fx: Vec<Value> = if self.replay.is_some() {
            fx.into_iter().map(|e| if e.get("cursor").and_then(Value::as_str) == Some("lock") { json!({"cursor": "none"}) } else { e }).collect()
        } else {
            fx
        };
        if !apply_effects(gpu, &fx, window, &mut self.audio, clip, Some(&mut self.gamepads), Some(&mut self.cursors), live) {
            match &mut self.kept {
                // The other end of the link hears it and may start the game again.
                Some(k) => k.quit = true,
                // Leave through the event loop, so the end-of-run output (the
                // --profile table) is printed by run_window.
                None => self.closing = true,
            }
            return;
        }
        self.input.set_locked(self.cursors.locked());
        // Replays only show what the lobby did.
        if self.replay.is_none() {
            for e in fx.iter().filter(|e| Effect::of(e) == Some(Effect::Lobby)) {
                self.lobby_effect(e);
            }
            for e in fx.iter().filter(|e| Effect::of(e) == Some(Effect::PackForget)) {
                // Kept packs are the launcher's: a sandboxed game can't remove them.
                if sandbox::current().is_some_and(|a| !a.all) {
                    gay_formats::note_out!("[pack-forget] not done: a sandboxed game can't remove kept packs");
                } else if let Some(hash) = e["pack-forget"].as_str().filter(|h| runtime_packs::kept_game(h).is_some_and(|d| self.hosts.runs_from(&d))) {
                    gay_formats::note_out!("[pack-forget] not done: {hash} runs a game this one opened (in a viewport or a window); forget it once it is closed");
                } else {
                    runtime_packs::forget(&self.game.dir, e);
                }
            }
        }
    }

    pub(crate) fn can_fast_tick(&mut self) -> bool {
        !self.game.http_waiting()
            && !self.game.sources_waiting()
            && !self.game.notify_waiting()
            && self.link.as_ref().is_none_or(|l| l.inbox.is_empty())
            && self.record.is_none()
            && self.kept.is_none()
            && self.take.as_ref().is_none_or(TakeKeeper::idle)
            && self.net.is_none()
            && self.replay.is_none()
            && !self.hosts.used
            && self.game.init_games.is_empty()
            && self.game.picks.is_empty()
            && !self.game.has_fs_requests()
            && !self.game.has_load_requests()
            && self.lobby.is_none()
            && !self.game.has_scene_edit()
            && !self.close_asked
            && !self.agent.wants_update()
            && self.game.assets_written.is_empty()
    }

    /// The game has quit, or its window closes: it gets no more updates.
    pub(crate) fn over(&self) -> bool {
        self.closing || self.kept.as_ref().is_some_and(|k| k.quit)
    }

    /// Whether something reads the view of every tick: other windows, or `feedback` canvases.
    fn view_wanted(&self) -> bool {
        self.desk.used || self.win.as_ref().is_some_and(|w| w.gpu.feeding())
    }

    /// Make the view of the last tick, when it was left out.
    fn view_now(&mut self) {
        if std::mem::take(&mut self.view_late) {
            self.game.render();
        }
    }

    /// One update of a game played here. `shown` false: another follows before the next picture, so
    /// a plain one leaves out its view (`view_late`).
    pub(crate) fn tick_local(&mut self, dt: f64, shown: bool) {
        if self.over() {
            return;
        }
        self.input.music = self.audio.music_state(dt);
        self.input.levels = self.audio.levels_state();
        if self.can_fast_tick() {
            let shown = shown || self.view_wanted();
            self.feed_canvases();
            if let Some((w, h)) = self.input.screen && w > 0 && h > 0 {
                self.screen = Some((w, h));
            }
            let started = Instant::now();
            let tick = self.game.tick;
            let fx = self.game.update_input_shown(&self.input, dt, shown);
            self.view_late = !shown;
            if fx.iter().any(|e| e.get("game").is_some()) {
                let inp = self.local_input(dt);
                self.input.clear_edges();
                host_after(&mut self.hosts, &self.game, self.win.as_mut().map(|w| &mut w.gpu), &inp, &fx, &[]);
            } else {
                self.input.clear_edges();
            }
            self.dev.timed_tick(started.elapsed(), self.game.ys_time, self.game.hist_time, self.game.tick);
            // The update kept its state for time travel (game.history).
            if self.game.tick != tick {
                self.dev_snapshot_updated();
            }
            self.finish_tick(fx);
        } else {
            // A pick and a hosted game read the last view.
            self.view_now();
            let inp = self.local_input(dt);
            self.input.clear_edges();
            self.tick_once(inp);
        }
    }

    pub(crate) fn lobby_effect(&mut self, e: &Value) {
        let Some(lobby) = &mut self.lobby else {
            gay_formats::note!("[lobby] this game has no relay: start it with --relay ws://HOST:PORT (or set online: {{relay: ..}} in config)");
            return;
        };
        let leave = e.get("lobby").and_then(Value::as_str) == Some("leave");
        if let Some(np) = &self.net {
            // Online, every machine leaves together (they ran the same
            // update), or with `"player" p`, player p alone: the relay
            // frees their seat (an open room goes on without them).
            let who = e.get("player").and_then(Value::as_u64);
            if leave && who.is_none_or(|p| p as usize == np.sync.me()) && np.room.is_some() {
                if who.is_some() {
                    np.client.send(json!({"type": "leave"}));
                }
                self.back_to_lobby(None);
            }
            return;
        }
        lobby.effect(e);
    }

    /// Should closing the window go to the game as input.close rather than
    /// quit? Only when it asked (`ask-close`), runs offline and live, and
    /// can answer: a game stopped by an error, paused in the devtools, or
    /// already asked and not yet updated closes at once, so a broken game
    /// never keeps its window open.
    pub(crate) fn asks_before_close(&self) -> bool {
        self.ask_close
            && !self.close_asked
            && self.net.is_none()
            && self.replay.is_none()
            && self.kept.is_none()
            && !self.dev.paused
            && self.game.error.is_none()
            && !self.game.load_failed()
    }

    /// The local input for an offline update, with input.lobby in a lobby.
    pub(crate) fn local_input(&mut self, dt: f64) -> Value {
        let mut inp = self.input.to_json(dt, self.game.tick);
        if let Some(l) = &self.lobby {
            self.last_lobby = l.snapshot();
            inp["lobby"] = self.last_lobby.clone();
        }
        if let Some(edit) = self.game.take_scene_edit() {
            inp["scene-edit"] = edit;
        }
        if std::mem::take(&mut self.close_asked) {
            inp["close"] = Value::Bool(true);
        }
        if let Some(l) = self.link.as_mut().filter(|l| !l.inbox.is_empty()) {
            inp["from-host"] = Value::Array(std::mem::take(&mut l.inbox));
        }
        self.agent.fill(&mut inp);
        inp
    }

    /// A room the lobby joined has started: restart the game online.
    pub(crate) fn go_online(&mut self, joined: net::Joined, room: String) {
        let Some(seed) = joined.start.get("seed").and_then(Value::as_u64) else {
            gay_formats::note!("[net] start without a seed");
            return;
        };
        let url = match &self.lobby {
            Some(l) => net::room_url(&l.relay, &room),
            None => return,
        };
        if let Some(l) = &mut self.lobby {
            l.close();
            self.game.lobby = l.env(Some(&room));
        }
        // Init sees no slots online; saves still go to the player's own.
        let dir = self.offline_saves.get_or_insert_with(|| std::mem::take(&mut self.game.saves)).dir.clone();
        self.game.saves = Saves::online(dir);
        let players = joined.start.get("players").and_then(Value::as_u64).unwrap_or(2) as usize;
        let net_env = net::net_env(joined.me, players, &joined.start);
        // A spectator never guesses (see run --watch).
        let watching = joined.watching();
        let rollback = rollback_mode(&self.game, &joined.start).map(|w| if watching { 0 } else { w });
        let np = NetPlay::new(joined, url, self.game.config.title.clone(), Some(room.clone()), None, rollback);
        self.game.seed = seed;
        self.game.net = net_env;
        // Back in a match we left: init's settled effects (http) went out the first time.
        self.game.catching_up = np.catching_up();
        self.game.start();
        self.game.catching_up = false;
        if np.watching {
            // The room's name lets others in: the terminal only, not the log.
            println!("[net] watching room {room}: {} players; Escape goes back to the lobby", np.sync.players());
        } else {
            println!(
                "[net] room {room} started: player {} of {}, {} ticks of input delay",
                np.sync.me() + 1,
                np.sync.players(),
                np.sync.delay()
            );
        }
        self.net = Some(np);
        self.restarted();
    }

    /// Leave the online game and restart in the lobby, saying why.
    pub(crate) fn back_to_lobby(&mut self, notice: Option<String>) {
        self.net = None;
        self.dev.net = None;
        if let Some(s) = self.offline_saves.take() {
            let online = std::mem::replace(&mut self.game.saves, s);
            self.game.saves.back_from_online(online);
        }
        self.game.net = Value::Null;
        self.game.seed = time_seed();
        if let Some(l) = &mut self.lobby {
            l.notice = notice;
            self.game.lobby = l.env(None);
        }
        self.game.start();
        self.restarted();
    }

    /// After a restart: a new recording, if one is kept, and a fresh start
    /// for the input and the clock.
    pub(crate) fn restarted(&mut self) {
        if let Some(f) = &mut self.record {
            let head = recording_head(&self.game, &json!(self.game.saves.slots));
            let _ = f.set_len(0).and_then(|_| f.rewind()).and_then(|_| writeln!(f, "{head}"));
        }
        self.input.forget_edges();
        self.clock.behind = 0.0;
        self.dev_snapshot(None);
    }

    /// A replay starts from the files as they are now, so a take ends when they change.
    fn end_take(&mut self) {
        if let Some(t) = &mut self.take {
            t.end("the game's files changed while it ran: restart it for a new take");
        }
    }

    /// Take in the game's files that changed (hot reload).
    pub(crate) fn look_for_changes(&mut self) {
        self.last_reload_check = Instant::now();
        let mut reloaded = false;
        if self.game.poll_scenes() {
            reloaded = true;
            self.end_take();
            self.dirty = true;
            gay_formats::note_out!("[reload] scenes");
        }
        self.game.poll_watches();
        if self.game.poll_reload() {
            reloaded = true;
            self.end_take();
            self.dirty = true;
            gay_formats::note_out!("[reload] code");
            self.reported_draw.clear(); // report again after an edit
            self.audio.reload();
            self.cursors.reload();
            if let Some(w) = &mut self.win {
                w.gpu.reload_assets();
                w.window.set_title(&self.game.config.title);
                w.window.set_window_icon(self.game.config.icon.as_ref().and_then(|n| gay_desktop::windowfx::window_icon(&self.game.dir.join("assets"), n)));
                if self.game.config.fullscreen != self.cfg_fullscreen {
                    set_fullscreen(&*w.window, self.game.config.fullscreen);
                }
            }
            self.cfg_fullscreen = self.game.config.fullscreen;
            self.update_screen();
        }
        if let Some(k) = self.kept.as_mut().filter(|_| reloaded) {
            k.reloaded = true;
            k.look(&self.game);
        }
    }

    pub(crate) fn step(&mut self) {
        if self.closing {
            return;
        }
        let now = Instant::now();
        let passed = self.clock.look(native_now());
        // Online play, sent steps and replays take at most this much in one go.
        let elapsed = passed.min(0.25);

        if self.game.poll_dialogs() | self.game.finish_sounds(&mut self.audio) {
            self.dirty = true;
        }
        // The launcher's requests, answered even while the game is stopped by an error.
        let held = self.link_step() | self.remote_step(elapsed);
        self.agent_step();
        if now - self.last_reload_check > Duration::from_millis(300) {
            self.look_for_changes();
        }
        if self.game.error.is_some() {
            if self.game.error != self.reported_error {
                self.dirty = true;
                let e = self.game.error.as_deref().unwrap_or("");
                gay_formats::note!("{e}");
                if self.bundled {
                    let log = gay_desktop::crash::write("the game stopped with a YS error", e);
                    if let Some(p) = &log {
                        gay_formats::note!("crash log: {}", p.display());
                    }
                    self.player_error = Some(gay_desktop::crash::player_error_text(e, log.as_deref()));
                }
                self.reported_error = self.game.error.clone();
            }
            return;
        }
        self.reported_error = None;
        self.player_error = None;
        if self.crash_test.is_some_and(|t| self.game.tick >= t) {
            panic!("GAY_ENGINE_CRASH_TEST: a test panic at tick {}", self.game.tick);
        }
        if !self.wallpaper {
            self.gamepads.poll(&mut self.input.pads);
        }
        if self.desk.used
            && let Some(w) = &self.win
        {
            self.input.desk_changed |= self.desk.changed;
            // Windows closed since an update last ran are kept for it.
            let unread = self.input.desk.as_mut().and_then(|d| d.remove("window-closed"));
            self.input.desk = self.desk.input(&*w.window);
            if let (Some(Value::Array(mut was)), Some(d)) = (unread, self.input.desk.as_mut()) {
                if let Some(Value::Array(now)) = d.remove("window-closed") {
                    was.extend(now);
                }
                d.insert("window-closed".into(), Value::Array(was));
            }
            self.input.mouse_window = self.desk.mouse_in.clone();
        }
        // The debugger holds the game at a stop until a step or continue.
        if held || self.dev.paused || self.game.debug_paused() {
            return;
        }

        if self.net.is_none()
            && let Some((joined, room)) = self.lobby.as_mut().and_then(net::Lobby::poll) {
            self.go_online(joined, room);
        }
        if self.net.is_some() {
            self.net_step(elapsed);
            return;
        }
        let rate = self.game.config.tick_rate;
        if self.replay.is_some() {
            // Replays feed recorded inputs at the game's own pace
            // (turn-based recordings advance about 4 turns per second).
            self.clock.behind += elapsed;
            let per = if rate == 0 { 0.25 } else { 1.0 / rate as f64 };
            while self.clock.behind >= per {
                self.clock.behind -= per;
                let Some(inp) = self.replay.as_mut().and_then(|q| q.pop_front()) else { break };
                self.tick_once(inp);
            }
            return;
        }
        if rate == 0 {
            // Turn-based: one update per input event, and one to answer picks
            // and fs requests.
            let lobby_moved = self.lobby.as_ref().is_some_and(|l| l.snapshot() != self.last_lobby);
            let asked = !self.game.picks.is_empty()
                || self.game.has_fs_requests()
                || self.game.has_load_requests()
                || self.game.http_waiting()
                || self.game.sources_waiting()
                || self.game.notify_waiting()
                || self.link.as_ref().is_some_and(|l| !l.inbox.is_empty())
                || self.take.as_ref().is_some_and(TakeKeeper::answered)
                || (self.hosts.used && self.hosts.answered())
                || self.agent_wants_update();
            let woke = self.input.wakes(self.game.config.wake_mouse) || self.close_asked;
            // init's update-again and wake-in.
            if !self.game.init_wake.is_empty() {
                let w = std::mem::take(&mut self.game.init_wake);
                self.schedule(&w);
            }
            // update-again (at most about 60 a second in a row) and wake-in.
            if let Some(woke) = self.clock.turn(woke || lobby_moved || self.game.has_scene_edit() || asked) {
                self.input.woke = woke.name();
                self.tick_local(0.0, true);
            }
            return;
        }
        let dt = 1.0 / rate as f64;
        self.clock.behind += passed;
        while let Some(began) = self.clock.tick(dt) {
            self.input.tick_at = Some(began);
            let started = Instant::now();
            let shown = !self.clock.more(dt);
            self.tick_local(dt, shown);
            self.clock.took(started.elapsed());
        }
        self.view_now();
        self.input.tick_at = None;
    }
}

/// Bring the renderer up to the game as it is now: its shaders, its particles and what the games
/// it hosts drew.
pub(crate) fn ready(gpu: &mut gay_render::gpu::Gpu, hosts: &mut host::Hosts, game: &Game, vfx_quality: Option<f64>) {
    if hosts.used {
        hosts.sync(gpu);
    }
    for p in gpu.set_shaders(&hosts.shaders(&game.shaders)) {
        gay_formats::note!("{p}");
    }
    gpu.set_particles(&hosts.particles(&game.particles));
    gpu.vfx_quality = vfx_quality.or(game.config.vfx_quality).unwrap_or(1.0);
    gpu.time = game.time();
    gpu.tick = game.tick;
}

impl App {
    pub(crate) fn redraw(&mut self) {
        if self.closing {
            return;
        }
        let logical = self.logical();
        let Some(w) = &mut self.win else { return };
        w.gpu.scaling = self.game.config.scale;
        w.gpu.linear = self.game.config.linear;
        if let Some(p) = w.gpu.set_hdr(self.game.config.hdr) {
            gay_formats::note!("{p}");
        }
        if self.game.config.looks != w.looks {
            self.game.config.looks.apply(&w.looks, &*w.window);
            w.looks = gay_desktop::windowfx::Looks { transparent: w.looks.transparent, ..self.game.config.looks };
        }
        w.gpu.set_font_fallbacks(&self.game.config.font_fallbacks);
        video_pictures(&mut self.game, Some(&mut w.gpu), false);
        let frame = match w.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t) | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            _ => {
                w.surface.configure(&w.gpu.device, &w.surface_config);
                // No frame this time: try again on the next wake, or an
                // idle game would show a stale picture until an event.
                self.dirty = true;
                return;
            }
        };
        let view = frame.texture.create_view(&Default::default());
        let size = (w.surface_config.width, w.surface_config.height);
        ready(&mut w.gpu, &mut self.hosts, &self.game, self.vfx_quality);
        self.dev.meter.frames.set_rate(self.game.config.tick_rate);
        self.dev.frame();
        self.dev.gpu_frame(w.gpu.gpu_timing(), w.gpu.gpu_ms());
        let scale = gay_render::gpu::viewport(size, logical, w.gpu.scaling)[2] / logical.0 as f32;
        let ui = w.window.scale_factor().round().max(1.0) as f32;
        if self.dev.wants_state(self.game.tick) {
            let tick = self.game.tick;
            self.dev.show_state(self.game.state(), tick);
        }
        if self.dev.overlay {
            self.dev.mem = gay_ys_host::memory::overlay(&self.game.mem);
        }
        w.gpu.hud = self.dev.hud(self.game.tick, self.game.view.nodes(), logical, scale, ui);
        let net_problem = self.net.as_ref().and_then(NetPlay::problem);
        let problems = w.gpu.render(
            &view,
            size,
            logical,
            self.game.config.background,
            self.game.view.nodes(),
            self.player_error.as_deref().or(self.game.error.as_deref()).or(net_problem.as_deref()),
        );
        for p in problems.into_iter().take(3) {
            if self.reported_draw.insert(p.clone()) {
                gay_formats::note!("draw: {p}");
            }
        }
        w.gpu.queue.present(frame);
        // A shader still being built was left out: look again soon.
        self.dirty |= w.gpu.waits_for_pipelines();
        self.desk.present(&mut w.gpu);
    }
}

impl App {
    /// A launched game's requests from its launcher (src/window_link.rs):
    /// answer them. True while the launcher holds it paused.
    pub(crate) fn link_step(&mut self) -> bool {
        let Some(l) = &mut self.link else { return false };
        for ask in l.poll() {
            match ask {
                window_link::Ask::State(paths) => {
                    let st = match &paths {
                        Some(p) => self.game.state_paths(p),
                        None => self.game.state().clone(),
                    };
                    window_link::reply(&json!({"state": st, "tick": self.game.tick}));
                }
                window_link::Ask::Close => {
                    gay_formats::note_out!("[launch] closed by the launcher");
                    self.closing = true;
                }
            }
        }
        let l = self.link.as_ref().is_some_and(|l| l.held);
        if !l {
            self.dirty |= self.link.as_ref().is_some_and(|l| !l.inbox.is_empty());
        }
        l || self.closing
    }
}
