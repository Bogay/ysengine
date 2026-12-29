//! An agent connected to the window of `gay edit` (`gay mcp --edit --window`, docs/mcp.md).
//!
//! The editor asks for it with a `{"cmd-listen" true}` effect (its Aa menu, editor/src/37-agent.ys)
//! and takes it back with false. The window then listens on 127.0.0.1 with a new token and leaves
//! a note of both in the user's data folder (src/remote/notes.rs), which the agent's side reads
//! (src/mcp/window.rs).
//!
//! One JSON object a message, each answered by one, in order:
//!
//!   {"cmd" c "call" n}  c goes to the editor's next update as `input.cmd`, with `input.cmd-by`
//!                  "agent" and `input.cmd-call`, one text for the commands of one call; the reply
//!                  is its `cmd-reply`. The editor says what an agent may do, and when.
//!   {"shot" true}  the window's picture, once the hosted game shows the scene as it is:
//!                  {"shot" {"png" base64 "size" [w h]}} or {"problem" text}
//!
//! `input.agent` tells the editor how it stands: `{"listening" b "linked" b}`, or `error`.

use super::tick::ready;
use super::*;
use crate::remote::{Listener, Note};
use gay_shell::effects::{Effect, last};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

/// How long a picture waits for the hosted game to show the last edits.
const SHOT_WAIT: Duration = Duration::from_secs(5);
/// The updates a picture waits for: the edits go to the game, its picture comes, the editor sees it.
const SHOT_UPDATES: u8 = 3;

#[derive(Default)]
pub(crate) struct Agent {
    /// The folder the editor edits. None: this window is no editor, and the effect does nothing.
    root: Option<PathBuf>,
    listener: Option<(Listener, Note)>,
    link: Option<(Sender<String>, Receiver<Option<String>>)>,
    error: Option<String>,
    /// The links there have been: each counts its calls from 1.
    links: u64,
    /// What came and has not begun.
    asked: VecDeque<Value>,
    doing: Option<Doing>,
    /// The last `input.agent`.
    told: Value,
}

enum Doing {
    /// A command for the next update.
    Send { cmd: Value, call: String },
    /// The editor has it.
    Sent,
    Shot { updates: u8, until: Instant },
}

impl Agent {
    pub(crate) fn of(root: Option<PathBuf>) -> Agent {
        Agent { root, ..Default::default() }
    }

    fn listen(&mut self, on: bool) {
        let Some(root) = &self.root else { return };
        // Turned off after it could not listen, the error goes, and it can be turned on again.
        if on == self.listener.is_some() && self.error.is_none() {
            return;
        }
        (self.listener, self.link, self.error, self.doing) = (None, None, None, None);
        self.asked.clear();
        if on {
            let made = Listener::start_here().and_then(|l| {
                let (port, token) = l.key();
                Ok((Note::leave(root, port, token)?, l))
            });
            match made {
                Ok((note, l)) => self.listener = Some((l, note)),
                Err(e) => self.error = Some(format!("{e:#}")),
            }
        }
    }

    fn state(&self) -> Value {
        match (&self.error, &self.listener) {
            (Some(e), _) => json!({"error": e}),
            (None, Some(_)) => json!({"listening": true, "linked": self.link.is_some()}),
            _ => Value::Null,
        }
    }

    /// Take a new link and what came on it.
    fn hear(&mut self) {
        let Some((listener, _)) = &mut self.listener else { return };
        if let Some(link) = listener.take() {
            self.link = Some(link);
            self.links += 1;
            self.asked.clear();
            // An answer still to come is to the link before this one.
            self.doing = None;
        }
        while let Some((_, from)) = &self.link {
            match from.try_recv() {
                Ok(Some(text)) => match gay_formats::load::load::<gay_formats::load::RemoteMessage>(&text) {
                    Ok(m) => self.asked.push_back(Value::Object(m.0)),
                    Err(e) => self.reply(&json!({"problem": format!("bad request: {e}")})),
                },
                Err(TryRecvError::Empty) => break,
                Ok(None) | Err(TryRecvError::Disconnected) => {
                    (self.link, self.doing) = (None, None);
                    self.asked.clear();
                }
            }
        }
    }

    fn reply(&self, r: &Value) {
        if let Some((to, _)) = &self.link {
            let _ = to.send(r.to_string());
        }
    }

    /// Does the editor have to update for it?
    pub(crate) fn wants_update(&self) -> bool {
        self.told != self.state() || self.doing.is_some()
    }

    /// Its part of an update's input.
    pub(crate) fn fill(&mut self, input: &mut Value) {
        self.told = self.state();
        if !self.told.is_null() {
            input["agent"] = self.told.clone();
        }
        match &mut self.doing {
            Some(Doing::Send { cmd, call }) => {
                input["cmd"] = cmd.take();
                input["cmd-call"] = json!(call);
                input["cmd-by"] = json!("agent");
                self.doing = Some(Doing::Sent);
            }
            Some(Doing::Shot { updates, .. }) => *updates = updates.saturating_sub(1),
            _ => {}
        }
    }

    /// What an update's effects say to it.
    pub(crate) fn effects(&mut self, fx: &[Value]) {
        if let Some(on) = last(fx, Effect::CmdListen) {
            self.listen(on.as_bool().unwrap_or(false));
        }
        if let Some(r) = last(fx, Effect::CmdReply)
            && matches!(self.doing, Some(Doing::Sent))
        {
            self.reply(r);
            self.doing = None;
        }
    }
}

impl App {
    /// Answer what the agent asks. A command goes on with the editor's next update.
    pub(crate) fn agent_step(&mut self) {
        self.agent.hear();
        // An editor that can't update answers nothing.
        let stuck = match &self.game.error {
            Some(e) => Some(format!("the editor stopped with an error: {e}")),
            None if self.dev.paused => Some("the editor is paused (F2 in its window goes on)".to_string()),
            None => None,
        };
        if let Some(why) = stuck {
            let n = self.agent.asked.len() + usize::from(self.agent.doing.take().is_some());
            self.agent.asked.clear();
            for _ in 0..n {
                self.agent.reply(&json!({"problem": why}));
            }
            return;
        }
        if self.agent.doing.is_none() {
            let Some(req) = self.agent.asked.pop_front() else { return };
            if let Some(c) = req.get("cmd") {
                self.agent.doing = Some(Doing::Send { cmd: c.clone(), call: format!("{}:{}", self.agent.links, req.get("call").unwrap_or(&Value::Null)) });
            } else if req.get("shot").is_some() {
                self.agent.doing = Some(Doing::Shot { updates: SHOT_UPDATES, until: Instant::now() + SHOT_WAIT });
            } else {
                self.agent.reply(&json!({"problem": "a request is a cmd or a shot"}));
            }
        }
        // While the game plays, it is always at work on its next picture.
        let playing = self.game.config.tick_rate > 0;
        if let Some(Doing::Shot { updates, until }) = &self.agent.doing
            && ((*updates == 0 && (playing || !self.hosts.any_busy())) || Instant::now() >= *until)
        {
            self.agent.doing = None;
            if let Some(w) = &mut self.win {
                ready(&mut w.gpu, &mut self.hosts, &self.game, self.vfx_quality);
            }
            let r = self.remote_shot(u32::MAX);
            self.agent.reply(&Value::Object(r));
        }
    }

    /// Whether the agent needs the editor to update now: not before the hosted game has done what
    /// the last update asked of it.
    pub(crate) fn agent_wants_update(&mut self) -> bool {
        self.agent.wants_update() && !(matches!(self.agent.doing, Some(Doing::Shot { .. } | Doing::Sent)) && self.hosts.any_busy())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turned_off_after_an_error_it_can_be_turned_on_again() {
        let mut a = Agent::of(Some("no/such/folder".into()));
        a.effects(&[json!({"cmd-listen": true})]);
        assert!(a.state()["error"].is_string(), "{}", a.state());
        a.effects(&[json!({"cmd-listen": false})]);
        assert_eq!(a.state(), Value::Null);
    }
}
