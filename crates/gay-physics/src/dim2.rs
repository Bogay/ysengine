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

    #[cfg(test)]
    mod tests {
        use super::*;
        use serde_json::json;

        fn m(v: Value) -> Map<String, Value> {
            v.as_object().unwrap().clone()
        }

        fn row(f: impl FnOnce(&mut Out)) -> String {
            Out::row(f)
        }

        #[test]
        fn rotations_spins_and_the_way_round() {
            assert!((rot(&json!(1.0)).unwrap().angle() - 1.0).abs() < 1e-6);
            assert!(rot(&json!("x")).is_none());
            assert_eq!(ang(&json!(2.5)), Some(2.5));
            assert_eq!(ang(&json!([1, 2])), None);
            assert_eq!(around(Vector::new(9.0, 9.0), Vector::new(2.0, 3.0)), Vector::new(-3.0, 2.0));
        }

        #[test]
        fn bodies_write_position_rotation_and_velocity() {
            let rb = RigidBodyBuilder::dynamic().translation(Vector::new(1.5, -2.0)).rotation(0.5).linvel(Vector::new(3.0, 4.0)).angvel(-1.25).build();
            assert_eq!(row(|o| write_pos(o, &rb)), "[1.5,-2]");
            assert_eq!(row(|o| write_rot(o, &rb)), "[0.5]");
            assert_eq!(row(|o| write_body(o, &rb)), "[1.5,-2,0.5,3,4,-1.25]");
            assert_eq!(row(|o| write_vec(o, Vector::new(7.0, -8.0))), "[7,-8]");
        }

        #[test]
        fn shapes_take_full_sizes() {
            let b = shape(&m(json!({"shape": "box", "size": [10, 20]}))).unwrap();
            assert_eq!(b.as_cuboid().unwrap().half_extents, Vector::new(5.0, 10.0));
            assert_eq!(shape(&m(json!({"size": [4, 6]}))).unwrap().as_cuboid().unwrap().half_extents, Vector::new(2.0, 3.0));
            let r = shape(&m(json!({"shape": "box", "size": [10, 20], "round": 2}))).unwrap();
            let r = r.as_round_cuboid().unwrap();
            assert_eq!((r.inner_shape.half_extents, r.border_radius), (Vector::new(3.0, 8.0), 2.0));
            // round 0 is a plain box
            assert!(shape(&m(json!({"shape": "box", "size": [10, 20], "round": 0}))).unwrap().as_cuboid().is_some());
            let c = shape(&m(json!({"shape": "capsule", "radius": 2, "height": 10}))).unwrap();
            let c = c.as_capsule().unwrap();
            assert_eq!((c.half_height(), c.radius), (3.0, 2.0));
            let short = shape(&m(json!({"shape": "capsule", "radius": 4, "height": 2}))).unwrap();
            assert_eq!(short.as_capsule().unwrap().half_height(), 0.0);
            assert_eq!(shape(&m(json!({"shape": "circle", "radius": 3}))).unwrap().as_ball().unwrap().radius, 3.0);
        }

        #[test]
        fn polygons_and_lines() {
            let tri = shape(&m(json!({"shape": "poly", "points": [[0, 0], [4, 0], [0, 3]]}))).unwrap();
            assert_eq!(tri.as_convex_polygon().unwrap().points().len(), 3);
            assert!(shape(&m(json!({"shape": "poly", "points": [[0, 0], "x"]}))).unwrap_err().contains("bad point"));
            let open = shape(&m(json!({"shape": "line", "points": [[0, 0], [4, 0], [4, 4]]}))).unwrap();
            assert_eq!(open.as_polyline().unwrap().vertices().len(), 3);
            let closed = shape(&m(json!({"shape": "chain", "points": [[0, 0], [4, 0], [4, 4]], "loop": true}))).unwrap();
            let v = closed.as_polyline().unwrap().vertices();
            assert_eq!((v.len(), v[3]), (4, v[0]));
            assert!(shape(&m(json!({"shape": "line", "points": [[0, 0]]}))).unwrap_err().contains("at least 2"));
        }

        #[test]
        fn sliders_move_along_their_axis_and_there_is_no_ball_joint() {
            let j = slider(Vector::new(0.0, 1.0));
            assert_eq!(j.local_axis1(), Vector::new(0.0, 1.0));
            assert!(j.as_prismatic().is_some());
            assert!(ball_joint().is_none());
        }
    }
}

// Each dimension builds its own copy of world.rs against its rapier crate.
#[allow(clippy::duplicate_mod)]
#[path = "world.rs"]
mod world;
pub use world::World;
