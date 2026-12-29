//! Triangles that share points, and the mesh they make: normals that are smooth over gentle
//! bends and sharp at creases, with a vertex for each different normal or uv.

use gay_plugin::mesh::{Mesh, V3, cross, dot, sub};
use std::collections::HashMap;

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn scale(a: V3, k: f64) -> V3 {
    a.map(|x| x * k)
}

pub fn len(a: V3) -> f64 {
    dot(a, a).sqrt()
}

/// a with length 1, or no length when it has next to none.
pub fn unit(a: V3) -> V3 {
    let l = len(a);
    if l < 1e-300 { [0.0; 3] } else { a.map(|x| x / l) }
}

/// A corner: the number of its point, and its uv in metres.
pub type Corner = (usize, [f64; 2]);

/// Triangles, counter-clockwise seen from outside.
#[derive(Default)]
pub struct Faces {
    pub points: Vec<V3>,
    pub triangles: Vec<[Corner; 3]>,
}

impl Faces {
    pub fn quad(&mut self, [a, b, c, d]: [Corner; 4]) {
        self.triangles.push([a, b, c]);
        self.triangles.push([a, c, d]);
    }

    /// The mesh. Two faces that meet at a point are shaded as one bend when the angle between
    /// them is at most `crease` degrees. Triangles without area are left out.
    pub fn mesh(&self, crease: f64) -> Mesh {
        let size = self.points.iter().flatten().fold(0.0f64, |m, x| m.max(x.abs())).max(1e-300);
        // Points in one place are one corner of the surface, whichever ring they came from.
        let mut places: HashMap<[i64; 3], usize> = HashMap::new();
        let place: Vec<usize> = self
            .points
            .iter()
            .map(|p| {
                let next = places.len();
                *places.entry(p.map(|x| libm::round(x / size * 1e7) as i64)).or_insert(next)
            })
            .collect();
        // Each triangle with its normal, as long as twice its area, and of length 1.
        let mut kept: Vec<(&[Corner; 3], V3, V3)> = vec![];
        let mut around: Vec<Vec<usize>> = vec![vec![]; places.len()];
        for t in &self.triangles {
            let [a, b, c] = t.map(|(i, _)| self.points[i]);
            let n = cross(sub(b, a), sub(c, a));
            let [i, j, k] = t.map(|(i, _)| place[i]);
            if i == j || j == k || k == i || len(n) < size * size * 1e-14 {
                continue;
            }
            for p in [i, j, k] {
                around[p].push(kept.len());
            }
            kept.push((t, n, unit(n)));
        }
        // A hair more than asked, so that a bend of just `crease` degrees is smooth.
        let bend = libm::cos(crease.clamp(0.0, 180.0).to_radians()) - 1e-9;
        let mut out = Mesh::default();
        let mut made: HashMap<(usize, [i64; 3], [u64; 2]), usize> = HashMap::new();
        for (t, _, face) in &kept {
            for &(point, uv) in t.iter() {
                let near = around[place[point]].iter().map(|&i| &kept[i]).filter(|f| dot(f.2, *face) >= bend);
                let n = unit(near.fold([0.0; 3], |s, f| add(s, f.1)));
                let key = (place[point], n.map(|x| libm::round(x * 1e4) as i64), uv.map(f64::to_bits));
                let vertex = *made.entry(key).or_insert_with(|| {
                    out.positions.extend(self.points[point]);
                    out.normals.extend(n);
                    out.uvs.extend(uv);
                    out.vertex_count() - 1
                });
                out.indices.push(vertex);
            }
        }
        out
    }
}
