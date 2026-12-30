//! `gay run --remote URL`: the editor's requests over the link (src/remote/).

#[allow(unused_imports)]
use super::*;
use crate::remote::{Kept, Restart, Steps};
use gay_render::host_input::{MOST_AGAIN, again_after, fill_input, has_edge};

/// The time between two paced steps that the second one makes up for, in updates: they are one
/// run for who watches.
const CATCH_UP: f64 = 4.0;

impl App {
    /// Answer the editor's requests. True while the editor holds the game
    /// paused.
    pub(crate) fn remote_step(&mut self, elapsed: f64) -> bool {
        let Some(r) = &mut self.remote else { return false };
        let was_held = r.held();
        let requests = r.poll();
        // What was kept for a link goes with it.
        let link = r.link();
        self.kept.take_if(|k| Some(k.link) != link);
        if self.kept.as_ref().is_some_and(Kept::full) {
            r.set_held(true);
        }
        self.paced_step(elapsed);
        for req in requests {
            if self.kept.is_some() {
                self.look_for_changes();
            }
            let Some(r) = &mut self.remote else { break };
            let extra = match crate::remote::answer(&mut self.game, &mut self.dev.meter.frames, r, &req) {
                crate::remote::Ask::Close => continue,
                crate::remote::Ask::Reply(extra) => extra,
                crate::remote::Ask::Files(files) => {
                    // Laid over the folder: the next look for changes reloads them.
                    let mut extra = serde_json::Map::new();
                    match self.remote_files.as_ref().map(|o| o.set(&files)) {
                        Some(Ok(_)) => self.last_reload_check = Instant::now() - Duration::from_secs(1),
                        Some(Err(e)) => {
                            extra.insert("problem".into(), json!(format!("files: {e}")));
                        }
                        None => {
                            extra.insert("problem".into(), json!("files: this game takes no files"));
                        }
                    }
                    extra
                }
                crate::remote::Ask::Shot(width) => self.remote_shot(width),
                crate::remote::Ask::Restart(how) => self.remote_restart(how),
                crate::remote::Ask::Hash => {
                    let hash = self.remote_hash();
                    [("hash".to_string(), json!(hash))].into_iter().collect()
                }
                crate::remote::Ask::Step(n) => {
                    for _ in 0..n {
                        if self.closing || self.game.error.is_some() || self.game.debug_paused() {
                            break;
                        }
                        let dt = match self.game.config.tick_rate {
                            0 => 0.0,
                            rate => 1.0 / rate as f64,
                        };
                        self.tick_local(dt, true);
                    }
                    self.dirty = true;
                    Default::default()
                }
                crate::remote::Ask::StepOn(mut steps) => {
                    if let Some(k) = &mut self.kept {
                        k.wait_for(steps.until);
                        if steps.pace && self.game.config.tick_rate > 0 {
                            let gap = k.ended.elapsed().as_secs_f64() * f64::from(self.game.config.tick_rate);
                            self.clock.behind = gap.min(CATCH_UP) / f64::from(self.game.config.tick_rate);
                            // It replies when they have run (`paced_step`).
                            k.paced = Some(steps);
                            continue;
                        }
                    }
                    while self.run_sent(&mut steps) {}
                    self.sent_ran(&steps)
                }
            };
            self.remote_reply(extra);
        }
        let held = self.remote.as_ref().is_some_and(crate::remote::Remote::held);
        if was_held && !held {
            // The device's own input again: not what was pressed while it was held.
            self.input.forget_edges();
            self.clock.behind = 0.0;
        }
        held
    }

    fn remote_reply(&mut self, mut extra: serde_json::Map<String, Value>) {
        if let Some(k) = &mut self.kept {
            k.tell(&self.game, &mut extra);
            if let Some(left) = self.clock.wake_left(native_now()) {
                extra.insert("wake-in".into(), json!(left));
            }
        }
        let paused = self.dev.paused;
        let Some(r) = &mut self.remote else { return };
        let playing = !r.held() && !paused;
        let reply = crate::remote::reply(&self.game, r, playing, extra);
        r.reply(reply);
    }

    fn remote_restart(&mut self, how: Restart) -> serde_json::Map<String, Value> {
        let mut extra = serde_json::Map::new();
        if self.net.is_some() || self.lobby.is_some() {
            extra.insert("problem".into(), json!("restart: not in an online game"));
            return extra;
        }
        if let Some(seed) = how.seed {
            self.game.seed = seed;
        }
        let link = self.remote.as_mut().filter(|_| how.record).and_then(|r| {
            r.set_held(true);
            r.link()
        });
        if link.is_some() {
            // Each start is from the player's own slots, and what the game saves stays in memory.
            let slots = self.own_slots.get_or_insert_with(|| self.game.saves.slots.clone()).clone();
            self.game.saves = Saves::memory(slots);
            self.game.files.access = gay_core::files::Access::Read;
            self.game.notify.mode = gay_core::notify::Mode::Quiet;
            crate::host_answers::set_live(&mut self.game, how.live);
        }
        self.clock.clear_again();
        self.clock.clear_wake();
        self.kept = None;
        self.game.start();
        self.restarted();
        self.kept = link.map(|l| Kept::new(&self.game, l));
        self.dirty = true;
        extra
    }

    fn remote_hash(&mut self) -> Option<i64> {
        match &mut self.kept {
            Some(k) => k.hash(&mut self.game),
            None => self.game.state_hash(0, None),
        }
    }

    /// Run what is due of the step that goes at the game's own speed, and reply after its last update.
    fn paced_step(&mut self, elapsed: f64) {
        let Some(mut steps) = self.kept.as_mut().and_then(|k| k.paced.take()) else { return };
        self.clock.behind += elapsed;
        let mut going = true;
        while going && self.clock.behind > 0.0 {
            let per = match self.game.config.tick_rate {
                0 => 0.0,
                rate => 1.0 / f64::from(rate),
            };
            if self.clock.behind < per {
                break;
            }
            self.clock.behind -= per;
            going = self.run_sent(&mut steps);
        }
        if going && !steps.inputs.is_empty() {
            if let Some(k) = &mut self.kept {
                k.paced = Some(steps);
            }
            return;
        }
        self.clock.behind = 0.0;
        if let Some(k) = &mut self.kept {
            k.ended = Instant::now();
        }
        let extra = self.sent_ran(&steps);
        self.remote_reply(extra);
    }

    /// After the updates of a sent step: what its reply says of them.
    fn sent_ran(&mut self, steps: &Steps) -> serde_json::Map<String, Value> {
        // What was pressed on the device meanwhile is not part of these updates.
        self.input.forget_edges();
        self.clock.clear_again();
        self.dirty = true;
        let mut extra = serde_json::Map::new();
        extra.insert("done".into(), json!(steps.done));
        if steps.hash {
            extra.insert("hash".into(), json!(self.remote_hash()));
        }
        extra
    }

    /// Run the next input of a sent step. False when there is none, or the game takes no more.
    fn run_sent(&mut self, steps: &mut Steps) -> bool {
        if self.over() || self.game.error.is_some() || self.game.debug_paused() {
            return false;
        }
        let Some(mut input) = steps.inputs.pop_front() else { return false };
        steps.done += 1;
        for again in 0..=MOST_AGAIN {
            let rate = self.game.config.tick_rate;
            let dt = if rate == 0 { 0.0 } else { 1.0 / f64::from(rate) };
            fill_input(&mut input, dt, self.game.tick);
            let turns = rate == 0 && !steps.exact;
            if !steps.exact {
                self.complete(&mut input, dt);
                if turns && again == 0 && self.clock.wake_left(native_now()).is_some() && !has_edge(&input) {
                    input["woke"] = json!("timer");
                }
                self.clock.clear_wake();
            }
            self.clock.clear_again();
            let next = again_after(&input);
            self.tick_once(input);
            if self.over() || self.game.error.is_some() || self.game.debug_paused() || self.kept.as_ref().is_some_and(Kept::answered) {
                return false;
            }
            if !turns || !self.clock.again() {
                break;
            }
            input = next;
        }
        true
    }

    /// What a sent input leaves out of what the window itself knows: its size, the music's place, a
    /// scene edit.
    fn complete(&mut self, input: &mut Value, dt: f64) {
        if let Some(edit) = self.game.take_scene_edit() {
            input["scene-edit"] = edit;
        }
        if let Some((w, h)) = self.input.screen
            && input.get("screen").is_none()
        {
            input["screen"] = json!({"width": w, "height": h});
        }
        if let Some(m) = self.audio.music_state(dt)
            && input.get("music").is_none()
        {
            input["music"] = json!(m);
        }
        if let Some(l) = self.audio.levels_state()
            && input.get("audio").is_none()
        {
            input["audio"] = gay_core::input::levels_json(&l);
        }
    }

    /// The game's picture now, for the editor: `{"shot" {"png" base64 "size"
    /// [w h] "tick" t}}`, at most `width` pixels wide and never bigger than
    /// the game draws (`size` is the game's own).
    pub(crate) fn remote_shot(&mut self, width: u32) -> serde_json::Map<String, Value> {
        use base64::Engine as _;
        let mut extra = serde_json::Map::new();
        let logical = self.logical();
        let Some(w) = &mut self.win else {
            extra.insert("problem".into(), json!("shot: no window yet"));
            return extra;
        };
        let k = (f64::from(width) / f64::from(logical.0.max(1))).min(1.0);
        let px = |n: u32| ((f64::from(n) * k).round() as u32).max(1);
        let made = w.gpu.render_to_image_at(logical, (px(logical.0), px(logical.1)), self.game.config.background, self.game.view.nodes(), self.game.error.as_deref());
        let png = made.and_then(|img| {
            let mut out = std::io::Cursor::new(Vec::new());
            img.write_to(&mut out, image::ImageFormat::Png)?;
            Ok(out.into_inner())
        });
        match png {
            Ok(bytes) => {
                let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
                extra.insert("shot".into(), json!({"png": b64, "size": [logical.0, logical.1], "tick": self.game.tick}));
            }
            Err(e) => {
                extra.insert("problem".into(), json!(format!("shot: {e:#}")));
            }
        }
        extra
    }
}
