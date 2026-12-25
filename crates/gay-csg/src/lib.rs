//! Solids of flat faces, a native plugin: the shapes the `model` plugin and the editor's Model
//! tool keep, `{"points" [[x y z] ...] "faces" [{"loop" [...] "holes" [[...] ...]} ...]}`.
//!
//! ```yaml
//! csg-triangles(solid)       # for each face [[a b c] ...], point numbers
//! ```
//!
//! A game asks for it with `requires: [csg]`. Like every native plugin it keeps nothing between
//! calls, and gives the same answer on every machine.

pub mod tri;

use gay_plugin::{NativeFunction, NativePlugin, finite};
use gay_ys::eval::{R, err};
use gay_ys::map::Map;
use gay_ys::value::Value;
use tri::V3;

/// The plugin, as `gay_ys_host::plugins` lists it.
pub struct Csg;

static FUNCTIONS: &[NativeFunction] = &[NativeFunction {
    name: "csg-triangles",
    args: "solid",
    min_args: 1,
    doc: "The triangles of each face of a solid {\"points\" \"faces\"}: [[a b c] ...] for each face, as numbers of the solid's points, turning the way the face's loop does. Holes are left out, every point of the outline and the holes is kept, and loops may touch in a point or along an edge. nil for a face that can't be cut: one with no area, or whose loops cross.",
    f: csg_triangles,
}];

impl NativePlugin for Csg {
    fn name(&self) -> &'static str {
        "csg"
    }

    fn description(&self) -> &'static str {
        "Solids of flat faces: cut faces with holes into triangles (csg-triangles)."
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

/// A solid as the functions read it: its points, and each face's outline and then its holes.
pub struct Solid {
    pub points: Vec<V3>,
    pub faces: Vec<Vec<Vec<usize>>>,
}

fn items<'a>(f: &str, what: &str, v: Option<&'a Value>) -> R<Vec<&'a Value>> {
    match v {
        None | Some(Value::Nil) => Ok(vec![]),
        Some(Value::Vec(x)) => Ok(x.iter().collect()),
        Some(Value::List(l)) => Ok(l.as_slice().iter().collect()),
        Some(other) => err(format!("{f}: {what} is a list, not a {}", other.type_name())),
    }
}

fn map<'a>(f: &str, what: &str, v: &'a Value) -> R<&'a Map> {
    match v {
        Value::Map(m) => Ok(m),
        other => err(format!("{f}: {what} is a map, not a {}", other.type_name())),
    }
}

fn get<'a>(m: &'a Map, k: &str) -> Option<&'a Value> {
    m.get(&Value::str(k))
}

fn solid(f: &str, v: &Value) -> R<Solid> {
    let m = map(f, "a solid", v)?;
    let mut points = vec![];
    for (i, p) in items(f, "points", get(m, "points"))?.into_iter().enumerate() {
        let what = format!("point {i}");
        let xs = items(f, &what, Some(p))?;
        let [x, y, z] = xs.as_slice() else { return err(format!("{f}: {what} is [x y z]")) };
        let num = |v: &Value| finite(|| format!("{f}: {what}"), v);
        points.push([num(x)?, num(y)?, num(z)?]);
    }
    let ring = |what: &str, v: Option<&Value>| -> R<Vec<usize>> {
        items(f, what, v)?
            .into_iter()
            .map(|x| match x {
                Value::Int(i) if *i >= 0 && (*i as usize) < points.len() => Ok(*i as usize),
                _ => err(format!("{f}: {what} names a point the solid lacks")),
            })
            .collect()
    };
    let mut faces = vec![];
    for (i, v) in items(f, "faces", get(m, "faces"))?.into_iter().enumerate() {
        let what = format!("face {i}");
        let face = map(f, &what, v)?;
        let mut loops = vec![ring(&what, get(face, "loop"))?];
        for h in items(f, &format!("{what}'s holes"), get(face, "holes"))? {
            loops.push(ring(&what, Some(h))?);
        }
        faces.push(loops);
    }
    Ok(Solid { points, faces })
}

fn csg_triangles(a: &[Value]) -> R<Value> {
    let s = solid("csg-triangles", &a[0])?;
    let ints = |t: [usize; 3]| Value::Vec(t.into_iter().map(|i| Value::Int(i as i64)).collect());
    Ok(Value::Vec(
        s.faces
            .iter()
            .map(|loops| tri::face(&s.points, loops).map_or(Value::Nil, |t| Value::Vec(t.into_iter().map(ints).collect())))
            .collect(),
    ))
}
