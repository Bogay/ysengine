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
            let extra = match crate::remote::answer(&mut self.game, &mut self.dev.frames, r, &req) {
                crate::remote::Ask::Close => continue,
                crate::remote::Ask::Reply(extra) => extra,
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
            };
            let paused = self.dev.paused;
            let Some(r) = &mut self.remote else { break };
            let playing = !r.held() && !paused;
            let reply = crate::remote::reply(&self.game, r, playing, extra);
            r.reply(reply);
        }
        self.remote.as_ref().is_some_and(crate::remote::Remote::held)
    }
}
