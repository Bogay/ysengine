//! Outline normals: each vertex with the average normal of its welded
//! position, for a shader's `smooth-normal` (re-exported from
//! crates/gay-render/src/mesh.rs).

use super::{normalize, Vertex3};
use bytemuck::{Pod, Zeroable};

/// A vertex as the GPU reads it: a `Vertex3` and its outline normal, the
/// average of the (distinct) normals of the vertices at its position, so a
/// cube's corner points out along the diagonal. A shader's vertex part
/// reads it as `smooth-normal`; pushing a hull out along it keeps the
/// faces of a hard-edged mesh together.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
pub struct GpuVertex3 {
    pub v: Vertex3,
    pub smooth: [f32; 3],
}

/// `verts` for the GPU, each with the outline normal of its welded position.
pub fn gpu_verts(verts: &[Vertex3]) -> Vec<GpuVertex3> {
    let smooth = smooth_normals(verts);
    verts.iter().zip(smooth).map(|(&v, smooth)| GpuVertex3 { v, smooth }).collect()
}

/// `verts` for the GPU with each vertex's own normal as its outline normal
/// (ribbons, which have no hard edges to weld).
pub fn gpu_verts_unwelded(verts: &[Vertex3]) -> Vec<GpuVertex3> {
    verts.iter().map(|&v| GpuVertex3 { v, smooth: v.normal }).collect()
}

/// For each vertex, the unit average of the distinct normals of all the
/// vertices at its position (positions compared exactly). A normal that
/// repeats counts once, so a corner's weight doesn't depend on how many
/// triangles meet there. A vertex alone at its position, or whose normals
/// cancel, keeps its own; a mesh already smooth comes out unchanged.
pub fn smooth_normals(verts: &[Vertex3]) -> Vec<[f32; 3]> {
    let key = |p: [f32; 3]| p.map(|c| if c == 0.0 { 0 } else { c.to_bits() });
    let mut at: std::collections::HashMap<[u32; 3], Vec<[f32; 3]>> = std::collections::HashMap::with_capacity(verts.len());
    for v in verts {
        let ns = at.entry(key(v.pos)).or_default();
        if !ns.iter().any(|n| n.map(f32::to_bits) == v.normal.map(f32::to_bits)) {
            ns.push(v.normal);
        }
    }
    verts
        .iter()
        .map(|v| {
            let ns = &at[&key(v.pos)];
            if ns.len() == 1 {
                return v.normal;
            }
            let sum = ns.iter().fold([0.0f32; 3], |a, n| [a[0] + n[0], a[1] + n[1], a[2] + n[2]]);
            if sum.iter().map(|c| c * c).sum::<f32>() < 1e-12 {
                v.normal
            } else {
                normalize(sum)
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::builtin;

    #[test]
    fn smooth_normals_weld_positions_and_keep_smooth_meshes() {
        // A cube's corner has three face normals: all three get the diagonal.
        let cube = builtin("cube").unwrap();
        let sm = smooth_normals(&cube.verts);
        let d = 1.0 / 3f32.sqrt();
        for (v, s) in cube.verts.iter().zip(&sm) {
            let want = v.pos.map(|c| if c > 0.0 { d } else { -d });
            assert!(s.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-5), "{:?} {s:?}", v.pos);
        }
        // Normals already shared stay as they are (a sphere's, a lone vertex).
        let ball = builtin("sphere").unwrap();
        for (v, s) in ball.verts.iter().zip(smooth_normals(&ball.verts)) {
            assert!(s.iter().zip(v.normal).all(|(a, b)| (a - b).abs() < 1e-6), "{:?}", v.pos);
        }
        // Repeats of one normal don't weigh more than a single one.
        let v = |n: [f32; 3]| Vertex3 { pos: [1.0, 2.0, 3.0], normal: n, color: [1.0; 4], uv: [0.0; 2] };
        let s = smooth_normals(&[v([1.0, 0.0, 0.0]), v([1.0, 0.0, 0.0]), v([1.0, 0.0, 0.0]), v([0.0, 1.0, 0.0])]);
        let h = 0.5f32.sqrt();
        assert!(s.iter().all(|n| (n[0] - h).abs() < 1e-6 && (n[1] - h).abs() < 1e-6), "{s:?}");
        // Opposite normals cancel: each keeps its own.
        let s = smooth_normals(&[v([1.0, 0.0, 0.0]), v([-1.0, 0.0, 0.0])]);
        assert_eq!(s, vec![[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]]);
    }
}
