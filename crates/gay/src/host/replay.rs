//! Hosted games that play a recording (docs/prelude/host.md, "Playing a
//! recording"): an open with `"replay"` starts the game as the recording
//! did (its seed, saves, languages, platform and start parameters), and
//! each update it runs, played or stepped, gets the recorded input in place
//! of the one it was sent. Which input that is follows from the game's tick,
//! so a recall goes back in the recording too. The game pauses at the end.
//!
//! `watch` answers with parts of the state after each update of one step, so
//! a hosting game can learn a whole run ahead of showing it.

use super::*;
use super::child::Child_;
use gay_core::game::Game;
use gay_core::save::Saves;

/// What a hosted game's process has of its recording.
pub(super) struct Replay {
    inputs: Vec<Value>,
    pub(super) saves: Saves,
}

impl Child_ {
    /// Read the recording an open request names (`"replay"`, a whole path)
    /// and set this process up as `gay replay` does.
    pub(super) fn open_replay(&mut self, req: &Value) -> Result<()> {
        self.replay = None;
        let Some(path) = req.get("replay").and_then(Value::as_str) else { return Ok(()) };
        let mut r = crate::read_recording(Path::new(path))?;
        anyhow::ensure!(r.net.is_null(), "{path} was recorded online, which a hosted game can't play");
        if let Some(p) = &r.platform {
            gay_core::game::set_played_on(p);
        }
        if let Some(l) = r.locales.take() {
            gay_core::game::set_player_locales(l);
        }
        gay_core::game::set_start_params(std::mem::take(&mut r.params));
        self.seed = r.seed;
        self.live = false;
        self.replay = Some(Replay { inputs: std::mem::take(&mut r.inputs).into(), saves: r.saves.clone() });
        self.recording = Some(r);
        Ok(())
    }

    /// The slots a replay starts from.
    pub(super) fn replay_saves(&self) -> Option<Saves> {
        self.replay.as_ref().map(|r| r.saves.clone())
    }

    /// A game just opened to play the recording: nothing it asks for goes
    /// out, and it keeps no history (host-keep is how a film goes back).
    pub(super) fn replaying(&mut self, g: &mut Game) {
        if self.replay.is_none() {
            return;
        }
        if let Some(r) = self.recording.take() {
            r.check(g);
        }
        g.recorded = true;
        g.sources.replaying();
        g.notify.replaying();
        g.history = 0;
    }

    /// The recorded inputs for the next `inputs.len()` updates, fewer at the
    /// end; `inputs` themselves without a recording.
    pub(super) fn recorded(&self, inputs: Vec<Value>, tick: u64) -> Vec<Value> {
        let Some(r) = &self.replay else { return inputs };
        let from = r.inputs.len().min(tick as usize);
        let to = r.inputs.len().min(from + inputs.len());
        r.inputs[from..to].to_vec()
    }

    /// `"replay"` in a reply: how long the recording is, in updates.
    pub(super) fn replay_reply(&self, extra: &mut Map<String, Value>) {
        if let Some(r) = &self.replay {
            extra.insert("replay".into(), json!(r.inputs.len()));
        }
    }
}

/// The answers a recorded input may leave out (a file read in an older
/// recording), found as `gay replay` finds them. Nothing is sent.
pub(super) fn answer(g: &mut Game, input: &mut Value) {
    g.answer_fs(input);
    g.answer_load(input);
    g.answer_http(input);
    g.answer_sources(input);
    g.answer_notify(input);
}

/// Parts of the state after each update of a step (`"watch"` {name path}).
pub(super) struct Watch<'a> {
    paths: &'a Value,
    from: u64,
    values: Map<String, Value>,
}

impl<'a> Watch<'a> {
    pub(super) fn new(req: &'a Value, g: &Game) -> Option<Watch<'a>> {
        let paths = req.get("watch").filter(|p| p.is_object())?;
        Some(Watch { paths, from: g.tick + 1, values: Map::new() })
    }

    /// After an update: one more value under each name.
    pub(super) fn see(&mut self, g: &mut Game) {
        let mut now = g.state_paths(self.paths);
        for name in self.paths.as_object().into_iter().flat_map(Map::keys) {
            let v = now.get_mut(name).map_or(Value::Null, Value::take);
            if let Value::Array(a) = self.values.entry(name).or_insert_with(|| json!([])) {
                a.push(v);
            }
        }
    }

    pub(super) fn reply(self, extra: &mut Map<String, Value>) {
        if !self.values.is_empty() {
            extra.insert("watch".into(), json!({"from": self.from, "values": self.values}));
        }
    }
}

/// The hosting side of both: the recording's length, and the watched values
/// for the next input.
#[derive(Default)]
pub(super) struct Played {
    ticks: Option<u64>,
    watched: Vec<Value>,
}

impl Host {
    pub(super) fn take_replay(&mut self, r: &Value) {
        if let Some(n) = r.get("replay").and_then(Value::as_u64) {
            self.replay.ticks = Some(n);
            // The end: it stands on its last picture.
            self.playing &= self.tick < n;
        }
        if let Some(w) = r.get("watch") {
            self.replay.watched.push(w.clone());
        }
    }

    pub(super) fn replay_status(&mut self, s: &mut Value) {
        if let Some(n) = self.replay.ticks {
            s["replay"] = json!({"ticks": n, "done": self.tick >= n});
        }
        if !self.replay.watched.is_empty() {
            s["watch"] = Value::Array(std::mem::take(&mut self.replay.watched));
        }
    }
}
