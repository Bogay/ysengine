//! Recording and rewinding (`record`, `rewind`), and the world copies that rewinds and snapshots keep.

use super::{key, Key, Pack, World};
use super::super::rapier::prelude::*;
use std::collections::VecDeque;
use std::sync::Arc;

/// How far apart the worlds a recording keeps to land a rewind on are, in seconds of world time.
pub(super) const CHECKPOINT_EVERY: Real = 0.25;

/// What `record` keeps: per step, where the bodies that moved in it were
/// before it, so playing the steps backwards puts every body back; and every
/// quarter second a copy of the world, which a rewind ends on exactly.
#[derive(Clone)]
pub(super) struct Recorder {
    pub(super) keep: Real,
    /// (dt, [(body, pose before the step)]), oldest first.
    pub(super) frames: VecDeque<Frame>,
    /// The number of steps recorded so far: frame i of `frames` is step `next - frames.len() + i`.
    pub(super) next: u64,
    /// (step, the world before that step), oldest first.
    pub(super) checkpoints: VecDeque<(u64, Arc<World>)>,
    /// World time since the last checkpoint.
    pub(super) since: Real,
}

impl Recorder {
    /// A recorder with no first checkpoint yet: the next tick takes it, once every effect of
    /// this update (the bodies a game adds after `record`, say) is in the world.
    pub(super) fn new(keep: Real) -> Recorder {
        Recorder { keep, frames: VecDeque::new(), next: 0, checkpoints: VecDeque::new(), since: 0.0 }
    }

    /// Seconds of world time from checkpoint step `at` to now.
    pub(super) fn seconds_since(&self, at: u64) -> Real {
        let first = self.next - self.frames.len() as u64;
        self.frames.iter().skip(at.saturating_sub(first) as usize).map(|(dt, _)| dt).sum()
    }

    /// Drop what is older than `keep`, keeping the checkpoints a rewind can still reach.
    pub(super) fn trim(&mut self) {
        let mut total: Real = self.frames.iter().map(|(dt, _)| dt).sum();
        while total > self.keep && let Some((dt, _)) = self.frames.front() {
            total -= dt;
            self.frames.pop_front();
        }
        let first = self.next - self.frames.len() as u64;
        while self.checkpoints.len() > 1 && self.checkpoints.front().is_some_and(|(i, _)| *i < first) {
            self.checkpoints.pop_front();
        }
    }
}

/// One recorded step: its dt, and where the bodies that moved in it were before it.
type Frame = (Real, Arc<Vec<(Key, Pose)>>);

/// A rewind under way: back to the checkpoint at step `to`, `speed` times as fast as it happened.
#[derive(Clone)]
pub(super) struct Rewind {
    pub(super) to: u64,
    pub(super) speed: Real,
    /// World time to play back on the next tick.
    pub(super) budget: Real,
}

impl World {
    /// A copy without the snapshots, recording or rewind: what a snapshot or checkpoint keeps.
    pub(super) fn bare(&self) -> World {
        let mut w = self.clone_parts();
        w.snaps.clear();
        w.rec = None;
        w.rewind = None;
        w.changed.clear();
        w.broken.clear();
        w.spent.clear();
        // Moves and queries queued this update belong to the world that goes on, not to the copy.
        w.moves.clear();
        w.queries.clear();
        w
    }

    /// Become a copy of `w` (a snapshot or checkpoint), keeping this world's snapshots, recording
    /// and pending moves and queries. Every body is reported again, and those `w` lacks as gone.
    pub(super) fn become_copy(&mut self, w: &World) {
        let mut n = w.clone_parts();
        n.snaps = std::mem::take(&mut self.snaps);
        n.rec = self.rec.take();
        n.queries = std::mem::take(&mut self.queries);
        n.moves = std::mem::take(&mut self.moves);
        n.gone = std::mem::take(&mut self.gone);
        n.broken = std::mem::take(&mut self.broken);
        n.spent = std::mem::take(&mut self.spent);
        for (id, h) in &self.bodies {
            if !n.bodies.contains_key(id) && let Some(v) = self.ids.get(&key(*h)) {
                n.gone.push(v.clone());
            }
        }
        n.changed = n.bodies.values().map(|h| key(*h)).collect();
        for p in n.packs.values_mut() {
            p.new_ids = true;
        }
        // A pack `w` lacks (its bodies came after it) is reported once, empty, so the game drops it.
        for name in self.packs.keys() {
            n.packs.entry(name.clone()).or_insert(Pack { members: Vec::new(), new_ids: true });
        }
        *self = n;
    }

    /// Play the rewind back by `dt` (times its speed): put the bodies where they were, step by
    /// step backwards, and on reaching its checkpoint become that world. Returns what to report
    /// as `rewind`: the seconds left, or "done".
    pub(super) fn rewind_tick(&mut self, dt: Real) -> Option<String> {
        let mut rw = self.rewind.take()?;
        let rec = self.rec.as_mut()?;
        rw.budget += dt * rw.speed;
        let mut back = Vec::new();
        while rw.budget > 0.0 && rec.next > rw.to && let Some((fdt, poses)) = rec.frames.pop_back() {
            rec.next -= 1;
            rw.budget -= fdt;
            back.push(poses);
        }
        let next = rec.next;
        rec.checkpoints.retain(|(i, _)| *i <= next);
        let landed = (next <= rw.to || rec.frames.is_empty()).then(|| rec.checkpoints.back().filter(|(i, _)| *i == next).map(|(_, w)| w.clone()));
        for poses in back {
            for (k, pose) in poses.iter() {
                if let Some(rb) = self.pw.bodies.get_mut(RigidBodyHandle::from_raw_parts(k.0, k.1)) {
                    rb.set_position(*pose, false);
                    rb.set_linvel(Vector::ZERO, false);
                    rb.set_angvel(AngVector::default(), false);
                    self.changed.insert(*k);
                }
            }
        }
        match landed {
            Some(Some(w)) => {
                self.become_copy(&w);
                if let Some(r) = self.rec.as_mut() {
                    r.since = 0.0;
                }
                Some("\"done\"".into())
            }
            // Nothing left to play and no checkpoint to land on: stop where it is.
            Some(None) => Some("\"done\"".into()),
            None => {
                let left = self.rec.as_ref().map_or(0.0, |r| r.seconds_since(rw.to));
                self.rewind = Some(rw);
                Some(format!("{left}"))
            }
        }
    }
}
