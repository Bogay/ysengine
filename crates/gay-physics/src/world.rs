// The physics world, shared by dim2.rs and dim3.rs: each loads it as its `world`
// module (`#[path]`, which cargo-mutants follows, unlike `include!`) beside
// `use rapier2d as rapier` (or rapier3d) and its own `mod dim`, so the same code builds against both crates. See crates/gay-physics/src/lib.rs for the
// effect format and the order things happen in.

use super::rapier::parry::query::ShapeCastOptions;
use super::{dim, rapier::prelude::*};
use super::super::{arr, id_key, num, Out};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use std::sync::Mutex;

type Key = (u32, u32);

fn key(h: RigidBodyHandle) -> Key {
    h.into_raw_parts()
}

/// Collects the step's collision events, in the order Rapier reports them.
#[derive(Default)]
struct Events(Mutex<Vec<(bool, ColliderHandle, ColliderHandle)>>);

impl EventHandler for Events {
    fn handle_collision_event(&self, _: &RigidBodySet, _: &ColliderSet, e: CollisionEvent, _: Option<&ContactPair>) {
        self.0.lock().unwrap().push((e.started(), e.collider1(), e.collider2()));
    }
    fn handle_contact_force_event(&self, _: Real, _: &RigidBodySet, _: &ColliderSet, _: &ContactPair, _: Real) {}
    fn handle_soft_body_tear_event(&self, _: &SoftBodySet, _: &SoftBodyTearEvent) {}
}

/// Collider `user_data` of a one-way platform (see `one-way`).
const ONE_WAY: u128 = 1;

/// Makes the colliders marked `one-way` solid only from above.
struct Hooks {
    up: Vector,
}

impl PhysicsHooks for Hooks {
    fn modify_solver_contacts(&self, context: &mut ContactModificationContext) {
        let one_way = |h: ColliderHandle| context.colliders.get(h).filter(|c| c.user_data == ONE_WAY);
        // The contact normal points out of collider 1: up when it is the platform, down when collider 2 is.
        let allowed = if let Some(c) = one_way(context.collider1) {
            c.position().rotation.inverse() * self.up
        } else if one_way(context.collider2).is_some() {
            let other = context.colliders.get(context.collider1).map_or(Rotation::IDENTITY, |c| c.position().rotation);
            other.inverse() * -self.up
        } else {
            return;
        };
        context.update_as_oneway_platform(allowed, 1.0);
    }
}

pub struct World {
    pw: PhysicsWorld,
    /// Which way is up for `move` (characters).
    up: Vector,
    /// Body id (as JSON text) -> handle, and back.
    bodies: BTreeMap<String, RigidBodyHandle>,
    ids: BTreeMap<Key, Value>,
    joints: BTreeMap<String, ImpulseJointHandle>,
    /// Joints that break (`break-force`, `break-torque`): their id and the most force
    /// and torque they hold, by the same key as `joints`.
    breaks: BTreeMap<String, Break>,
    /// Ids of joints that broke since the last report.
    broken: Vec<Value>,
    /// Packs (`pack` on a body): bodies reported together as flat lists of poses, by name.
    packs: BTreeMap<String, Pack>,
    /// Body -> the pack it is in.
    packed: BTreeMap<Key, String>,
    /// Bodies added or set since the last report: reported even if asleep or fixed.
    changed: BTreeSet<Key>,
    /// Bodies that were awake at the last report: reported once more when they fall asleep.
    awake: BTreeSet<Key>,
    /// Bodies with a force or torque for the next step only.
    forced: BTreeSet<Key>,
    /// Ids removed since the last report.
    gone: Vec<Value>,
    /// `move` effects, run before the next step.
    moves: Vec<Map<String, Value>>,
    /// `ray` and `area` queries, answered after the next step.
    queries: Vec<Map<String, Value>>,
    /// How fast the world's time runs: each step is `dt * time` (`time` effect; 0 stops it).
    time: Real,
    /// Frozen bodies (`freeze`): what to give back when they thaw: their type and
    /// velocities, plus the impulses they took while frozen.
    frozen: BTreeMap<Key, Frozen>,
    /// Named snapshots (`snapshot`), shared by the copies F2 time travel keeps.
    snaps: BTreeMap<String, Arc<World>>,
    /// The last few seconds of motion, for `rewind` (`record`).
    rec: Option<Recorder>,
    /// A `rewind` playing back.
    rewind: Option<Rewind>,
    /// Force fields (`field`), by id: each pushes the bodies in its reach every step.
    fields: BTreeMap<String, Field>,
    /// Ids of fields whose `life` ran out since the last report.
    spent: Vec<Value>,
}

/// A force field: a pull toward a point (a black hole; negative pushes away), a swirl around
/// an axis (a tornado) or a wind, as an acceleration, so heavy and light bodies move alike.
/// Its strength fades out toward `radius` and in and out over `grow` and `fade`.
#[derive(Clone)]
struct Field {
    id: Value,
    /// The effect's keys so far: a later `field` with the same id changes only the keys it gives.
    spec: Map<String, Value>,
    kind: FieldKind,
    at: Vector,
    /// No radius: the whole world.
    radius: Option<Real>,
    strength: Real,
    falloff: Falloff,
    /// The wind's direction, or the swirl's axis (unit vectors).
    dir: Vector,
    /// Swirl only: how hard it draws bodies in toward its axis, and lifts them along it.
    inward: Real,
    lift: Real,
    /// Swirl only: how far along the axis from `at` it reaches (none: no limit).
    height: Option<Real>,
    /// Slows bodies in reach, per second (keeps an orbit or a funnel from flinging them out).
    drag: Real,
    /// Only bodies with a collider in these layers.
    layers: Option<Group>,
    life: Option<Real>,
    grow: Real,
    fade: Real,
    /// World seconds since it started (time stops and slows with the world's).
    age: Real,
}

#[derive(Clone, Copy, PartialEq)]
enum FieldKind {
    Pull,
    Swirl,
    Wind,
}

#[derive(Clone, Copy)]
enum Falloff {
    None,
    Linear,
    Smooth,
}

impl Field {
    fn parse(id: Value, spec: Map<String, Value>, up: Vector) -> Result<Field, String> {
        let n = |k: &str| -> Result<Option<Real>, String> {
            match get(&spec, k) {
                None => Ok(None),
                Some(v) => num(v).filter(|x| x.is_finite()).map(Some).ok_or_else(|| format!("field {k} is a number, not {v}")),
            }
        };
        let positive = |k: &str| -> Result<Real, String> {
            let v = n(k)?.unwrap_or(0.0);
            if v < 0.0 { Err(format!("field {k} is a number from 0 up")) } else { Ok(v) }
        };
        let kind = match get(&spec, "kind").and_then(Value::as_str) {
            Some("pull") => FieldKind::Pull,
            Some("swirl") => FieldKind::Swirl,
            Some("wind") => FieldKind::Wind,
            other => return Err(format!("a field's kind is pull, swirl or wind, not {}", other.unwrap_or("missing"))),
        };
        let at = match get(&spec, "at") {
            Some(v) => dim::vec(v).ok_or("field at is a point")?,
            None if kind == FieldKind::Wind => Vector::ZERO,
            None => return Err("a pull or swirl field needs at".into()),
        };
        let radius = n("radius")?;
        if radius.is_some_and(|r| r <= 0.0) {
            return Err("field radius is a positive number".into());
        }
        let dir = match (kind, get(&spec, "dir").or(get(&spec, "axis"))) {
            (FieldKind::Pull, _) => Vector::ZERO,
            (_, Some(v)) => dim::vec(v).and_then(|d| d.try_normalize()).ok_or("field dir/axis is a vector, not zero")?,
            (FieldKind::Swirl, None) => up,
            (FieldKind::Wind, None) => return Err("a wind field needs dir".into()),
        };
        let falloff = match get(&spec, "falloff").and_then(Value::as_str) {
            None | Some("linear") => Falloff::Linear,
            Some("none") => Falloff::None,
            Some("smooth") => Falloff::Smooth,
            Some(o) => return Err(format!("field falloff is none, linear or smooth, not {o:?}")),
        };
        let life = n("life")?;
        if life.is_some_and(|l| l <= 0.0) {
            return Err("field life is a positive number of seconds".into());
        }
        Ok(Field {
            id,
            kind,
            at,
            radius,
            strength: n("strength")?.ok_or("a field needs strength")?,
            falloff,
            dir,
            inward: n("in")?.unwrap_or(0.0),
            lift: n("lift")?.unwrap_or(0.0),
            height: n("height")?,
            drag: positive("drag")?,
            layers: layers(get(&spec, "layers"))?,
            life,
            grow: positive("grow")?,
            fade: positive("fade")?,
            age: 0.0,
            spec,
        })
    }

    /// How strong it is now, from 0 to 1, as it grows in and fades out.
    fn now(&self) -> Real {
        let mut w: Real = 1.0;
        if self.grow > 0.0 {
            w = w.min(self.age / self.grow);
        }
        if let (Some(life), true) = (self.life, self.fade > 0.0) {
            w = w.min((life - self.age) / self.fade);
        }
        w.clamp(0.0, 1.0)
    }

    /// How strong it is at distance `d` from its middle, from 0 to 1.
    fn reach(&self, d: Real) -> Real {
        let Some(r) = self.radius else { return 1.0 };
        if d >= r {
            return 0.0;
        }
        let x = 1.0 - d / r;
        match self.falloff {
            Falloff::None => 1.0,
            Falloff::Linear => x,
            Falloff::Smooth => x * x * (3.0 - 2.0 * x),
        }
    }

    /// The acceleration it gives a body at `p` moving at `v`.
    fn accel(&self, p: Vector, v: Vector) -> Vector {
        let rel = p - self.at;
        let (w, a) = match self.kind {
            FieldKind::Pull => {
                let d = rel.length();
                let w = self.reach(d);
                if w == 0.0 || d < 1e-6 {
                    return Vector::ZERO;
                }
                (w, -rel / d * self.strength)
            }
            FieldKind::Wind => (self.reach(rel.length()), self.dir * self.strength),
            FieldKind::Swirl => {
                let along = rel.dot(self.dir);
                if self.height.is_some_and(|h| along < 0.0 || along > h) {
                    return Vector::ZERO;
                }
                let out = rel - self.dir * along;
                let d = out.length();
                let w = self.reach(d);
                if w == 0.0 || d < 1e-6 {
                    return Vector::ZERO;
                }
                let out = out / d;
                (w, dim::around(self.dir, out) * self.strength - out * self.inward + self.dir * self.lift)
            }
        };
        (a - v * self.drag) * w
    }
}

/// A joint that breaks: its id, and the most force and torque it holds (infinite: no limit).
#[derive(Clone)]
struct Break {
    id: Value,
    force: Real,
    torque: Real,
}

/// A pack's bodies, in the order they were added; `new_ids` when the list changed since
/// the last report, so the report gives the ids again.
#[derive(Clone, Default)]
struct Pack {
    members: Vec<Key>,
    new_ids: bool,
}

/// How far apart the worlds a recording keeps to land a rewind on are, in seconds of world time.
const CHECKPOINT_EVERY: Real = 0.25;

/// What `record` keeps: per step, where the bodies that moved in it were
/// before it, so playing the steps backwards puts every body back; and every
/// quarter second a copy of the world, which a rewind ends on exactly.
#[derive(Clone)]
struct Recorder {
    keep: Real,
    /// (dt, [(body, pose before the step)]), oldest first.
    frames: VecDeque<Frame>,
    /// The number of steps recorded so far: frame i of `frames` is step `next - frames.len() + i`.
    next: u64,
    /// (step, the world before that step), oldest first.
    checkpoints: VecDeque<(u64, Arc<World>)>,
    /// World time since the last checkpoint.
    since: Real,
}

impl Recorder {
    /// A recorder with no first checkpoint yet: the next tick takes it, once every effect of
    /// this update (the bodies a game adds after `record`, say) is in the world.
    fn new(keep: Real) -> Recorder {
        Recorder { keep, frames: VecDeque::new(), next: 0, checkpoints: VecDeque::new(), since: 0.0 }
    }

    /// Seconds of world time from checkpoint step `at` to now.
    fn seconds_since(&self, at: u64) -> Real {
        let first = self.next - self.frames.len() as u64;
        self.frames.iter().skip(at.saturating_sub(first) as usize).map(|(dt, _)| dt).sum()
    }

    /// Drop what is older than `keep`, keeping the checkpoints a rewind can still reach.
    fn trim(&mut self) {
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
struct Rewind {
    to: u64,
    speed: Real,
    /// World time to play back on the next tick.
    budget: Real,
}

/// A frozen body's motion, kept until it thaws.
#[derive(Clone)]
struct Frozen {
    kind: RigidBodyType,
    vel: Vector,
    spin: AngVector,
}

impl Clone for World {
    /// A copy that steps on exactly as the original would. The pipelines
    /// are scratch space, so the copy gets fresh ones.
    fn clone(&self) -> World {
        self.clone_parts()
    }
}

impl World {
    fn clone_parts(&self) -> World {
        let p = &self.pw;
        World {
            pw: PhysicsWorld {
                gravity: p.gravity,
                integration_parameters: p.integration_parameters,
                physics_pipeline: PhysicsPipeline::new(),
                collision_pipeline: CollisionPipeline::new(),
                islands: p.islands.clone(),
                broad_phase: p.broad_phase.clone(),
                narrow_phase: p.narrow_phase.clone(),
                bodies: p.bodies.clone(),
                colliders: p.colliders.clone(),
                impulse_joints: p.impulse_joints.clone(),
                multibody_joints: p.multibody_joints.clone(),
                soft_bodies: p.soft_bodies.clone(),
                ccd_solver: CCDSolver::new(),
            },
            up: self.up,
            bodies: self.bodies.clone(),
            ids: self.ids.clone(),
            joints: self.joints.clone(),
            breaks: self.breaks.clone(),
            broken: self.broken.clone(),
            packs: self.packs.clone(),
            packed: self.packed.clone(),
            changed: self.changed.clone(),
            awake: self.awake.clone(),
            forced: self.forced.clone(),
            gone: self.gone.clone(),
            moves: self.moves.clone(),
            queries: self.queries.clone(),
            time: self.time,
            frozen: self.frozen.clone(),
            snaps: self.snaps.clone(),
            rec: self.rec.clone(),
            rewind: self.rewind.clone(),
            fields: self.fields.clone(),
            spent: self.spent.clone(),
        }
    }
}

fn get<'a>(m: &'a Map<String, Value>, k: &str) -> Option<&'a Value> {
    m.get(k).filter(|v| !v.is_null())
}

fn flag(m: &Map<String, Value>, k: &str) -> Option<bool> {
    m.get(k).and_then(Value::as_bool)
}

/// A `time` scale: a number from 0 (stopped) up.
fn time_scale(v: Option<&Value>) -> Result<Option<Real>, String> {
    match v {
        None => Ok(None),
        Some(v) => num(v).filter(|t| *t >= 0.0 && t.is_finite()).map(Some).ok_or_else(|| format!("time is a number from 0 up, not {v}")),
    }
}

/// `[0 3]` -> the bits of collision layers 0 and 3.
fn layers(v: Option<&Value>) -> Result<Option<Group>, String> {
    let Some(v) = v else { return Ok(None) };
    let a = arr(v).ok_or("layers and mask are lists of layer numbers 0-31")?;
    let mut bits = 0u32;
    for l in a {
        match l.as_u64() {
            Some(n) if n < 32 => bits |= 1 << n,
            _ => return Err(format!("bad layer {l} (use 0-31)")),
        }
    }
    Ok(Some(Group::from_bits_truncate(bits)))
}

impl World {
    /// A new world from a `world` effect.
    pub fn new(m: &Map<String, Value>) -> Result<World, String> {
        let mut pw = PhysicsWorld::new();
        pw.gravity = match get(m, "gravity") {
            Some(g) => dim::vec(g).ok_or("gravity is a vector")?,
            None => Vector::ZERO,
        };
        if let Some(u) = get(m, "unit") {
            pw.integration_parameters.length_unit = num(u).filter(|u| *u > 0.0).ok_or("unit is a positive number")?;
        }
        if let Some(n) = get(m, "iterations").and_then(Value::as_u64) {
            pw.integration_parameters.num_solver_iterations = (n as usize).clamp(1, 64);
        }
        let up = match get(m, "up") {
            Some(u) => dim::vec(u).and_then(|u| u.try_normalize()).ok_or("up is a vector")?,
            None => (-pw.gravity).try_normalize().unwrap_or_else(dim::default_up),
        };
        Ok(World {
            pw,
            up,
            bodies: BTreeMap::new(),
            ids: BTreeMap::new(),
            joints: BTreeMap::new(),
            breaks: BTreeMap::new(),
            broken: Vec::new(),
            packs: BTreeMap::new(),
            packed: BTreeMap::new(),
            changed: BTreeSet::new(),
            awake: BTreeSet::new(),
            forced: BTreeSet::new(),
            gone: Vec::new(),
            moves: Vec::new(),
            queries: Vec::new(),
            time: time_scale(get(m, "time"))?.unwrap_or(1.0),
            frozen: BTreeMap::new(),
            snaps: BTreeMap::new(),
            rec: None,
            rewind: None,
            fields: BTreeMap::new(),
            spent: Vec::new(),
        })
    }

    fn handle(&self, m: &Map<String, Value>) -> Result<RigidBodyHandle, String> {
        let id = m.get("id").ok_or("needs an id")?;
        self.bodies.get(&id_key(id)).copied().ok_or_else(|| format!("no body {id}"))
    }

    fn id_of_collider(&self, c: ColliderHandle) -> Option<&Value> {
        let parent = self.pw.colliders.get(c)?.parent()?;
        self.ids.get(&key(parent))
    }

    /// Apply one effect (everything but `world`, which makes a new World).
    pub fn apply(&mut self, op: &str, m: &Map<String, Value>) -> Result<(), String> {
        match op {
            "add" => self.add(m),
            "set" => self.set(m),
            "push" => self.push(m),
            "remove" => {
                let ids = match get(m, "ids").and_then(arr) {
                    Some(a) => a.clone(),
                    None => vec![m.get("id").cloned().ok_or("needs an id")?],
                };
                for id in ids {
                    self.remove(&id);
                }
                Ok(())
            }
            "joint" => self.joint(m),
            "time" => {
                self.time = time_scale(get(m, "scale"))?.ok_or("time needs a scale")?;
                Ok(())
            }
            "freeze" => self.freeze(m),
            "field" => self.field(m),
            "snapshot" => {
                let name = id_key(get(m, "name").ok_or("a snapshot needs a name")?);
                let now = Arc::new(self.bare());
                self.snaps.insert(name, now);
                Ok(())
            }
            "restore" => {
                let name = get(m, "name").ok_or("restore needs a name")?;
                let w = self.snaps.get(&id_key(name)).cloned().ok_or_else(|| format!("no snapshot {name}"))?;
                self.become_copy(&w);
                // What was recorded happened after the snapshot: a rewind starts over from here.
                if let Some(keep) = self.rec.as_ref().map(|r| r.keep) {
                    self.rec = Some(Recorder::new(keep));
                }
                Ok(())
            }
            "forget" => {
                self.snaps.remove(&id_key(get(m, "name").ok_or("forget needs a name")?));
                Ok(())
            }
            "record" => {
                let keep = get(m, "seconds").and_then(num).filter(|s| *s >= 0.0 && s.is_finite()).ok_or("record needs seconds (0 stops)")?;
                if keep == 0.0 {
                    self.rec = None;
                    self.rewind = None;
                } else if let Some(r) = self.rec.as_mut() {
                    r.keep = keep;
                    r.trim();
                } else {
                    self.rec = Some(Recorder::new(keep));
                }
                Ok(())
            }
            "rewind" => {
                let back = get(m, "seconds").and_then(num).filter(|s| *s > 0.0 && s.is_finite()).ok_or("rewind needs seconds")?;
                let speed = get(m, "speed").map_or(Some(1.0), num).filter(|s| *s > 0.0 && s.is_finite()).ok_or("speed is a positive number")?;
                let rec = self.rec.as_ref().ok_or("rewind needs a recording: send record first")?;
                // The latest checkpoint at least `back` seconds ago, or the oldest.
                let to = rec.checkpoints.iter().rev().find(|(i, _)| rec.seconds_since(*i) >= back).or(rec.checkpoints.front()).map_or(rec.next, |(i, _)| *i);
                self.rewind = Some(Rewind { to, speed, budget: 0.0 });
                Ok(())
            }
            "unjoint" => {
                let id = m.get("id").ok_or("needs an id")?;
                if let Some(j) = self.joints.remove(&id_key(id)) {
                    self.pw.remove_impulse_joint(j);
                }
                self.breaks.remove(&id_key(id));
                Ok(())
            }
            "move" => {
                self.handle(m)?;
                self.moves.push(m.clone());
                Ok(())
            }
            "ray" | "area" => {
                m.get("id").ok_or("a query needs an id, to find its answer by")?;
                if op == "ray" {
                    get(m, "from").and_then(dim::vec).ok_or("a ray needs from")?;
                    get(m, "to").and_then(dim::vec).ok_or("a ray needs to")?;
                } else {
                    dim::shape(m)?;
                }
                self.queries.push(m.clone());
                Ok(())
            }
            other => Err(format!("unknown physics effect {other:?}")),
        }
    }

    fn remove(&mut self, id: &Value) {
        if let Some(h) = self.bodies.remove(&id_key(id)) {
            self.pw.remove_body(h);
            let k = key(h);
            self.ids.remove(&k);
            self.changed.remove(&k);
            self.awake.remove(&k);
            self.forced.remove(&k);
            self.frozen.remove(&k);
            if let Some(name) = self.packed.remove(&k)
                && let Some(p) = self.packs.get_mut(&name)
            {
                p.members.retain(|m| *m != k);
                p.new_ids = true;
            }
            self.gone.push(id.clone());
            // Rapier dropped the body's joints with it.
            let joints = &self.pw.impulse_joints;
            self.joints.retain(|_, j| joints.get(*j).is_some());
            let held = &self.joints;
            self.breaks.retain(|k, _| held.contains_key(k));
        }
    }

    fn add(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        let id = m.get("id").filter(|v| !v.is_null()).ok_or("needs an id")?.clone();
        let pack = match get(m, "pack") {
            None => None,
            Some(v) => Some(v.as_str().filter(|s| !s.is_empty()).ok_or_else(|| format!("pack is a name, not {v}"))?.to_string()),
        };
        let mut b = match get(m, "type").and_then(Value::as_str).unwrap_or("dynamic") {
            "dynamic" => RigidBodyBuilder::dynamic(),
            "fixed" | "static" => RigidBodyBuilder::fixed(),
            "kinematic" => RigidBodyBuilder::kinematic_velocity_based(),
            "character" => RigidBodyBuilder::kinematic_position_based(),
            other => return Err(format!("unknown body type {other:?} (dynamic, fixed, kinematic, character)")),
        };
        if let Some(p) = get(m, "pos") {
            b = b.translation(dim::vec(p).ok_or("bad pos")?);
        }
        if let Some(v) = get(m, "vel") {
            b = b.linvel(dim::vec(v).ok_or("bad vel")?);
        }
        if let Some(s) = get(m, "spin") {
            b = b.angvel(dim::ang(s).ok_or("bad spin")?);
        }
        let n = |k: &str| get(m, k).and_then(num);
        if let Some(d) = n("damping") {
            b = b.linear_damping(d);
        }
        if let Some(d) = n("angular-damping") {
            b = b.angular_damping(d);
        }
        if let Some(g) = n("gravity-scale") {
            b = b.gravity_scale(g);
        }
        if flag(m, "lock-rotation") == Some(true) {
            b = b.lock_rotations();
        }
        if let Some(c) = flag(m, "ccd") {
            b = b.ccd_enabled(c);
        }
        if let Some(s) = flag(m, "can-sleep") {
            b = b.can_sleep(s);
        }
        let mut rb = b.build();
        if let Some(r) = get(m, "rot") {
            rb.set_rotation(dim::rot(r).ok_or("bad rot")?, false);
        }
        // Colliders: the body map is one shape, or "shapes" lists several,
        // each taking the body's material where it names none.
        let mut colliders = Vec::new();
        let parts: Vec<Map<String, Value>> = match get(m, "shapes").and_then(arr) {
            Some(list) => list
                .iter()
                .map(|s| {
                    let mut part = m.clone();
                    part.remove("shapes");
                    part.extend(s.as_object().cloned().unwrap_or_default());
                    part
                })
                .collect(),
            None if get(m, "shape").is_some() || get(m, "size").is_some() || get(m, "radius").is_some() => vec![m.clone()],
            None => vec![],
        };
        for p in &parts {
            colliders.push(self.collider(p)?);
        }
        // Replace a body that has this id.
        self.remove(&id);
        if let Some(i) = self.gone.iter().rposition(|g| *g == id) {
            self.gone.remove(i);
        }
        let h = self.pw.bodies.insert(rb);
        for c in colliders {
            self.pw.colliders.insert_with_parent(c, h, &mut self.pw.bodies);
        }
        self.bodies.insert(id_key(&id), h);
        self.ids.insert(key(h), id);
        self.changed.insert(key(h));
        if let Some(name) = pack {
            let p = self.packs.entry(name.clone()).or_default();
            p.members.push(key(h));
            p.new_ids = true;
            self.packed.insert(key(h), name);
        }
        Ok(())
    }

    fn collider(&self, m: &Map<String, Value>) -> Result<Collider, String> {
        let mut c = ColliderBuilder::new(dim::shape(m)?).active_events(ActiveEvents::COLLISION_EVENTS);
        let offset = match get(m, "offset") {
            Some(o) => Some(dim::vec(o).ok_or("bad offset")?),
            None => None,
        };
        let angle = match get(m, "angle") {
            Some(a) => Some(dim::rot(a).ok_or("bad angle")?),
            None => None,
        };
        if offset.is_some() || angle.is_some() {
            c = c.position(Pose::from_parts(offset.unwrap_or(Vector::ZERO), angle.unwrap_or(Rotation::IDENTITY)));
        }
        let n = |k: &str| get(m, k).and_then(num);
        if let Some(d) = n("density") {
            c = c.density(d);
        }
        if let Some(d) = n("mass") {
            c = c.mass(d);
        }
        if let Some(f) = n("friction") {
            c = c.friction(f);
        }
        if let Some(r) = n("restitution").or(n("bounce")) {
            c = c.restitution(r);
        }
        if let Some(s) = flag(m, "sensor") {
            c = c.sensor(s);
        }
        match get(m, "one-way") {
            None | Some(Value::Bool(false)) => {}
            Some(Value::String(d)) if d == "up" => {
                c = c.user_data(ONE_WAY).active_hooks(ActiveHooks::MODIFY_SOLVER_CONTACTS);
            }
            Some(v) => return Err(format!("bad one-way {v} (use \"up\")")),
        }
        let member = layers(get(m, "layers"))?;
        let filter = layers(get(m, "mask"))?;
        if member.is_some() || filter.is_some() {
            c = c.collision_groups(InteractionGroups::new(
                member.unwrap_or(Group::ALL),
                filter.unwrap_or(Group::ALL),
                InteractionTestMode::And,
            ));
        }
        Ok(c.build())
    }

    fn set(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        let h = self.handle(m)?;
        let rb = &mut self.pw.bodies[h];
        let mut frozen = self.frozen.get_mut(&key(h));
        if let Some(t) = get(m, "type").and_then(Value::as_str) {
            let t = match t {
                "dynamic" => RigidBodyType::Dynamic,
                "fixed" | "static" => RigidBodyType::Fixed,
                "kinematic" => RigidBodyType::KinematicVelocityBased,
                "character" => RigidBodyType::KinematicPositionBased,
                other => return Err(format!("unknown body type {other:?}")),
            };
            // A frozen body takes its new type, and the velocities below, when it thaws.
            match frozen.as_mut() {
                Some(f) => f.kind = t,
                None => rb.set_body_type(t, true),
            }
        }
        if let Some(p) = get(m, "pos") {
            rb.set_translation(dim::vec(p).ok_or("bad pos")?, true);
        }
        if let Some(r) = get(m, "rot") {
            rb.set_rotation(dim::rot(r).ok_or("bad rot")?, true);
        }
        if let Some(v) = get(m, "vel") {
            let v = dim::vec(v).ok_or("bad vel")?;
            match frozen.as_mut() {
                Some(f) => f.vel = v,
                None => rb.set_linvel(v, true),
            }
        }
        if let Some(s) = get(m, "spin") {
            let s = dim::ang(s).ok_or("bad spin")?;
            match frozen.as_mut() {
                Some(f) => f.spin = s,
                None => rb.set_angvel(s, true),
            }
        }
        let n = |k: &str| get(m, k).and_then(num);
        if let Some(d) = n("damping") {
            rb.set_linear_damping(d);
        }
        if let Some(d) = n("angular-damping") {
            rb.set_angular_damping(d);
        }
        if let Some(g) = n("gravity-scale") {
            rb.set_gravity_scale(g, true);
        }
        if let Some(e) = flag(m, "enabled") {
            rb.set_enabled(e);
        }
        match flag(m, "sleep") {
            Some(true) => rb.sleep(),
            Some(false) => rb.wake_up(true),
            None => {}
        }
        self.changed.insert(key(h));
        Ok(())
    }

    fn push(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        let h = self.handle(m)?;
        let rb = &mut self.pw.bodies[h];
        if let Some(f) = self.frozen.get_mut(&key(h)) {
            // A frozen body keeps its kicks for when it thaws (as velocity, at its centre); a force acts over a step, so it is dropped.
            if let Some(i) = get(m, "impulse") {
                let i = dim::vec(i).ok_or("bad impulse")?;
                let mass = rb.mass();
                if mass > 0.0 {
                    f.vel += i / mass;
                }
            }
            return Ok(());
        }
        if let Some(i) = get(m, "impulse") {
            let i = dim::vec(i).ok_or("bad impulse")?;
            match get(m, "at") {
                Some(at) => rb.apply_impulse_at_point(i, dim::vec(at).ok_or("bad at")?, true),
                None => rb.apply_impulse(i, true),
            }
        }
        if let Some(t) = get(m, "spin") {
            rb.apply_torque_impulse(dim::ang(t).ok_or("bad spin")?, true);
        }
        if let Some(f) = get(m, "force") {
            let f = dim::vec(f).ok_or("bad force")?;
            match get(m, "at") {
                Some(at) => rb.add_force_at_point(f, dim::vec(at).ok_or("bad at")?, true),
                None => rb.add_force(f, true),
            }
            self.forced.insert(key(h));
        }
        if let Some(t) = get(m, "torque") {
            rb.add_torque(dim::ang(t).ok_or("bad torque")?, true);
            self.forced.insert(key(h));
        }
        Ok(())
    }

    fn joint(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        let id = m.get("id").filter(|v| !v.is_null()).ok_or("needs an id")?;
        let body = |k: &str| -> Result<RigidBodyHandle, String> {
            let v = m.get(k).ok_or_else(|| format!("a joint needs {k}"))?;
            self.bodies.get(&id_key(v)).copied().ok_or_else(|| format!("no body {v}"))
        };
        let (a, b) = (body("a")?, body("b")?);
        let n = |k: &str| get(m, k).and_then(num);
        let kind = get(m, "kind").and_then(Value::as_str).unwrap_or("hinge");
        // The axis the limits and motor act on.
        let (mut j, axis) = match kind {
            "hinge" | "revolute" => (dim::hinge(m), Some(JointAxis::AngX)),
            "fixed" | "weld" => (FixedJointBuilder::new().build().into(), None),
            "slider" | "prismatic" => {
                let ax = get(m, "axis").and_then(dim::vec).and_then(|v| v.try_normalize()).ok_or("a slider needs axis")?;
                (dim::slider(ax), Some(JointAxis::LinX))
            }
            "rope" => (RopeJointBuilder::new(n("length").ok_or("a rope needs length")?).build().into(), None),
            "spring" => (
                SpringJointBuilder::new(
                    n("length").ok_or("a spring needs length")?,
                    n("stiffness").unwrap_or(100.0),
                    n("damping").unwrap_or(1.0),
                )
                .build()
                .into(),
                None,
            ),
            "ball" => (dim::ball_joint().ok_or("ball joints are 3D only; use hinge")?, None),
            other => return Err(format!("unknown joint kind {other:?} (hinge, fixed, slider, rope, spring, ball)")),
        };
        if let Some(p) = get(m, "anchor-a") {
            j.set_local_anchor1(dim::vec(p).ok_or("bad anchor-a")?);
        }
        if let Some(p) = get(m, "anchor-b") {
            j.set_local_anchor2(dim::vec(p).ok_or("bad anchor-b")?);
        }
        if matches!(kind, "fixed" | "weld") {
            // A weld holds the two at the turn they have now (its frame on b is turned by
            // b's rotation back to a's), rather than turning them to face the same way.
            let (ra, rb) = (*self.pw.bodies[a].rotation(), *self.pw.bodies[b].rotation());
            j.local_frame2.rotation = rb.inverse() * ra;
        }
        j.set_contacts_enabled(flag(m, "collide").unwrap_or(false));
        if let Some(ax) = axis {
            if let Some(l) = get(m, "limits").and_then(arr) {
                let (lo, hi) = (l.first().and_then(num), l.get(1).and_then(num));
                j.set_limits(ax, [lo.ok_or("bad limits")?, hi.ok_or("bad limits")?]);
            }
            let damping = n("motor-damping").unwrap_or(1.0);
            if let Some(t) = n("motor-target") {
                j.set_motor_position(ax, t, n("motor-stiffness").unwrap_or(100.0), damping);
            } else if let Some(s) = n("motor-speed") {
                j.set_motor_velocity(ax, s, damping);
            }
            if let Some(f) = n("motor-force") {
                j.set_motor_max_force(ax, f);
            }
        }
        let limit = |k: &str| match get(m, k) {
            None => Ok(Real::INFINITY),
            Some(v) => num(v).filter(|f| *f >= 0.0).ok_or_else(|| format!("{k} is a number from 0 up, not {v}")),
        };
        let (force, torque) = (limit("break-force")?, limit("break-torque")?);
        if let Some(old) = self.joints.remove(&id_key(id)) {
            self.pw.remove_impulse_joint(old);
        }
        self.breaks.remove(&id_key(id));
        if force.is_finite() || torque.is_finite() {
            self.breaks.insert(id_key(id), Break { id: id.clone(), force, torque });
        }
        let h = self.pw.insert_impulse_joint(a, b, j);
        self.joints.insert(id_key(id), h);
        Ok(())
    }

    /// `freeze`: stop bodies where they are (`on`, default true) or let them go
    /// again (`on: false`). Bodies: `ids`, `id`, or `all: true` (less `except`).
    /// A frozen body is kinematic with no velocity, so it holds still in the
    /// air and others bump into it as into a wall; it thaws with the velocity
    /// it had, plus the impulses it was given while frozen.
    fn freeze(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        let on = flag(m, "on").unwrap_or(true);
        let keys: Vec<RigidBodyHandle> = if flag(m, "all") == Some(true) {
            let skip: BTreeSet<String> = get(m, "except").and_then(arr).map(|a| a.iter().map(id_key).collect()).unwrap_or_default();
            self.bodies.iter().filter(|(id, _)| !skip.contains(*id)).map(|(_, h)| *h).collect()
        } else {
            let ids = match get(m, "ids").and_then(arr) {
                Some(a) => a.clone(),
                None => vec![m.get("id").cloned().ok_or("freeze needs ids, an id or all: true")?],
            };
            let mut hs = Vec::new();
            for id in &ids {
                hs.push(*self.bodies.get(&id_key(id)).ok_or_else(|| format!("no body {id}"))?);
            }
            hs
        };
        for h in keys {
            let k = key(h);
            let rb = &mut self.pw.bodies[h];
            if on {
                // Only moving kinds freeze; a fixed body is still already, and a character moves only when told to.
                if self.frozen.contains_key(&k) || !matches!(rb.body_type(), RigidBodyType::Dynamic | RigidBodyType::KinematicVelocityBased) {
                    continue;
                }
                self.frozen.insert(k, Frozen { kind: rb.body_type(), vel: rb.linvel(), spin: rb.angvel() });
                rb.set_body_type(RigidBodyType::KinematicVelocityBased, true);
                rb.set_linvel(Vector::ZERO, true);
                rb.set_angvel(AngVector::default(), true);
            } else if let Some(f) = self.frozen.remove(&k) {
                rb.set_body_type(f.kind, true);
                rb.set_linvel(f.vel, true);
                rb.set_angvel(f.spin, true);
            } else {
                continue;
            }
            self.changed.insert(k);
        }
        Ok(())
    }

    /// Start a force field, change one (only the keys given; `life` given starts its clock
    /// again), or stop it with `off: true`.
    fn field(&mut self, m: &Map<String, Value>) -> Result<(), String> {
        let id = m.get("id").filter(|v| !v.is_null()).ok_or("a field needs an id")?.clone();
        let k = id_key(&id);
        if flag(m, "off") == Some(true) {
            self.fields.remove(&k);
            return Ok(());
        }
        let old = self.fields.get(&k);
        let mut spec = old.map(|f| f.spec.clone()).unwrap_or_default();
        for (key, v) in m {
            if key != "physics" && key != "id" {
                spec.insert(key.clone(), v.clone());
            }
        }
        let mut f = Field::parse(id, spec, self.up)?;
        if let Some(o) = old
            && !m.contains_key("life")
        {
            f.age = o.age;
        }
        self.fields.insert(k, f);
        Ok(())
    }

    /// Give every dynamic body in a field's reach its push for the step ahead (as a force
    /// for this step only), then age the fields by `dt` and drop those whose life ran out.
    fn push_fields(&mut self, dt: Real) {
        if self.fields.is_empty() {
            return;
        }
        let fields: Vec<(&Field, Real)> = self.fields.values().map(|f| (f, f.now())).filter(|(_, w)| *w > 0.0).collect();
        for (h, rb) in self.pw.bodies.iter_mut() {
            if !rb.is_dynamic() {
                continue;
            }
            let groups = || {
                let cs = &self.pw.colliders;
                rb.colliders().iter().filter_map(|c| cs.get(*c)).fold(Group::empty(), |g, c| g | c.collision_groups().memberships)
            };
            let (p, v) = (rb.center_of_mass(), rb.linvel());
            let mut a = Vector::ZERO;
            for (f, w) in &fields {
                if f.layers.is_some_and(|l| !groups().intersects(l)) {
                    continue;
                }
                a += f.accel(p, v) * *w;
            }
            if a != Vector::ZERO {
                let mass = rb.mass();
                rb.add_force(a * mass, true);
                self.forced.insert(key(h));
            }
        }
        let mut spent = Vec::new();
        for (k, f) in self.fields.iter_mut() {
            f.age += dt;
            if f.life.is_some_and(|l| f.age >= l) {
                spent.push(k.clone());
            }
        }
        for k in spent {
            if let Some(f) = self.fields.remove(&k) {
                self.spent.push(f.id);
            }
        }
    }

    /// A copy without the snapshots, recording or rewind: what a snapshot or checkpoint keeps.
    fn bare(&self) -> World {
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
    fn become_copy(&mut self, w: &World) {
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

    /// The packs to report: those with a body that moved (or was added or removed), each as
    /// `"name":{"pos":[..],"rot":[..]}` plus `"ids"` when its bodies changed. An emptied
    /// pack is reported once, empty, and forgotten.
    fn write_packs(&mut self, moved: &BTreeSet<String>) -> Vec<String> {
        let mut out = Vec::new();
        let mut empty = Vec::new();
        for (name, p) in self.packs.iter_mut() {
            if !p.new_ids && !moved.contains(name) {
                continue;
            }
            let bodies = &self.pw.bodies;
            let rbs: Vec<&RigidBody> = p.members.iter().filter_map(|k| bodies.get(RigidBodyHandle::from_raw_parts(k.0, k.1))).collect();
            let pos = Out::row(|o| rbs.iter().for_each(|rb| dim::write_pos(o, rb)));
            let rot = Out::row(|o| rbs.iter().for_each(|rb| dim::write_rot(o, rb)));
            let mut fields = format!("\"pos\":{pos},\"rot\":{rot}");
            if p.new_ids {
                let ids: Vec<String> = p.members.iter().filter_map(|k| self.ids.get(k)).map(Value::to_string).collect();
                fields.push_str(&format!(",\"ids\":[{}]", ids.join(",")));
                p.new_ids = false;
            }
            out.push(format!("{}:{{{fields}}}", Value::from(name.as_str())));
            if p.members.is_empty() {
                empty.push(name.clone());
            }
        }
        for name in empty {
            self.packs.remove(&name);
        }
        out
    }

    /// Break the joints that held more than their `break-force` (or `break-torque`) in the
    /// step just taken: the force is the joint's impulse over its last substep (the solver
    /// takes `iterations` substeps a step, and keeps the last one's impulse).
    fn break_joints(&mut self, dt: Real) {
        let dt = dt / self.pw.integration_parameters.num_solver_iterations.max(1) as Real;
        let lin = dim::DIM as usize;
        let ang = if lin == 2 { 1 } else { 3 };
        let mut snap = Vec::new();
        for (k, b) in &self.breaks {
            let Some(j) = self.joints.get(k).and_then(|h| self.pw.impulse_joints.get(*h)) else { continue };
            let size = |r: std::ops::Range<usize>| r.map(|i| j.impulses[i] * j.impulses[i]).sum::<Real>().sqrt() / dt;
            if size(0..lin) > b.force || size(lin..lin + ang) > b.torque {
                snap.push(k.clone());
            }
        }
        for k in snap {
            if let Some(h) = self.joints.remove(&k) {
                self.pw.remove_impulse_joint(h);
            }
            if let Some(b) = self.breaks.remove(&k) {
                self.broken.push(b.id);
            }
        }
    }

    /// Play the rewind back by `dt` (times its speed): put the bodies where they were, step by
    /// step backwards, and on reaching its checkpoint become that world. Returns what to report
    /// as `rewind`: the seconds left, or "done".
    fn rewind_tick(&mut self, dt: Real) -> Option<String> {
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

    /// Run the queued `move`s, step by dt (not when it is 0), answer the
    /// queued queries, and write what changed as JSON for `input.physics`.
    pub fn tick(&mut self, dt: f32) -> String {
        // A rewind plays in the game's time, whatever the world's own clock says; nothing steps meanwhile.
        if self.rec.as_ref().is_some_and(|r| r.checkpoints.is_empty()) {
            let now = Arc::new(self.bare());
            let rec = self.rec.as_mut().unwrap();
            rec.checkpoints.push_back((rec.next, now));
        }
        let rewound = self.rewind_tick(dt);
        let rewinding = rewound.is_some();
        let dt = if rewinding { 0.0 } else { dt * self.time };
        let events = Events::default();
        let moves = if rewinding {
            self.moves.clear();
            Vec::new()
        } else {
            std::mem::take(&mut self.moves)
        };
        let mut grounded = Vec::new();
        for m in &moves {
            if let Ok(h) = self.handle(m) {
                let t = self.character_move(h, m, dt);
                let below = t.ground.and_then(|c| self.id_of_collider(c)).map_or("null".to_string(), |i| i.to_string());
                grounded.push(Out::row(|o| {
                    o.raw(&m["id"].to_string());
                    for b in [t.down, t.up, t.left, t.right] {
                        o.raw(if b { "true" } else { "false" });
                    }
                    o.raw(&below);
                }));
            }
        }
        if dt > 0.0 {
            // Recording: where each body that moves in this step was before it.
            let before: Vec<(Key, Pose)> = match self.rec {
                Some(_) => self.pw.bodies.iter().filter(|(_, rb)| !rb.is_fixed()).map(|(h, rb)| (key(h), *rb.position())).collect(),
                None => Vec::new(),
            };
            self.push_fields(dt);
            self.pw.integration_parameters.dt = dt;
            self.pw.step_with_events(&Hooks { up: self.up }, &events);
            if let Some(rec) = self.rec.as_mut() {
                let bodies = &self.pw.bodies;
                let moved: Vec<(Key, Pose)> = before
                    .into_iter()
                    .filter(|(k, p)| bodies.get(RigidBodyHandle::from_raw_parts(k.0, k.1)).is_some_and(|rb| rb.position() != p))
                    .collect();
                rec.frames.push_back((dt, Arc::new(moved)));
                rec.next += 1;
                rec.since += dt;
                rec.trim();
            }
            self.break_joints(dt);
        }
        for k in std::mem::take(&mut self.forced) {
            if let Some(rb) = self.pw.bodies.get_mut(RigidBodyHandle::from_raw_parts(k.0, k.1)) {
                rb.reset_forces(false);
                rb.reset_torques(false);
            }
        }
        let queries = std::mem::take(&mut self.queries);
        let (mut contacts, mut ended) = (Vec::new(), Vec::new());
        for (started, c1, c2) in events.0.into_inner().unwrap() {
            if let (Some(a), Some(b)) = (self.id_of_collider(c1), self.id_of_collider(c2)) {
                let pair = format!("[{a},{b}]");
                if started { contacts.push(pair) } else { ended.push(pair) }
            }
        }
        let (mut hits, mut areas) = (Vec::new(), Vec::new());
        for q in queries {
            if q.contains_key("from") {
                hits.push(self.ray(&q));
            } else {
                areas.push(self.area(&q));
            }
        }
        let mut bodies = Vec::new();
        let mut awake = BTreeSet::new();
        let mut moved_packs = BTreeSet::new();
        for (h, rb) in self.pw.bodies.iter() {
            let k = key(h);
            let moving = !rb.is_fixed() && !rb.is_sleeping();
            if moving {
                awake.insert(k);
            }
            let report = moving || self.changed.contains(&k) || self.awake.contains(&k);
            if let Some(name) = self.packed.get(&k) {
                if report {
                    moved_packs.insert(name.clone());
                }
                continue;
            }
            if report && let Some(id) = self.ids.get(&k) {
                bodies.push(Out::row(|o| {
                    o.raw(&id.to_string());
                    dim::write_body(o, rb);
                }));
            }
        }
        self.awake = awake;
        self.changed.clear();
        let gone: Vec<String> = std::mem::take(&mut self.gone).iter().map(Value::to_string).collect();
        let mut out = format!("{{\"dim\":{}", dim::DIM);
        for (name, list) in [
            ("bodies", bodies),
            ("gone", gone),
            ("contacts", contacts),
            ("ended", ended),
            ("hits", hits),
            ("areas", areas),
            ("moves", grounded),
            ("broken", std::mem::take(&mut self.broken).iter().map(Value::to_string).collect()),
            ("spent", std::mem::take(&mut self.spent).iter().map(Value::to_string).collect()),
        ] {
            if !list.is_empty() {
                out.push_str(&format!(",\"{name}\":[{}]", list.join(",")));
            }
        }
        if let Some(r) = rewound {
            out.push_str(&format!(",\"rewind\":{r}"));
        }
        let packs = self.write_packs(&moved_packs);
        if !packs.is_empty() {
            out.push_str(&format!(",\"packs\":{{{}}}", packs.join(",")));
        }
        out.push('}');
        // A checkpoint after the report, so it holds nothing still to report.
        if dt > 0.0 && self.rec.as_ref().is_some_and(|r| r.since >= CHECKPOINT_EVERY) {
            let now = Arc::new(self.bare());
            let rec = self.rec.as_mut().unwrap();
            rec.checkpoints.push_back((rec.next, now));
            rec.since = 0.0;
        }
        out
    }

    /// The colliders a query looks at, in a fixed order: not those of its
    /// `exclude` bodies, and no sensors unless it asks with `sensors: true`.
    ///
    /// Queries test every collider rather than going through the broad
    /// phase, whose boxes only catch up with the bodies at the next step
    /// (and refreshing it between steps would hide new bodies from the
    /// solver). For the few hundred bodies of a game this costs little.
    fn query_colliders<'a>(&'a self, q: &Map<String, Value>) -> impl Iterator<Item = (ColliderHandle, &'a Collider)> + use<'a> {
        let skip: BTreeSet<Key> = get(q, "exclude")
            .and_then(arr)
            .map(|a| a.iter().filter_map(|id| self.bodies.get(&id_key(id)).map(|h| key(*h))).collect())
            .unwrap_or_default();
        let sensors = flag(q, "sensors") == Some(true);
        self.pw.colliders.iter().filter(move |(_, c)| {
            c.is_enabled() && (sensors || !c.is_sensor()) && c.parent().is_some_and(|p| !skip.contains(&key(p)))
        })
    }

    /// `[query-id body-id point.. normal.. distance]`, or `[query-id null]`.
    fn ray(&self, q: &Map<String, Value>) -> String {
        let qid = q["id"].to_string();
        let from = dim::vec(&q["from"]).unwrap_or(Vector::ZERO);
        let to = dim::vec(&q["to"]).unwrap_or(Vector::ZERO);
        let len = (to - from).length();
        let mut best: Option<(ColliderHandle, RayIntersection)> = None;
        if let Some(dir) = (to - from).try_normalize() {
            let ray = Ray::new(from, dir);
            for (h, c) in self.query_colliders(q) {
                if let Some(i) = c.shape().cast_ray_and_get_normal(c.position(), &ray, len, true)
                    && best.as_ref().is_none_or(|(_, b)| i.time_of_impact < b.time_of_impact) {
                    best = Some((h, i));
                }
            }
        }
        match best.and_then(|(c, i)| Some((self.id_of_collider(c)?, i))) {
            Some((id, i)) => Out::row(|o| {
                o.raw(&qid);
                o.raw(&id.to_string());
                dim::write_vec(o, from + (to - from).normalize() * i.time_of_impact);
                dim::write_vec(o, i.normal);
                o.nums(&[i.time_of_impact]);
            }),
            None => format!("[{qid},null]"),
        }
    }

    /// `[query-id [body-id ...]]`: the bodies overlapping a shape at `pos`.
    fn area(&self, q: &Map<String, Value>) -> String {
        let qid = q["id"].to_string();
        let Ok(shape) = dim::shape(q) else { return format!("[{qid},[]]") };
        let pos = get(q, "pos").and_then(dim::vec).unwrap_or(Vector::ZERO);
        let rot = get(q, "rot").and_then(dim::rot).unwrap_or(Rotation::IDENTITY);
        let at = Pose::from_parts(pos, rot);
        let dispatcher = self.pw.narrow_phase.query_dispatcher();
        let mut found = BTreeSet::new();
        let mut ids = Vec::new();
        for (_, c) in self.query_colliders(q) {
            let pos12 = at.inv_mul(c.position());
            if dispatcher.intersection_test(&pos12, shape.as_ref(), c.shape()).is_ok_and(|hit| hit.intersecting) {
                let p = c.parent().unwrap();
                if found.insert(key(p))
                    && let Some(id) = self.ids.get(&key(p)) {
                    ids.push(id.to_string());
                }
            }
        }
        format!("[{qid},[{}]]", ids.join(","))
    }

    /// Move a body by `by` this tick, sliding along what it runs into
    /// (collide and slide). Returns what it ends up touching: `down` is
    /// standing on a floor, a surface less steep than `slope` (radians from
    /// flat, default 0.8), and `ground` the collider of that floor.
    ///
    /// Rapier has a character controller, but its 2D version measures slope
    /// angles with a sign, so it sticks to walls on one side; this one treats
    /// both dimensions and both sides alike.
    fn character_move(&mut self, h: RigidBodyHandle, m: &Map<String, Value>, dt: f32) -> Touching {
        let Some(by) = get(m, "by").and_then(dim::vec) else { return Touching::default() };
        let rb = &self.pw.bodies[h];
        let Some(&c) = rb.colliders().first() else { return Touching::default() };
        let col = &self.pw.colliders[c];
        // From the body, not the collider: a `set` of `pos` this update moved the body, and the collider only follows at
        // the next step. The collider's own `offset` still applies, and comes off again when the body is placed.
        let body = *rb.position();
        let mut start = col.position_wrt_parent().map_or(body, |local| body * *local);
        let (shape, offset) = (col.shared_shape().clone(), start.translation - body.translation);
        let n = |k: &str| get(m, k).and_then(num);
        let up = self.up;
        let unit = self.pw.integration_parameters.length_unit;
        let floor_cos = n("slope").unwrap_or(0.8).cos();
        // Keep this gap to everything, so the next cast starts clear.
        let skin = 0.01 * unit;
        let height = shape.compute_local_aabb().half_extents().dot(up.abs()) * 2.0;
        // The casts below ignore what they start inside, so first get out of anything that moved into the
        // character since its last move (a kinematic lift rising into it, a platform sliding against it).
        start.translation = self.push_out(h, shape.as_ref(), start, skin, floor_cos, dt);
        let snap = match get(m, "snap") {
            Some(Value::Bool(false)) => 0.0,
            Some(v) => num(v).unwrap_or(0.0),
            None => 0.2 * height,
        };
        let cast = |from: Vector, dir: Vector, dist: Real, ignore: &[ColliderHandle]| {
            let at = Pose::from_parts(from, start.rotation);
            let bottom = {
                let a = shape.compute_aabb(&at);
                a.center().dot(up) - a.half_extents().dot(up.abs())
            };
            // A one-way platform counts only when moving down onto it from above.
            let skip = |ch: ColliderHandle, o: &Collider| {
                !ignore.contains(&ch)
                    && !(o.user_data == ONE_WAY && (dir.dot(up) >= 0.0 || {
                        let a = o.compute_aabb();
                        a.center().dot(up) + a.half_extents().dot(up.abs()) > bottom + 2.0 * skin
                    }))
            };
            let filter = QueryFilter::default().exclude_rigid_body(h).exclude_sensors().predicate(&skip);
            let opts = ShapeCastOptions {
                target_distance: skin,
                stop_at_penetration: false,
                max_time_of_impact: dist,
                compute_impact_geometry_on_penetration: true,
            };
            self.pw.query_pipeline_with_filter(filter).cast_shape(&at, dir, shape.as_ref(), opts)
        };
        // A hit we are not moving into (touching it, moving along or away)
        // is skipped, or sliding along a floor would stop at every step.
        let first_hit_past = |from: Vector, dir: Vector, dist: Real, past: &[ColliderHandle]| {
            let mut ignore = past.to_vec();
            for _ in 0..4 {
                let (ch, hit) = cast(from, dir, dist, &ignore)?;
                let mut normal = hit.normal1;
                if normal.dot(dir) > 0.0 {
                    normal = -normal;
                }
                if hit.time_of_impact > 0.0 || normal.dot(dir) < -1.0e-3 {
                    return Some((ch, hit.time_of_impact, normal));
                }
                ignore.push(ch);
            }
            None
        };
        let first_hit = |from: Vector, dir: Vector, dist: Real| first_hit_past(from, dir, dist, &[]);
        let floor = |at: Vector| first_hit(at, -up, 2.0 * skin).filter(|(_, _, n)| n.dot(up) >= floor_cos).map(|(ch, _, _)| ch);
        let was_grounded = floor(start.translation);
        // Riding: the ground moves this step, so the character goes with it. The move itself is made against
        // where the ground is now, and the ground's own motion added after it (see below), so a rising floor
        // lifts the character instead of the step moving the floor up into it.
        let ride = if matches!(get(m, "ride"), Some(Value::Bool(true)))
            && let Some(ground) = was_grounded.and_then(|ch| self.pw.colliders.get(ch)?.parent())
            && let Some(other) = self.pw.bodies.get(ground)
        {
            Some((other.colliders().to_vec(), other.linvel() * dt))
        } else {
            None
        };
        let was_grounded = was_grounded.is_some();
        let mut pos = start.translation;
        let mut remaining = by;
        let mut grounded = false;
        let mut pushed = Vec::new();
        for _ in 0..4 {
            let len = remaining.length();
            if len < 1.0e-5 * unit {
                break;
            }
            let dir = remaining / len;
            let Some((ch, toi, normal)) = first_hit(pos, dir, len) else {
                pos += remaining;
                break;
            };
            pos += dir * toi;
            remaining -= dir * toi;
            pushed.push((ch, normal, remaining));
            if normal.dot(up) >= floor_cos {
                // A floor: keep going sideways, along its slope.
                grounded = true;
                let side = remaining - up * remaining.dot(up);
                remaining = side - normal * side.dot(normal);
            } else {
                // A wall or a ceiling: slide along it, but a wall never lifts.
                let mut slide = remaining - normal * remaining.dot(normal);
                if normal.dot(up) > -0.1 && slide.dot(up) > 0.0 && by.dot(up) <= 0.0 {
                    slide -= up * slide.dot(up);
                }
                remaining = slide;
            }
        }
        // Stick to the ground when walking off a small drop or down a slope.
        if was_grounded && !grounded && by.dot(up) <= 0.0 && snap > 0.0
            && let Some((_, toi, normal)) = first_hit(pos, -up, snap)
            && normal.dot(up) >= floor_cos
        {
            pos -= up * toi;
            grounded = true;
        }
        let ground = floor(pos);
        grounded = grounded || ground.is_some();
        let touching = |dir: Vector| first_hit(pos, dir, 2.0 * skin).is_some();
        // A wall is steeper than a floor: a walkable slope beside the character is not one.
        let wall = |dir: Vector| first_hit(pos, dir, 2.0 * skin).is_some_and(|(_, _, n)| n.dot(up) < floor_cos);
        let t = Touching {
            down: grounded,
            up: touching(up),
            left: wall(-Vector::X),
            right: wall(Vector::X),
            ground,
        };
        // Then the ground's motion, past the ground itself (it moves too) but stopping at anything else.
        if let Some((past, shift)) = ride
            && let Some(dir) = shift.try_normalize()
        {
            let len = shift.length();
            pos += dir * first_hit_past(pos, dir, len, &past).map_or(len, |(_, toi, _)| toi);
        }
        // With "push" (the character's mass), it shoves dynamic bodies it runs into.
        if let Some(mass) = n("push").filter(|m| *m > 0.0) {
            for (ch, normal, left) in pushed {
                let Some(parent) = self.pw.colliders.get(ch).and_then(|c| c.parent()) else { continue };
                let into = left.dot(-normal).max(0.0) / dt.max(1.0 / 240.0);
                if let Some(other) = self.pw.bodies.get_mut(parent).filter(|b| b.is_dynamic()) {
                    other.apply_impulse(-normal * (mass * into), true);
                }
            }
        }
        let pos = pos - offset;
        let rb = &mut self.pw.bodies[h];
        if rb.body_type() == RigidBodyType::KinematicPositionBased {
            rb.set_next_kinematic_translation(pos);
        } else {
            rb.set_translation(pos, true);
        }
        self.changed.insert(key(h));
        t
    }
}

impl World {
    /// Where a character's `shape` at `at` ends up once pushed out of the solid colliders it overlaps,
    /// deepest first, along each contact's normal to `skin` clear. A one-way platform pushes only up,
    /// and only as far as it rose into the character in a step of `dt`, so one jumping up through
    /// it is not popped on top.
    fn push_out(&self, h: RigidBodyHandle, shape: &dyn Shape, mut at: Pose, skin: Real, floor_cos: Real, dt: Real) -> Vector {
        let dispatcher = self.pw.narrow_phase.query_dispatcher();
        let filter = QueryFilter::default().exclude_rigid_body(h).exclude_sensors();
        for _ in 0..4 {
            let mut near: Vec<ColliderHandle> =
                self.pw.query_pipeline_with_filter(filter).intersect_shape(at, shape).map(|(ch, _)| ch).collect();
            // In handle order, so a tie between equally deep overlaps goes the same way every run.
            near.sort_by_key(|ch| ch.into_raw_parts());
            let mut deepest: Option<(Real, Vector)> = None;
            for ch in near {
                let Some(c) = self.pw.colliders.get(ch) else { continue };
                let Ok(Some(hit)) = dispatcher.contact(&at.inv_mul(c.position()), shape, c.shape(), 0.0) else { continue };
                // normal1 points from the character toward the other shape, in the character's frame.
                let out = -(at.rotation * hit.normal1);
                let rose = || {
                    let v = c.parent().and_then(|b| self.pw.bodies.get(b)).map_or(0.0, |b| b.linvel().dot(self.up));
                    v.max(0.0) * dt + 2.0 * skin
                };
                if hit.dist >= 0.0 || (c.user_data == ONE_WAY && (out.dot(self.up) < floor_cos || -hit.dist > rose())) {
                    continue;
                }
                if deepest.is_none_or(|(d, _)| hit.dist < d) {
                    deepest = Some((hit.dist, out));
                }
            }
            let Some((dist, out)) = deepest else { break };
            at.translation += out * (skin - dist);
        }
        at.translation
    }
}

/// What a moved character ends up touching.
#[derive(Default)]
struct Touching {
    down: bool,
    up: bool,
    /// Against a surface on the -x side, or the +x side.
    left: bool,
    right: bool,
    /// The collider it stands on.
    ground: Option<ColliderHandle>,
}
