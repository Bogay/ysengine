//! 3D meshes and the math the 3D pass needs: loading OBJ and glTF files
//! into one indexed triangle list, built-in shapes, and the camera and
//! model matrices. Pure Rust, no GPU: gpu/ uploads what this makes, on the
//! desktop and in the browser alike.
//!
//! Conventions (the prelude's `68-3d.ys` follows the same ones):
//! - right-handed, +Y up; a camera looks down its -Z; depth runs 0..1.
//! - matrices are column-major `[f32; 16]` (as in glTF and WGSL).
//! - `rot` is [x y z] Euler radians applied as R = Ry * Rx * Rz (yaw,
//!   pitch, roll), a single number (yaw about +Y), or a quaternion [x y z w].

use bytemuck::{Pod, Zeroable};
use crate::node::{fixed, nums, Node};
use serde_json::Value;

mod parts;
mod sky;
pub(crate) use parts::note_part;
pub use parts::MeshPart;
pub use sky::{Fog, Sky};

#[path = "rig.rs"]
pub mod rig;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
pub struct Vertex3 {
    pub pos: [f32; 3],
    pub normal: [f32; 3],
    /// Linear RGBA: the material's base colour times any vertex colour.
    pub color: [f32; 4],
    /// Texture coordinates, v down like image rows (glTF's convention).
    pub uv: [f32; 2],
}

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

/// A corner of a flat-shaded triangle: position, colour, uv.
type Corner = ([f32; 3], [f32; 4], [f32; 2]);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshData {
    pub verts: Vec<Vertex3>,
    pub indices: Vec<u32>,
    /// The images a glTF file's materials colour it with, when it has any.
    pub texture: Option<MeshImages>,
    /// Runs of `indices` by glTF material (mesh/parts.rs); empty for OBJ and built-ins.
    pub parts: Vec<MeshPart>,
}

/// A glTF file's base colour images, still encoded (PNG or JPEG bytes:
/// crates/gay-render/src/gpu/ decodes them through `load_media`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshImages {
    pub images: Vec<Vec<u8>>,
    /// 0: one image over the whole mesh, with the file's own uvs (it may
    /// repeat). Else the images share one square atlas of `grid` x `grid`
    /// slots, each `slot` pixels: image k fills slot k (left to right, then
    /// down), the slot after the last image is white for untextured parts,
    /// and the uvs were moved into the slots (clamped to 0..1: no repeat).
    pub grid: u32,
    pub slot: u32,
}

/// Most images one mesh file may colour itself with; the materials using
/// any more are drawn in their base colour only.
pub const MAX_MESH_IMAGES: usize = 15;

impl MeshData {
    /// Axis-aligned bounds (min, max); zeros for an empty mesh.
    #[allow(dead_code)]
    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        if self.verts.is_empty() {
            return ([0.0; 3], [0.0; 3]);
        }
        let mut lo = [f32::INFINITY; 3];
        let mut hi = [f32::NEG_INFINITY; 3];
        for v in &self.verts {
            for k in 0..3 {
                lo[k] = lo[k].min(v.pos[k]);
                hi[k] = hi[k].max(v.pos[k]);
            }
        }
        (lo, hi)
    }

    /// The mesh a `mesh-make` effect describes (checked by
    /// `load::MeshVerts`). Without `normals` each triangle gets its face
    /// normal, so vertices are not shared; without `colors` a vertex is
    /// white. `colors` are sRGB, as in draw commands. `uvs` default to 0 0.
    pub fn from_verts(v: &crate::load::MeshVerts) -> MeshData {
        let at = |i: usize| [v.positions[3 * i], v.positions[3 * i + 1], v.positions[3 * i + 2]];
        let color = |i: usize| match v.colors.get(4 * i..4 * i + 4) {
            Some(c) => [srgb_to_linear(c[0]), srgb_to_linear(c[1]), srgb_to_linear(c[2]), c[3]],
            None => [1.0; 4],
        };
        let uv = |i: usize| match v.uvs.get(2 * i..2 * i + 2) {
            Some(t) => [t[0], t[1]],
            None => [0.0; 2],
        };
        let mut m = MeshData::default();
        if v.normals.is_empty() {
            for t in v.indices.chunks_exact(3) {
                let p = [at(t[0] as usize), at(t[1] as usize), at(t[2] as usize)];
                let n = normalize(cross(sub(p[1], p[0]), sub(p[2], p[0])));
                for (k, &i) in t.iter().enumerate() {
                    m.indices.push(m.verts.len() as u32);
                    m.verts.push(Vertex3 { pos: p[k], normal: n, color: color(i as usize), uv: uv(i as usize) });
                }
            }
        } else {
            for i in 0..v.positions.len() / 3 {
                let n = [v.normals[3 * i], v.normals[3 * i + 1], v.normals[3 * i + 2]];
                m.verts.push(Vertex3 { pos: at(i), normal: normalize(n), color: color(i), uv: uv(i) });
            }
            m.indices = v.indices.clone();
        }
        m
    }

    /// Append triangles, giving each its face normal (vertices are not shared).
    fn push_flat(&mut self, tris: &[[Corner; 3]]) {
        for t in tris {
            let n = normalize(cross(sub(t[1].0, t[0].0), sub(t[2].0, t[0].0)));
            for (pos, color, uv) in t {
                self.indices.push(self.verts.len() as u32);
                self.verts.push(Vertex3 { pos: *pos, normal: n, color: *color, uv: *uv });
            }
        }
    }
}

// ---------------------------------------------------------------- math

pub type Mat4 = [f32; 16];

pub const IDENTITY: Mat4 = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];

pub fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn normalize(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    if l > 0.0 {
        [a[0] / l, a[1] / l, a[2] / l]
    } else {
        [0.0, 0.0, 0.0]
    }
}

/// a * b (b is applied first).
pub fn mul(a: &Mat4, b: &Mat4) -> Mat4 {
    let mut m = [0.0; 16];
    for c in 0..4 {
        for r in 0..4 {
            m[c * 4 + r] = (0..4).map(|k| a[k * 4 + r] * b[c * 4 + k]).sum();
        }
    }
    m
}

pub fn transform_point(m: &Mat4, p: [f32; 3]) -> [f32; 3] {
    let w = m[3] * p[0] + m[7] * p[1] + m[11] * p[2] + m[15];
    let w = if w == 0.0 { 1.0 } else { w };
    [
        (m[0] * p[0] + m[4] * p[1] + m[8] * p[2] + m[12]) / w,
        (m[1] * p[0] + m[5] * p[1] + m[9] * p[2] + m[13]) / w,
        (m[2] * p[0] + m[6] * p[1] + m[10] * p[2] + m[14]) / w,
    ]
}

/// Perspective projection; `fovy` is the vertical field of view in radians.
pub fn perspective(fovy: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let f = 1.0 / (fovy / 2.0).tan();
    let mut m = [0.0; 16];
    m[0] = f / aspect;
    m[5] = f;
    m[10] = far / (near - far);
    m[11] = -1.0;
    m[14] = near * far / (near - far);
    m
}

/// Orthographic projection showing `height` world units vertically.
pub fn orthographic(height: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let mut m = IDENTITY;
    m[0] = 2.0 / (height * aspect);
    m[5] = 2.0 / height;
    m[10] = 1.0 / (near - far);
    m[14] = near / (near - far);
    m
}

/// The view matrix of a camera at `eye` looking at `target`.
pub fn look_at(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> Mat4 {
    let f = normalize(sub(target, eye));
    let mut s = normalize(cross(f, up));
    if s == [0.0; 3] {
        // Looking straight along `up`: pick any sideways axis.
        s = normalize(cross(f, if f[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] }));
    }
    let u = cross(s, f);
    [
        s[0], u[0], -f[0], 0.0,
        s[1], u[1], -f[1], 0.0,
        s[2], u[2], -f[2], 0.0,
        -dot(s, eye), -dot(u, eye), dot(f, eye), 1.0,
    ]
}

/// The rotation matrix of a unit quaternion [x y z w].
pub fn quat_matrix([x, y, z, w]: [f32; 4]) -> Mat4 {
    let l = (x * x + y * y + z * z + w * w).sqrt();
    let (x, y, z, w) = if l > 0.0 { (x / l, y / l, z / l, w / l) } else { (0.0, 0.0, 0.0, 1.0) };
    [
        1.0 - 2.0 * (y * y + z * z), 2.0 * (x * y + z * w), 2.0 * (x * z - y * w), 0.0,
        2.0 * (x * y - z * w), 1.0 - 2.0 * (x * x + z * z), 2.0 * (y * z + x * w), 0.0,
        2.0 * (x * z + y * w), 2.0 * (y * z - x * w), 1.0 - 2.0 * (x * x + y * y), 0.0,
        0.0, 0.0, 0.0, 1.0,
    ]
}

/// R = Ry(y) * Rx(x) * Rz(z).
pub fn euler_matrix([x, y, z]: [f32; 3]) -> Mat4 {
    let (sx, cx) = x.sin_cos();
    let (sy, cy) = y.sin_cos();
    let (sz, cz) = z.sin_cos();
    let rx = [1.0, 0.0, 0.0, 0.0, 0.0, cx, sx, 0.0, 0.0, -sx, cx, 0.0, 0.0, 0.0, 0.0, 1.0];
    let ry = [cy, 0.0, -sy, 0.0, 0.0, 1.0, 0.0, 0.0, sy, 0.0, cy, 0.0, 0.0, 0.0, 0.0, 1.0];
    let rz = [cz, sz, 0.0, 0.0, -sz, cz, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
    mul(&ry, &mul(&rx, &rz))
}

/// T * R * S.
pub fn compose(pos: [f32; 3], rot: &Mat4, scale: [f32; 3]) -> Mat4 {
    let mut m = *rot;
    for c in 0..3 {
        for r in 0..3 {
            m[c * 4 + r] *= scale[c];
        }
    }
    m[12] = pos[0];
    m[13] = pos[1];
    m[14] = pos[2];
    m
}

/// The model matrix of a `billboard`: a unit quad in the XY plane facing +Z,
/// scaled to `size`, with `pivot` (fractions from the image's top left) at
/// `pos`, turned to face `cam`. With `lock_y` it only turns about the up axis.
pub fn billboard_matrix(cam: &Camera, pos: [f32; 3], size: [f32; 2], pivot: [f32; 2], lock_y: bool) -> Mat4 {
    let f = normalize(sub(cam.target, cam.pos));
    let (x, y, z);
    let toward = if cam.ortho.is_some() { [-f[0], -f[1], -f[2]] } else { normalize(sub(cam.pos, pos)) };
    let flat = sub(toward, [0, 1, 2].map(|k| cam.up[k] * dot(toward, normalize(cam.up))));
    if lock_y && dot(flat, flat) > 1e-8 {
        let up = normalize(cam.up);
        z = normalize(flat);
        x = normalize(cross(up, z));
        y = up;
    } else {
        // Parallel to the screen: the same for every billboard.
        x = normalize(cross(f, cam.up));
        y = cross(x, f);
        z = [-f[0], -f[1], -f[2]];
    }
    let at = |k: usize| pos[k] + x[k] * (0.5 - pivot[0]) * size[0] + y[k] * (pivot[1] - 0.5) * size[1];
    #[rustfmt::skip]
    let m = [
        x[0] * size[0], x[1] * size[0], x[2] * size[0], 0.0,
        y[0] * size[1], y[1] * size[1], y[2] * size[1], 0.0,
        z[0], z[1], z[2], 0.0,
        at(0), at(1), at(2), 1.0,
    ];
    m
}

/// The matrix for normals: the cofactor matrix of the upper 3x3 (the
/// inverse transpose up to scale), signed so mirrored models keep their
/// normals pointing out. Three columns.
pub fn normal_matrix(m: &Mat4) -> [[f32; 3]; 3] {
    let c0 = [m[0], m[1], m[2]];
    let c1 = [m[4], m[5], m[6]];
    let c2 = [m[8], m[9], m[10]];
    // Rows of the inverse transpose are cross products of the columns.
    let (a, b, c) = (cross(c1, c2), cross(c2, c0), cross(c0, c1));
    let s = if dot(c0, a) < 0.0 { -1.0 } else { 1.0 };
    let k = |v: [f32; 3]| [v[0] * s, v[1] * s, v[2] * s];
    [k(a), k(b), k(c)]
}

fn vec3<'a, N: Node<'a>>(v: Option<N>) -> Option<[f32; 3]> {
    fixed(v)
}

/// The model matrix of a `mesh` command: `matrix` (16 numbers, column
/// major) if given, else from `pos`, `rot` and `scale`.
pub fn model_matrix<'a, N: Node<'a>>(cmd: N) -> Result<Mat4, String> {
    if let Some(m) = cmd.get("matrix") {
        return nums(Some(m)).try_into().map_err(|_| "mesh matrix needs 16 numbers (column major)".to_string());
    }
    let pos = match cmd.get("pos") {
        None => [0.0; 3],
        Some(p) => vec3(Some(p)).ok_or("mesh pos needs [x y z]")?,
    };
    let rot = match cmd.get("rot") {
        None => IDENTITY,
        Some(r) => parse_rot(r, "mesh")?,
    };
    let scale = match cmd.get("scale") {
        None => [1.0; 3],
        Some(s) => parse_scale(s, "mesh")?,
    };
    Ok(compose(pos, &rot, scale))
}

/// A `rot`: a yaw, [x y z] radians or a quaternion [x y z w].
pub fn parse_rot<'a, N: Node<'a>>(r: N, what: &str) -> Result<Mat4, String> {
    if r.is_number() {
        return Ok(euler_matrix([0.0, r.as_f64().unwrap_or(0.0) as f32, 0.0]));
    }
    match nums(Some(r))[..] {
        [x, y, z] => Ok(euler_matrix([x, y, z])),
        [x, y, z, w] => Ok(quat_matrix([x, y, z, w])),
        _ => Err(format!("{what} rot needs a yaw, [x y z] radians or a quaternion [x y z w]")),
    }
}

/// A `scale`: a number (all three axes) or [x y z].
pub fn parse_scale<'a, N: Node<'a>>(s: N, what: &str) -> Result<[f32; 3], String> {
    if s.is_number() {
        return Ok([s.as_f64().unwrap_or(1.0) as f32; 3]);
    }
    vec3(Some(s)).ok_or(format!("{what} scale needs a number or [x y z]"))
}

/// Is the box `lo`..`hi` under `m` (a view-projection times a model
/// matrix) wholly outside the view volume? True when all eight corners lie
/// outside one of its six planes (left, right, bottom, top, near, far), so
/// nothing of it can reach the screen. Conservative: a box that crosses a
/// corner of the volume may be kept, never one that shows dropped. The
/// small margin covers rounding against the GPU's own clipping.
pub fn outside_view(m: &Mat4, lo: [f32; 3], hi: [f32; 3]) -> bool {
    // Bit k of `out` stays set while every corner is outside plane k.
    let mut out = 0b11_1111u8;
    for k in 0..8 {
        let p = [if k & 1 == 0 { lo[0] } else { hi[0] }, if k & 2 == 0 { lo[1] } else { hi[1] }, if k & 4 == 0 { lo[2] } else { hi[2] }];
        let c = |r: usize| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r];
        let (x, y, z, w) = (c(0), c(1), c(2), c(3));
        let eps = 1e-5 * (x.abs() + y.abs() + z.abs() + w.abs());
        let planes = [w + x, w - x, w + y, w - y, z, w - z];
        let mut here = 0u8;
        for (i, v) in planes.iter().enumerate() {
            // NaN (a broken matrix) counts as inside: drawn, as before.
            if *v < -eps {
                here |= 1 << i;
            }
        }
        out &= here;
        if out == 0 {
            return false;
        }
    }
    true
}

/// A `camera3d` command: where the camera is and how it projects.
#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    pub pos: [f32; 3],
    pub target: [f32; 3],
    pub up: [f32; 3],
    /// Vertical field of view in degrees.
    pub fov: f32,
    pub near: f32,
    pub far: f32,
    /// Orthographic, showing this many world units vertically.
    pub ortho: Option<f32>,
    /// `fog: {color near far}` (parsed by crates/gay-render/src/draw/, which reads colours).
    pub fog: Option<Fog>,
    /// `sky:` drawn behind the meshes (parsed by crates/gay-render/src/draw/).
    pub sky: Option<Sky>,
}

impl Default for Camera {
    fn default() -> Self {
        Camera { pos: [0.0, 2.0, 6.0], target: [0.0; 3], up: [0.0, 1.0, 0.0], fov: 60.0, near: 0.1, far: 1000.0, ortho: None, fog: None, sky: None }
    }
}

impl Camera {
    pub fn parse<'a, N: Node<'a>>(cmd: N) -> Result<Camera, String> {
        let d = Camera::default();
        let get = |k: &str, d: [f32; 3]| match cmd.get(k) {
            None => Ok(d),
            Some(v) => vec3(Some(v)).ok_or(format!("camera3d {} needs [x y z]", if k == "camera3d" { "position" } else { k })),
        };
        let num = |k: &str, d: f32| cmd.get(k).and_then(N::as_f64).map_or(d, |x| x as f32);
        let pos = match cmd.get("camera3d") {
            Some(v) if v.is_list() => get("camera3d", d.pos)?,
            _ => get("pos", d.pos)?,
        };
        let c = Camera {
            pos,
            target: get("target", d.target)?,
            up: get("up", d.up)?,
            fov: num("fov", d.fov),
            near: num("near", d.near),
            far: num("far", d.far),
            ortho: cmd.get("ortho").and_then(N::as_f64).map(|x| x as f32),
            fog: None,
            sky: None,
        };
        if !(c.near > 0.0 && c.far > c.near) {
            return Err("camera3d needs 0 < near < far".into());
        }
        Ok(c)
    }

    /// Projection times view, for a canvas `aspect` (width / height) wide.
    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        let proj = match self.ortho {
            Some(h) => orthographic(h, aspect, self.near, self.far),
            None => perspective(self.fov.to_radians(), aspect, self.near, self.far),
        };
        mul(&proj, &look_at(self.pos, self.target, self.up))
    }
}

/// A `light3d` command: one directional sun plus ambient light, linear RGB.
#[derive(Clone, Debug, PartialEq)]
pub struct Light {
    /// The direction the sunlight travels (normalized).
    pub dir: [f32; 3],
    pub color: [f32; 3],
    pub ambient: [f32; 3],
    /// `ambient: sky` (1) or `{sky: k}`: ambient light from the camera's
    /// sky, the colour it shows in each surface's direction, times k
    /// (`ambient` stands in when the scene has no sky).
    pub ambient_sky: Option<f32>,
    /// `shadows`: the sun casts shadows, from a map fitted to what the camera sees.
    pub shadows: Option<Shadows>,
}

impl Default for Light {
    fn default() -> Self {
        Light { dir: normalize([-0.4, -1.0, -0.3]), color: [1.0; 3], ambient: [0.25; 3], ambient_sky: None, shadows: None }
    }
}

/// The sun's shadow map (`light3d`'s `shadows: true` or `{size distance soft}`): `size`
/// texels square, covering what the camera sees up to `distance` from it, with edges
/// blurred over `soft` texels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadows {
    pub size: u32,
    pub distance: f32,
    pub soft: f32,
}

impl Default for Shadows {
    fn default() -> Self {
        Shadows { size: 2048, distance: 40.0, soft: 1.5 }
    }
}

/// Where the sun's shadow map looks: an orthographic view along `dir` holding the
/// sphere round the part of `cam`'s view (drawn at `aspect`) up to `distance` away,
/// and everything up to `back` further toward the sun (what casts shadows into it).
/// The view moves in whole texels, so shadow edges hold still as the camera moves.
/// Returns the matrix (world -> clip, depth 0..1), a texel's size in world units, and
/// the depth range in world units.
pub fn sun_shadow_view(cam: &Camera, aspect: f32, dir: [f32; 3], s: &Shadows) -> (Mat4, f32, f32) {
    let f = normalize(sub(cam.target, cam.pos));
    let mut side = normalize(cross(f, cam.up));
    if side == [0.0; 3] {
        side = normalize(cross(f, if f[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] }));
    }
    let up = cross(side, f);
    let far = cam.far.min(s.distance.max(cam.near * 2.0));
    let mut corners = Vec::with_capacity(8);
    for z in [cam.near, far] {
        let hh = match cam.ortho {
            Some(h) => h / 2.0,
            None => z * (cam.fov.to_radians() / 2.0).tan(),
        };
        let hw = hh * aspect;
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let p = (0..3).map(|i| cam.pos[i] + f[i] * z + side[i] * hw * a + up[i] * hh * b).collect::<Vec<f32>>();
            corners.push([p[0], p[1], p[2]]);
        }
    }
    let n = corners.len() as f32;
    let centre = (0..3).map(|i| corners.iter().map(|c| c[i]).sum::<f32>() / n).collect::<Vec<f32>>();
    let centre = [centre[0], centre[1], centre[2]];
    let r = corners.iter().map(|c| dot(sub(*c, centre), sub(*c, centre)).sqrt()).fold(0.0f32, f32::max);
    // A sixteenth of a unit at a time, so the map's scale holds still too.
    let r = ((r * 16.0).ceil() / 16.0).max(0.25);
    let l_up = if dir[1].abs() > 0.99 { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] };
    let view = look_at([0.0; 3], dir, l_up);
    let c = transform_point(&view, centre);
    let texel = 2.0 * r / s.size.max(1) as f32;
    let (cx, cy) = ((c[0] / texel).round() * texel, (c[1] / texel).round() * texel);
    let back = 2.0 * r + 20.0;
    // View space looks down -z: depth -z, from the sphere's near side less `back` to its far side.
    let (near, far) = (-c[2] - r - back, -c[2] + r);
    let range = far - near;
    let mut proj = IDENTITY;
    proj[0] = 1.0 / r;
    proj[5] = 1.0 / r;
    proj[10] = -1.0 / range;
    proj[12] = -cx / r;
    proj[13] = -cy / r;
    proj[14] = -near / range;
    (mul(&proj, &view), texel, range)
}

/// Most point lights one 3D scene lights per pixel: the size of the 3D
/// shader's light array (crates/gay-render/src/gpu/). More are fine; the nearest to the
/// camera are used (`nearest_points`).
pub const MAX_POINT_LIGHTS: usize = 8;

/// A `light3d` command with `pos`: a point light, in world space (after
/// any 3D groups), with its colour in linear RGB times `energy`. It lights
/// `color * (1 - d / range)^2` at distance `d`, nothing past `range`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointLight {
    pub pos: [f32; 3],
    pub color: [f32; 3],
    pub range: f32,
}

/// The `MAX_POINT_LIGHTS` of `lights` nearest to `eye`, nearest first;
/// lights at the same distance keep their command order.
pub fn nearest_points(lights: &[PointLight], eye: [f32; 3]) -> Vec<PointLight> {
    let dist = |l: &PointLight| {
        let d = sub(l.pos, eye);
        dot(d, d)
    };
    let mut v = lights.to_vec();
    // Stable, so ties go by command order.
    v.sort_by(|a, b| dist(a).total_cmp(&dist(b)));
    v.truncate(MAX_POINT_LIGHTS);
    v
}

// ---------------------------------------------------------------- built-in shapes

/// Names that are built in rather than loaded from `assets/`.
#[allow(dead_code)]
pub const BUILTIN: [&str; 4] = ["cube", "sphere", "plane", "cylinder"];

/// A unit-sized built-in shape centred on the origin, in white.
pub fn builtin(name: &str) -> Option<MeshData> {
    let mut m = MeshData::default();
    let w = [1.0; 4];
    match name {
        "cube" => {
            // Six faces of a cube with side 1: (normal, u axis, v axis), u x v = normal.
            let faces: [([f32; 3], [f32; 3], [f32; 3]); 6] = [
                ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
                ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
                ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
                ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
                ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
                ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
            ];
            for (n, u, v) in faces {
                let base = m.verts.len() as u32;
                for (su, sv) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
                    let pos = [0, 1, 2].map(|k| n[k] * 0.5 + u[k] * su + v[k] * sv);
                    m.verts.push(Vertex3 { pos, normal: n, color: w, uv: [su + 0.5, 0.5 - sv] });
                }
                m.indices.extend([0, 1, 2, 0, 2, 3].map(|i| base + i));
            }
        }
        "plane" => {
            // 1 x 1 on the XZ plane, facing +Y.
            for (x, z) in [(-0.5, 0.5), (0.5, 0.5), (0.5, -0.5), (-0.5, -0.5)] {
                m.verts.push(Vertex3 { pos: [x, 0.0, z], normal: [0.0, 1.0, 0.0], color: w, uv: [x + 0.5, 0.5 - z] });
            }
            m.indices.extend([0, 1, 2, 0, 2, 3]);
        }
        // 1 x 1 in the XY plane facing +Z: what `billboard` turns to the camera.
        "billboard" => {
            for (x, y) in [(-0.5, -0.5), (0.5, -0.5), (0.5, 0.5), (-0.5, 0.5)] {
                m.verts.push(Vertex3 { pos: [x, y, 0.0], normal: [0.0, 0.0, 1.0], color: w, uv: [x + 0.5, 0.5 - y] });
            }
            m.indices.extend([0, 1, 2, 0, 2, 3]);
        }
        "sphere" => {
            // Radius 0.5, UV sphere.
            let (rings, segs) = (16u32, 32u32);
            for r in 0..=rings {
                let phi = r as f32 / rings as f32 * std::f32::consts::PI;
                for s in 0..=segs {
                    let th = s as f32 / segs as f32 * std::f32::consts::TAU;
                    let n = [phi.sin() * th.cos(), phi.cos(), -phi.sin() * th.sin()];
                    m.verts.push(Vertex3 { pos: n.map(|c| c * 0.5), normal: n, color: w, uv: [s as f32 / segs as f32, r as f32 / rings as f32] });
                }
            }
            for r in 0..rings {
                for s in 0..segs {
                    let a = r * (segs + 1) + s;
                    let b = a + segs + 1;
                    m.indices.extend([a, b, a + 1, a + 1, b, b + 1]);
                }
            }
        }
        "cylinder" => {
            // Radius 0.5, height 1, axis +Y, with caps.
            let segs = 32u32;
            let ring = |y: f32, n: Option<[f32; 3]>, m: &mut MeshData| {
                for s in 0..=segs {
                    let th = s as f32 / segs as f32 * std::f32::consts::TAU;
                    let (c, sn) = (th.cos(), -th.sin());
                    m.verts.push(Vertex3 { pos: [c * 0.5, y, sn * 0.5], normal: n.unwrap_or([c, 0.0, sn]), color: w, uv: [s as f32 / segs as f32, 0.5 - y] });
                }
            };
            ring(-0.5, None, &mut m);
            ring(0.5, None, &mut m);
            for s in 0..segs {
                let (a, b) = (s, s + segs + 1);
                m.indices.extend([a, a + 1, b, b, a + 1, b + 1]);
            }
            for (y, n) in [(0.5f32, 1.0f32), (-0.5, -1.0)] {
                let centre = m.verts.len() as u32;
                m.verts.push(Vertex3 { pos: [0.0, y, 0.0], normal: [0.0, n, 0.0], color: w, uv: [0.5, 0.5] });
                ring(y, Some([0.0, n, 0.0]), &mut m);
                for s in 0..segs {
                    let (a, b) = (centre + 1 + s, centre + 2 + s);
                    if n > 0.0 {
                        m.indices.extend([centre, a, b]);
                    } else {
                        m.indices.extend([centre, b, a]);
                    }
                }
            }
        }
        _ => return None,
    }
    Some(m)
}

// ---------------------------------------------------------------- loading

/// Why a mesh file could not be turned into triangles yet.
#[derive(Debug, PartialEq)]
pub enum LoadError {
    /// A file it needs is still loading (the browser fetches on demand).
    Pending(String),
    Bad(String),
}

/// Reads `assets/<file>`: `Ok(None)` while it is still loading.
pub type Read<'a> = &'a mut dyn FnMut(&str) -> Result<Option<Vec<u8>>, String>;

fn need(read: Read, file: &str) -> Result<Vec<u8>, LoadError> {
    match read(file) {
        Ok(Some(b)) => Ok(b),
        Ok(None) => Err(LoadError::Pending(file.to_string())),
        Err(e) => Err(LoadError::Bad(e)),
    }
}

/// The folder part of an asset path ("" or "models/").
fn dir_of(file: &str) -> &str {
    file.rfind('/').map_or("", |i| &file[..=i])
}

/// Load `file` (.obj, .gltf or .glb), reading it and any files it refers
/// to (.mtl, .bin) through `read`.
#[allow(dead_code)] // the fuzz cases and tests
pub fn load(file: &str, read: Read) -> Result<MeshData, LoadError> {
    load_rigged(file, read).map(|(m, _)| m)
}

/// `load`, with the file's rig when it is an animated or skinned glTF.
pub fn load_rigged(file: &str, read: Read) -> Result<(MeshData, Option<rig::Rig>), LoadError> {
    let bytes = need(read, file)?;
    let ext = file.rsplit_once('.').map(|x| x.1.to_ascii_lowercase()).unwrap_or_default();
    let bad = |e: String| LoadError::Bad(format!("assets/{file}: {e}"));
    match ext.as_str() {
        "obj" => {
            let text = String::from_utf8_lossy(&bytes);
            match parse_obj(&text, dir_of(file), read) {
                Ok(m) => Ok((m, None)),
                Err(LoadError::Bad(e)) => Err(bad(e)),
                Err(p) => Err(p),
            }
        }
        "gltf" | "glb" => parse_gltf_rigged(&bytes, dir_of(file), read).map_err(|e| match e {
            LoadError::Bad(e) => bad(e),
            p => p,
        }),
        _ => Err(bad("not a .obj, .gltf or .glb file".into())),
    }
}

/// Materials of a .mtl file: name -> linear diffuse colour with alpha.
fn parse_mtl(text: &str) -> std::collections::HashMap<String, [f32; 4]> {
    let mut out = std::collections::HashMap::new();
    let mut cur: Option<String> = None;
    for line in text.lines() {
        let mut w = line.split_whitespace();
        match w.next() {
            Some("newmtl") => {
                let name = w.collect::<Vec<_>>().join(" ");
                out.insert(name.clone(), [1.0; 4]);
                cur = Some(name);
            }
            Some("Kd") => {
                let v: Vec<f32> = w.filter_map(|x| x.parse().ok()).collect();
                if let (Some(c), [r, g, b, ..]) = (cur.as_ref().and_then(|n| out.get_mut(n)), &v[..]) {
                    c[..3].copy_from_slice(&[*r, *g, *b]);
                }
            }
            Some("d") => {
                if let (Some(c), Some(a)) = (cur.as_ref().and_then(|n| out.get_mut(n)), w.next().and_then(|x| x.parse().ok())) {
                    c[3] = a;
                }
            }
            Some("Tr") => {
                if let (Some(c), Some(t)) = (cur.as_ref().and_then(|n| out.get_mut(n)), w.next().and_then(|x| x.parse::<f32>().ok())) {
                    c[3] = 1.0 - t;
                }
            }
            _ => {}
        }
    }
    out
}

/// Wavefront OBJ: `v` (with optional r g b), `vn`, `f` (polygons are
/// fanned into triangles), `mtllib` and `usemtl` for diffuse colours.
pub fn parse_obj(text: &str, dir: &str, read: Read) -> Result<MeshData, LoadError> {
    let mut pos: Vec<([f32; 3], [f32; 4])> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut mats = std::collections::HashMap::new();
    let mut color = [1.0f32; 4];
    let mut m = MeshData::default();
    let mut flat: Vec<[Corner; 3]> = Vec::new();
    let mut shared: std::collections::HashMap<(usize, usize, [u32; 4], [u32; 2]), u32> = std::collections::HashMap::new();
    for (ln, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("");
        let mut w = line.split_whitespace();
        let bad = |what: &str| LoadError::Bad(format!("line {}: {what}", ln + 1));
        match w.next() {
            Some("v") => {
                let v: Vec<f32> = w.map(|x| x.parse().map_err(|_| bad("bad number"))).collect::<Result<_, _>>()?;
                match v[..] {
                    [x, y, z] | [x, y, z, _] => pos.push(([x, y, z], [1.0; 4])),
                    [x, y, z, r, g, b] => pos.push(([x, y, z], [srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b), 1.0])),
                    _ => return Err(bad("v needs x y z")),
                }
            }
            Some("vt") => {
                let v: Vec<f32> = w.map(|x| x.parse().map_err(|_| bad("bad number"))).collect::<Result<_, _>>()?;
                let [u, vv, ..] = v[..] else { return Err(bad("vt needs u v")) };
                // OBJ's v runs up; ours runs down like image rows.
                uvs.push([u, 1.0 - vv]);
            }
            Some("vn") => {
                let v: Vec<f32> = w.map(|x| x.parse().map_err(|_| bad("bad number"))).collect::<Result<_, _>>()?;
                let [x, y, z] = v[..] else { return Err(bad("vn needs x y z")) };
                normals.push(normalize([x, y, z]));
            }
            Some("mtllib") => {
                let file = format!("{dir}{}", w.collect::<Vec<_>>().join(" "));
                match read(&file) {
                    Ok(Some(b)) => mats.extend(parse_mtl(&String::from_utf8_lossy(&b))),
                    Ok(None) => return Err(LoadError::Pending(file)),
                    // A missing .mtl only loses colours.
                    Err(_) => {}
                }
            }
            Some("usemtl") => {
                let name = w.collect::<Vec<_>>().join(" ");
                color = mats.get(&name).copied().unwrap_or([1.0; 4]);
            }
            Some("f") => {
                let mut corners = Vec::new();
                for c in w {
                    let mut parts = c.split('/');
                    let idx = |s: Option<&str>, len: usize| -> Result<Option<usize>, LoadError> {
                        match s {
                            None | Some("") => Ok(None),
                            Some(s) => {
                                let i: i64 = s.parse().map_err(|_| bad("bad face index"))?;
                                let i = if i < 0 { len as i64 + i } else { i - 1 };
                                if i < 0 || i as usize >= len {
                                    return Err(bad("face index out of range"));
                                }
                                Ok(Some(i as usize))
                            }
                        }
                    };
                    let p = idx(parts.next(), pos.len())?.ok_or_else(|| bad("face needs vertex indices"))?;
                    let t = idx(parts.next(), uvs.len())?;
                    let n = idx(parts.next(), normals.len())?;
                    corners.push((p, t, n));
                }
                if corners.len() < 3 {
                    return Err(bad("face needs 3 or more vertices"));
                }
                let tint = |c: [f32; 4]| [c[0] * color[0], c[1] * color[1], c[2] * color[2], c[3] * color[3]];
                for i in 1..corners.len() - 1 {
                    let tri = [corners[0], corners[i], corners[i + 1]];
                    if tri.iter().all(|c| c.2.is_some()) {
                        for (p, t, n) in tri {
                            let c = tint(pos[p].1);
                            let uv = t.map_or([0.0; 2], |t| uvs[t]);
                            let key = (p, n.unwrap(), c.map(f32::to_bits), uv.map(f32::to_bits));
                            let at = *shared.entry(key).or_insert_with(|| {
                                m.verts.push(Vertex3 { pos: pos[p].0, normal: normals[n.unwrap()], color: c, uv });
                                m.verts.len() as u32 - 1
                            });
                            m.indices.push(at);
                        }
                    } else {
                        flat.push(tri.map(|(p, t, _)| (pos[p].0, tint(pos[p].1), t.map_or([0.0; 2], |t| uvs[t]))));
                    }
                }
            }
            _ => {}
        }
    }
    m.push_flat(&flat);
    Ok(m)
}

pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn base64(s: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => return Err("bad base64 data URI".into()),
        };
        acc = (acc << 6) | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

/// One glTF primitive's triangles in its mesh's space (`Gltf::prim`).
struct Prim {
    positions: Vec<[f32; 3]>,
    normals: Option<Vec<[f32; 3]>>,
    /// Linear RGBA: the material's base colour times COLOR_0.
    colors: Vec<[f32; 4]>,
    uvs: Vec<[f32; 2]>,
    /// Whole triangles only.
    indices: Vec<u32>,
    /// Per vertex: JOINTS_0 and WEIGHTS_0, when the primitive has both.
    skin: Option<Vec<([u32; 4], [f32; 4])>>,
    /// Morph targets: per target, each vertex's POSITION offset and, when
    /// the target has one, its NORMAL offset.
    targets: Vec<MorphTarget>,
}

/// One morph target of a primitive: offsets per vertex.
pub type MorphTarget = (Vec<[f32; 3]>, Option<Vec<[f32; 3]>>);

/// Most morph targets a primitive may have, so a hostile file can't make
/// posing slow.
const MAX_TARGETS: usize = 64;

/// The pieces of a glTF file needed to read its triangles.
struct Gltf {
    json: Value,
    buffers: Vec<Vec<u8>>,
    /// Material -> its image's slot in the atlas, when the images share one
    /// (`MeshImages::grid` > 0).
    slots: Vec<Option<usize>>,
    /// The atlas: (slots per side, slot size in pixels, the white slot).
    atlas: Option<(u32, u32, usize)>,
}

impl Gltf {
    fn arr(&self, k: &str) -> &[Value] {
        self.json.get(k).and_then(Value::as_array).map_or(&[], |a| a)
    }

    /// Accessor `i` as rows of floats (normalized integers mapped to 0..1 / -1..1).
    fn floats(&self, i: usize) -> Result<Vec<Vec<f32>>, String> {
        let acc = self.arr("accessors").get(i).ok_or(format!("no accessor {i}"))?;
        let count = acc.get("count").and_then(Value::as_u64).ok_or("accessor without count")? as usize;
        let n = match acc.get("type").and_then(Value::as_str) {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            Some("MAT4") => 16,
            t => return Err(format!("accessor type {t:?} not supported")),
        };
        if acc.get("sparse").is_some() {
            return Err("sparse accessors are not supported".into());
        }
        let ct = acc.get("componentType").and_then(Value::as_u64).unwrap_or(5126);
        let norm = acc.get("normalized").and_then(Value::as_bool).unwrap_or(false);
        let size = match ct {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return Err(format!("component type {ct} not supported")),
        };
        let Some(bv) = acc.get("bufferView").and_then(Value::as_u64) else {
            return Ok(vec![vec![0.0; n]; count]);
        };
        let view = self.arr("bufferViews").get(bv as usize).ok_or(format!("no bufferView {bv}"))?;
        let buf = view.get("buffer").and_then(Value::as_u64).unwrap_or(0) as usize;
        let data = self.buffers.get(buf).ok_or(format!("no buffer {buf}"))?;
        let start = view.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize
            + acc.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize;
        let stride = view.get("byteStride").and_then(Value::as_u64).map_or(size * n, |s| s as usize);
        let mut out = Vec::with_capacity(count);
        for r in 0..count {
            let mut row = Vec::with_capacity(n);
            for k in 0..n {
                let at = start + r * stride + k * size;
                let b = data.get(at..at + size).ok_or("accessor runs past its buffer")?;
                let x = match ct {
                    5120 => { let v = b[0] as i8 as f32; if norm { (v / 127.0).max(-1.0) } else { v } }
                    5121 => { let v = b[0] as f32; if norm { v / 255.0 } else { v } }
                    5122 => { let v = i16::from_le_bytes([b[0], b[1]]) as f32; if norm { (v / 32767.0).max(-1.0) } else { v } }
                    5123 => { let v = u16::from_le_bytes([b[0], b[1]]) as f32; if norm { v / 65535.0 } else { v } }
                    5125 => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32,
                    _ => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                };
                row.push(x);
            }
            out.push(row);
        }
        Ok(out)
    }

    /// Accessor `i` as integer indices.
    fn indices(&self, i: usize) -> Result<Vec<u32>, String> {
        Ok(self.floats(i)?.into_iter().map(|r| r[0] as u32).collect())
    }

    fn node_matrix(node: &Value) -> Mat4 {
        if let Ok(m) = <[f32; 16]>::try_from(nums(node.get("matrix"))) {
            return m;
        }
        let t = vec3(node.get("translation")).unwrap_or([0.0; 3]);
        let s = vec3(node.get("scale")).unwrap_or([1.0; 3]);
        let r = match nums(node.get("rotation"))[..] {
            [x, y, z, w] => quat_matrix([x, y, z, w]),
            _ => IDENTITY,
        };
        compose(t, &r, s)
    }

    /// The triangles of primitive `p` in its mesh's own space: positions,
    /// normals when it has them, colour (material base colour times
    /// COLOR_0) and uv per vertex, the indices, and JOINTS_0/WEIGHTS_0 when
    /// skinned. None for points and lines, which are not drawn.
    fn prim(&self, p: &Value) -> Result<Option<Prim>, String> {
        if p.get("mode").and_then(Value::as_u64).unwrap_or(4) != 4 {
            return Ok(None); // points and lines are not drawn
        }
        let attr = |k: &str| p.get("attributes").and_then(|a| a.get(k)).and_then(Value::as_u64);
        let Some(pi) = attr("POSITION") else { return Ok(None) };
        let positions = self.floats(pi as usize)?;
        let normals = attr("NORMAL").map(|i| self.floats(i as usize)).transpose()?;
        let colors = attr("COLOR_0").map(|i| self.floats(i as usize)).transpose()?;
        let texcoords = attr("TEXCOORD_0").map(|i| self.floats(i as usize)).transpose()?;
        // Rows must be wide enough, and normals/colours cover every position.
        let fits = |rows: &Vec<Vec<f32>>| rows.len() >= positions.len() && rows.iter().all(|r| r.len() >= 3);
        if !fits(&positions) || !normals.as_ref().is_none_or(fits) || !colors.as_ref().is_none_or(fits) {
            return Err("POSITION/NORMAL/COLOR_0 accessors have the wrong type or count".into());
        }
        let base = p
            .get("material")
            .and_then(Value::as_u64)
            .and_then(|m| self.arr("materials").get(m as usize))
            .and_then(|m| m.get("pbrMetallicRoughness"))
            .map(|r| nums(r.get("baseColorFactor")))
            .and_then(|c| <[f32; 4]>::try_from(c).ok())
            .unwrap_or([1.0; 4]);
        let indices: Vec<u32> = match p.get("indices").and_then(Value::as_u64) {
            Some(i) => self.indices(i as usize)?,
            None => (0..positions.len() as u32).collect(),
        };
        if indices.iter().any(|&i| i as usize >= positions.len()) {
            return Err("index out of range".into());
        }
        let n = positions.len();
        let color = |i: usize| {
            let c = colors.as_ref().and_then(|c| c.get(i)).map_or([1.0; 4], |r| [r[0], r[1], r[2], *r.get(3).unwrap_or(&1.0)]);
            [c[0] * base[0], c[1] * base[1], c[2] * base[2], c[3] * base[3]]
        };
        let file_uv = |i: usize| texcoords.as_ref().and_then(|t| t.get(i)).map_or([0.0; 2], |r| [r[0], *r.get(1).unwrap_or(&0.0)]);
        let material = p.get("material").and_then(Value::as_u64).map(|m| m as usize);
        let uv = |i: usize| match self.atlas {
            None => file_uv(i),
            Some((grid, slot, white)) => match material.and_then(|m| self.slots.get(m).copied().flatten()) {
                Some(k) => atlas_uv(file_uv(i), k, grid, slot),
                None => atlas_uv([0.5; 2], white, grid, slot),
            },
        };
        let four = |k: &str| -> Result<Option<Vec<[f32; 4]>>, String> {
            let Some(a) = attr(k) else { return Ok(None) };
            let rows = self.floats(a as usize)?;
            if rows.len() < n || rows.iter().any(|r| r.len() != 4) {
                return Err(format!("{k} accessor has the wrong type or count"));
            }
            Ok(Some(rows.into_iter().map(|r| [r[0], r[1], r[2], r[3]]).collect()))
        };
        let (joints, weights) = (four("JOINTS_0")?, four("WEIGHTS_0")?);
        let targets_json = p.get("targets").and_then(Value::as_array).map_or(&[][..], |a| a);
        if targets_json.len() > MAX_TARGETS {
            return Err(format!("{} morph targets; a primitive may have at most {MAX_TARGETS}", targets_json.len()));
        }
        let mut targets = Vec::with_capacity(targets_json.len());
        for t in targets_json {
            let three = |k: &str| -> Result<Option<Vec<[f32; 3]>>, String> {
                let Some(a) = t.get(k).and_then(Value::as_u64) else { return Ok(None) };
                let rows = self.floats(a as usize)?;
                if rows.len() < n || rows.iter().any(|r| r.len() != 3) {
                    return Err(format!("morph target {k} accessor has the wrong type or count"));
                }
                Ok(Some(rows.into_iter().take(n).map(|r| [r[0], r[1], r[2]]).collect()))
            };
            let pos = three("POSITION")?.unwrap_or_else(|| vec![[0.0; 3]; n]);
            targets.push((pos, three("NORMAL")?));
        }
        let skin = match (joints, weights) {
            (Some(j), Some(w)) => Some(j.into_iter().zip(w).map(|(j, w)| (j.map(|x| x as u32), w)).collect()),
            _ => None,
        };
        Ok(Some(Prim {
            positions: positions.iter().map(|r| [r[0], r[1], r[2]]).collect(),
            normals: normals.map(|ns| ns.iter().map(|r| [r[0], r[1], r[2]]).collect()),
            colors: (0..n).map(color).collect(),
            uvs: (0..n).map(uv).collect(),
            indices: indices[..indices.len() / 3 * 3].to_vec(),
            skin,
            targets,
        }))
    }

    fn add_mesh(&self, mi: usize, xf: &Mat4, out: &mut MeshData) -> Result<(), String> {
        let mesh = self.arr("meshes").get(mi).ok_or(format!("no mesh {mi}"))?;
        let nm = normal_matrix(xf);
        let prims = mesh.get("primitives").and_then(Value::as_array).map_or(&[][..], |a| a);
        for json in prims {
            let Some(p) = self.prim(json)? else { continue };
            let first = out.indices.len();
            let world = |i: usize| transform_point(xf, p.positions[i]);
            match &p.normals {
                Some(ns) => {
                    let at = out.verts.len() as u32;
                    for (i, n) in ns.iter().enumerate().take(p.positions.len()) {
                        let n = normalize([0, 1, 2].map(|k| nm[0][k] * n[0] + nm[1][k] * n[1] + nm[2][k] * n[2]));
                        out.verts.push(Vertex3 { pos: world(i), normal: n, color: p.colors[i], uv: p.uvs[i] });
                    }
                    out.indices.extend(p.indices.iter().map(|i| at + i));
                }
                None => {
                    let tris: Vec<_> = p
                        .indices
                        .chunks_exact(3)
                        .map(|t| [0, 1, 2].map(|k| (world(t[k] as usize), p.colors[t[k] as usize], p.uvs[t[k] as usize])))
                        .collect();
                    out.push_flat(&tris);
                }
            }
            note_part(&mut out.parts, self.material_name(json), first, out.indices.len());
        }
        Ok(())
    }

    fn add_node(&self, ni: usize, parent: &Mat4, out: &mut MeshData, depth: u32) -> Result<(), String> {
        if depth > 64 {
            return Err("node hierarchy too deep (a cycle?)".into());
        }
        let node = self.arr("nodes").get(ni).ok_or(format!("no node {ni}"))?;
        let xf = mul(parent, &Self::node_matrix(node));
        if let Some(mi) = node.get("mesh").and_then(Value::as_u64) {
            self.add_mesh(mi as usize, &xf, out)?;
        }
        for c in node.get("children").and_then(Value::as_array).map_or(&[][..], |a| a) {
            if let Some(c) = c.as_u64() {
                self.add_node(c as usize, &xf, out, depth + 1)?;
            }
        }
        Ok(())
    }
}

/// `uv` (clamped to 0..1) moved into slot `k` of a `grid` x `grid` atlas of
/// `slot`-pixel slots, half a pixel in from the slot's edges so a linear
/// filter doesn't pick up the next one.
fn atlas_uv(uv: [f32; 2], k: usize, grid: u32, slot: u32) -> [f32; 2] {
    let inset = 0.5 / slot.max(1) as f32;
    let at = [(k as u32 % grid) as f32, (k as u32 / grid) as f32];
    [0, 1].map(|a| (at[a] + inset + uv[a].clamp(0.0, 1.0) * (1.0 - 2.0 * inset)) / grid as f32)
}

/// The image material `m`'s base colour texture shows: its `source` image.
fn material_image(json: &Value, m: &Value) -> Option<usize> {
    let t = m.get("pbrMetallicRoughness")?.get("baseColorTexture")?.get("index")?.as_u64()?;
    json.get("textures")?.get(t as usize)?.get("source")?.as_u64().map(|i| i as usize)
}

/// What a glTF file's materials colour it with: the images (up to
/// `MAX_MESH_IMAGES`), each material's slot, and whether they share an
/// atlas: they do when there is more than one image, or when some drawn
/// part has none.
fn plan_images(json: &Value) -> (Vec<usize>, Vec<Option<usize>>, bool) {
    let mats = json.get("materials").and_then(Value::as_array).map_or(&[][..], |a| a);
    let mut images: Vec<usize> = Vec::new();
    let slots: Vec<Option<usize>> = mats
        .iter()
        .map(|m| {
            let i = material_image(json, m)?;
            match images.iter().position(|&x| x == i) {
                Some(k) => Some(k),
                None if images.len() < MAX_MESH_IMAGES => {
                    images.push(i);
                    Some(images.len() - 1)
                }
                None => None,
            }
        })
        .collect();
    let meshes = json.get("meshes").and_then(Value::as_array).map_or(&[][..], |a| a);
    let bare = meshes.iter().flat_map(|m| m.get("primitives").and_then(Value::as_array).map_or(&[][..], |a| a)).any(|p| {
        let drawn = p.get("mode").and_then(Value::as_u64).unwrap_or(4) == 4;
        let m = p.get("material").and_then(Value::as_u64).map(|m| m as usize);
        drawn && m.and_then(|m| slots.get(m).copied().flatten()).is_none()
    });
    let shared = images.len() > 1 || (!images.is_empty() && bare);
    (images, slots, shared)
}

/// The encoded bytes of image `i`: a data URI, a file beside the glTF file
/// or a buffer view.
fn image_bytes(g: &Gltf, i: usize, dir: &str, read: Read) -> Result<Vec<u8>, LoadError> {
    let bad = |e: String| LoadError::Bad(format!("image {i}: {e}"));
    let img = g.arr("images").get(i).ok_or(bad("no such image".into()))?;
    if let Some(uri) = img.get("uri").and_then(Value::as_str) {
        if uri.starts_with("data:") {
            let (_, data) = uri.split_once(";base64,").ok_or(bad("only base64 data URIs are supported".into()))?;
            return base64(data).map_err(bad);
        }
        return need(read, &format!("{dir}{}", uri.replace("%20", " ")));
    }
    let bv = img.get("bufferView").and_then(Value::as_u64).ok_or(bad("no uri or bufferView".into()))?;
    let view = g.arr("bufferViews").get(bv as usize).ok_or(bad(format!("no bufferView {bv}")))?;
    let buf = view.get("buffer").and_then(Value::as_u64).unwrap_or(0) as usize;
    let start = view.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let len = view.get("byteLength").and_then(Value::as_u64).unwrap_or(0) as usize;
    let data = g.buffers.get(buf).ok_or(bad(format!("no buffer {buf}")))?;
    data.get(start..start.saturating_add(len)).map(<[u8]>::to_vec).ok_or(bad("bufferView runs past its buffer".into()))
}

/// glTF 2.0 (.gltf with data URIs or .bin files, or binary .glb): the
/// triangles of the default scene with node transforms applied, coloured by
/// each material's base colour factor and COLOR_0, with TEXCOORD_0 as uvs.
/// The materials' base colour textures come along as `MeshData::texture`
/// (a draw that names its own `texture` draws that instead); their other
/// textures (normal, metal, emissive) are ignored.
#[allow(dead_code)] // the fuzz cases and tests
pub fn parse_gltf(bytes: &[u8], dir: &str, read: Read) -> Result<MeshData, LoadError> {
    parse_gltf_rigged(bytes, dir, read).map(|(m, _)| m)
}

/// `parse_gltf`, with the file's rig when it has skins or animations
/// (crates/gay-render/src/rig.rs); then the triangles are the rig at rest, skinned.
pub fn parse_gltf_rigged(bytes: &[u8], dir: &str, read: Read) -> Result<(MeshData, Option<rig::Rig>), LoadError> {
    let bad = LoadError::Bad;
    let (json, bin): (&[u8], Option<&[u8]>) = if bytes.starts_with(b"glTF") {
        let u32_at = |i: usize| bytes.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
        let mut at = 12;
        let (mut json, mut bin) = (None, None);
        while let (Some(len), Some(kind)) = (u32_at(at), u32_at(at + 4)) {
            let chunk = bytes.get(at + 8..at + 8 + len).ok_or(bad("truncated .glb chunk".into()))?;
            match kind {
                0x4E4F534A => json = Some(chunk),
                0x004E4942 => bin = Some(chunk),
                _ => {}
            }
            at += 8 + len;
        }
        (json.ok_or(bad("no JSON chunk in .glb".into()))?, bin)
    } else {
        (bytes, None)
    };
    let json: Value = crate::load::load::<crate::load::Json>(json).map_err(|e| bad(format!("bad glTF JSON: {e}")))?.0;
    if json.get("extensionsRequired").and_then(Value::as_array).is_some_and(|a| !a.is_empty()) {
        return Err(bad(format!("needs glTF extensions {}", json["extensionsRequired"])));
    }
    let mut buffers = Vec::new();
    for b in json.get("buffers").and_then(Value::as_array).map_or(&[][..], |a| a) {
        let data = match b.get("uri").and_then(Value::as_str) {
            None => bin.ok_or(bad("buffer without uri outside a .glb".into()))?.to_vec(),
            Some(uri) if uri.starts_with("data:") => {
                let (_, data) = uri.split_once(";base64,").ok_or(bad("only base64 data URIs are supported".into()))?;
                base64(data).map_err(bad)?
            }
            Some(uri) => need(read, &format!("{dir}{}", uri.replace("%20", " ")))?,
        };
        buffers.push(data);
    }
    let (images, slots, shared) = plan_images(&json);
    let atlas = shared.then(|| {
        let grid = ((images.len() + 1) as f32).sqrt().ceil() as u32;
        // At most 2048 a side: WebGL2 may not take more, and it is 16 MB as it is.
        (grid, (2048 / grid).min(1024), images.len())
    });
    let g = Gltf { json, buffers, slots, atlas };
    let texture = match images.is_empty() {
        true => None,
        false => {
            let mut bytes = Vec::with_capacity(images.len());
            for &i in &images {
                bytes.push(image_bytes(&g, i, dir, read)?);
            }
            let (grid, slot) = g.atlas.map_or((0, 0), |(grid, slot, _)| (grid, slot));
            Some(MeshImages { images: bytes, grid, slot })
        }
    };
    let scene = g.json.get("scene").and_then(Value::as_u64).unwrap_or(0) as usize;
    let roots: Option<Vec<usize>> = g.arr("scenes").get(scene).map(|s| {
        s.get("nodes").and_then(Value::as_array).map_or(&[][..], |a| a).iter().filter_map(|n| n.as_u64().map(|n| n as usize)).collect()
    });
    if let Some(r) = rig::build(&g, roots.as_deref().unwrap_or(&[])).map_err(bad)? {
        return Ok((MeshData { texture, ..r.pose(&[]) }, Some(r)));
    }
    let mut out = MeshData::default();
    match roots {
        Some(roots) => {
            for n in roots {
                g.add_node(n, &IDENTITY, &mut out, 0).map_err(bad)?;
            }
        }
        None => {
            for mi in 0..g.arr("meshes").len() {
                g.add_mesh(mi, &IDENTITY, &mut out).map_err(bad)?;
            }
        }
    }
    out.texture = texture;
    Ok((out, None))
}

/// A `ribbon` command: a strip through `points`, `widths[i]` wide at each,
/// turned to face the camera (or `facing`, a fixed normal) as it bends.
#[derive(Clone, Debug, PartialEq)]
pub struct Ribbon {
    pub points: Vec<[f32; 3]>,
    pub widths: Vec<f32>,
    /// Linear RGBA at each point, multiplied by the draw's `tint`.
    pub colors: Vec<[f32; 4]>,
    /// None: the strip turns to the camera. Some(n): it lies across `n`.
    pub facing: Option<[f32; 3]>,
    /// None: u runs 0..1 over the whole length. Some(l): one image every `l`
    /// world units, so a repeating texture tiles instead of stretching.
    pub uv_length: Option<f32>,
}

/// The ribbon's triangles for a camera: two vertices per point (u along the
/// strip, v 0 on the edge to the left of its way, as seen, and 1 on the
/// right, so an image's top row runs along the left edge) and two triangles between each
/// pair of points. Normals face the viewer.
pub fn ribbon_strip(cam: &Camera, r: &Ribbon) -> (Vec<Vertex3>, Vec<u32>) {
    let n = r.points.len();
    let mut verts = Vec::with_capacity(n * 2);
    let mut idx = Vec::with_capacity(n.saturating_sub(1) * 6);
    if n < 2 {
        return (verts, idx);
    }
    let total: f32 = r.points.windows(2).map(|w| dot(sub(w[1], w[0]), sub(w[1], w[0])).sqrt()).sum();
    let ahead = normalize(sub(cam.target, cam.pos));
    let mut along = 0.0;
    let mut last_side = [0.0f32; 3];
    for i in 0..n {
        let p = r.points[i];
        if i > 0 {
            along += dot(sub(p, r.points[i - 1]), sub(p, r.points[i - 1])).sqrt();
        }
        let tangent = normalize(sub(r.points[(i + 1).min(n - 1)], r.points[i.saturating_sub(1)]));
        let normal = match r.facing {
            Some(f) => normalize(f),
            None if cam.ortho.is_some() => [-ahead[0], -ahead[1], -ahead[2]],
            None => normalize(sub(cam.pos, p)),
        };
        let mut side = normalize(cross(normal, tangent));
        // Seen end on (tangent along the view), keep the last good side.
        if dot(side, side) == 0.0 {
            side = last_side;
        }
        last_side = side;
        let h = r.widths[i] / 2.0;
        let u = match r.uv_length {
            Some(l) if l > 0.0 => along / l,
            _ if total > 0.0 => along / total,
            _ => 0.0,
        };
        let c = r.colors[i];
        for (s, v) in [(h, 0.0), (-h, 1.0)] {
            verts.push(Vertex3 { pos: [p[0] + side[0] * s, p[1] + side[1] * s, p[2] + side[2] * s], normal, color: c, uv: [u, v] });
        }
        if i + 1 < n {
            let k = (i * 2) as u32;
            idx.extend_from_slice(&[k, k + 1, k + 2, k + 1, k + 3, k + 2]);
        }
    }
    (verts, idx)
}

#[cfg(test)]
mod tests {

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
    use super::*;
    use serde_json::json;

    /// A ribbon's strip: two vertices per point, the side across the
    /// direction and the view, u along the length, v across.
    #[test]
    fn ribbon_strip_faces_the_camera() {
        let cam = Camera { pos: [0.0, 0.0, 10.0], target: [0.0; 3], ..Default::default() };
        let r = Ribbon { points: vec![[0.0; 3], [1.0, 0.0, 0.0], [3.0, 0.0, 0.0]], widths: vec![0.2, 0.4, 0.0], colors: vec![[1.0; 4]; 3], facing: None, uv_length: None };
        let (v, ix) = ribbon_strip(&cam, &r);
        assert_eq!((v.len(), ix.len()), (6, 12));
        assert_eq!(ix[..6], [0, 1, 2, 1, 3, 2]);
        // Along +x, seen from +z: sides are +-y, half the width each.
        let close = |a: [f32; 3], b: [f32; 3]| (0..3).all(|k| (a[k] - b[k]).abs() < 1e-5);
        assert!(close(v[2].pos, [1.0, 0.2, 0.0]) && close(v[3].pos, [1.0, -0.2, 0.0]), "{:?} {:?}", v[2].pos, v[3].pos);
        assert_eq!(v.iter().map(|x| x.uv).collect::<Vec<_>>(), [[0.0, 0.0], [0.0, 1.0], [1.0 / 3.0, 0.0], [1.0 / 3.0, 1.0], [1.0, 0.0], [1.0, 1.0]]);
        // A ribbon lying on the ground (facing up) spreads along z, and
        // uv-length tiles: u is the distance over it.
        let flat = Ribbon { facing: Some([0.0, 1.0, 0.0]), uv_length: Some(0.5), ..r.clone() };
        let (v, _) = ribbon_strip(&cam, &flat);
        assert!(close(v[2].pos, [1.0, 0.0, -0.2]) || close(v[2].pos, [1.0, 0.0, 0.2]));
        assert_eq!(v[4].uv[0], 6.0);
        // Fewer than two points: nothing.
        assert!(ribbon_strip(&cam, &Ribbon { points: vec![[0.0; 3]], widths: vec![1.0], colors: vec![[1.0; 4]], ..r }).0.is_empty());
    }


    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|k| (a[k] - b[k]).abs() < 1e-4)
    }

    fn no_files(f: &str) -> Result<Option<Vec<u8>>, String> {
        Err(format!("{f}: not found"))
    }

    #[test]
    fn camera_projects_target_to_centre() {
        let cam = Camera { pos: [3.0, 4.0, 5.0], target: [1.0, 0.0, -1.0], ..Default::default() };
        let vp = cam.view_proj(16.0 / 9.0);
        let c = transform_point(&vp, cam.target);
        assert!(c[0].abs() < 1e-5 && c[1].abs() < 1e-5 && c[2] > 0.0 && c[2] < 1.0, "{c:?}");
        // Near plane maps to depth 0, far to 1.
        let cam = Camera { pos: [0.0; 3], target: [0.0, 0.0, -1.0], near: 1.0, far: 10.0, ..Default::default() };
        let vp = cam.view_proj(1.0);
        assert!((transform_point(&vp, [0.0, 0.0, -1.0])[2]).abs() < 1e-5);
        assert!((transform_point(&vp, [0.0, 0.0, -10.0])[2] - 1.0).abs() < 1e-5);
        // +Y is up on screen, +X right.
        assert!(transform_point(&vp, [0.0, 1.0, -5.0])[1] > 0.0);
        assert!(transform_point(&vp, [1.0, 0.0, -5.0])[0] > 0.0);
    }

    #[test]
    fn rotations_agree() {
        // A yaw of 90 degrees turns +X into -Z, as a quaternion about +Y does.
        let a = std::f32::consts::FRAC_PI_2;
        let e = euler_matrix([0.0, a, 0.0]);
        let q = quat_matrix([0.0, (a / 2.0).sin(), 0.0, (a / 2.0).cos()]);
        assert!(close(transform_point(&e, [1.0, 0.0, 0.0]), [0.0, 0.0, -1.0]));
        assert!(close(transform_point(&q, [1.0, 0.0, 0.0]), [0.0, 0.0, -1.0]));
        // A pitch of 90 degrees turns +Y into +Z.
        assert!(close(transform_point(&euler_matrix([a, 0.0, 0.0]), [0.0, 1.0, 0.0]), [0.0, 0.0, 1.0]));
        let m = model_matrix(&json!({"mesh": "cube", "pos": [1, 2, 3], "rot": a, "scale": 2})).unwrap();
        assert!(close(transform_point(&m, [1.0, 0.0, 0.0]), [1.0, 2.0, 1.0]));
        assert!(model_matrix(&json!({"mesh": "cube", "rot": [1, 2]})).is_err());
    }

    #[test]
    fn normal_matrix_handles_scale_and_mirror() {
        let m = compose([0.0; 3], &IDENTITY, [2.0, 1.0, -1.0]);
        let n = normal_matrix(&m);
        // A +X normal stays +X (direction only), a +Z normal flips with the mirror.
        assert!(n[0][0] > 0.0 && n[2][2] < 0.0);
    }

    #[test]
    fn builtins_face_outwards() {
        for name in BUILTIN {
            let m = builtin(name).unwrap();
            assert!(!m.indices.is_empty() && m.indices.len() % 3 == 0, "{name}");
            for t in m.indices.chunks(3) {
                let [a, b, c] = [0, 1, 2].map(|k| m.verts[t[k] as usize]);
                let face = cross(sub(b.pos, a.pos), sub(c.pos, a.pos));
                if dot(face, face) < 1e-10 {
                    continue; // sphere poles
                }
                assert!(dot(face, a.normal) > 0.0, "{name}: triangle {t:?} winds clockwise");
            }
            let (lo, hi) = m.bounds();
            assert!(close(lo, [-0.5, if name == "plane" { 0.0 } else { -0.5 }, -0.5]), "{name} {lo:?}");
            assert!(close(hi, [0.5, if name == "plane" { 0.0 } else { 0.5 }, 0.5]), "{name} {hi:?}");
        }
    }

    #[test]
    fn obj_texture_coordinates_run_down() {
        let obj = "v 0 0 0\nv 1 0 0\nv 1 1 0\nvt 0 0\nvt 1 0\nvt 1 0.25\nvn 0 0 1\nf 1/1/1 2/2/1 3/3/1\nf 1/1 2/2 3/3\n";
        let m = parse_obj(obj, "", &mut no_files).unwrap();
        assert_eq!(m.verts.len(), 6);
        assert_eq!(m.verts[2].uv, [1.0, 0.75]);
        assert_eq!(m.verts[0].uv, [0.0, 1.0]);
        // Without normals too.
        assert_eq!(m.verts[5].uv, [1.0, 0.75]);
        // A made mesh without uvs has 0 0.
        let v = crate::load::MeshVerts { name: "m".into(), positions: vec![0.0; 9], normals: vec![], uvs: vec![], colors: vec![], indices: vec![0, 1, 2] };
        assert_eq!(MeshData::from_verts(&v).verts[1].uv, [0.0, 0.0]);
    }

    #[test]
    fn obj_with_materials_and_flat_normals() {
        let obj = "mtllib m.mtl\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nvn 0 0 1\nusemtl red\nf 1//1 2//1 3//1\nf -4 -2 -1\n";
        let mut read = |f: &str| -> Result<Option<Vec<u8>>, String> {
            assert_eq!(f, "models/m.mtl");
            Ok(Some(b"newmtl red\nKd 1 0 0\nd 0.5\n".to_vec()))
        };
        let m = parse_obj(obj, "models/", &mut read).unwrap();
        assert_eq!(m.indices.len(), 6);
        assert_eq!(m.verts[0].color, [1.0, 0.0, 0.0, 0.5]);
        // The second face had no normals: it gets its face normal.
        assert!(close(m.verts[3].normal, [0.0, 0.0, 1.0]));
        // A quad is fanned into two triangles.
        let m = parse_obj("v 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\nf 1 2 3 4\n", "", &mut no_files).unwrap();
        assert_eq!(m.indices.len(), 6);
        assert!(parse_obj("f 1 2 3\n", "", &mut no_files).is_err());
        // A .mtl still loading means the mesh is too.
        let mut later = |_: &str| -> Result<Option<Vec<u8>>, String> { Ok(None) };
        assert_eq!(parse_obj("mtllib a.mtl\n", "", &mut later), Err(LoadError::Pending("a.mtl".into())));
    }

    /// A glTF triangle: positions as floats, u16 indices, in a data URI or a .glb.
    fn triangle_gltf() -> (Value, Vec<u8>) {
        let mut bin = Vec::new();
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            bin.extend(f.to_le_bytes());
        }
        for i in [0u16, 1, 2, 0] {
            bin.extend(i.to_le_bytes());
        }
        let json = json!({
            "asset": {"version": "2.0"},
            "scene": 0,
            "scenes": [{"nodes": [0]}],
            "nodes": [{"children": [1], "translation": [10, 0, 0]}, {"mesh": 0, "scale": [2, 2, 2]}],
            "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1, "material": 0}]}],
            "materials": [{"pbrMetallicRoughness": {"baseColorFactor": [0, 1, 0, 1]}}],
            "buffers": [{"byteLength": bin.len()}],
            "bufferViews": [{"buffer": 0, "byteLength": 36}, {"buffer": 0, "byteOffset": 36, "byteLength": 6}],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
                {"bufferView": 1, "componentType": 5123, "count": 3, "type": "SCALAR"}
            ]
        });
        (json, bin)
    }

    fn check_triangle(m: &MeshData) {
        assert_eq!(m.indices.len(), 3);
        assert!(close(m.verts[1].pos, [12.0, 0.0, 0.0]));
        assert!(close(m.verts[0].normal, [0.0, 0.0, 1.0]));
        assert_eq!(m.verts[0].color, [0.0, 1.0, 0.0, 1.0]);
    }

    #[test]
    fn gltf_embedded_external_and_glb() {
        let (mut json, bin) = triangle_gltf();
        // External .bin, relative to the .gltf.
        json["buffers"][0]["uri"] = json!("tri.bin");
        let bytes = serde_json::to_vec(&json).unwrap();
        let mut read = |f: &str| -> Result<Option<Vec<u8>>, String> {
            match f {
                "m/tri.gltf" => Ok(Some(bytes.clone())),
                "m/tri.bin" => Ok(Some(bin.clone())),
                _ => Err(format!("{f}: not found")),
            }
        };
        check_triangle(&load("m/tri.gltf", &mut read).unwrap());
        // Data URI.
        const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut enc = String::new();
        for c in bin.chunks(3) {
            let n = c.iter().enumerate().fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
            for k in 0..=c.len() {
                enc.push(B64[(n >> (18 - 6 * k) & 63) as usize] as char);
            }
            enc.push_str(&"=".repeat(3 - c.len()));
        }
        json["buffers"][0]["uri"] = json!(format!("data:application/octet-stream;base64,{enc}"));
        check_triangle(&parse_gltf(&serde_json::to_vec(&json).unwrap(), "", &mut no_files).unwrap());
        // Binary .glb.
        json["buffers"][0].as_object_mut().unwrap().remove("uri");
        let mut j = serde_json::to_vec(&json).unwrap();
        while j.len() % 4 != 0 {
            j.push(b' ');
        }
        let mut b = bin.clone();
        while b.len() % 4 != 0 {
            b.push(0);
        }
        let mut glb = b"glTF".to_vec();
        glb.extend(2u32.to_le_bytes());
        glb.extend(((12 + 8 + j.len() + 8 + b.len()) as u32).to_le_bytes());
        glb.extend((j.len() as u32).to_le_bytes());
        glb.extend(0x4E4F534Au32.to_le_bytes());
        glb.extend(&j);
        glb.extend((b.len() as u32).to_le_bytes());
        glb.extend(0x004E4942u32.to_le_bytes());
        glb.extend(&b);
        check_triangle(&parse_gltf(&glb, "", &mut no_files).unwrap());
        assert!(matches!(load("x.fbx", &mut |_: &str| Ok(Some(vec![]))), Err(LoadError::Bad(_))));
    }

    #[test]
    fn gltf_bad_accessors_are_errors_not_panics() {
        let (mut json, bin) = triangle_gltf();
        json["buffers"][0]["uri"] = json!("tri.bin");
        let mut read = |_: &str| -> Result<Option<Vec<u8>>, String> { Ok(Some(bin.clone())) };
        // NORMAL pointing at a SCALAR accessor: rows too narrow.
        json["meshes"][0]["primitives"][0]["attributes"]["NORMAL"] = json!(1);
        assert!(matches!(parse_gltf(&serde_json::to_vec(&json).unwrap(), "", &mut read), Err(LoadError::Bad(_))));
        // POSITION as SCALAR.
        json["meshes"][0]["primitives"][0]["attributes"] = json!({"POSITION": 1});
        assert!(matches!(parse_gltf(&serde_json::to_vec(&json).unwrap(), "", &mut read), Err(LoadError::Bad(_))));
    }

    /// A material's base colour texture comes along with the mesh: one
    /// image as it is, or several (or one beside untextured parts) in an
    /// atlas whose slots the uvs are moved into.
    #[test]
    fn gltf_base_colour_textures_come_along() {
        let (mut json, bin) = triangle_gltf();
        json["buffers"][0]["uri"] = json!("tri.bin");
        json["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"] = json!({"index": 0});
        json["textures"] = json!([{"source": 0}]);
        json["images"] = json!([{"uri": "skin%20a.png"}]);
        let mut read = |f: &str| -> Result<Option<Vec<u8>>, String> {
            match f {
                "tri.bin" => Ok(Some(bin.clone())),
                "skin a.png" => Ok(Some(b"PNG!".to_vec())),
                _ => Err(format!("{f}: not found")),
            }
        };
        let m = parse_gltf(&serde_json::to_vec(&json).unwrap(), "", &mut read).unwrap();
        assert_eq!(m.texture, Some(MeshImages { images: vec![b"PNG!".to_vec()], grid: 0, slot: 0 }));
        assert_eq!(m.verts[0].uv, [0.0, 0.0]);
        // A second, untextured part: the image and a white slot share a 2 x 2 atlas.
        let prim = json["meshes"][0]["primitives"][0].clone();
        json["meshes"][0]["primitives"] = json!([prim, {"attributes": {"POSITION": 0}, "indices": 1, "material": 1}]);
        json["materials"] = json!([json["materials"][0], {}]);
        let m = parse_gltf(&serde_json::to_vec(&json).unwrap(), "", &mut read).unwrap();
        let t = m.texture.as_ref().unwrap();
        assert_eq!((t.grid, t.slot, t.images.len()), (2, 1024, 1));
        let inset = 0.5 / 1024.0;
        assert_eq!(m.verts[0].uv, [inset / 2.0, inset / 2.0]);
        assert_eq!(m.verts[3].uv, [0.75, 0.25]);
        // An image in a buffer view (as a .glb holds it).
        json["images"] = json!([{"bufferView": 2, "mimeType": "image/png"}]);
        json["bufferViews"] = json!([json["bufferViews"][0], json["bufferViews"][1], {"buffer": 0, "byteOffset": 4, "byteLength": 4}]);
        let m = parse_gltf(&serde_json::to_vec(&json).unwrap(), "", &mut read).unwrap();
        assert_eq!(m.texture.unwrap().images, vec![bin[4..8].to_vec()]);
        // An image file still loading means the mesh is too.
        json["images"] = json!([{"uri": "late.png"}]);
        let mut later = |f: &str| -> Result<Option<Vec<u8>>, String> { Ok((f == "tri.bin").then(|| bin.clone())) };
        assert_eq!(parse_gltf(&serde_json::to_vec(&json).unwrap(), "", &mut later), Err(LoadError::Pending("late.png".into())));
    }

    /// The sun's shadow view holds what the camera sees up to `distance` (in its x, y
    /// and depth range), and moves in whole texels as the camera moves.
    #[test]
    fn sun_shadow_view_holds_the_view_and_snaps() {
        let cam = Camera { pos: [0.0, 5.0, 10.0], target: [0.0, 0.0, 0.0], ..Default::default() };
        let sh = Shadows { size: 1024, distance: 20.0, soft: 1.0 };
        let (m, texel, range) = sun_shadow_view(&cam, 16.0 / 9.0, normalize([-0.5, -1.0, -0.3]), &sh);
        assert!(texel > 0.0 && range > 0.0);
        for p in [[0.0, 0.0, 0.0], [3.0, 0.0, 2.0], [-4.0, 1.0, -3.0], [0.0, 4.9, 9.5]] {
            let q = transform_point(&m, p);
            assert!(q[0].abs() < 1.0 && q[1].abs() < 1.0 && q[2] > 0.0 && q[2] < 1.0, "{p:?} -> {q:?}");
        }
        // Something high above, toward the sun, still lands in the depth range.
        let q = transform_point(&m, [0.0, 15.0, 0.0]);
        assert!(q[2] > 0.0 && q[2] < 1.0, "a caster above: {q:?}");
        // Moving the camera a hair sideways moves the map by whole texels (or not at all).
        let moved = Camera { pos: [0.013, 5.0, 10.0], target: [0.013, 0.0, 0.0], ..cam.clone() };
        let (m2, texel2, _) = sun_shadow_view(&moved, 16.0 / 9.0, normalize([-0.5, -1.0, -0.3]), &sh);
        assert_eq!(texel, texel2);
        let shift = (transform_point(&m2, [0.0; 3])[0] - transform_point(&m, [0.0; 3])[0]) * sh.size as f32 / 2.0;
        assert!((shift - shift.round()).abs() < 1e-2, "moved {shift} texels");
    }
}
