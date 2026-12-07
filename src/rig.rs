//! Animated glTF meshes: a file's node tree, skins and animation clips, and
//! the triangles they make at some time of one clip or a blend of several
//! (`Rig::pose`). Skinning runs on the CPU, so every renderer (desktop,
//! WebGPU, WebGL2) draws a posed mesh like any other mesh; src/gpu.rs keeps
//! the posed meshes of a frame. Pure Rust, compiled into web/engine and the
//! other crates that include src/mesh.rs, as its child module.
//!
//! What is read: node translation/rotation/scale (or matrix) as the rest
//! pose, `skins` (joints and inverse bind matrices) with JOINTS_0 and
//! WEIGHTS_0, and `animations` channels on translation, rotation and scale
//! with STEP, LINEAR or CUBICSPLINE samplers. A mesh on a node without a
//! skin follows its node. Morph target weights are not read (the base shape
//! is drawn), and a channel on a node given by `matrix` is ignored.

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
    /// Vertices in their mesh's own space, each with its `binds` entry.
    verts: Vec<Vertex3>,
    binds: Vec<Bind>,
    indices: Vec<u32>,
}

impl Rig {
    /// The index of the clip named `name`.
    pub fn clip(&self, name: &str) -> Option<usize> {
        self.clips.iter().position(|c| c.name == name)
    }

    /// The index of the node named `name` (the first, if several share it).
    pub fn node(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|n| n == name)
    }

    /// Every node's matrix in the file's space (where `pose` puts the
    /// triangles) at the blend of `layers`, or at rest without any: what a
    /// thing held in a hand (`attach`) or a hitbox on a bone follows.
    pub fn globals(&self, layers: &[Layer]) -> Vec<Mat4> {
        let locals = self.locals(layers);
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
        let global = self.globals(layers);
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
        let verts = self
            .verts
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
        MeshData { verts, indices: self.indices.clone() }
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
    if g.arr("skins").is_empty() && g.arr("animations").is_empty() {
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
        let mut duration: f32 = 0.0;
        for c in a.get("channels").and_then(Value::as_array).map_or(&[][..], |a| a) {
            let target = c.get("target");
            let path = match target.and_then(|t| t.get("path")).and_then(Value::as_str) {
                Some("translation") => Some(Path::Translation),
                Some("rotation") => Some(Path::Rotation),
                Some("scale") => Some(Path::Scale),
                _ => None, // weights (morph targets), extensions
            };
            let Some(node) = target.and_then(|t| t.get("node")).and_then(Value::as_u64).map(|n| n as usize) else { continue };
            let s = c.get("sampler").and_then(Value::as_u64).and_then(|s| samplers.get(s as usize)).ok_or("animation channel without a sampler")?;
            let input = s.get("input").and_then(Value::as_u64).ok_or("animation sampler without input")?;
            let times: Vec<f32> = g.floats(input as usize)?.into_iter().map(|r| r[0]).collect();
            if times.len() > MAX_KEYS || times.iter().any(|t| !t.is_finite()) || times.windows(2).any(|w| w[1] < w[0]) {
                return Err(format!("animation {ai}: key times must be finite and rising"));
            }
            duration = duration.max(times.last().copied().unwrap_or(0.0));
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
        clips.push(Clip { name, duration, channels });
    }
    let names = nodes.iter().enumerate().map(|(i, n)| n.get("name").and_then(Value::as_str).map_or_else(|| format!("node-{i}"), str::to_string)).collect();
    let mut rig = Rig { names, parents, rest, order, skins, clips, verts: Vec::new(), binds: Vec::new(), indices: Vec::new() };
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
    Ok(Some(rig))
}

/// Mesh `mi` on node `node`, skinned by `skin` when given (then the node's
/// own transform is not used, as glTF says).
fn add_mesh(g: &Gltf, rig: &mut Rig, mi: usize, node: usize, skin: Option<usize>) -> Result<(), String> {
    let mesh = g.arr("meshes").get(mi).ok_or(format!("no mesh {mi}"))?;
    for p in mesh.get("primitives").and_then(Value::as_array).map_or(&[][..], |a| a) {
        let Some(p) = g.prim(p)? else { continue };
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
    }
    Ok(())
}

/// For tests: a .glb with one triangle skinned to two joints (joint 1 a
/// child of joint 0, one unit up), an animation turning joint 1 a quarter
/// turn about z over one second, and one moving joint 0 up by 2.
#[cfg(test)]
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
    let j = serde_json::to_vec(&json).unwrap();
    let pad = |mut v: Vec<u8>, b: u8| {
        while v.len() % 4 != 0 {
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
        assert!(close(at(&r.globals(&[])[j1]), [0.0, 1.0, 0.0]));
        let lift = r.clip("lift").unwrap();
        assert!(close(at(&r.globals(&[Layer { clip: lift, time: 2.0, weight: 1.0 }])[j1]), [0.0, 3.0, 0.0]));
        // Bent a quarter turn: its x axis now points along +y.
        let bend = r.clip("bend").unwrap();
        let m = r.globals(&[Layer { clip: bend, time: 1.0, weight: 1.0 }])[j1];
        assert!(close([m[0], m[1], m[2]], [0.0, 1.0, 0.0]), "{m:?}");
        assert!(r.node("hand").is_none());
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
}
