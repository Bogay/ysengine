//! Animated glTF meshes: a file's node tree, skins and animation clips, and
//! the triangles they make at some time of one clip or a blend of several
//! (`Rig::pose`). Skinning runs on the CPU, so every renderer (desktop,
//! WebGPU, WebGL2) draws a posed mesh like any other mesh; crates/gay-render/src/gpu/ keeps
//! the posed meshes of a frame. Pure Rust, compiled into web/engine and the
//! other crates that include crates/gay-render/src/mesh.rs, as its child module.
//!
//! What is read: node translation/rotation/scale (or matrix) as the rest
//! pose, `skins` (joints and inverse bind matrices) with JOINTS_0 and
//! WEIGHTS_0, and `animations` channels on translation, rotation and scale
//! with STEP, LINEAR or CUBICSPLINE samplers. A mesh on a node without a
//! skin follows its node. Morph targets (POSITION and NORMAL offsets) are
//! mixed by the mesh's (or node's) default weights, the clips' `weights`
//! channels, and weights a draw names by target name (`extras.targetNames`),
//! before skinning. A channel on a node given by `matrix` is ignored.

use super::{cross, mul, normal_matrix, normalize, nums, quat_matrix, sub, transform_point, Gltf, Mat4, MeshData, Vertex3, IDENTITY};
use serde_json::Value;

/// Most nodes, joints per skin and keys per channel a rig may have, so a
/// hostile file can't make posing slow.
const MAX_NODES: usize = 4096;
const MAX_KEYS: usize = 1 << 20;

/// A node's local transform as translation, rotation [x y z w], scale.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Trs {
    t: [f32; 3],
    r: [f32; 4],
    s: [f32; 3],
}

impl Trs {
    fn matrix(&self) -> Mat4 {
        super::compose(self.t, &quat_matrix(self.r), self.s)
    }
}

#[derive(Clone, Copy, Debug)]
enum Rest {
    /// Given by `matrix`: not animated.
    Matrix(Mat4),
    Trs(Trs),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Path {
    Translation,
    Rotation,
    Scale,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Interp {
    Step,
    Linear,
    Cubic,
}

#[derive(Debug)]
struct Channel {
    node: usize,
    path: Path,
    interp: Interp,
    times: Vec<f32>,
    /// `width` numbers per key (3 for translation and scale, 4 for
    /// rotation), or 3 x `width` (in-tangent, value, out-tangent) for
    /// CUBICSPLINE.
    values: Vec<f32>,
}

impl Channel {
    fn width(&self) -> usize {
        if self.path == Path::Rotation { 4 } else { 3 }
    }

    /// Key `k`'s value (the middle one of a cubic key).
    fn value(&self, k: usize) -> [f32; 4] {
        let w = self.width();
        let at = if self.interp == Interp::Cubic { (3 * k + 1) * w } else { k * w };
        let mut out = [0.0; 4];
        out[..w].copy_from_slice(&self.values[at..at + w]);
        out
    }

    /// The value at time `t`; before the first key the first value, after
    /// the last the last.
    fn sample(&self, t: f32) -> [f32; 4] {
        let n = self.times.len();
        if n == 1 || t <= self.times[0] {
            return self.value(0);
        }
        if t >= self.times[n - 1] {
            return self.value(n - 1);
        }
        let k = self.times.partition_point(|&x| x <= t) - 1;
        let (t0, t1) = (self.times[k], self.times[k + 1]);
        let dt = t1 - t0;
        let u = if dt > 0.0 { (t - t0) / dt } else { 0.0 };
        let w = self.width();
        let rot = self.path == Path::Rotation;
        match self.interp {
            Interp::Step => self.value(k),
            Interp::Linear if rot => slerp(self.value(k), self.value(k + 1), u),
            Interp::Linear => {
                let (a, b) = (self.value(k), self.value(k + 1));
                [0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * u)
            }
            Interp::Cubic => {
                let v = |key: usize, part: usize, i: usize| self.values[(3 * key + part) * w + i];
                let (u2, u3) = (u * u, u * u * u);
                let mut out = [0.0; 4];
                for (i, o) in out.iter_mut().enumerate().take(w) {
                    *o = (2.0 * u3 - 3.0 * u2 + 1.0) * v(k, 1, i)
                        + (u3 - 2.0 * u2 + u) * dt * v(k, 2, i)
                        + (-2.0 * u3 + 3.0 * u2) * v(k + 1, 1, i)
                        + (u3 - u2) * dt * v(k + 1, 0, i);
                }
                if rot { quat_normalize(out) } else { out }
            }
        }
    }
}

fn quat_normalize(q: [f32; 4]) -> [f32; 4] {
    let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if l > 0.0 { q.map(|x| x / l) } else { [0.0, 0.0, 0.0, 1.0] }
}

/// Spherical interpolation between unit quaternions, the short way round.
fn slerp(a: [f32; 4], b: [f32; 4], u: f32) -> [f32; 4] {
    let mut d = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    let b = if d < 0.0 {
        d = -d;
        b.map(|x| -x)
    } else {
        b
    };
    if d > 0.9995 {
        return quat_normalize([0, 1, 2, 3].map(|i| a[i] + (b[i] - a[i]) * u));
    }
    let th = d.min(1.0).acos();
    let s = th.sin();
    let (ka, kb) = (((1.0 - u) * th).sin() / s, (u * th).sin() / s);
    [0, 1, 2, 3].map(|i| a[i] * ka + b[i] * kb)
}

/// An animation of the file: its name (`anim-<index>` when it has none)
/// and length in seconds (its last key).
#[derive(Debug)]
pub struct Clip {
    pub name: String,
    pub duration: f32,
    channels: Vec<Channel>,
    weights: Vec<WeightChannel>,
}

/// A `weights` channel: a morph target weight per target of the node's
/// mesh, per key (three per key, in-tangent, value, out-tangent, for
/// CUBICSPLINE).
#[derive(Debug)]
struct WeightChannel {
    node: usize,
    interp: Interp,
    times: Vec<f32>,
    width: usize,
    values: Vec<f32>,
}

impl WeightChannel {
    /// The weights at time `t`, held at the first and last keys.
    fn sample(&self, t: f32) -> Vec<f32> {
        let w = self.width;
        let cubic = self.interp == Interp::Cubic;
        let value = |k: usize| {
            let at = if cubic { (3 * k + 1) * w } else { k * w };
            self.values[at..at + w].to_vec()
        };
        let n = self.times.len();
        if n == 1 || t <= self.times[0] {
            return value(0);
        }
        if t >= self.times[n - 1] {
            return value(n - 1);
        }
        let k = self.times.partition_point(|&x| x <= t) - 1;
        let (t0, t1) = (self.times[k], self.times[k + 1]);
        let dt = t1 - t0;
        let u = if dt > 0.0 { (t - t0) / dt } else { 0.0 };
        match self.interp {
            Interp::Step => value(k),
            Interp::Linear => value(k).iter().zip(value(k + 1)).map(|(a, b)| a + (b - a) * u).collect(),
            Interp::Cubic => {
                let v = |key: usize, part: usize, i: usize| self.values[(3 * key + part) * w + i];
                let (u2, u3) = (u * u, u * u * u);
                (0..w)
                    .map(|i| {
                        (2.0 * u3 - 3.0 * u2 + 1.0) * v(k, 1, i) + (u3 - 2.0 * u2 + u) * dt * v(k, 2, i) + (-2.0 * u3 + 3.0 * u2) * v(k + 1, 1, i) + (u3 - u2) * dt * v(k + 1, 0, i)
                    })
                    .collect()
            }
        }
    }
}

/// The morph targets of one mesh on one node: their names, default
/// weights, and offsets for the rig's vertices `verts` (per vertex, one
/// offset per target).
#[derive(Debug)]
struct Morph {
    node: usize,
    names: Vec<String>,
    defaults: Vec<f32>,
    verts: Vec<u32>,
    pos: Vec<[f32; 3]>,
    normal: Option<Vec<[f32; 3]>>,
}

/// How a vertex moves: with a node, or with up to four joints of a skin.
#[derive(Clone, Copy, Debug)]
enum Bind {
    Node(u32),
    Skin { skin: u32, joints: [u32; 4], weights: [f32; 4] },
}

#[derive(Debug)]
struct Skin {
    joints: Vec<usize>,
    inverse_bind: Vec<Mat4>,
}

/// One clip of a pose: which (`Rig::clip`), when in it (seconds, already
/// wrapped or clamped by the caller) and how much of the pose it gives
/// (weights are shared out over their sum).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layer {
    pub clip: usize,
    pub time: f32,
    pub weight: f32,
}

/// A node's transform set from code, over what the clips give
/// (`mesh` `pose`): `rot`, `pos` and `scale` replace the node's own
/// rotation, translation and scale, and `turn` then turns it in its own
/// frame (after `rot`), so a head turns on top of the walk clip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NodePose {
    pub node: usize,
    pub rot: Option<Mat4>,
    pub turn: Option<Mat4>,
    pub pos: Option<[f32; 3]>,
    pub scale: Option<[f32; 3]>,
}

impl NodePose {
    /// `local` (a node's matrix from its parent) with this pose on it.
    fn apply(&self, local: &Mat4) -> Mat4 {
        let col = |c: usize| [local[c * 4], local[c * 4 + 1], local[c * 4 + 2]];
        let len = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let scale = [len(col(0)), len(col(1)), len(col(2))];
        let mut rot = IDENTITY;
        for (c, &l) in scale.iter().enumerate() {
            for r in 0..3 {
                rot[c * 4 + r] = if l > 1e-12 { local[c * 4 + r] / l } else if c == r { 1.0 } else { 0.0 };
            }
        }
        let rot = self.rot.unwrap_or(rot);
        let rot = self.turn.map_or(rot, |t| mul(&rot, &t));
        super::compose(self.pos.unwrap_or([local[12], local[13], local[14]]), &rot, self.scale.unwrap_or(scale))
    }
}

/// `m`'s rotation: its 3x3 part with each axis made unit length, no
/// translation.
fn rot_of(m: &Mat4) -> Mat4 {
    let mut r = IDENTITY;
    for c in 0..3 {
        let len = (m[c * 4] * m[c * 4] + m[c * 4 + 1] * m[c * 4 + 1] + m[c * 4 + 2] * m[c * 4 + 2]).sqrt();
        for k in 0..3 {
            r[c * 4 + k] = if len > 1e-12 { m[c * 4 + k] / len } else if c == k { 1.0 } else { 0.0 };
        }
    }
    r
}

/// The inverse of rotation `r` (its transpose).
fn rot_inv(r: &Mat4) -> Mat4 {
    let mut t = IDENTITY;
    for c in 0..3 {
        for k in 0..3 {
            t[c * 4 + k] = r[k * 4 + c];
        }
    }
    t
}

/// `v` taken through the inverse of `m`'s 3x3 part (a direction or offset
/// in `m`'s parent space into `m`'s own); `v` unchanged if `m` is singular.
fn undo_linear(m: &Mat4, v: [f32; 3]) -> [f32; 3] {
    let a = |r: usize, c: usize| m[c * 4 + r];
    let det = a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0)) + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
    if det.abs() < 1e-12 {
        return v;
    }
    let inv = [
        [a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1), a(0, 2) * a(2, 1) - a(0, 1) * a(2, 2), a(0, 1) * a(1, 2) - a(0, 2) * a(1, 1)],
        [a(1, 2) * a(2, 0) - a(1, 0) * a(2, 2), a(0, 0) * a(2, 2) - a(0, 2) * a(2, 0), a(0, 2) * a(1, 0) - a(0, 0) * a(1, 2)],
        [a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0), a(0, 1) * a(2, 0) - a(0, 0) * a(2, 1), a(0, 0) * a(1, 1) - a(0, 1) * a(1, 0)],
    ];
    [0, 1, 2].map(|r| (inv[r][0] * v[0] + inv[r][1] * v[1] + inv[r][2] * v[2]) / det)
}

/// How a rig plays another file's clips (`mesh` `retarget`): which of the
/// source's nodes moves which of the destination's, the source's pose
/// that matches the destination's rest pose, and a turn about y from the
/// source's facing to the destination's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Retarget {
    /// (source node, destination node).
    pub bones: Vec<(usize, usize)>,
    /// The source pose that matches the destination's rest pose (its rest
    /// pose when empty), such as a T-pose clip.
    pub rest: Vec<Layer>,
    /// Radians about y from the source's world to the destination's: π
    /// when one faces +z and the other -z (VRM 0.x characters).
    pub turn: f32,
}

/// The nodes of `dst` set (`NodePose`s, by `dst`'s indices) so that they
/// move as `src`'s nodes do at the blend of `layers`, as `how` maps them.
/// Each mapped node turns from its rest as its source turns from the
/// source's rest (`how.rest`), the turn taken through world space so the
/// two rigs' bones may point their own ways; a mapped node with no mapped
/// node above it (the hips) also moves as its source moves, scaled by
/// their rest heights. Both rigs should stand in the same pose at rest
/// (a T-pose, say), or `how.rest` should name the source pose that does.
pub fn retarget(src: &Rig, layers: &[Layer], dst: &Rig, how: &Retarget) -> Vec<NodePose> {
    let (s_rest_l, s_anim_l) = (src.locals(&how.rest), src.locals(layers));
    let (s_rest_g, s_anim_g) = (src.globals(&how.rest, &[]), src.globals(layers, &[]));
    let (d_rest_l, d_rest_g) = (dst.locals(&[]), dst.globals(&[], &[]));
    let turn = super::euler_matrix([0.0, how.turn, 0.0]);
    let parent_rot = |g: &[Mat4], parents: &[Option<usize>], n: usize| parents[n].map_or(IDENTITY, |p| rot_of(&g[p]));
    let mapped = |n: usize| how.bones.iter().any(|b| b.0 == n);
    let is_root = |mut n: usize| {
        while let Some(p) = src.parents[n] {
            if mapped(p) {
                return false;
            }
            n = p;
        }
        true
    };
    let pos = |m: &Mat4| [m[12], m[13], m[14]];
    how.bones
        .iter()
        .filter(|&&(s, d)| s < src.parents.len() && d < dst.parents.len())
        .map(|&(s, d)| {
            // The source's turn from rest, in world space (its parent at rest).
            let sp = parent_rot(&s_rest_g, &src.parents, s);
            let dw = mul(&sp, &mul(&rot_of(&s_anim_l[s]), &mul(&rot_inv(&rot_of(&s_rest_l[s])), &rot_inv(&sp))));
            let dw = mul(&turn, &mul(&dw, &rot_inv(&turn)));
            let dp = parent_rot(&d_rest_g, &dst.parents, d);
            let rot = mul(&rot_inv(&dp), &mul(&dw, &mul(&dp, &rot_of(&d_rest_l[d]))));
            let mut out = NodePose { node: d, rot: Some(rot), turn: None, pos: None, scale: None };
            if is_root(s) {
                let (sh, dh) = (pos(&s_rest_g[s])[1], pos(&d_rest_g[d])[1]);
                let k = if sh.abs() > 1e-6 && dh.abs() > 1e-6 { dh / sh } else { 1.0 };
                let moved = [0, 1, 2].map(|i| (pos(&s_anim_g[s])[i] - pos(&s_rest_g[s])[i]) * k);
                let moved = super::transform_point(&turn, moved);
                let local = match dst.parents[d] {
                    Some(p) => undo_linear(&d_rest_g[p], moved),
                    None => moved,
                };
                let at = pos(&d_rest_l[d]);
                out.pos = Some([at[0] + local[0], at[1] + local[1], at[2] + local[2]]);
            }
            out
        })
        .collect()
}

/// The parts of a glTF file that move its triangles.
#[derive(Debug)]
pub struct Rig {
    /// Each node's name (`node-<index>` when it has none).
    pub names: Vec<String>,
    parents: Vec<Option<usize>>,
    rest: Vec<Rest>,
    /// Every node once, each after its parent.
    order: Vec<usize>,
    skins: Vec<Skin>,
    pub clips: Vec<Clip>,
    morphs: Vec<Morph>,
    /// Vertices in their mesh's own space, each with its `binds` entry.
    verts: Vec<Vertex3>,
    binds: Vec<Bind>,
    indices: Vec<u32>,
    /// `indices` by material, as `MeshData::parts`.
    parts: Vec<crate::mesh::MeshPart>,
    /// `welds`, once asked for.
    welds: std::sync::OnceLock<Vec<Vec<u32>>>,
}

impl Rig {
    /// The vertices that stand at one position in every pose, by position
    /// (those alone left out): they share a position at rest and move alike,
    /// with the same nodes, weights and morph offsets. Worked out once, so a
    /// pose's outline normals (`gpu_verts_welded`) needn't look for them.
    pub fn welds(&self) -> &[Vec<u32>] {
        use crate::mesh::smooth::position_key;
        self.welds.get_or_init(|| {
            // The offsets of each vertex that move it: a part without
            // targets still meets one whose targets leave their seam alone.
            let mut morphed: Vec<Vec<(usize, usize, [u32; 3])>> = vec![Vec::new(); self.verts.len()];
            for (k, m) in self.morphs.iter().enumerate() {
                let nt = m.names.len();
                for (i, &v) in m.verts.iter().enumerate() {
                    let ds = m.pos[i * nt..(i + 1) * nt].iter().map(|&d| position_key(d)).enumerate();
                    morphed[v as usize].extend(ds.filter(|(_, d)| *d != [0; 3]).map(|(t, d)| (k, t, d)));
                }
            }
            // Each skin's joints by what they do (the node and its inverse
            // bind), as an exporter may give the parts of one body a skin each.
            let mut known = std::collections::HashMap::new();
            let mut id = |j: usize, ib: &Mat4| {
                let next = known.len() as u32;
                *known.entry((j, ib.map(f32::to_bits))).or_insert(next)
            };
            let joints: Vec<Vec<u32>> = self.skins.iter().map(|s| s.joints.iter().zip(&s.inverse_bind).map(|(&j, ib)| id(j, ib)).collect()).collect();
            let mut at: std::collections::HashMap<_, Vec<u32>> = std::collections::HashMap::new();
            for (i, ((v, b), m)) in self.verts.iter().zip(&self.binds).zip(&morphed).enumerate() {
                // The node, or the joints that pull it and how much.
                let bind = match *b {
                    Bind::Node(n) => (Some(n), [None; 4]),
                    Bind::Skin { skin, joints: js, weights } => (None, [0, 1, 2, 3].map(|k| (weights[k] != 0.0).then(|| (joints[skin as usize][js[k] as usize], weights[k].to_bits())))),
                };
                at.entry((position_key(v.pos), bind, m)).or_default().push(i as u32);
            }
            at.into_values().filter(|g| g.len() > 1).collect()
        })
    }

    /// The index of the clip named `name`.
    pub fn clip(&self, name: &str) -> Option<usize> {
        self.clips.iter().position(|c| c.name == name)
    }

    /// The names of the morph targets, each once, in file order.
    pub fn morph_names(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for n in self.morphs.iter().flat_map(|m| &m.names) {
            if !out.contains(&n.as_str()) {
                out.push(n);
            }
        }
        out
    }

    /// Each morph's target weights at the blend of `layers` (a layer
    /// without a channel for the morph's node gives its defaults), then
    /// set by name from `set` (every target of that name). An unknown name
    /// is an error that lists the names.
    pub fn morph_weights(&self, layers: &[Layer], set: &[(&str, f32)]) -> Result<Vec<Vec<f32>>, String> {
        for (name, _) in set {
            if !self.morphs.iter().any(|m| m.names.iter().any(|n| n == name)) {
                let names = self.morph_names();
                return Err(format!("morph: no target {name:?} (the mesh has {})", if names.is_empty() { "none".into() } else { names.join(", ") }));
            }
        }
        let layers: Vec<&Layer> = layers.iter().filter(|l| l.weight > 0.0 && l.clip < self.clips.len()).collect();
        let total: f32 = layers.iter().map(|l| l.weight).sum();
        Ok(self
            .morphs
            .iter()
            .map(|m| {
                let mut w = if layers.iter().any(|l| self.clips[l.clip].weights.iter().any(|c| c.node == m.node)) {
                    let mut acc = vec![0.0; m.names.len()];
                    for l in &layers {
                        let share = l.weight / total;
                        let one = self.clips[l.clip].weights.iter().find(|c| c.node == m.node).map_or_else(|| m.defaults.clone(), |c| c.sample(l.time));
                        for (a, v) in acc.iter_mut().zip(one) {
                            *a += share * v;
                        }
                    }
                    acc
                } else {
                    m.defaults.clone()
                };
                for (name, v) in set {
                    for (k, n) in m.names.iter().enumerate() {
                        if n == name {
                            w[k] = *v;
                        }
                    }
                }
                w
            })
            .collect())
    }

    /// The index of the node named `name` (the first, if several share it).
    pub fn node(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|n| n == name)
    }

    /// Every node's matrix in the file's space (where `pose` puts the
    /// triangles) at the blend of `layers`, or at rest without any: what a
    /// thing held in a hand (`attach`) or a hitbox on a bone follows.
    pub fn globals(&self, layers: &[Layer], nodes: &[NodePose]) -> Vec<Mat4> {
        let mut locals = self.locals(layers);
        for p in nodes {
            if let Some(l) = locals.get_mut(p.node) {
                *l = p.apply(l);
            }
        }
        let mut global = vec![IDENTITY; self.parents.len()];
        for &n in &self.order {
            global[n] = match self.parents[n] {
                Some(p) => mul(&global[p], &locals[n]),
                None => locals[n],
            };
        }
        global
    }

    /// The triangles at the blend of `layers`, or at rest (each node's own
    /// transform) without any. A layer's channels set the nodes they name;
    /// the rest keep their rest transform. Layers mix by weight: positions
    /// and scales as a weighted mean, rotations as a normalized weighted sum.
    pub fn pose(&self, layers: &[Layer]) -> MeshData {
        let weights = self.morph_weights(layers, &[]).unwrap_or_default();
        self.pose_morphed(layers, &weights, &[])
    }

    /// `pose`, with the morph targets mixed by `weights` (from
    /// `morph_weights`) before skinning, and the nodes set from code
    /// (`nodes`) after the clips.
    pub fn pose_morphed(&self, layers: &[Layer], weights: &[Vec<f32>], nodes: &[NodePose]) -> MeshData {
        let mut base = std::borrow::Cow::Borrowed(&self.verts);
        for (m, w) in self.morphs.iter().zip(weights) {
            let nt = m.names.len();
            if w.iter().all(|&x| x == 0.0) || nt == 0 {
                continue;
            }
            let verts = base.to_mut();
            for (i, &v) in m.verts.iter().enumerate() {
                let vx = &mut verts[v as usize];
                for (k, &wk) in w.iter().enumerate().take(nt) {
                    if wk == 0.0 {
                        continue;
                    }
                    for (p, d) in vx.pos.iter_mut().zip(m.pos[i * nt + k]) {
                        *p += wk * d;
                    }
                    if let Some(ns) = &m.normal {
                        for (n, d) in vx.normal.iter_mut().zip(ns[i * nt + k]) {
                            *n += wk * d;
                        }
                    }
                }
            }
        }
        let global = self.globals(layers, nodes);
        let normals: Vec<_> = global.iter().map(normal_matrix).collect();
        let joints: Vec<Vec<(Mat4, [[f32; 3]; 3])>> = self
            .skins
            .iter()
            .map(|s| {
                s.joints
                    .iter()
                    .zip(&s.inverse_bind)
                    .map(|(&j, ib)| {
                        let m = mul(&global[j], ib);
                        (m, normal_matrix(&m))
                    })
                    .collect()
            })
            .collect();
        let apply = |nm: &[[f32; 3]; 3], n: [f32; 3]| [0, 1, 2].map(|k| nm[0][k] * n[0] + nm[1][k] * n[1] + nm[2][k] * n[2]);
        let verts = base
            .iter()
            .zip(&self.binds)
            .map(|(v, b)| {
                let (pos, normal) = match *b {
                    Bind::Node(n) => (transform_point(&global[n as usize], v.pos), apply(&normals[n as usize], v.normal)),
                    Bind::Skin { skin, joints: js, weights } => {
                        let (mut m, mut nm) = ([0.0; 16], [[0.0; 3]; 3]);
                        for (j, w) in js.iter().zip(weights) {
                            if w == 0.0 {
                                continue;
                            }
                            let (jm, jn) = &joints[skin as usize][*j as usize];
                            for k in 0..16 {
                                m[k] += w * jm[k];
                            }
                            for (c, col) in nm.iter_mut().enumerate() {
                                for r in 0..3 {
                                    col[r] += w * jn[c][r];
                                }
                            }
                        }
                        (transform_point(&m, v.pos), apply(&nm, v.normal))
                    }
                };
                Vertex3 { pos, normal: normalize(normal), ..*v }
            })
            .collect();
        MeshData { verts, indices: self.indices.clone(), texture: None, parts: self.parts.clone() }
    }

    /// Each node's local matrix for `layers`.
    fn locals(&self, layers: &[Layer]) -> Vec<Mat4> {
        let layers: Vec<&Layer> = layers.iter().filter(|l| l.weight > 0.0 && l.clip < self.clips.len()).collect();
        let total: f32 = layers.iter().map(|l| l.weight).sum();
        let rest_trs = |n: usize| match self.rest[n] {
            Rest::Trs(t) => Some(t),
            Rest::Matrix(_) => None,
        };
        let mut posed: Vec<Option<Trs>> = (0..self.rest.len()).map(rest_trs).collect();
        if !layers.is_empty() {
            let mut sum: Vec<Option<Trs>> = vec![None; self.rest.len()];
            for l in &layers {
                let w = l.weight / total;
                let mut one: Vec<Option<Trs>> = (0..self.rest.len()).map(rest_trs).collect();
                for ch in &self.clips[l.clip].channels {
                    let Some(t) = &mut one[ch.node] else { continue };
                    let v = ch.sample(l.time);
                    match ch.path {
                        Path::Translation => t.t = [v[0], v[1], v[2]],
                        Path::Scale => t.s = [v[0], v[1], v[2]],
                        Path::Rotation => t.r = quat_normalize(v),
                    }
                }
                for (acc, t) in sum.iter_mut().zip(one) {
                    let Some(t) = t else { continue };
                    let acc = acc.get_or_insert(Trs { t: [0.0; 3], r: [0.0; 4], s: [0.0; 3] });
                    // Rotations on the same side as the first layer's, so they add up.
                    let d: f32 = (0..4).map(|i| acc.r[i] * t.r[i]).sum();
                    let k = if d < 0.0 { -w } else { w };
                    for i in 0..3 {
                        acc.t[i] += w * t.t[i];
                        acc.s[i] += w * t.s[i];
                    }
                    for i in 0..4 {
                        acc.r[i] += k * t.r[i];
                    }
                }
            }
            posed = sum.into_iter().map(|t| t.map(|t| Trs { r: quat_normalize(t.r), ..t })).collect();
        }
        posed
            .iter()
            .zip(&self.rest)
            .map(|(p, r)| match (p, r) {
                (Some(t), _) => t.matrix(),
                (None, Rest::Matrix(m)) => *m,
                (None, Rest::Trs(t)) => t.matrix(),
            })
            .collect()
    }
}

/// The rig of a glTF file when it has skins or animations, with the
/// triangles of the scene's nodes (as `Gltf::add_node` finds them).
pub(super) fn build(g: &Gltf, roots: &[usize]) -> Result<Option<Rig>, String> {
    let morphs = g.arr("meshes").iter().any(|m| m.get("primitives").and_then(Value::as_array).is_some_and(|ps| ps.iter().any(|p| p.get("targets").is_some())));
    if g.arr("skins").is_empty() && g.arr("animations").is_empty() && !morphs {
        return Ok(None);
    }
    let nodes = g.arr("nodes");
    if nodes.len() > MAX_NODES {
        return Err(format!("{} nodes; an animated file may have at most {MAX_NODES}", nodes.len()));
    }
    let mut parents = vec![None; nodes.len()];
    for (i, n) in nodes.iter().enumerate() {
        for c in n.get("children").and_then(Value::as_array).map_or(&[][..], |a| a) {
            let c = c.as_u64().map(|c| c as usize).filter(|&c| c < nodes.len() && c != i).ok_or("bad node child")?;
            if parents[c].replace(i).is_some() {
                return Err(format!("node {c} has two parents"));
            }
        }
    }
    // Parents before children; nodes in a cycle are left out (and stay at rest).
    let mut order = Vec::with_capacity(nodes.len());
    let mut stack: Vec<usize> = (0..nodes.len()).filter(|&n| parents[n].is_none()).rev().collect();
    while let Some(n) = stack.pop() {
        order.push(n);
        for c in nodes[n].get("children").and_then(Value::as_array).map_or(&[][..], |a| a).iter().rev() {
            stack.push(c.as_u64().unwrap_or(0) as usize);
        }
    }
    let rest = nodes
        .iter()
        .map(|n| {
            if n.get("matrix").is_some() {
                return Rest::Matrix(Gltf::node_matrix(n));
            }
            let three = |k: &str, d: [f32; 3]| <[f32; 3]>::try_from(nums(n.get(k))).unwrap_or(d);
            let r = <[f32; 4]>::try_from(nums(n.get("rotation"))).map(quat_normalize).unwrap_or([0.0, 0.0, 0.0, 1.0]);
            Rest::Trs(Trs { t: three("translation", [0.0; 3]), r, s: three("scale", [1.0; 3]) })
        })
        .collect();
    let mut skins = Vec::new();
    for s in g.arr("skins") {
        let joints: Vec<usize> = s
            .get("joints")
            .and_then(Value::as_array)
            .map_or(&[][..], |a| a)
            .iter()
            .map(|j| j.as_u64().map(|j| j as usize).filter(|&j| j < nodes.len()).ok_or("bad skin joint"))
            .collect::<Result<_, _>>()?;
        let inverse_bind = match s.get("inverseBindMatrices").and_then(Value::as_u64) {
            Some(a) => {
                let rows = g.floats(a as usize)?;
                if rows.len() < joints.len() || rows.iter().any(|r| r.len() != 16) {
                    return Err("inverseBindMatrices has the wrong type or count".into());
                }
                rows.iter().take(joints.len()).map(|r| <[f32; 16]>::try_from(&r[..]).unwrap()).collect()
            }
            None => vec![IDENTITY; joints.len()],
        };
        skins.push(Skin { joints, inverse_bind });
    }
    let mut clips = Vec::new();
    for (ai, a) in g.arr("animations").iter().enumerate() {
        let samplers = a.get("samplers").and_then(Value::as_array).map_or(&[][..], |a| a);
        let mut channels = Vec::new();
        let mut weights = Vec::new();
        let mut duration: f32 = 0.0;
        for c in a.get("channels").and_then(Value::as_array).map_or(&[][..], |a| a) {
            let target = c.get("target");
            let path = match target.and_then(|t| t.get("path")).and_then(Value::as_str) {
                Some("translation") => Some(Path::Translation),
                Some("rotation") => Some(Path::Rotation),
                Some("scale") => Some(Path::Scale),
                _ => None, // weights (below), extensions
            };
            let is_weights = target.and_then(|t| t.get("path")).and_then(Value::as_str) == Some("weights");
            let Some(node) = target.and_then(|t| t.get("node")).and_then(Value::as_u64).map(|n| n as usize) else { continue };
            let s = c.get("sampler").and_then(Value::as_u64).and_then(|s| samplers.get(s as usize)).ok_or("animation channel without a sampler")?;
            let input = s.get("input").and_then(Value::as_u64).ok_or("animation sampler without input")?;
            let times: Vec<f32> = g.floats(input as usize)?.into_iter().map(|r| r[0]).collect();
            if times.len() > MAX_KEYS || times.iter().any(|t| !t.is_finite()) || times.windows(2).any(|w| w[1] < w[0]) {
                return Err(format!("animation {ai}: key times must be finite and rising"));
            }
            duration = duration.max(times.last().copied().unwrap_or(0.0));
            if is_weights {
                if node >= nodes.len() {
                    return Err(format!("animation {ai}: no node {node}"));
                }
                let interp = match s.get("interpolation").and_then(Value::as_str) {
                    None | Some("LINEAR") => Interp::Linear,
                    Some("STEP") => Interp::Step,
                    Some("CUBICSPLINE") => Interp::Cubic,
                    Some(i) => return Err(format!("animation {ai}: interpolation {i} not supported")),
                };
                let output = s.get("output").and_then(Value::as_u64).ok_or("animation sampler without output")?;
                let values: Vec<f32> = g.floats(output as usize)?.into_iter().flatten().collect();
                let per = if interp == Interp::Cubic { 3 } else { 1 };
                let keys = times.len() * per;
                if times.is_empty() || values.is_empty() || !values.len().is_multiple_of(keys) || values.len() / keys > 64 {
                    return Err(format!("animation {ai}: weights output has the wrong count"));
                }
                weights.push(WeightChannel { node, interp, width: values.len() / keys, times, values });
                continue;
            }
            let Some(path) = path else { continue };
            if node >= nodes.len() {
                return Err(format!("animation {ai}: no node {node}"));
            }
            let interp = match s.get("interpolation").and_then(Value::as_str) {
                None | Some("LINEAR") => Interp::Linear,
                Some("STEP") => Interp::Step,
                Some("CUBICSPLINE") => Interp::Cubic,
                Some(i) => return Err(format!("animation {ai}: interpolation {i} not supported")),
            };
            let output = s.get("output").and_then(Value::as_u64).ok_or("animation sampler without output")?;
            let rows = g.floats(output as usize)?;
            let width = if path == Path::Rotation { 4 } else { 3 };
            let per = if interp == Interp::Cubic { 3 } else { 1 };
            if times.is_empty() || rows.len() < times.len() * per || rows.iter().any(|r| r.len() != width) {
                return Err(format!("animation {ai}: output accessor has the wrong type or count"));
            }
            let values = rows.iter().take(times.len() * per).flatten().copied().collect();
            channels.push(Channel { node, path, interp, times, values });
        }
        let name = a.get("name").and_then(Value::as_str).map_or_else(|| format!("anim-{ai}"), str::to_string);
        clips.push(Clip { name, duration, channels, weights });
    }
    let names = nodes.iter().enumerate().map(|(i, n)| n.get("name").and_then(Value::as_str).map_or_else(|| format!("node-{i}"), str::to_string)).collect();
    let mut rig = Rig { names, parents, rest, order, skins, clips, morphs: Vec::new(), verts: Vec::new(), binds: Vec::new(), indices: Vec::new(), parts: Vec::new(), welds: Default::default() };
    let mut seen = vec![false; nodes.len()];
    let mut stack: Vec<usize> = roots.iter().rev().copied().collect();
    while let Some(n) = stack.pop() {
        let node = nodes.get(n).ok_or(format!("no node {n}"))?;
        if std::mem::replace(&mut seen[n], true) {
            continue;
        }
        if let Some(mi) = node.get("mesh").and_then(Value::as_u64) {
            let skin = node.get("skin").and_then(Value::as_u64).map(|s| s as usize);
            if skin.is_some_and(|s| s >= rig.skins.len()) {
                return Err(format!("node {n}: no skin {}", skin.unwrap()));
            }
            add_mesh(g, &mut rig, mi as usize, n, skin)?;
        }
        for c in node.get("children").and_then(Value::as_array).map_or(&[][..], |a| a).iter().rev() {
            stack.push(c.as_u64().unwrap_or(0) as usize);
        }
    }
    // A weights channel must give one weight per target of its node's mesh.
    for c in rig.clips.iter_mut() {
        c.weights.retain(|w| rig.morphs.iter().any(|m| m.node == w.node && m.names.len() == w.width));
    }
    Ok(Some(rig))
}

/// Mesh `mi` on node `node`, skinned by `skin` when given (then the node's
/// own transform is not used, as glTF says).
fn add_mesh(g: &Gltf, rig: &mut Rig, mi: usize, node: usize, skin: Option<usize>) -> Result<(), String> {
    let mesh = g.arr("meshes").get(mi).ok_or(format!("no mesh {mi}"))?;
    let mut morph: Option<Morph> = None;
    for json in mesh.get("primitives").and_then(Value::as_array).map_or(&[][..], |a| a) {
        let Some(p) = g.prim(json)? else { continue };
        let first = rig.verts.len();
        let first_index = rig.indices.len();
        let bind = |i: usize| -> Result<Bind, String> {
            match (skin, &p.skin) {
                (Some(s), Some(js)) => {
                    let (joints, w) = js[i];
                    if joints.iter().any(|&j| j as usize >= rig.skins[s].joints.len()) {
                        return Err(format!("mesh {mi}: joint index past its skin's joints"));
                    }
                    let sum: f32 = w.iter().sum();
                    let weights = if sum > 0.0 { w.map(|x| x / sum) } else { [1.0, 0.0, 0.0, 0.0] };
                    Ok(Bind::Skin { skin: s as u32, joints, weights })
                }
                _ => Ok(Bind::Node(node as u32)),
            }
        };
        match &p.normals {
            Some(ns) => {
                let at = rig.verts.len() as u32;
                for (i, &normal) in ns.iter().enumerate().take(p.positions.len()) {
                    rig.verts.push(Vertex3 { pos: p.positions[i], normal, color: p.colors[i], uv: p.uvs[i] });
                    rig.binds.push(bind(i)?);
                }
                rig.indices.extend(p.indices.iter().map(|i| at + i));
            }
            None => {
                // Flat shaded: each corner its own vertex with the face normal.
                for t in p.indices.chunks_exact(3) {
                    let c = [t[0] as usize, t[1] as usize, t[2] as usize];
                    let n = normalize(cross(sub(p.positions[c[1]], p.positions[c[0]]), sub(p.positions[c[2]], p.positions[c[0]])));
                    for i in c {
                        rig.indices.push(rig.verts.len() as u32);
                        rig.verts.push(Vertex3 { pos: p.positions[i], normal: n, color: p.colors[i], uv: p.uvs[i] });
                        rig.binds.push(bind(i)?);
                    }
                }
            }
        }
        crate::mesh::note_part(&mut rig.parts, g.material_part(json), first_index, rig.indices.len());
        if !p.targets.is_empty() {
            let nt = p.targets.len();
            let m = morph.get_or_insert_with(|| {
                // The mesh's extras, as Blender writes them, else the first
                // primitive's, as VRM 0.x files have them.
                let names = mesh.get("extras").and_then(|e| e.get("targetNames")).or_else(|| json.get("extras").and_then(|e| e.get("targetNames"))).and_then(Value::as_array);
                let names = (0..nt).map(|k| names.and_then(|a| a.get(k)).and_then(Value::as_str).map_or_else(|| format!("target-{k}"), str::to_string)).collect();
                let weights = g.arr("nodes").get(node).and_then(|n| n.get("weights")).or(mesh.get("weights"));
                let defaults = (0..nt).map(|k| nums(weights).get(k).copied().unwrap_or(0.0)).collect();
                Morph { node, names, defaults, verts: Vec::new(), pos: Vec::new(), normal: Some(Vec::new()) }
            });
            if m.names.len() != nt {
                return Err(format!("mesh {mi}: primitives with different numbers of morph targets"));
            }
            // Which source vertex each new rig vertex came from.
            let src: Vec<usize> = match &p.normals {
                Some(_) => (0..rig.verts.len() - first).collect(),
                None => p.indices.chunks_exact(3).flatten().map(|&i| i as usize).collect(),
            };
            // Flat-shaded triangles get face normals, which offsets don't fit.
            let normals = p.normals.is_some() && p.targets.iter().all(|t| t.1.is_some()) && m.normal.is_some();
            if !normals {
                m.normal = None;
            }
            for (j, &i) in src.iter().enumerate() {
                m.verts.push((first + j) as u32);
                for t in &p.targets {
                    m.pos.push(t.0[i]);
                    if let (Some(ns), Some(tn)) = (&mut m.normal, &t.1) {
                        ns.push(tn[i]);
                    }
                }
            }
        }
    }
    if let Some(m) = morph {
        rig.morphs.push(m);
    }
    Ok(())
}

/// For tests: a .glb with one triangle skinned to two joints (joint 1 a
/// child of joint 0, one unit up), an animation turning joint 1 a quarter
/// turn about z over one second, and one moving joint 0 up by 2.
#[cfg(any(test, feature = "test-support"))]
pub fn rigged() -> Vec<u8> {
    use serde_json::json;
    let mut bin = Vec::new();
    let f = |bin: &mut Vec<u8>, xs: &[f32]| xs.iter().for_each(|x| bin.extend(x.to_le_bytes()));
    // 0: positions (3 verts), at 0..36
    f(&mut bin, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 2.0, 0.0]);
    // 1: joints (u8 x4 each), at 36..48: verts 0, 1 on joint 0, vert 2 on joint 1
    bin.extend([0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0]);
    // 2: weights at 48..96
    f(&mut bin, &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    // 3: inverse binds at 96..224: joint 0 at origin, joint 1 at y 1
    let mut ib1 = IDENTITY;
    ib1[13] = -1.0;
    f(&mut bin, &IDENTITY);
    f(&mut bin, &ib1);
    // 4: times [0 1] at 224..232; 5: rotations at 232..264; 6: times [0 2] 264..272; 7: translations 272..296
    f(&mut bin, &[0.0, 1.0]);
    let h = std::f32::consts::FRAC_1_SQRT_2;
    f(&mut bin, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, h, h]);
    f(&mut bin, &[0.0, 2.0]);
    f(&mut bin, &[0.0, 0.0, 0.0, 0.0, 2.0, 0.0]);
    let view = |off: usize, len: usize| json!({"buffer": 0, "byteOffset": off, "byteLength": len});
    let json = json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0, 2]}],
        "nodes": [
            {"children": [1]},
            {"translation": [0, 1, 0]},
            {"mesh": 0, "skin": 0, "translation": [50, 0, 0]}
        ],
        "skins": [{"joints": [0, 1], "inverseBindMatrices": 3}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0, "JOINTS_0": 1, "WEIGHTS_0": 2}}]}],
        "animations": [
            {"name": "bend", "samplers": [{"input": 4, "output": 5}], "channels": [{"sampler": 0, "target": {"node": 1, "path": "rotation"}}]},
            {"name": "lift", "samplers": [{"input": 6, "output": 7, "interpolation": "STEP"}], "channels": [{"sampler": 0, "target": {"node": 0, "path": "translation"}}]}
        ],
        "bufferViews": [view(0, 36), view(36, 12), view(48, 48), view(96, 128), view(224, 8), view(232, 32), view(264, 8), view(272, 24)],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
            {"bufferView": 1, "componentType": 5121, "count": 3, "type": "VEC4"},
            {"bufferView": 2, "componentType": 5126, "count": 3, "type": "VEC4"},
            {"bufferView": 3, "componentType": 5126, "count": 2, "type": "MAT4"},
            {"bufferView": 4, "componentType": 5126, "count": 2, "type": "SCALAR"},
            {"bufferView": 5, "componentType": 5126, "count": 2, "type": "VEC4"},
            {"bufferView": 6, "componentType": 5126, "count": 2, "type": "SCALAR"},
            {"bufferView": 7, "componentType": 5126, "count": 2, "type": "VEC3"}
        ],
        "buffers": [{"byteLength": bin.len()}]
    });
    glb(&json, bin)
}

/// For tests: a .glb with one triangle whose morph target "Up" moves its
/// first corner 1 along z (default weight 0.5), and a clip "rise" moving that
/// weight from 0 to 1 over a second.
#[cfg(any(test, feature = "test-support"))]
pub fn morphed() -> Vec<u8> {
    use serde_json::json;
    let mut bin = Vec::new();
    let f = |bin: &mut Vec<u8>, xs: &[f32]| xs.iter().for_each(|x| bin.extend(x.to_le_bytes()));
    f(&mut bin, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    f(&mut bin, &[0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    f(&mut bin, &[0.0, 1.0]);
    f(&mut bin, &[0.0, 1.0]);
    let view = |off: usize, len: usize| json!({"buffer": 0, "byteOffset": off, "byteLength": len});
    let json = json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0, "name": "face"}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "targets": [{"POSITION": 1}]}], "weights": [0.5], "extras": {"targetNames": ["Up"]}}],
        "animations": [{"name": "rise", "samplers": [{"input": 2, "output": 3}], "channels": [{"sampler": 0, "target": {"node": 0, "path": "weights"}}]}],
        "bufferViews": [view(0, 36), view(36, 36), view(72, 8), view(80, 8)],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3"},
            {"bufferView": 1, "componentType": 5126, "count": 3, "type": "VEC3"},
            {"bufferView": 2, "componentType": 5126, "count": 2, "type": "SCALAR"},
            {"bufferView": 3, "componentType": 5126, "count": 2, "type": "SCALAR"}
        ],
        "buffers": [{"byteLength": bin.len()}]
    });
    glb(&json, bin)
}

/// For tests: a .glb of a 2 x 2 square facing +z, its left half drawn with
/// material "Skin" and its right half with "Hair" (two primitives, white).
/// `rigged` makes it a skinned mesh on one joint, which takes the rig's path,
/// with a clip "idle" that keeps it still.
#[cfg(any(test, feature = "test-support"))]
pub fn two_parts(rigged: bool) -> Vec<u8> {
    let (json, bin) = two_parts_json(rigged);
    glb(&json, bin)
}

/// For tests: `two_parts(false)` with material k showing image k, both
/// `png` (sampled at uv 0), and given `materials[k]`'s keys (such as
/// `alphaMode` and `alphaCutoff`).
#[cfg(any(test, feature = "test-support"))]
pub fn two_parts_textured(png: &[u8], materials: [serde_json::Value; 2]) -> Vec<u8> {
    use serde_json::json;
    let (mut json, mut bin) = two_parts_json(false);
    let at = bin.len();
    bin.extend(png);
    json["bufferViews"].as_array_mut().unwrap().push(json!({"buffer": 0, "byteOffset": at, "byteLength": png.len()}));
    json["buffers"][0]["byteLength"] = json!(bin.len());
    json["images"] = json!([{"bufferView": 9, "mimeType": "image/png"}, {"bufferView": 9, "mimeType": "image/png"}]);
    json["textures"] = json!([{"source": 0}, {"source": 1}]);
    for (k, extra) in materials.into_iter().enumerate() {
        let m = &mut json["materials"][k];
        m["pbrMetallicRoughness"] = json!({"baseColorTexture": {"index": k}});
        for (key, v) in extra.as_object().into_iter().flatten() {
            m[key] = v.clone();
        }
    }
    glb(&json, bin)
}

#[cfg(any(test, feature = "test-support"))]
fn two_parts_json(rigged: bool) -> (serde_json::Value, Vec<u8>) {
    use serde_json::json;
    let mut bin = Vec::new();
    let f = |bin: &mut Vec<u8>, xs: &[f32]| xs.iter().for_each(|x| bin.extend(x.to_le_bytes()));
    // 0: positions (8) at 0..96; 1: normals at 96..192; 2, 3: u16 indices at 192..204, 204..216
    f(&mut bin, &[-1.0, -1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, -1.0, 1.0, 0.0, 0.0, -1.0, 0.0, 1.0, -1.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0, 0.0]);
    f(&mut bin, &[0.0, 0.0, 1.0].repeat(8));
    for i in [0u16, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7] {
        bin.extend(i.to_le_bytes());
    }
    // 4: joints at 216..248 (all joint 0); 5: weights at 248..376; 6: inverse bind at 376..440
    bin.extend([0u8; 32]);
    f(&mut bin, &[1.0, 0.0, 0.0, 0.0].repeat(8));
    f(&mut bin, &IDENTITY);
    // 7: times [0 1] at 440..448; 8: the root's translations (still) at 448..472
    f(&mut bin, &[0.0, 1.0]);
    f(&mut bin, &[0.0; 6]);
    let view = |off: usize, len: usize| json!({"buffer": 0, "byteOffset": off, "byteLength": len});
    let mut attrs = json!({"POSITION": 0, "NORMAL": 1});
    if rigged {
        attrs["JOINTS_0"] = json!(4);
        attrs["WEIGHTS_0"] = json!(5);
    }
    let mut json = json!({
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [{"attributes": attrs, "indices": 2, "material": 0}, {"attributes": attrs, "indices": 3, "material": 1}]}],
        "materials": [{"name": "Skin"}, {"name": "Hair"}],
        "bufferViews": [view(0, 96), view(96, 96), view(192, 12), view(204, 12), view(216, 32), view(248, 128), view(376, 64), view(440, 8), view(448, 24)],
        "accessors": [
            {"bufferView": 0, "componentType": 5126, "count": 8, "type": "VEC3", "min": [-1, -1, 0], "max": [1, 1, 0]},
            {"bufferView": 1, "componentType": 5126, "count": 8, "type": "VEC3"},
            {"bufferView": 2, "componentType": 5123, "count": 6, "type": "SCALAR"},
            {"bufferView": 3, "componentType": 5123, "count": 6, "type": "SCALAR"},
            {"bufferView": 4, "componentType": 5121, "count": 8, "type": "VEC4"},
            {"bufferView": 5, "componentType": 5126, "count": 8, "type": "VEC4"},
            {"bufferView": 6, "componentType": 5126, "count": 1, "type": "MAT4"},
            {"bufferView": 7, "componentType": 5126, "count": 2, "type": "SCALAR"},
            {"bufferView": 8, "componentType": 5126, "count": 2, "type": "VEC3"}
        ],
        "buffers": [{"byteLength": bin.len()}]
    });
    if rigged {
        json["nodes"] = json!([{"mesh": 0, "skin": 0}, {"name": "root"}]);
        json["scenes"] = json!([{"nodes": [0, 1]}]);
        json["skins"] = json!([{"joints": [1], "inverseBindMatrices": 6}]);
        json["animations"] = json!([{"name": "idle", "samplers": [{"input": 7, "output": 8}], "channels": [{"sampler": 0, "target": {"node": 1, "path": "translation"}}]}]);
    }
    (json, bin)
}

/// A .glb file of `json` and the binary chunk `bin`.
#[cfg(any(test, feature = "test-support"))]
fn glb(json: &serde_json::Value, bin: Vec<u8>) -> Vec<u8> {
    let j = serde_json::to_vec(json).unwrap();
    let pad = |mut v: Vec<u8>, b: u8| {
        while !v.len().is_multiple_of(4) {
            v.push(b);
        }
        v
    };
    let (j, bin) = (pad(j, b' '), pad(bin, 0));
    let mut glb = b"glTF".to_vec();
    glb.extend(2u32.to_le_bytes());
    glb.extend(((12 + 8 + j.len() + 8 + bin.len()) as u32).to_le_bytes());
    glb.extend((j.len() as u32).to_le_bytes());
    glb.extend(0x4E4F534Au32.to_le_bytes());
    glb.extend(j);
    glb.extend((bin.len() as u32).to_le_bytes());
    glb.extend(0x004E4942u32.to_le_bytes());
    glb.extend(bin);
    glb
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|k| (a[k] - b[k]).abs() < 1e-4)
    }

    fn rig() -> (MeshData, Rig) {
        let (m, r) = super::super::parse_gltf_rigged(&rigged(), "", &mut |f: &str| Err(f.to_string())).unwrap();
        (m, r.unwrap())
    }

    /// Each primitive's indices are a part named by its material, on the
    /// plain path and the rig's; same-material runs next to each other merge.
    #[test]
    fn parts_by_material() {
        let none = &mut |f: &str| Err(f.to_string());
        for rigged in [false, true] {
            let (m, r) = super::super::parse_gltf_rigged(&two_parts(rigged), "", none).unwrap();
            assert_eq!(r.is_some(), rigged);
            let names: Vec<(&str, u32, u32)> = m.parts.iter().map(|p| (p.name.as_str(), p.first, p.count)).collect();
            assert_eq!(names, [("Skin", 0, 6), ("Hair", 6, 6)], "rigged {rigged}");
            if let Some(r) = r {
                assert_eq!(r.pose(&[]).parts, m.parts, "a posed mesh keeps them");
            }
        }
        let (m, _) = rig();
        assert_eq!(m.parts, [crate::mesh::MeshPart { name: String::new(), first: 0, count: 3, blend: false }], "no material: one unnamed part");
        let mut parts = Vec::new();
        crate::mesh::note_part(&mut parts, ("a".into(), false), 0, 3);
        crate::mesh::note_part(&mut parts, ("a".into(), false), 3, 6);
        crate::mesh::note_part(&mut parts, ("b".into(), false), 6, 6);
        assert_eq!(parts, [crate::mesh::MeshPart { name: "a".into(), first: 0, count: 6, blend: false }]);
    }

    /// Each material's `alphaMode` reaches its part (`blend`) and its
    /// image (`MeshImages::alpha`: BLEND if any material showing it blends,
    /// else the lowest MASK cutoff, else opaque).
    #[test]
    fn alpha_modes_reach_parts_and_images() {
        use crate::mesh::ImageAlpha;
        use serde_json::json;
        let none = &mut |f: &str| Err(f.to_string());
        let load = |a: serde_json::Value, b: serde_json::Value| super::super::parse_gltf(&two_parts_textured(b"PNG!", [a, b]), "", &mut |f: &str| Err(f.to_string())).unwrap();
        let m = load(json!({}), json!({"alphaMode": "BLEND"}));
        assert_eq!(m.parts.iter().map(|p| p.blend).collect::<Vec<_>>(), [false, true]);
        assert_eq!(m.texture.unwrap().alpha, [ImageAlpha::Opaque, ImageAlpha::Blend]);
        let m = load(json!({"alphaMode": "MASK", "alphaCutoff": 0.7}), json!({"alphaMode": "MASK"}));
        assert_eq!(m.texture.unwrap().alpha, [ImageAlpha::Mask(0.7), ImageAlpha::Mask(0.5)], "the default cutoff is 0.5");
        // One image shown by two materials: BLEND if either blends, else the lower cutoff.
        let one = |a: serde_json::Value, b: serde_json::Value| {
            let file = two_parts_textured(b"PNG!", [a, b]);
            let (_, bin) = crate::mesh::gltf_chunks(&file).unwrap();
            let mut json = crate::mesh::gltf_json(&file).unwrap();
            json["materials"][1]["pbrMetallicRoughness"]["baseColorTexture"]["index"] = serde_json::json!(0);
            super::super::parse_gltf(&glb(&json, bin.unwrap().to_vec()), "", &mut |f: &str| Err(f.to_string())).unwrap().texture.unwrap().alpha
        };
        assert_eq!(one(json!({}), json!({"alphaMode": "BLEND"})), [ImageAlpha::Blend]);
        assert_eq!(one(json!({"alphaMode": "MASK", "alphaCutoff": 0.7}), json!({"alphaMode": "MASK", "alphaCutoff": 0.3})), [ImageAlpha::Mask(0.3)]);
        assert_eq!(one(json!({"alphaMode": "OPAQUE"}), json!({})), [ImageAlpha::Opaque]);
        let (m, _) = super::super::parse_gltf_rigged(&two_parts(false), "", none).unwrap();
        assert!(m.texture.is_none() && m.parts.iter().all(|p| !p.blend));
        let mut px = vec![9, 9, 9, 0, 9, 9, 9, 127, 9, 9, 9, 128, 9, 9, 9, 255];
        crate::mesh::apply_alpha(&mut px, ImageAlpha::Mask(0.5));
        assert_eq!([px[3], px[7], px[11], px[15]], [0, 0, 255, 255]);
        crate::mesh::apply_alpha(&mut px, ImageAlpha::Opaque);
        assert_eq!([px[3], px[7]], [255, 255]);
    }

    /// Morph target names on the primitive (VRM 0.x) when the mesh has none.
    #[test]
    fn morph_names_on_the_primitive() {
        let file = morphed();
        let (_, bin) = crate::mesh::gltf_chunks(&file).unwrap();
        let mut json = crate::mesh::gltf_json(&file).unwrap();
        let names = json["meshes"][0]["extras"].take();
        json["meshes"][0]["primitives"][0]["extras"] = names;
        let (_, r) = super::super::parse_gltf_rigged(&glb(&json, bin.unwrap().to_vec()), "", &mut |f: &str| Err(f.to_string())).unwrap();
        assert_eq!(r.unwrap().morph_names(), ["Up"]);
    }

    /// A mesh pick's `gltf`: the file's JSON, data URIs left out.
    #[test]
    fn gltf_json_of_a_file() {
        let j = crate::mesh::gltf_json(&two_parts(true)).unwrap();
        assert_eq!(j["materials"][1]["name"], "Hair");
        assert_eq!(j["skins"][0]["joints"][0], 1);
        let text = serde_json::json!({"asset": {"version": "2.0"}, "buffers": [{"uri": "data:application/octet-stream;base64,AAAA", "byteLength": 3}, {"uri": "a.bin"}]});
        let j = crate::mesh::gltf_json(text.to_string().as_bytes()).unwrap();
        assert_eq!(j["buffers"][0]["uri"], "data:");
        assert_eq!(j["buffers"][1]["uri"], "a.bin");
        assert!(crate::mesh::gltf_json(b"glTF\x02\0\0\0").is_err());
    }

    #[test]
    fn morph_targets_mix_defaults_clips_and_names() {
        let (m, r) = super::super::parse_gltf_rigged(&morphed(), "", &mut |f: &str| Err(f.to_string())).unwrap();
        let r = r.expect("a file with morph targets has a rig");
        assert_eq!(m.verts[0].pos, [0.0, 0.0, 0.5], "the rest shape takes the default weight 0.5");
        assert_eq!(r.morph_names(), ["Up"]);
        assert_eq!(r.clips[0].name, "rise");
        assert_eq!(r.clips[0].duration, 1.0);
        let at = |t: f32, set: &[(&str, f32)]| {
            let layers = [Layer { clip: 0, time: t, weight: 1.0 }];
            let w = r.morph_weights(&layers, set).unwrap();
            let p = r.pose_morphed(&layers, &w, &[]);
            p.verts[0].pos[2]
        };
        assert_eq!(at(0.25, &[]), 0.25, "the clip's weights channel");
        assert_eq!(at(1.0, &[]), 1.0);
        assert_eq!(at(1.0, &[("Up", 0.75)]), 0.75, "a weight named by the draw wins");
        assert_eq!(r.morph_weights(&[], &[]).unwrap(), [vec![0.5]], "no clip: the defaults");
        let e = r.morph_weights(&[], &[("Down", 1.0)]).unwrap_err();
        assert!(e.contains("no target \"Down\"") && e.contains("Up"), "{e}");
    }

    #[test]
    fn rest_pose_ignores_the_skinned_node_transform() {
        let (m, r) = rig();
        assert_eq!(r.clips.iter().map(|c| (c.name.as_str(), c.duration)).collect::<Vec<_>>(), [("bend", 1.0), ("lift", 2.0)]);
        // The skinned node sits at x 50, which skinning ignores.
        assert!(close(m.verts[2].pos, [0.0, 2.0, 0.0]), "{:?}", m.verts[2].pos);
        assert_eq!(m, r.pose(&[]));
    }

    #[test]
    fn clips_sample_and_blend() {
        let (_, r) = rig();
        let bend = r.clip("bend").unwrap();
        let at = |layers: &[Layer]| r.pose(layers).verts.iter().map(|v| v.pos).collect::<Vec<_>>();
        // Quarter turn about z at joint 1 (y 1): vert 2 (y 2) swings to x -1.
        let p = at(&[Layer { clip: bend, time: 1.0, weight: 1.0 }]);
        assert!(close(p[2], [-1.0, 1.0, 0.0]), "{:?}", p[2]);
        assert!(close(p[1], [1.0, 0.0, 0.0]));
        // Half way: an eighth turn (slerp).
        let p = at(&[Layer { clip: bend, time: 0.5, weight: 1.0 }]);
        let h = std::f32::consts::FRAC_1_SQRT_2;
        assert!(close(p[2], [-h, 1.0 + h, 0.0]), "{:?}", p[2]);
        // STEP: the lift holds 0 until its second key.
        let lift = r.clip("lift").unwrap();
        assert!(close(at(&[Layer { clip: lift, time: 1.9, weight: 1.0 }])[0], [0.0; 3]));
        assert!(close(at(&[Layer { clip: lift, time: 2.0, weight: 1.0 }])[0], [0.0, 2.0, 0.0]));
        // Mixed half and half: joint 0 halfway up, joint 1 half bent.
        let p = at(&[Layer { clip: lift, time: 2.0, weight: 3.0 }, Layer { clip: bend, time: 1.0, weight: 3.0 }]);
        assert!(close(p[0], [0.0, 1.0, 0.0]), "{:?}", p[0]);
        assert!(close(p[2], [-h, 2.0 + h, 0.0]), "{:?}", p[2]);
        // Normals follow: the triangle faces +z throughout.
        assert!(r.pose(&[Layer { clip: bend, time: 1.0, weight: 1.0 }]).verts.iter().all(|v| close(v.normal, [0.0, 0.0, 1.0]) || v.normal == [0.0; 3]));
    }

    #[test]
    fn node_matrices_follow_the_pose() {
        let (_, r) = rig();
        assert_eq!(r.names, ["node-0", "node-1", "node-2"]);
        let j1 = r.node("node-1").unwrap();
        let at = |m: &Mat4| [m[12], m[13], m[14]];
        // At rest joint 1 sits one unit up; lifted, three.
        assert!(close(at(&r.globals(&[], &[])[j1]), [0.0, 1.0, 0.0]));
        let lift = r.clip("lift").unwrap();
        assert!(close(at(&r.globals(&[Layer { clip: lift, time: 2.0, weight: 1.0 }], &[])[j1]), [0.0, 3.0, 0.0]));
        // Bent a quarter turn: its x axis now points along +y.
        let bend = r.clip("bend").unwrap();
        let m = r.globals(&[Layer { clip: bend, time: 1.0, weight: 1.0 }], &[])[j1];
        assert!(close([m[0], m[1], m[2]], [0.0, 1.0, 0.0]), "{m:?}");
        assert!(r.node("hand").is_none());
    }

    /// Nodes set from code: `rot` replaces the node's rotation, `turn`
    /// turns it on top (of the clip or of `rot`), `pos` and `scale`
    /// replace; children follow, and the skinned triangles with them.
    #[test]
    fn nodes_set_from_code() {
        let (_, r) = rig();
        let (j0, j1) = (r.node("node-0").unwrap(), r.node("node-1").unwrap());
        let at = |m: &Mat4| [m[12], m[13], m[14]];
        let x_axis = |m: &Mat4| [m[0], m[1], m[2]];
        let quarter = super::super::euler_matrix([0.0, 0.0, std::f32::consts::FRAC_PI_2]);
        let set = |node, rot, turn, pos| NodePose { node, rot, turn, pos, scale: None };
        let bend = r.clip("bend").unwrap();
        let bent = [Layer { clip: bend, time: 1.0, weight: 1.0 }];
        // `rot` on joint 1 at rest: as the bend clip's end.
        let g = r.globals(&[], &[set(j1, Some(quarter), None, None)]);
        assert!(close(x_axis(&g[j1]), [0.0, 1.0, 0.0]), "{:?}", g[j1]);
        // `turn` on top of the clip: two quarter turns, x points along -x.
        let g = r.globals(&bent, &[set(j1, None, Some(quarter), None)]);
        assert!(close(x_axis(&g[j1]), [-1.0, 0.0, 0.0]), "{:?}", g[j1]);
        // `rot` replaces the clip's rotation: identity undoes the bend.
        let g = r.globals(&bent, &[set(j1, Some(IDENTITY), None, None)]);
        assert!(close(x_axis(&g[j1]), [1.0, 0.0, 0.0]));
        // `pos` on the root moves its child too.
        let g = r.globals(&[], &[set(j0, None, None, Some([5.0, 0.0, 0.0]))]);
        assert!(close(at(&g[j1]), [5.0, 1.0, 0.0]), "{:?}", at(&g[j1]));
        // The triangles: the same pose from code as from the clip.
        let by_clip = r.pose(&bent);
        let by_code = r.pose_morphed(&[], &[], &[set(j1, Some(quarter), None, None)]);
        for (a, b) in by_clip.verts.iter().zip(&by_code.verts) {
            assert!(close(a.pos, b.pos), "{:?} vs {:?}", a.pos, b.pos);
        }
        // `scale` keeps the rotation: a doubled joint 1 still bent.
        let g = r.globals(&bent, &[NodePose { node: j1, rot: None, turn: None, pos: None, scale: Some([2.0; 3]) }]);
        assert!(close(x_axis(&g[j1]), [0.0, 2.0, 0.0]), "{:?}", g[j1]);
    }

    /// A rig playing its own clips through `retarget` lands where the
    /// clip puts it; a reference pose (`rest`) equal to the clip leaves
    /// it at rest; a half turn about y mirrors x and z.
    #[test]
    fn retarget_plays_another_rigs_clips() {
        let (_, r) = rig();
        let pos = |m: &Mat4| [m[12], m[13], m[14]];
        let bones: Vec<(usize, usize)> = (0..r.names.len()).map(|n| (n, n)).collect();
        let (bend, lift) = (r.clip("bend").unwrap(), r.clip("lift").unwrap());
        let layers = [Layer { clip: bend, time: 0.5, weight: 1.0 }, Layer { clip: lift, time: 2.0, weight: 1.0 }];
        let how = Retarget { bones: bones.clone(), rest: Vec::new(), turn: 0.0 };
        let want = r.globals(&layers, &[]);
        let got = r.globals(&[], &retarget(&r, &layers, &r, &how));
        for (w, g) in want.iter().zip(&got) {
            assert!(close(pos(w), pos(g)) && close([w[0], w[1], w[2]], [g[0], g[1], g[2]]), "{w:?} vs {g:?}");
        }
        // The clip as the reference pose: no change from rest.
        let how = Retarget { bones: bones.clone(), rest: layers.to_vec(), turn: 0.0 };
        let rest = r.globals(&[], &[]);
        for (w, g) in rest.iter().zip(&r.globals(&[], &retarget(&r, &layers, &r, &how))) {
            assert!(close(pos(w), pos(g)), "{w:?} vs {g:?}");
        }
        // Facing the other way: the lift (straight up) stays up, a bend
        // toward +x becomes one toward -x.
        let how = Retarget { bones, rest: Vec::new(), turn: std::f32::consts::PI };
        let bent = [Layer { clip: bend, time: 1.0, weight: 1.0 }];
        let j1 = r.node("node-1").unwrap();
        let m = r.globals(&[], &retarget(&r, &bent, &r, &how))[j1];
        assert!(close([m[0], m[1], m[2]], [0.0, -1.0, 0.0]), "x axis turned the other way: {m:?}");
        let m = r.globals(&[], &retarget(&r, &[Layer { clip: lift, time: 2.0, weight: 1.0 }], &r, &how))[j1];
        assert!(close(pos(&m), [0.0, 3.0, 0.0]), "{m:?}");
    }

    #[test]
    fn bad_rigs_are_errors() {
        let read = &mut |f: &str| Err(f.to_string());
        let mut glb = rigged();
        // Make joint index 1 point past a one-joint skin (same length).
        let at = glb.windows(14).position(|w| w == b"\"joints\":[0,1]").unwrap();
        glb[at..at + 14].copy_from_slice(b"\"joints\":[0]  ");
        let e = super::super::parse_gltf_rigged(&glb, "", read).unwrap_err();
        assert!(matches!(e, super::super::LoadError::Bad(ref m) if m.contains("joint index")), "{e:?}");
    }

    #[test]
    fn cubic_spline_hits_its_keys() {
        let ch = Channel { node: 0, path: Path::Translation, interp: Interp::Cubic, times: vec![0.0, 1.0], values: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 3.0, 3.0, 3.0, 0.0, 0.0, 0.0] };
        assert_eq!(ch.sample(0.0), [1.0, 1.0, 1.0, 0.0]);
        assert_eq!(ch.sample(1.0), [3.0, 3.0, 3.0, 0.0]);
        assert!((ch.sample(0.5)[0] - 2.0).abs() < 1e-5);
    }

    /// A pose's outline normals from the welds worked out at rest are the
    /// ones looked for vertex by vertex, and a morph pulls a corner apart.
    #[test]
    fn welds_match_looking_for_meeting_vertices() {
        let cube = crate::mesh::builtin("cube").unwrap();
        let n = cube.verts.len();
        let mut rig = Rig {
            names: vec!["n".into()], parents: vec![None], rest: vec![Rest::Matrix(IDENTITY)], order: vec![0], skins: Vec::new(), clips: Vec::new(),
            morphs: Vec::new(), verts: cube.verts.clone(), binds: vec![Bind::Node(0); n], indices: cube.indices.clone(), parts: Vec::new(), welds: Default::default(),
        };
        assert_eq!(rig.welds().iter().map(Vec::len).collect::<Vec<_>>(), [3; 8]);
        let turned = NodePose { node: 0, rot: Some(crate::mesh::quat_matrix([0.0, 0.6, 0.0, 0.8])), turn: None, pos: None, scale: None };
        let m = rig.pose_morphed(&[], &[], &[turned]);
        assert_eq!(crate::mesh::gpu_verts_welded(&m.verts, rig.welds()), crate::mesh::gpu_verts(&m.verts));
        // One vertex of a corner moves by a morph: the other two still meet.
        rig.morphs.push(Morph { node: 0, names: vec!["pull".into()], defaults: vec![0.0], verts: vec![0], pos: vec![[0.5, 0.0, 0.0]], normal: None });
        rig.welds = Default::default();
        let mut sizes: Vec<_> = rig.welds().iter().map(Vec::len).collect();
        sizes.sort();
        assert_eq!(sizes, [2, 3, 3, 3, 3, 3, 3, 3]);
        let m = rig.pose_morphed(&[], &[vec![1.0]], &[]);
        assert_eq!(crate::mesh::gpu_verts_welded(&m.verts, rig.welds()), crate::mesh::gpu_verts(&m.verts));
    }

    /// Two parts of a body, each with a skin of its own (the same joints in
    /// another order) and only one with morph targets, still meet at a seam.
    #[test]
    fn welds_join_parts_with_their_own_skins() {
        let vert = |x: f32, normal: [f32; 3]| Vertex3 { pos: [x, 1.0, 0.0], normal, color: [1.0; 4], uv: [0.0; 2] };
        let skin = |joints: Vec<usize>| Skin { inverse_bind: vec![IDENTITY; joints.len()], joints };
        let bind = |skin: u32, joints: [u32; 4], w: f32| Bind::Skin { skin, joints, weights: [w, 1.0 - w, 0.0, 0.0] };
        let (x, z) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let rig = Rig {
            names: vec!["a".into(), "b".into()], parents: vec![None; 2], rest: vec![Rest::Matrix(IDENTITY); 2], order: vec![0, 1],
            skins: vec![skin(vec![0, 1]), skin(vec![1, 0])], clips: Vec::new(),
            // The target moves vertex 3 only; vertex 2 is on the seam.
            morphs: vec![Morph { node: 0, names: vec!["smile".into()], defaults: vec![0.0], verts: vec![2, 3], pos: vec![[0.0; 3], [0.1, 0.0, 0.0]], normal: None }],
            verts: vec![vert(2.0, x), vert(1.0, x), vert(2.0, z), vert(1.0, z), vert(2.0, z)],
            // Vertices 0 and 2 are pulled alike (an unused slot's joint
            // doesn't matter); 4 is pulled more by the other joint.
            binds: vec![bind(0, [0, 1, 0, 0], 0.25), bind(0, [0, 1, 0, 0], 0.25), bind(1, [1, 0, 1, 0], 0.25), bind(1, [1, 0, 0, 0], 0.25), bind(1, [1, 0, 0, 0], 0.75)],
            indices: vec![0, 1, 2, 2, 3, 4], parts: Vec::new(), welds: Default::default(),
        };
        assert_eq!(rig.welds(), [vec![0, 2]]);
        let turned = NodePose { node: 1, rot: Some(crate::mesh::quat_matrix([0.0, 0.6, 0.0, 0.8])), turn: None, pos: None, scale: None };
        let m = rig.pose_morphed(&[], &[vec![1.0]], &[turned]);
        assert_eq!(crate::mesh::gpu_verts_welded(&m.verts, rig.welds()), crate::mesh::gpu_verts(&m.verts));
    }
}
