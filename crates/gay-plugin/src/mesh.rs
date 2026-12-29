//! Meshes as native plugins pass them to a game and back: the map that the `mesh-make` effect
//! takes, without its name, and the readers of the arguments that come with one.

use crate::finite;
use gay_ys::eval::{R, err};
use gay_ys::map::Map;
use gay_ys::value::Value;
use std::rc::Rc;

pub type V3 = [f64; 3];

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// A triangle mesh: `positions` x y z per vertex, `indices` three per
/// triangle. The other attributes are per vertex too, or empty.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub positions: Vec<f64>,
    pub normals: Vec<f64>,
    pub colors: Vec<f64>,
    pub uvs: Vec<f64>,
    pub indices: Vec<usize>,
}

/// Floats per vertex of each attribute, in the order `Mesh` lists them.
pub const WIDTHS: [usize; 4] = [3, 3, 4, 2];

impl Mesh {
    pub fn vertex_count(&self) -> usize {
        self.positions.len() / 3
    }

    pub fn pos(&self, i: usize) -> V3 {
        [self.positions[3 * i], self.positions[3 * i + 1], self.positions[3 * i + 2]]
    }

    pub fn attrs(&self) -> [&Vec<f64>; 4] {
        [&self.positions, &self.normals, &self.colors, &self.uvs]
    }

    pub fn attrs_mut(&mut self) -> [&mut Vec<f64>; 4] {
        [&mut self.positions, &mut self.normals, &mut self.colors, &mut self.uvs]
    }

    /// Which attributes this mesh has (positions always).
    pub fn has(&self) -> [bool; 4] {
        let a = self.attrs();
        [true, !a[1].is_empty(), !a[2].is_empty(), !a[3].is_empty()]
    }

    /// Check the lists fit together. Returns a message for the first problem.
    pub fn check(&self) -> Result<(), String> {
        if !self.positions.len().is_multiple_of(3) {
            return Err("positions is not a multiple of 3 long".into());
        }
        let n = self.vertex_count();
        for (k, (a, w)) in self.attrs().iter().zip(WIDTHS).enumerate().skip(1) {
            if !a.is_empty() && a.len() != n * w {
                return Err(format!("{} has {} numbers, want {} ({} per vertex)", ["", "normals", "colors", "uvs"][k], a.len(), n * w, w));
            }
        }
        if !self.indices.len().is_multiple_of(3) {
            return Err("indices is not a multiple of 3 long".into());
        }
        if let Some(i) = self.indices.iter().find(|i| **i >= n) {
            return Err(format!("index {i} is past the {n} vertices"));
        }
        Ok(())
    }
}

/// The items of a vector or a list; none for nil, None for anything else.
pub fn items(v: &Value) -> Option<Vec<&Value>> {
    match v {
        Value::Vec(x) => Some(x.iter().collect()),
        Value::List(l) => Some(l.as_slice().iter().collect()),
        Value::Nil => Some(vec![]),
        _ => None,
    }
}

/// A list of finite numbers. `f` is the function and `what` the argument, for the error.
pub fn numbers(f: &str, what: &str, v: &Value) -> R<Vec<f64>> {
    let Some(xs) = items(v) else { return err(format!("{f}: {what} is a list of numbers, not a {}", v.type_name())) };
    xs.iter().enumerate().map(|(i, x)| finite(|| format!("{f}: {what} {i}"), x)).collect()
}

/// An `[x y z]`.
pub fn v3(f: &str, what: &str, v: &Value) -> R<[f64; 3]> {
    match numbers(f, what, v)?.as_slice() {
        [x, y, z] => Ok([*x, *y, *z]),
        _ => err(format!("{f}: {what} is [x y z]")),
    }
}

/// A key of an options map, nil counting as absent.
pub fn get<'a>(m: &'a Map, k: &str) -> Option<&'a Value> {
    m.get(&Value::str(k)).filter(|v| !v.is_nil())
}

/// An optional options map.
pub fn opts(f: &str, v: Option<&Value>) -> R<Option<Rc<Map>>> {
    match v {
        None | Some(Value::Nil) => Ok(None),
        Some(Value::Map(m)) => Ok(Some(m.clone())),
        Some(other) => err(format!("{f}: opts is a map, not a {}", other.type_name())),
    }
}

/// A mesh map as a Mesh, checked.
pub fn mesh(f: &str, v: &Value) -> R<Mesh> {
    let Value::Map(m) = v else { return err(format!("{f}: mesh is a map with positions and indices, not a {}", v.type_name())) };
    let list = |k: &str| get(m, k).map_or(Ok(vec![]), |v| numbers(f, k, v));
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

/// Numbers as a YS vector.
pub fn floats(v: &[f64]) -> Value {
    Value::Vec(v.iter().map(|f| Value::Float(*f)).collect())
}

/// A mesh as the map a game has.
pub fn mesh_value(m: &Mesh) -> Value {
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
