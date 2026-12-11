//! The 2D physics world: rapier2d plus the parts of the effect format that
//! depend on the dimension (vectors, rotations, shapes). The rest is in
//! world.rs, shared with dim3.rs.

use rapier2d as rapier;

/// Dimension-specific parsing and output.
mod dim {
    use super::rapier::prelude::*;
    use super::super::{arr, num, Out};
    use serde_json::{Map, Value};

    pub const DIM: u8 = 2;

    /// `[x y]`
    pub fn vec(v: &Value) -> Option<Vector> {
        let a = arr(v)?;
        Some(Vector::new(num(a.first()?)?, num(a.get(1)?)?))
    }

    /// The default `up` for characters: -y, because y grows down the screen.
    pub fn default_up() -> Vector {
        Vector::new(0.0, -1.0)
    }

    /// A rotation in radians.
    pub fn rot(v: &Value) -> Option<Rotation> {
        num(v).map(Rotation::new)
    }

    /// Angular velocity or torque: a number.
    pub fn ang(v: &Value) -> Option<AngVector> {
        num(v)
    }

    /// `[id x y rot vx vy spin]`
    pub fn write_body(o: &mut Out, rb: &RigidBody) {
        let t = rb.translation();
        let v = rb.linvel();
        o.nums(&[t.x, t.y, rb.rotation().angle(), v.x, v.y, rb.angvel()]);
    }

    pub fn write_pos(o: &mut Out, rb: &RigidBody) {
        let t = rb.translation();
        o.nums(&[t.x, t.y]);
    }

    pub fn write_rot(o: &mut Out, rb: &RigidBody) {
        o.nums(&[rb.rotation().angle()]);
    }

    /// The way round at a point `out` from the middle: +x turns toward +y (the plane has one axis).
    pub fn around(_axis: Vector, out: Vector) -> Vector {
        Vector::new(-out.y, out.x)
    }

    pub fn write_vec(o: &mut Out, v: Vector) {
        o.nums(&[v.x, v.y]);
    }

    fn points(v: Option<&Value>) -> Result<Vec<Vector>, String> {
        let a = v.and_then(arr).ok_or("needs points: [[x y] ...]")?;
        a.iter().map(|p| vec(p).ok_or_else(|| format!("bad point {p}"))).collect()
    }

    /// A collision shape. Sizes are full widths, not half extents.
    pub fn shape(m: &Map<String, Value>) -> Result<SharedShape, String> {
        let n = |k: &str| m.get(k).and_then(num);
        let kind = m.get("shape").and_then(Value::as_str).unwrap_or("box");
        Ok(match kind {
            "ball" | "circle" => SharedShape::ball(n("radius").ok_or("a ball needs radius")?),
            "box" | "rect" => {
                let s = m.get("size").and_then(vec).ok_or("a box needs size: [w h]")?;
                match n("round") {
                    Some(r) if r > 0.0 => SharedShape::round_cuboid(s.x / 2.0 - r, s.y / 2.0 - r, r),
                    _ => SharedShape::cuboid(s.x / 2.0, s.y / 2.0),
                }
            }
            "capsule" => {
                let r = n("radius").ok_or("a capsule needs radius")?;
                SharedShape::capsule_y((n("height").ok_or("a capsule needs height")? / 2.0 - r).max(0.0), r)
            }
            "poly" | "polygon" => SharedShape::convex_hull(&points(m.get("points"))?).ok_or("poly: the points have no area")?,
            "line" | "chain" => {
                let mut p = points(m.get("points"))?;
                if p.len() < 2 {
                    return Err("a line needs at least 2 points".into());
                }
                if m.get("loop").and_then(Value::as_bool) == Some(true) {
                    p.push(p[0]);
                }
                SharedShape::polyline(p, None)
            }
            other => return Err(format!("unknown 2D shape {other:?} (ball, box, capsule, poly, line)")),
        })
    }

    /// A hinge turns around the anchor.
    pub fn hinge(_m: &Map<String, Value>) -> GenericJoint {
        RevoluteJointBuilder::new().build().into()
    }

    pub fn slider(axis: Vector) -> GenericJoint {
        PrismaticJointBuilder::new(axis).build().into()
    }

    pub fn ball_joint() -> Option<GenericJoint> {
        None
    }
}

include!("world.rs");
