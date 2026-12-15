//! The 3D physics world: rapier3d plus the parts of the effect format that
//! depend on the dimension. The rest is in world.rs, shared with dim2.rs.

use rapier3d as rapier;

mod dim {
    use super::rapier::prelude::*;
    use super::super::{arr, num, Out};
    use serde_json::{Map, Value};

    pub const DIM: u8 = 3;

    /// `[x y z]`
    pub fn vec(v: &Value) -> Option<Vector> {
        let a = arr(v)?;
        Some(Vector::new(num(a.first()?)?, num(a.get(1)?)?, num(a.get(2)?)?))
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
            [x, y, z] => Some(Rotation::from_rotation_y(*y) * Rotation::from_rotation_x(*x) * Rotation::from_rotation_z(*z)),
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
        o.nums(&[t.x, t.y, t.z, q.x, q.y, q.z, q.w, v.x, v.y, v.z, s.x, s.y, s.z]);
    }

    pub fn write_pos(o: &mut Out, rb: &RigidBody) {
        let t = rb.translation();
        o.nums(&[t.x, t.y, t.z]);
    }

    pub fn write_rot(o: &mut Out, rb: &RigidBody) {
        let q = rb.rotation();
        o.nums(&[q.x, q.y, q.z, q.w]);
    }

    /// The way round `axis` (right-handed) at a point `out` from it.
    pub fn around(axis: Vector, out: Vector) -> Vector {
        axis.cross(out)
    }

    pub fn write_vec(o: &mut Out, v: Vector) {
        o.nums(&[v.x, v.y, v.z]);
    }

    /// `points` ([[x y z] ...]), or else `positions` (x y z ..., flat: a
    /// mesh pick's `geometry`, a `mesh-make` map).
    fn points(m: &Map<String, Value>) -> Result<Vec<Vector>, String> {
        if let (None, Some(flat)) = (m.get("points"), m.get("positions").and_then(arr)) {
            let xs: Option<Vec<f32>> = flat.iter().map(num).collect();
            let xs = xs.filter(|x| x.len() % 3 == 0).ok_or("positions wants x y z numbers, three per point")?;
            return Ok(xs.chunks_exact(3).map(|p| Vector::new(p[0], p[1], p[2])).collect());
        }
        let a = m.get("points").and_then(arr).ok_or("needs points: [[x y z] ...] (or positions: [x y z ...])")?;
        a.iter().map(|p| vec(p).ok_or_else(|| format!("bad point {p}"))).collect()
    }

    /// A collision shape. Sizes are full widths, not half extents.
    pub fn shape(m: &Map<String, Value>) -> Result<SharedShape, String> {
        let n = |k: &str| m.get(k).and_then(num);
        let kind = m.get("shape").and_then(Value::as_str).unwrap_or("box");
        let radius = |what: &str| n("radius").ok_or(format!("a {what} needs radius"));
        let half = |what: &str| n("height").map(|h| h / 2.0).ok_or(format!("a {what} needs height"));
        Ok(match kind {
            "ball" | "sphere" => SharedShape::ball(radius("ball")?),
            "box" | "cube" => {
                let s = m.get("size").and_then(vec).ok_or("a box needs size: [w h d]")?;
                match n("round") {
                    Some(r) if r > 0.0 => SharedShape::round_cuboid(s.x / 2.0 - r, s.y / 2.0 - r, s.z / 2.0 - r, r),
                    _ => SharedShape::cuboid(s.x / 2.0, s.y / 2.0, s.z / 2.0),
                }
            }
            "capsule" => {
                let r = radius("capsule")?;
                SharedShape::capsule_y((half("capsule")? - r).max(0.0), r)
            }
            "cylinder" => SharedShape::cylinder(half("cylinder")?, radius("cylinder")?),
            "cone" => SharedShape::cone(half("cone")?, radius("cone")?),
            "hull" | "poly" => SharedShape::convex_hull(&points(m)?).ok_or("hull: the points have no volume")?,
            "mesh" => {
                let p = points(m)?;
                let idx: Option<Vec<[u32; 3]>> = match (m.get("faces"), m.get("indices").and_then(arr)) {
                    (None, Some(flat)) => {
                        let ix: Option<Vec<u32>> = flat.iter().map(|i| i.as_u64().and_then(|i| u32::try_from(i).ok())).collect();
                        ix.filter(|ix| ix.len() % 3 == 0).map(|ix| ix.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect())
                    }
                    (faces, _) => faces.and_then(arr).ok_or("a mesh needs faces: [[i j k] ...] (or indices: [i j k ...])")?.iter().map(|f| {
                        let a = arr(f)?;
                        Some([a.first()?.as_u64()? as u32, a.get(1)?.as_u64()? as u32, a.get(2)?.as_u64()? as u32])
                    }).collect(),
                };
                let idx = idx.ok_or("mesh: bad face")?;
                if idx.iter().flatten().any(|&i| i as usize >= p.len()) {
                    return Err("mesh: a face points past the last point".into());
                }
                SharedShape::trimesh(p, idx).map_err(|e| format!("mesh: {e}"))?
            }
            other => return Err(format!("unknown 3D shape {other:?} (ball, box, capsule, cylinder, cone, hull, mesh)")),
        })
    }

    /// A hinge turns around `axis` (default `[0 1 0]`) through the anchor.
    pub fn hinge(m: &Map<String, Value>) -> GenericJoint {
        let axis = m.get("axis").and_then(vec).and_then(|a| a.try_normalize()).unwrap_or(Vector::Y);
        RevoluteJointBuilder::new(axis).build().into()
    }

    pub fn slider(axis: Vector) -> GenericJoint {
        PrismaticJointBuilder::new(axis).build().into()
    }

    pub fn ball_joint() -> Option<GenericJoint> {
        Some(SphericalJointBuilder::new().build().into())
    }

    #[cfg(test)]
    #[test]
    fn mesh_and_hull_take_flat_positions_and_indices() {
        let m = |v: serde_json::Value| v.as_object().unwrap().clone();
        let quad = [0, 0, 0, 1, 0, 0, 1, 0, 1, 0, 0, 1];
        let flat = shape(&m(serde_json::json!({"shape": "mesh", "positions": quad, "indices": [0, 1, 2, 0, 2, 3]}))).unwrap();
        let nested = shape(&m(serde_json::json!({"shape": "mesh", "points": [[0, 0, 0], [1, 0, 0], [1, 0, 1], [0, 0, 1]], "faces": [[0, 1, 2], [0, 2, 3]]}))).unwrap();
        assert_eq!(flat.as_trimesh().unwrap().indices(), nested.as_trimesh().unwrap().indices());
        let e = shape(&m(serde_json::json!({"shape": "mesh", "positions": quad, "indices": [0, 1]}))).err().unwrap();
        assert!(e.contains("bad face"), "{e}");
        let cube: Vec<i32> = (0..8).flat_map(|i| [i & 1, (i >> 1) & 1, (i >> 2) & 1]).collect();
        assert!(shape(&m(serde_json::json!({"shape": "hull", "positions": cube}))).is_ok());
        assert!(shape(&m(serde_json::json!({"shape": "hull", "positions": [0, 1]}))).is_err());
    }
}

include!("world.rs");
