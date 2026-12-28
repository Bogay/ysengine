//! Force fields (`field`): what each one is, how hard it pushes, and the step that applies them.

use super::{flag, get, key, layers, World};
use super::super::dim;
use super::super::rapier::prelude::*;
use super::super::super::{id_key, num};
use serde_json::{Map, Value};

/// A force field: a pull toward a point (a black hole; negative pushes away), a swirl around
/// an axis (a tornado) or a wind, as an acceleration, so heavy and light bodies move alike.
/// Its strength fades out toward `radius` and in and out over `grow` and `fade`.
#[derive(Clone)]
pub(super) struct Field {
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

impl World {
    /// Start a force field, change one (only the keys given; `life` given starts its clock
    /// again), or stop it with `off: true`.
    pub(super) fn field(&mut self, m: &Map<String, Value>) -> Result<(), String> {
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
    pub(super) fn push_fields(&mut self, dt: Real) {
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
}
