//! Character movement (`move`): collide and slide, and pushing a character out of what it overlaps.

use super::{get, key, World, ONE_WAY};
use super::super::dim;
use super::super::rapier::parry::query::ShapeCastOptions;
use super::super::rapier::prelude::*;
use super::super::super::num;
use serde_json::{Map, Value};

impl World {
    /// Move a body by `by` this tick, sliding along what it runs into
    /// (collide and slide). Returns what it ends up touching: `down` is
    /// standing on a floor, a surface less steep than `slope` (radians from
    /// flat, default 0.8), and `ground` the collider of that floor.
    ///
    /// Rapier has a character controller, but its 2D version measures slope
    /// angles with a sign, so it sticks to walls on one side; this one treats
    /// both dimensions and both sides alike.
    pub(super) fn character_move(&mut self, h: RigidBodyHandle, m: &Map<String, Value>, dt: f32) -> Touching {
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
        let cast = |from: Vector, dir: Vector, dist: Real, gap: Real, ignore: &[ColliderHandle]| {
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
                target_distance: gap,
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
                let (ch, hit) = cast(from, dir, dist, skin, &ignore)?;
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
        // What is beside the character or over it. The way a surface faces says which: a ceiling is as flat as a
        // floor, and a wall is steeper than both. The cast looks past the others, so a crate that leans on the
        // character hides no ceiling, and it keeps no gap, so it doesn't run into what the character slides along.
        let touches = |dir: Vector, faces: &dyn Fn(Real) -> bool| {
            let mut past = Vec::new();
            for _ in 0..4 {
                let Some((ch, hit)) = cast(pos, dir, 3.0 * skin, 0.0, &past) else { return false };
                let normal = if hit.normal1.dot(dir) > 0.0 { -hit.normal1 } else { hit.normal1 };
                if faces(normal.dot(up)) {
                    return true;
                }
                past.push(ch);
            }
            false
        };
        let wall = |dir: Vector| touches(dir, &|n| n.abs() < floor_cos);
        let t = Touching {
            down: grounded,
            up: touches(up, &|n| n <= -floor_cos),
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
pub(super) struct Touching {
    pub(super) down: bool,
    pub(super) up: bool,
    /// Against a surface on the -x side, or the +x side.
    pub(super) left: bool,
    pub(super) right: bool,
    /// The collider it stands on.
    pub(super) ground: Option<ColliderHandle>,
}
