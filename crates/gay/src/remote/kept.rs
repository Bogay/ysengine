//! A linked game whose updates are kept for the other end (`{"op" "restart" "record" true}`,
//! src/remote/mod.rs): the input of each update since its start, with the answers it got, goes out
//! with the replies, so that the other end has a recording that plays back. `gay mcp --window` and
//! `--listen` play a game so (src/mcp/remote.rs).

use super::serve::Steps;
use gay_core::game::Game;
use serde_json::{Map, Value, json};
use std::time::Instant;

/// The most inputs one reply brings: with more left it has `more`.
const A_REPLY: usize = 600;
/// The most inputs kept for the next reply. The other end asks many times a second, so only one
/// that forgot the game gets here: the game then stands still.
const MOST: usize = 40_000;

pub(crate) struct Kept {
    /// The link it is kept for (`Remote::link`): with that gone, so is this.
    pub(crate) link: u64,
    inputs: Vec<Value>,
    /// `Game::starts` when the inputs began.
    starts: u64,
    /// The recording's first line, until a reply takes it.
    start: Option<Value>,
    restarted: bool,
    pub(crate) reloaded: bool,
    /// The game asked to quit. Its window stays, for the other end to look at and start again.
    pub(crate) quit: bool,
    /// Counts the hashes taken: each is kept under a number, and the one before is dropped.
    hashes: u64,
    /// The call of one of the game's own tools (plugins/agent) that a step waits for, and its answer.
    until: Option<u64>,
    answer: Option<Value>,
    /// The step that runs at the game's own speed, and when the last one ended.
    pub(crate) paced: Option<Steps>,
    pub(crate) ended: Instant,
}

impl Kept {
    /// From the game as it has just started.
    pub(crate) fn new(g: &Game, link: u64) -> Kept {
        Kept {
            link,
            inputs: Vec::new(),
            starts: g.starts,
            start: Some(head(g)),
            restarted: false,
            reloaded: false,
            quit: false,
            hashes: 0,
            until: None,
            answer: None,
            paced: None,
            ended: Instant::now(),
        }
    }

    /// Did the game start over by itself (its macros changed, its restart key)? What was kept is
    /// from the game before.
    pub(crate) fn look(&mut self, g: &Game) {
        if g.starts != self.starts {
            self.inputs.clear();
            (self.starts, self.start, self.restarted, self.quit) = (g.starts, Some(head(g)), true, false);
        }
    }

    /// An update is about to run on `input`.
    pub(crate) fn input(&mut self, g: &Game, input: &Value) {
        self.look(g);
        self.inputs.push(input.clone());
    }

    pub(crate) fn full(&self) -> bool {
        self.inputs.len() >= MOST
    }

    /// Wait for the answer to this call, if there is one to wait for.
    pub(crate) fn wait_for(&mut self, call: Option<u64>) {
        (self.until, self.answer) = (call, None);
    }

    /// Whether the call waited for has its answer.
    pub(crate) fn answered(&self) -> bool {
        self.answer.is_some()
    }

    /// What an update asked for.
    pub(crate) fn effects(&mut self, fx: &[Value]) {
        if let Some(id) = self.until.filter(|_| self.answer.is_none()) {
            self.answer = fx.iter().map(|e| &e["to-host"]["agent"]).find(|a| a["id"] == id).cloned();
        }
    }

    pub(crate) fn hash(&mut self, g: &mut Game) -> Option<i64> {
        let old = self.hashes;
        self.hashes += 1;
        g.state_hash(self.hashes, (old > 0).then_some(old))
    }

    /// Put what the other end has not heard yet in a reply.
    pub(crate) fn tell(&mut self, g: &Game, extra: &mut Map<String, Value>) {
        self.look(g);
        extra.insert("recording".into(), json!(true));
        let n = self.inputs.len().min(A_REPLY);
        extra.insert("ran".into(), self.inputs.drain(..n).collect());
        if let Some(s) = self.start.take() {
            extra.insert("start".into(), s);
        }
        if let Some(a) = self.answer.take() {
            extra.insert("answer".into(), a);
        }
        let (more, restarted, reloaded) = (!self.inputs.is_empty(), std::mem::take(&mut self.restarted), std::mem::take(&mut self.reloaded));
        for (k, on) in [("more", more), ("restarted", restarted), ("reloaded", reloaded), ("quit", self.quit)] {
            if on {
                extra.insert(k.into(), json!(true));
            }
        }
    }
}

fn head(g: &Game) -> Value {
    crate::app::recording_head(g, &json!(g.saves.slots))
}
