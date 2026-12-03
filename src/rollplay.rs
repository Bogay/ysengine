//! Rollback in a desktop online game (plan R3,
//! /mnt/project-files/rollback/plan.md): what `App::net_step` keeps beside
//! `net::Rollback` when the game says `netcode: rollback`. `net::Rollback`
//! knows which inputs are real and which ticks ran on guesses; this keeps
//! what those ticks left behind until they settle (the merged input for
//! `--record`, effects that wait for the confirmed tick), the round trip
//! for time sync, and the numbers the F1 overlay shows.
//!
//! The rules, shared with the browser (web/engine.js):
//! - Frame ids are network ticks: frame `t` is the state before tick `t`
//!   runs (so after tick `t - 1`), snapped right before `t` runs, every time
//!   it runs.
//! - Effects by `net::fx_class`: `State` ones are part of the frame
//!   (`Game::advance` applies them); a `OneShot` plays the first time its
//!   tick runs, never on a re-run, and never while catching up; a `Voice`
//!   applies on every run, so the last one wins; a `Commit` (`save`, `http`...) waits for its
//!   tick to settle and comes from the tick's last run; `Offline` ones are
//!   dropped.
//! - A settled tick `u` is recorded, and its state (frame `u + 1`, or the
//!   current state when `u + 1` has not run yet) is hashed under `u + 1`,
//!   as lockstep hashes after each tick.
//! - Each `hash` message carries `ack`: the newest tick this machine has
//!   every player's input for. The player whose input that was takes the
//!   round trip from it (`hash` messages go over the WebSocket and the
//!   relay forwards them whole, unlike inputs that came as datagrams).

use std::collections::{BTreeMap, VecDeque};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::net::{self, FxClass};

/// Round-trip samples kept; their median is the estimate. (The smallest
/// would be biased low by jitter, and every one is a little high: the
/// other machine may have had our input up to a tick before it said.)
const RTT_SAMPLES: usize = 16;
/// Send times kept for our own inputs (10 s at 60 ticks/s).
const SENT_KEPT: usize = 600;

/// What the F1 overlay shows about rollback, per second.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Stats {
    pub rollbacks: u64,
    pub reran: u64,
    pub skips: u64,
}

pub struct RollPlay {
    pub r: net::Rollback,
    /// The merged input each unsettled tick last ran on.
    inputs: BTreeMap<u64, Value>,
    /// Effects of each unsettled tick's last run that wait for it to settle.
    commits: BTreeMap<u64, Vec<Value>>,
    /// The next tick to settle (record, commit, hash).
    pub done: u64,
    /// When we sent our input for each recent tick.
    sent_at: VecDeque<(u64, Instant)>,
    /// Recent round trips.
    rtts: VecDeque<Duration>,
    /// The latest tick each player's input was for.
    heard: Vec<Option<u64>>,
    /// Every rollback since the game started.
    pub misses: u64,
    /// This second's numbers so far, and the last whole second's.
    counting: Stats,
    pub per_second: Stats,
    since: Instant,
    /// Ticks ahead of the furthest-behind player, as last measured.
    pub advantage: f64,
}

impl RollPlay {
    pub fn new(r: net::Rollback) -> RollPlay {
        let players = r.players;
        RollPlay {
            r,
            inputs: BTreeMap::new(),
            commits: BTreeMap::new(),
            done: 0,
            sent_at: VecDeque::new(),
            rtts: VecDeque::new(),
            heard: vec![None; players],
            misses: 0,
            counting: Stats::default(),
            per_second: Stats::default(),
            since: Instant::now(),
            advantage: 0.0,
        }
    }

    /// Another player's (or our replayed) input.
    pub fn receive(&mut self, player: usize, tick: u64, input: Value) {
        if let Some(h) = self.heard.get_mut(player) {
            *h = Some(h.map_or(tick, |h| h.max(tick)));
        }
        self.r.receive(player, tick, input);
    }

    /// We sent our input for `tick` now.
    pub fn sent(&mut self, tick: u64) {
        self.sent_at.push_back((tick, Instant::now()));
        if self.sent_at.len() > SENT_KEPT {
            self.sent_at.pop_front();
        }
    }

    /// Another player's `hash` message said it had every input up to `ack`.
    pub fn acked(&mut self, ack: u64) {
        let Some(at) = self.sent_at.iter().find(|(t, _)| *t == ack).map(|(_, at)| *at) else { return };
        self.rtts.push_back(at.elapsed());
        if self.rtts.len() > RTT_SAMPLES {
            self.rtts.pop_front();
        }
    }

    /// The `ack` for our next `hash` message: the newest tick we have every
    /// input for (None before the first).
    pub fn ack(&self) -> Option<u64> {
        self.r.confirmed().checked_sub(1)
    }

    /// The round trip in ticks (0 before the first sample).
    pub fn rtt_ticks(&self, rate: u32) -> f64 {
        let mut v: Vec<Duration> = self.rtts.iter().copied().collect();
        v.sort();
        v.get(v.len() / 2).map_or(0.0, |d| d.as_secs_f64() * rate as f64)
    }

    /// Time sync, once a frame: whether to skip a tick, which also
    /// measures the advantage the overlay shows.
    pub fn should_skip(&mut self, rate: u32) -> bool {
        let rtt = self.rtt_ticks(rate);
        let theirs = (0..self.r.players).filter(|&p| p != self.r.me).map(|p| self.heard[p]).collect::<Option<Vec<u64>>>();
        if let Some(min) = theirs.and_then(|h| h.into_iter().min()) {
            self.advantage = self.r.next as f64 - (min as f64 - self.r.delay as f64 + rtt / 2.0);
        }
        let skip = self.r.should_skip(rtt);
        if skip {
            self.counting.skips += 1;
        }
        skip
    }

    /// A rollback re-ran `ticks` ticks.
    pub fn rolled_back(&mut self, ticks: u64) {
        self.misses += 1;
        self.counting.rollbacks += 1;
        self.counting.reran += ticks;
    }

    /// Move the per-second numbers on when a second has passed (and say
    /// whether it did).
    pub fn tick_stats(&mut self) -> bool {
        if self.since.elapsed() < Duration::from_secs(1) {
            return false;
        }
        self.per_second = std::mem::take(&mut self.counting);
        self.since = Instant::now();
        true
    }

    /// The overlay's line (web/engine.js shows the same).
    pub fn overlay(&self) -> String {
        format!(
            "[net] rollback: {}/s, re-run {} ticks/s, misses {}, advantage {:.1}",
            self.per_second.rollbacks, self.per_second.reran, self.misses, self.advantage
        )
    }

    /// Note what tick `tick` ran on, and sort its effects: returns the ones
    /// to carry out now and keeps the ones that wait for it to settle.
    /// `first`: the tick runs for the first time; `quiet`: catching up.
    pub fn ran(&mut self, tick: u64, input: Value, fx: Vec<Value>, first: bool, quiet: bool) -> Vec<Value> {
        self.inputs.insert(tick, input);
        let (now, later) = sort_effects(fx, first && !quiet);
        self.commits.insert(tick, later);
        now
    }

    /// What tick `tick` left for when it settles: its merged input and its
    /// waiting effects.
    pub fn settle(&mut self, tick: u64) -> (Option<Value>, Vec<Value>) {
        (self.inputs.remove(&tick), self.commits.remove(&tick).unwrap_or_default())
    }
}

/// Split one run's effects into those to carry out now and those that wait
/// for the tick to settle (see the module doc). `one_shots`: this run may
/// play one-shot sounds and rumbles.
pub fn sort_effects(fx: Vec<Value>, one_shots: bool) -> (Vec<Value>, Vec<Value>) {
    let mut now = Vec::new();
    let mut later = Vec::new();
    for e in fx {
        match net::fx_class(&e) {
            FxClass::State | FxClass::Offline => {}
            FxClass::OneShot if one_shots => now.push(e),
            FxClass::OneShot => {}
            FxClass::Voice => now.push(e),
            FxClass::Commit => later.push(e),
        }
    }
    (now, later)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn effects_follow_the_rules() {
        let fx = vec![
            json!({"sound": "hit"}),
            json!({"sound": "engine", "id": "car", "loop": true}),
            json!({"save": {"slot": "a", "data": 1}}),
            json!({"lobby": "leave"}),
            json!({"http": "post", "url": "https://x", "from": 0}),
            json!({"tick-rate": 30}),
        ];
        let (now, later) = sort_effects(fx.clone(), true);
        assert!(now.contains(&json!({"sound": "hit"})), "{now:?}");
        assert!(now.iter().any(|e| e.get("id").is_some()), "a voice plays: {now:?}");
        assert_eq!(
            later,
            vec![json!({"save": {"slot": "a", "data": 1}}), json!({"lobby": "leave"}), json!({"http": "post", "url": "https://x", "from": 0})]
        );
        let (again, _) = sort_effects(fx, false);
        assert!(!again.contains(&json!({"sound": "hit"})), "a re-run plays no one-shot: {again:?}");
        assert!(again.iter().any(|e| e.get("id").is_some()), "but voices follow it: {again:?}");
    }

    /// An `http` effect waits for its tick to settle and comes out once,
    /// from the tick's last run, however often the tick was re-simulated.
    #[test]
    fn an_http_effect_settles_once() {
        let mut rp = RollPlay::new(net::Rollback::new(0, 2, 2, 8, &json!({})));
        let req = |n: u64| json!({"http": "post", "url": "https://x", "body": n});
        assert!(rp.ran(3, json!({}), vec![req(1)], true, false).is_empty(), "nothing goes out on a guess");
        assert!(rp.ran(3, json!({}), vec![req(2)], false, false).is_empty(), "nor on a re-run");
        assert!(rp.ran(4, json!({}), vec![], true, false).is_empty());
        assert_eq!(rp.settle(3).1, vec![req(2)]);
        assert!(rp.settle(3).1.is_empty(), "settled once");
    }

    #[test]
    fn the_round_trip_comes_from_acks() {
        let n = json!({});
        let mut rp = RollPlay::new(net::Rollback::new(0, 2, 2, 8, &n));
        assert_eq!(rp.rtt_ticks(60), 0.0);
        assert_eq!(rp.ack(), Some(1), "the first delay ticks are everybody's");
        rp.sent(5);
        std::thread::sleep(Duration::from_millis(50));
        rp.acked(5);
        rp.acked(99); // not ours: ignored
        let rtt = rp.rtt_ticks(60);
        assert!((3.0..30.0).contains(&rtt), "{rtt}");
    }

    #[test]
    fn a_tick_keeps_its_last_run() {
        let n = json!({});
        let mut rp = RollPlay::new(net::Rollback::new(0, 2, 2, 8, &n));
        let now = rp.ran(3, json!({"n": 1}), vec![json!({"save": 1}), json!({"sound": "a"})], true, false);
        assert_eq!(now, vec![json!({"sound": "a"})]);
        rp.ran(3, json!({"n": 2}), vec![json!({"save": 2})], false, false);
        assert_eq!(rp.settle(3), (Some(json!({"n": 2})), vec![json!({"save": 2})]));
        assert_eq!(rp.settle(3), (None, vec![]));
    }
}
