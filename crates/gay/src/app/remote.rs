//! `gay run --remote URL`: the editor's requests over the link (src/remote/).

#[allow(unused_imports)]
use super::*;

impl App {
    /// Answer the editor's requests. True while the editor holds the game
    /// paused.
    pub(crate) fn remote_step(&mut self) -> bool {
        let Some(r) = &mut self.remote else { return false };
        for req in r.poll() {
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
                crate::remote::Ask::Restart => {
                    let mut extra = serde_json::Map::new();
                    if self.net.is_some() || self.lobby.is_some() {
                        extra.insert("problem".into(), json!("restart: not in an online game"));
                    } else {
                        self.game.start();
                        self.restarted();
                        self.dirty = true;
                    }
                    extra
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
                        self.tick_local(dt);
                    }
                    self.dirty = true;
                    Default::default()
                }
                crate::remote::Ask::StepOn(inputs) => {
                    for input in inputs {
                        if self.closing || self.game.error.is_some() || self.game.debug_paused() {
                            break;
                        }
                        self.tick_once(input);
                    }
                    // What was pressed on the device meanwhile is not part of these updates.
                    self.input.clear_edges();
                    self.dirty = true;
                    Default::default()
                }
            };
            let paused = self.dev.paused;
            let Some(r) = &mut self.remote else { break };
            let playing = !r.held() && !paused;
            let reply = crate::remote::reply(&self.game, r, playing, extra);
            r.reply(reply);
        }
        self.remote.as_ref().is_some_and(crate::remote::Remote::held)
    }

    /// The game's picture now, for the editor: `{"shot" {"png" base64 "size"
    /// [w h] "tick" t}}`, at most `width` pixels wide and never bigger than
    /// the game draws (`size` is the game's own).
    fn remote_shot(&mut self, width: u32) -> serde_json::Map<String, Value> {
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
