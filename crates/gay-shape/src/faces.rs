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

/// Where triangles that look more ways than this meet in one place, each is shaded flat, as every
/// pair of them would have to be looked at. The tip of a cone of 256 sides, on another, has 512.
const MOST_AROUND: usize = 600;

/// The angle between two vectors.
fn angle(a: V3, b: V3) -> f64 {
    libm::acos(dot(unit(a), unit(b)).clamp(-1.0, 1.0))
}

/// Triangles, counter-clockwise seen from outside.
#[derive(Default)]
pub struct Faces {
    pub points: Vec<V3>,
    pub triangles: Vec<[Corner; 3]>,
}

impl Faces {
    /// Four corners, cut along the shorter diagonal: a twisted side then bends the same way on both
    /// sides of a hull, and its inside doesn't come through its outside.
    pub fn quad(&mut self, [a, b, c, d]: [Corner; 4]) {
        let far = |p: Corner, q: Corner| len(sub(self.points[p.0], self.points[q.0]));
        let turn = far(b, d) < far(a, c) * (1.0 - 1e-6);
        let [a, b, c, d] = if turn { [b, c, d, a] } else { [a, b, c, d] };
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
        // Each triangle with its normal, and round each place the normals with the triangles' angles
        // there: a quad's two triangles then count as much as the quad, whichever way it is cut.
        let mut kept: Vec<(&[Corner; 3], V3)> = vec![];
        let mut around: Vec<Vec<(V3, f64)>> = vec![vec![]; places.len()];
        // Where in `around` a place has this normal: triangles that look the same way share it.
        let mut ways: HashMap<(usize, [i64; 3]), usize> = HashMap::new();
        for t in &self.triangles {
            let [a, b, c] = t.map(|(i, _)| self.points[i]);
            let n = cross(sub(b, a), sub(c, a));
            let [i, j, k] = t.map(|(i, _)| place[i]);
            if i == j || j == k || k == i || len(n) < size * size * 1e-14 {
                continue;
            }
            let n = unit(n);
            for (at, p, q, r) in [(i, a, b, c), (j, b, c, a), (k, c, a, b)] {
                let next = around[at].len();
                let way = *ways.entry((at, n.map(|x| libm::round(x * 1e7) as i64))).or_insert(next);
                if way == next {
                    around[at].push((n, 0.0));
                }
                around[at][way].1 += angle(sub(q, p), sub(r, p));
            }
            kept.push((t, n));
        }
        // A hair more than asked, so that a bend of just `crease` degrees is smooth.
        let bend = libm::cos(crease.clamp(0.0, 180.0).to_radians()) - 1e-9;
        let mut out = Mesh::default();
        let mut made: HashMap<(usize, [i64; 3], [u64; 2]), usize> = HashMap::new();
        for (t, face) in &kept {
            for &(point, uv) in t.iter() {
                let around = &around[place[point]];
                let n = if around.len() > MOST_AROUND {
                    *face
                } else {
                    let near = around.iter().filter(|(n, _)| dot(*n, *face) >= bend);
                    unit(near.fold([0.0; 3], |s, (n, angle)| add(s, scale(*n, *angle))))
                };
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
