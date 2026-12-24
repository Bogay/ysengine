//! Mesh cutting, a native plugin: slice a mesh by a plane into two capped
//! pieces, split a mesh into its connected parts, recentre a piece on its
//! middle, and break a concave piece into convex hulls a physics body can use.
//!
//! ```yaml
//! cut =: mesh-slice(rock [0 1 0] [1 0 0.2])          # {"front" mesh "back" mesh}
//! piece =: mesh-center(cut.front)                    # {"mesh" m "center" [x y z]}
//! hulls =: mesh-hulls(piece.mesh)                    # [[[x y z] ...] ...]
//! ```
//!
//! A mesh is the map the `mesh-make` effect takes, without its name:
//! `positions` (x y z per vertex, flat), `indices` (three per triangle; none:
//! every three vertices), and optionally `normals`, `colors` (r g b a) and
//! `uvs`. So `merge(piece.mesh {"mesh-make" "chunk"})` uploads a result, and a
//! `mesh-make` map can be cut as it is. A game asks for it with
//! `requires: [slice]`. Like every native plugin it keeps nothing between
//! calls, and gives the same answer on every machine.

mod geom;

use gay_plugin::{NativeFunction, NativePlugin, finite as num};
use gay_ys::eval::{R, err};
use gay_ys::map::Map;
use gay_ys::value::Value;
pub use geom::{CapLook, Mesh, Plane};

/// The plugin, as `gay_ys_host::plugins` lists it.
pub struct Slice;

static FUNCTIONS: &[NativeFunction] = &[
    NativeFunction {
        name: "mesh-slice",
        args: "mesh point normal opts?",
        min_args: 3,
        doc: "Cut a mesh by the plane through point with this normal: {\"front\" mesh \"back\" mesh}, front on the side the normal points to. Closed meshes get a flat cap over each cut. Options: \"cap\" false (no caps), \"cap-color\" [r g b a] (the caps' vertex colour, when the mesh has colors), \"cap-uv\" (cap uvs are plane coordinates times this, default 1).",
        f: mesh_slice,
    },
    NativeFunction {
        name: "mesh-islands",
        args: "mesh",
        min_args: 1,
        doc: "The mesh's separate parts (those that share no vertex position), as a vector of meshes.",
        f: mesh_islands,
    },
    NativeFunction {
        name: "mesh-center",
        args: "mesh",
        min_args: 1,
        doc: "{\"mesh\" m \"center\" [x y z]}: the centre of the mesh's volume (of its surface if it is open) and the mesh moved so that centre is at its origin, ready to be a body at center.",
        f: mesh_center,
    },
    NativeFunction {
        name: "mesh-hulls",
        args: "mesh opts?",
        min_args: 1,
        doc: "Convex pieces that together fill a closed mesh (V-HACD), as a vector of point lists [[x y z] ...], each a physics hull shape. Options: \"max\" (most pieces, default 16), \"resolution\" (voxels along the longest side, default 64; more is finer and slower).",
        f: mesh_hulls,
    },
];

impl NativePlugin for Slice {
    fn name(&self) -> &'static str {
        "slice"
    }

    fn description(&self) -> &'static str {
        "Mesh cutting: slice a mesh by a plane with caps, split it into parts, recentre a piece and break it into convex hulls for physics (mesh-slice, mesh-islands, mesh-center, mesh-hulls)."
    }

    fn version(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_VERSION"))
    }

    fn license(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_LICENSE"))
    }

    fn functions(&self) -> &'static [NativeFunction] {
        FUNCTIONS
    }
}

// ---------------------------------------------------------------- YS values

fn items(v: &Value) -> Option<Vec<&Value>> {
    match v {
        Value::Vec(x) => Some(x.iter().collect()),
        Value::List(l) => Some(l.as_slice().iter().collect()),
        Value::Nil => Some(vec![]),
        _ => None,
    }
}

fn numbers(f: &str, what: &str, v: &Value) -> R<Vec<f64>> {
    let Some(xs) = items(v) else { return err(format!("{f}: {what} is a list of numbers, not a {}", v.type_name())) };
    xs.iter().enumerate().map(|(i, x)| num(|| format!("{f}: {what} {i}"), x)).collect()
}

fn v3(f: &str, what: &str, v: &Value) -> R<[f64; 3]> {
    match numbers(f, what, v)?.as_slice() {
        [x, y, z] => Ok([*x, *y, *z]),
        _ => err(format!("{f}: {what} is [x y z]")),
    }
}

fn get<'a>(m: &'a Map, k: &str) -> Option<&'a Value> {
    m.get(&Value::str(k)).filter(|v| !v.is_nil())
}

fn opts(f: &str, v: Option<&Value>) -> R<Option<std::rc::Rc<Map>>> {
    match v {
        None | Some(Value::Nil) => Ok(None),
        Some(Value::Map(m)) => Ok(Some(m.clone())),
        Some(other) => err(format!("{f}: opts is a map, not a {}", other.type_name())),
    }
}

/// A mesh map as a Mesh, checked.
fn mesh(f: &str, v: &Value) -> R<Mesh> {
    let Value::Map(m) = v else { return err(format!("{f}: mesh is a map with positions and indices, not a {}", v.type_name())) };
    let list = |k: &str| -> R<Vec<f64>> { get(m, k).map_or(Ok(vec![]), |v| numbers(f, k, v)) };
    let mut out = Mesh { positions: list("positions")?, normals: list("normals")?, colors: list("colors")?, uvs: list("uvs")?, indices: vec![] };
    match get(m, "indices") {
        Some(v) => {
            for (i, x) in numbers(f, "indices", v)?.into_iter().enumerate() {
                if x < 0.0 || x.fract() != 0.0 {
                    return err(format!("{f}: index {i} is {x}, not a vertex number"));
                }
                out.indices.push(x as usize);
            }
        }
        None => out.indices = (0..out.positions.len() / 3 / 3 * 3).collect(),
    }
    out.check().or_else(|e| err(format!("{f}: {e}")))?;
    Ok(out)
}

fn floats(v: &[f64]) -> Value {
    Value::Vec(v.iter().map(|f| Value::Float(*f)).collect())
}

fn mesh_value(m: &Mesh) -> Value {
    let mut pairs = vec![
        (Value::str("positions"), floats(&m.positions)),
        (Value::str("indices"), Value::Vec(m.indices.iter().map(|i| Value::Int(*i as i64)).collect())),
    ];
    for (k, a) in [("normals", &m.normals), ("colors", &m.colors), ("uvs", &m.uvs)] {
        if !a.is_empty() {
            pairs.push((Value::str(k), floats(a)));
        }
    }
    Value::map(Map::from_distinct(pairs))
}

fn mesh_slice(a: &[Value]) -> R<Value> {
    const F: &str = "mesh-slice";
    let m = mesh(F, &a[0])?;
    let point = v3(F, "point", &a[1])?;
    let normal = v3(F, "normal", &a[2])?;
    let Some(plane) = Plane::new(point, normal) else { return err(format!("{F}: normal is [0 0 0]")) };
    let o = opts(F, a.get(3))?;
    let mut look = CapLook::default();
    let mut cap = true;
    if let Some(o) = &o {
        if let Some(c) = get(o, "cap") {
            cap = c.truthy();
        }
        if let Some(c) = get(o, "cap-color") {
            match numbers(F, "cap-color", c)?.as_slice() {
                [r, g, b] => look.color = [*r, *g, *b, 1.0],
                [r, g, b, al] => look.color = [*r, *g, *b, *al],
                _ => return err(format!("{F}: cap-color is [r g b] or [r g b a]")),
            }
        }
        if let Some(s) = get(o, "cap-uv") {
            look.uv_scale = num(|| format!("{F}: cap-uv"), s)?;
        }
    }
    let (front, back) = geom::slice(&m, plane, cap.then_some(&look));
    Ok(Value::map(Map::from_distinct(vec![(Value::str("front"), mesh_value(&front)), (Value::str("back"), mesh_value(&back))])))
}

fn mesh_islands(a: &[Value]) -> R<Value> {
    let m = mesh("mesh-islands", &a[0])?;
    Ok(Value::Vec(geom::islands(&m).iter().map(mesh_value).collect()))
}

fn mesh_center(a: &[Value]) -> R<Value> {
    let m = mesh("mesh-center", &a[0])?;
    let c = geom::center(&m);
    Ok(Value::map(Map::from_distinct(vec![(Value::str("mesh"), mesh_value(&geom::moved(&m, c))), (Value::str("center"), floats(&c))])))
}

/// The hulls' points, in f32 (physics' precision), for `mesh-hulls`.
///
/// parry's VHACD builds hulls of its voxels with `convex_hull`, which panics when its algorithm
/// gives up ("exiting an unfinished work"), so a mesh from a game could stop the engine. One hull
/// needs no VHACD: it is the hull of the mesh's points. For more, a panic inside VHACD is caught
/// where the build unwinds and the answer is that one hull.
pub fn hulls(m: &Mesh, max: u32, resolution: u32) -> Vec<Vec<[f32; 3]>> {
    use parry3d::math::Vector;
    let points: Vec<Vector> = (0..m.vertex_count()).map(|i| {
        let p = m.pos(i);
        Vector::new(p[0] as f32, p[1] as f32, p[2] as f32)
    }).collect();
    let tris: Vec<[u32; 3]> = m.indices.chunks_exact(3).map(|t| [t[0] as u32, t[1] as u32, t[2] as u32]).collect();
    if tris.is_empty() {
        return vec![];
    }
    if max <= 1 {
        return one_hull(&points);
    }
    // The panic's message still goes to stderr, which says why one hull came back.
    let many = std::panic::catch_unwind(|| decompose(&points, &tris, max, resolution));
    match many {
        Ok(h) if !h.is_empty() => h,
        _ => one_hull(&points),
    }
}

fn decompose(points: &[parry3d::math::Vector], tris: &[[u32; 3]], max: u32, resolution: u32) -> Vec<Vec<[f32; 3]>> {
    use parry3d::transformation::vhacd::{VHACD, VHACDParameters};
    let params = VHACDParameters { max_convex_hulls: max, resolution: resolution.clamp(8, 256), ..VHACDParameters::default() };
    let d = VHACD::decompose(&params, points, tris, true);
    d.compute_exact_convex_hulls(points, tris)
        .into_iter()
        .filter(|(pts, _)| pts.len() >= 4)
        .map(|(pts, _)| pts.iter().map(|p| [p.x, p.y, p.z]).collect())
        .collect()
}

/// The hull of all the points; the box round them when the hull can't be built; nothing when
/// they have no volume.
fn one_hull(points: &[parry3d::math::Vector]) -> Vec<Vec<[f32; 3]>> {
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for p in points {
        for (k, v) in [p.x, p.y, p.z].into_iter().enumerate() {
            lo[k] = lo[k].min(v);
            hi[k] = hi[k].max(v);
        }
    }
    if !(0..3).all(|k| hi[k] - lo[k] > 1e-6) {
        return vec![];
    }
    match parry3d::transformation::try_convex_hull(points) {
        Ok((pts, _)) if pts.len() >= 4 => vec![pts.iter().map(|p| [p.x, p.y, p.z]).collect()],
        _ => vec![(0..8).map(|k| [if k & 1 == 0 { lo[0] } else { hi[0] }, if k & 2 == 0 { lo[1] } else { hi[1] }, if k & 4 == 0 { lo[2] } else { hi[2] }]).collect()],
    }
}

fn mesh_hulls(a: &[Value]) -> R<Value> {
    const F: &str = "mesh-hulls";
    let m = mesh(F, &a[0])?;
    let o = opts(F, a.get(1))?;
    let int = |k: &str, d: u32| -> R<u32> {
        match o.as_ref().and_then(|o| get(o, k)) {
            Some(v) => Ok(num(|| format!("{F}: {k}"), v)?.clamp(1.0, 4096.0) as u32),
            None => Ok(d),
        }
    };
    let out = hulls(&m, int("max", 16)?, int("resolution", 64)?);
    Ok(Value::Vec(
        out.into_iter()
            .map(|h| Value::Vec(h.into_iter().map(|p| Value::Vec(p.iter().map(|x| Value::Float(*x as f64)).collect())).collect()))
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_l_shape_breaks_into_at_least_two_hulls() {
        // Two boxes side by side make an L in x-y, extruded along z: concave.
        let mut m = Mesh::default();
        let boxes = [([0., 0., 0.], [2., 1., 1.]), ([0., 1., 0.], [1., 2., 1.])];
        for (lo, hi) in boxes {
            let base = m.vertex_count();
            for k in 0..8 {
                let p = [if k & 1 == 0 { lo[0] } else { hi[0] }, if k & 2 == 0 { lo[1] } else { hi[1] }, if k & 4 == 0 { lo[2] } else { hi[2] }];
                m.positions.extend(p);
            }
            let f: [[usize; 4]; 6] = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [1, 3, 7, 5], [0, 4, 6, 2]];
            for q in f {
                m.indices.extend([q[0], q[1], q[2], q[0], q[2], q[3]].map(|i| base + i));
            }
        }
        let h = hulls(&m, 8, 32);
        assert!(h.len() >= 2, "{} hulls", h.len());
        assert!(h.iter().all(|p| p.len() >= 4));
        assert_eq!(h, hulls(&m, 8, 32), "the same every time");
    }

    /// The slab Glimmerward's Sever cut off its mound: VHACD panicked on it.
    fn mound_slab() -> Mesh {
        let mut lines = include_str!("../testdata/mound-slab.txt").lines().filter(|l| !l.starts_with('#'));
        let positions = lines.next().unwrap().split(' ').map(|v| v.parse().unwrap()).collect();
        let indices = lines.next().unwrap().split(' ').map(|v| v.parse().unwrap()).collect();
        Mesh { positions, indices, ..Mesh::default() }
    }

    #[test]
    fn a_mesh_vhacd_panics_on_still_gives_hulls() {
        let m = mound_slab();
        // What the game asked for: one hull, at the default resolution.
        let one = hulls(&m, 1, 64);
        assert_eq!(one.len(), 1);
        assert!(one[0].len() >= 4);
        // More hulls go through VHACD: whether it panics or not, hulls come back.
        for max in [2, 16] {
            let h = hulls(&m, max, 64);
            assert!(!h.is_empty() && h.iter().all(|p| p.len() >= 4), "max {max}");
        }
    }

    #[test]
    fn points_without_volume_give_no_hull() {
        let m = Mesh { positions: vec![0., 0., 0., 1., 0., 0., 0., 1., 0.], indices: vec![0, 1, 2], ..Mesh::default() };
        assert!(hulls(&m, 1, 64).is_empty());
    }
}
