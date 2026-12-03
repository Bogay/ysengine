//! The 3D physics world: rapier3d plus the parts of the effect format that
//! depend on the dimension. The rest is in world.rs, shared with dim2.rs.

use rapier3d as rapier;

mod dim {
    use super::super::{Out, arr, num};
    use super::rapier::prelude::*;
    use serde_json::{Map, Value};

    pub const DIM: u8 = 3;

    /// `[x y z]`
    pub fn vec(v: &Value) -> Option<Vector> {
        let a = arr(v)?;
        Some(Vector::new(
            num(a.first()?)?,
            num(a.get(1)?)?,
            num(a.get(2)?)?,
        ))
    }

    pub fn default_up() -> Vector {
        Vector::Y
    }

    /// The same rotations a `mesh` draw command takes: a number (yaw),
    /// `[x y z]` radians applied as R = Ry * Rx * Rz, or a quaternion `[x y z w]`.
    pub fn rot(v: &Value) -> Option<Rotation> {
        if let Some(yaw) = num(v) {
            return Some(Rotation::from_rotation_y(yaw));
        }
        let a = arr(v)?;
        let f: Option<Vec<f32>> = a.iter().map(num).collect();
        match f?.as_slice() {
            [x, y, z] => Some(
                Rotation::from_rotation_y(*y)
                    * Rotation::from_rotation_x(*x)
                    * Rotation::from_rotation_z(*z),
            ),
            [x, y, z, w] => Some(Rotation::from_xyzw(*x, *y, *z, *w).normalize()),
            _ => None,
        }
    }

    /// Angular velocity or torque: `[x y z]`, around each axis.
    pub fn ang(v: &Value) -> Option<AngVector> {
        vec(v)
    }

    /// `[id x y z qx qy qz qw vx vy vz sx sy sz]`
    pub fn write_body(o: &mut Out, rb: &RigidBody) {
        let t = rb.translation();
        let q = rb.rotation();
        let v = rb.linvel();
        let s = rb.angvel();
        o.nums(&[
            t.x, t.y, t.z, q.x, q.y, q.z, q.w, v.x, v.y, v.z, s.x, s.y, s.z,
        ]);
    }

    pub fn write_vec(o: &mut Out, v: Vector) {
        o.nums(&[v.x, v.y, v.z]);
    }

    fn points(v: Option<&Value>) -> Result<Vec<Vector>, String> {
        let a = v.and_then(arr).ok_or("needs points: [[x y z] ...]")?;
        a.iter()
            .map(|p| vec(p).ok_or_else(|| format!("bad point {p}")))
            .collect()
    }

    /// A collision shape. Sizes are full widths, not half extents.
    pub fn shape(m: &Map<String, Value>) -> Result<SharedShape, String> {
        let n = |k: &str| m.get(k).and_then(num);
        let kind = m.get("shape").and_then(Value::as_str).unwrap_or("box");
        let radius = |what: &str| n("radius").ok_or(format!("a {what} needs radius"));
        let half = |what: &str| {
            n("height")
                .map(|h| h / 2.0)
                .ok_or(format!("a {what} needs height"))
        };
        Ok(match kind {
            "ball" | "sphere" => SharedShape::ball(radius("ball")?),
            "box" | "cube" => {
                let s = m
                    .get("size")
                    .and_then(vec)
                    .ok_or("a box needs size: [w h d]")?;
                match n("round") {
                    Some(r) if r > 0.0 => {
                        SharedShape::round_cuboid(s.x / 2.0 - r, s.y / 2.0 - r, s.z / 2.0 - r, r)
                    }
                    _ => SharedShape::cuboid(s.x / 2.0, s.y / 2.0, s.z / 2.0),
                }
            }
            "capsule" => {
                let r = radius("capsule")?;
                SharedShape::capsule_y((half("capsule")? - r).max(0.0), r)
            }
            "cylinder" => SharedShape::cylinder(half("cylinder")?, radius("cylinder")?),
            "cone" => SharedShape::cone(half("cone")?, radius("cone")?),
            "hull" | "poly" => SharedShape::convex_hull(&points(m.get("points"))?)
                .ok_or("hull: the points have no volume")?,
            "mesh" => {
                let faces = m
                    .get("faces")
                    .and_then(arr)
                    .ok_or("a mesh needs faces: [[i j k] ...]")?;
                let idx: Option<Vec<[u32; 3]>> = faces
                    .iter()
                    .map(|f| {
                        let a = arr(f)?;
                        Some([
                            a.first()?.as_u64()? as u32,
                            a.get(1)?.as_u64()? as u32,
                            a.get(2)?.as_u64()? as u32,
                        ])
                    })
                    .collect();
                let p = points(m.get("points"))?;
                let idx = idx.ok_or("mesh: bad face")?;
                if idx.iter().flatten().any(|&i| i as usize >= p.len()) {
                    return Err("mesh: a face points past the last point".into());
                }
                SharedShape::trimesh(p, idx).map_err(|e| format!("mesh: {e}"))?
            }
            other => {
                return Err(format!(
                    "unknown 3D shape {other:?} (ball, box, capsule, cylinder, cone, hull, mesh)"
                ));
            }
        })
    }

    /// A hinge turns around `axis` (default `[0 1 0]`) through the anchor.
    pub fn hinge(m: &Map<String, Value>) -> GenericJoint {
        let axis = m
            .get("axis")
            .and_then(vec)
            .and_then(|a| a.try_normalize())
            .unwrap_or(Vector::Y);
        RevoluteJointBuilder::new(axis).build().into()
    }

    pub fn slider(axis: Vector) -> GenericJoint {
        PrismaticJointBuilder::new(axis).build().into()
    }

    pub fn ball_joint() -> Option<GenericJoint> {
        Some(SphericalJointBuilder::new().build().into())
    }
}

include!("world.rs");
