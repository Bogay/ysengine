//! Moving meshes and putting them together.

use crate::faces::{add, unit};
use gay_plugin::mesh::{Mesh, V3, cross, sub};

/// Where a mesh goes: scaled, then turned, then moved, as a `mesh` command does.
#[derive(Clone, Copy)]
pub struct Place {
    pub at: V3,
    /// Rows of the rotation.
    pub rot: [V3; 3],
    pub scale: V3,
}

impl Default for Place {
    fn default() -> Self {
        Place { at: [0.0; 3], rot: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], scale: [1.0; 3] }
    }
}

/// `rot: [x y z]`: Ry * Rx * Rz, as on a `mesh`.
pub fn euler([x, y, z]: V3) -> [V3; 3] {
    let ((sx, cx), (sy, cy), (sz, cz)) = (libm::sincos(x), libm::sincos(y), libm::sincos(z));
    [
        [cy * cz + sy * sx * sz, sy * sx * cz - cy * sz, sy * cx],
        [cx * sz, cx * cz, -sx],
        [cy * sx * sz - sy * cz, sy * sz + cy * sx * cz, cy * cx],
    ]
}

/// A quaternion `[x y z w]` as a rotation. One of any length turns as the one of length 1 does.
pub fn quaternion(q: [f64; 4]) -> [V3; 3] {
    let l = q.iter().map(|v| v * v).sum::<f64>();
    if l < 1e-300 {
        return Place::default().rot;
    }
    let [x, y, z, w] = q;
    let k = 2.0 / l;
    [
        [1.0 - k * (y * y + z * z), k * (x * y - z * w), k * (x * z + y * w)],
        [k * (x * y + z * w), 1.0 - k * (x * x + z * z), k * (y * z - x * w)],
        [k * (x * z - y * w), k * (y * z + x * w), 1.0 - k * (x * x + y * y)],
    ]
}

impl Place {
    fn turned(&self, v: V3) -> V3 {
        self.rot.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2])
    }

    /// The point there.
    pub fn there(&self, p: V3) -> V3 {
        add(self.turned(std::array::from_fn(|i| p[i] * self.scale[i])), self.at)
    }

    /// The point that goes to p, for a place that doesn't scale.
    pub fn back(&self, p: V3) -> V3 {
        let v = sub(p, self.at);
        std::array::from_fn(|i| self.rot[0][i] * v[0] + self.rot[1][i] * v[1] + self.rot[2][i] * v[2])
    }

    /// The mesh there. A scale that mirrors turns the triangles round, so outside stays out.
    pub fn apply(&self, m: &mut Mesh) {
        let [a, b, c] = self.scale;
        for p in m.positions.as_chunks_mut::<3>().0 {
            *p = add(self.turned([p[0] * a, p[1] * b, p[2] * c]), self.at);
        }
        // Normals scale the other way round; times all three, so that a scale of 0 is no trouble.
        let flip = if a * b * c < 0.0 { -1.0 } else { 1.0 };
        for n in m.normals.as_chunks_mut::<3>().0 {
            *n = self.turned(unit([n[0] * b * c * flip, n[1] * a * c * flip, n[2] * a * b * flip]));
        }
        if flip < 0.0 {
            m.indices.as_chunks_mut::<3>().0.iter_mut().for_each(|t| t.swap(1, 2));
        }
    }
}

/// A mesh with a vertex for each corner and the normals of its flat faces, as the engine shades
/// one that has no normals.
fn flat(m: &Mesh) -> Mesh {
    let mut out = Mesh { indices: (0..m.indices.len()).collect(), ..Mesh::default() };
    for t in m.indices.as_chunks::<3>().0 {
        let [a, b, c] = t.map(|i| m.pos(i));
        let n = unit(cross(sub(b, a), sub(c, a)));
        for &i in t {
            out.positions.extend(m.pos(i));
            out.normals.extend(n);
            out.colors.extend(m.colors.iter().skip(4 * i).take(4));
            out.uvs.extend(m.uvs.iter().skip(2 * i).take(2));
        }
    }
    out
}

/// One mesh of all of them. What only some have, the others get: flat normals, white, uv 0.
pub fn join(meshes: Vec<Mesh>) -> Mesh {
    let any = |f: fn(&Mesh) -> &Vec<f64>| meshes.iter().any(|m| !f(m).is_empty());
    let (normals, colors, uvs) = (any(|m| &m.normals), any(|m| &m.colors), any(|m| &m.uvs));
    let mut out = Mesh::default();
    for mut m in meshes {
        if normals && m.normals.is_empty() {
            m = flat(&m);
        }
        let (base, n) = (out.vertex_count(), m.vertex_count());
        if colors {
            m.colors.resize(4 * n, 1.0);
        }
        if uvs {
            m.uvs.resize(2 * n, 0.0);
        }
        out.positions.extend(m.positions);
        out.normals.extend(m.normals);
        out.colors.extend(m.colors);
        out.uvs.extend(m.uvs);
        out.indices.extend(m.indices.iter().map(|i| base + i));
    }
    out
}
