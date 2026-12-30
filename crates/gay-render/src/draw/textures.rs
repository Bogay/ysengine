//! What the builder asks the renderer for (`Textures`), animation layers on rigs, mesh files without a GPU.

use super::*;

/// What drawing needs of the loaded images, fonts, meshes and canvases.
pub trait Textures {
    /// Looks up (texture id, width, height) for a sprite name.
    fn sprite(&mut self, name: &str) -> Option<(u32, f32, f32)>;
    /// Looks up a named region of a sheet's atlas.
    fn region(&mut self, sheet: &str, _region: &str) -> Result<Region, String> {
        Err(format!("no atlas assets/{sheet}.atlas.json"))
    }
    /// (ascent, line height) of a TTF font for a 1px em, or None if the game
    /// has no such font.
    fn font(&mut self, _name: &str) -> Option<(f32, f32)> {
        None
    }
    /// A glyph of a font rasterized at an em size of `em_px` physical pixels,
    /// grown by `outline_px` physical pixels on every side when that's above
    /// zero (an outline's shape; the advance is the plain glyph's).
    fn glyph(&mut self, _font: &str, _c: char, _em_px: f32, _outline_px: f32) -> Option<Glyph> {
        None
    }
    /// A line of text in a TTF font shaped (kerning, ligatures, scripts that
    /// join, right-to-left runs), or None when the renderer can't shape
    /// this font (then text is drawn a character at a time, with `glyph`).
    fn shape(&mut self, _font: &str, _line: &str, _features: &[harfrust::Feature]) -> Option<Arc<Shaped>> {
        None
    }
    /// The image of a glyph `shape` placed, as for `glyph`: None for blank
    /// glyphs (and while a font is still loading).
    fn shaped_glyph(&mut self, _font: &str, _key: GlyphKey, _em_px: f32, _outline_px: f32) -> Option<GlyphImage> {
        None
    }
    /// The image of a glyph `shape` placed or of a character drawn alone.
    fn shaped_glyph_or_char(&mut self, font: &str, key: GlyphKey, em_px: f32, outline_px: f32) -> Option<GlyphImage> {
        match key {
            GlyphKey::Char(c) => self.glyph(font, c, em_px, outline_px).and_then(|g| g.image),
            GlyphKey::Id { .. } => self.shaped_glyph(font, key, em_px, outline_px),
        }
    }
    /// Looks up (pipeline index, parameters) for a shader name.
    fn shader(&mut self, _name: &str) -> Option<(u32, Arc<[ShaderParam]>)> {
        None
    }
    /// Whether shader `id` can draw 2D shapes (`three` false) or meshes
    /// (true): a shader that reads `world-pos` only works on meshes, and
    /// the reason when it can't.
    /// The image names shader `id` reads (`image("name" uv)`), by slot.
    fn shader_images(&mut self, _id: u32) -> Vec<String> {
        Vec::new()
    }
    fn shader_works(&mut self, _id: u32, _three: bool) -> Result<(), String> {
        Ok(())
    }
    /// Whether hosted game `id` can be shown: not while the shaders its first
    /// picture draws with are being built.
    fn hosted_ready(&mut self, _id: &str, _game: &HostedView) -> bool {
        true
    }
    /// Does shader `id`'s vertex part read `smooth-normal` (an outline
    /// pushed out along it)? Only then does a posed mesh it draws need its
    /// outline normals worked out ([`Textures::posed_mesh`]).
    fn shader_reads_smooth(&mut self, _id: u32) -> bool {
        false
    }
    /// The draw commands a `{particles: name ...}` command stands for (its
    /// name already scoped), from the game's particle systems
    /// (`gay_particles::Library::expand`) at the renderer's `vfx-quality`.
    fn particles(&mut self, _cmd: &Value) -> Result<Vec<Value>, String> {
        Ok(Vec::new())
    }
    /// The plan for drawing a `{particles ...}` command (its name already
    /// scoped) on the GPU, or None to draw it with `particles` on the CPU
    /// (no GPU particles here, or a system the shader can't take).
    fn particle_plan(&mut self, _cmd: &Value) -> Option<Result<ParticlePlan, String>> {
        None
    }
    /// Whether the GPU can draw planned particles with `blend` in this
    /// frame: not while the pipeline for them is being built.
    fn particles_ready(&mut self, _blend: Blend) -> bool {
        true
    }
    /// What a `{particles ...}` command (its name already scoped) has alive
    /// now and at `times` (`gay_particles::Library::info`), with `"ms"`, the
    /// time one evaluation of it took where the renderer can tell: the
    /// answer to a `{"pick" "particles"}` effect (`host-particles`).
    fn particle_info(&mut self, _cmd: &Value, _times: &[f64]) -> Result<Value, String> {
        Err("no particle systems here".into())
    }
    /// Load meshes and images ahead (a `preload` pick, pick.rs) and say how
    /// far it is. Without a GPU a mesh is read at once, and an image, which
    /// nothing here draws, counts as loaded.
    fn preload(&mut self, ask: &PreloadAsk) -> PreloadState {
        let n = ask.meshes.len() + ask.images.len();
        let failed = ask.meshes.iter().filter_map(|m| Some((m.clone(), self.mesh(m).err()?))).collect();
        PreloadState { done: n, total: n, failed }
    }

    /// Looks up (loading it the first time) a 3D mesh: a built-in shape or
    /// `assets/<name>.glb|.gltf|.obj`.
    fn mesh(&mut self, _name: &str) -> Result<u32, String> {
        Err("3D meshes need the GPU renderer".into())
    }
    /// The (min, max) model-space bounds of a mesh `mesh()` returned.
    fn mesh_bounds(&mut self, _mesh: u32) -> Option<([f32; 3], [f32; 3])> {
        None
    }
    /// Mesh `mesh`'s index runs by material (`MeshData::parts`), which a
    /// draw's `parts` names; None where meshes aren't drawn.
    fn mesh_parts(&mut self, _mesh: u32) -> Option<std::sync::Arc<[crate::mesh::MeshPart]>> {
        None
    }
    /// The image mesh `mesh` (from `mesh()`) brings from its file (its
    /// materials' base colour textures), drawn when a draw names no
    /// `texture`: (image name for `sprite`, whether it may repeat).
    fn mesh_texture(&mut self, _mesh: u32) -> Option<(String, bool)> {
        None
    }
    /// Mesh `mesh` (from `mesh()`) posed at the blend of `layers` of its
    /// animation clips (at rest without any), with morph target weights
    /// `morph` set by name and nodes set from code (`pose`), as a mesh id
    /// for this frame: an `anim`, `morph` or `pose` mesh draw. With
    /// `looping` times wrap around each clip, else they stop at its ends.
    /// `smooth`: a shader that draws it reads `smooth-normal`, so the
    /// posed copy needs its outline normals (welding the posed vertices
    /// again costs most of a pose; without it each vertex has its own).
    fn posed_mesh(&mut self, _mesh: u32, _layers: &[AnimLayer], _looping: bool, _morph: &[(&str, f32)], _pose: &[BonePose], _smooth: bool) -> Result<u32, String> {
        Err("animated meshes need the GPU renderer".into())
    }
    /// Does mesh `mesh` (from `mesh()`) have clips, nodes or morph targets
    /// to pose? Without one, a `lod` band's mesh draws as it is. Yes when
    /// it can't tell, so posing it reports what is missing.
    fn mesh_rigged(&mut self, _mesh: u32) -> bool {
        true
    }
    /// The nodes of mesh `dst` (from `mesh()`) set so they move as mesh
    /// `how.mesh`'s nodes do at the blend of `layers` of its clips: a
    /// `retarget` draw (`retarget_of`).
    fn retarget_pose(&mut self, _dst: u32, _how: &RetargetAsk, _layers: &[AnimLayer], _looping: bool) -> Result<Vec<BonePose<'static>>, String> {
        Err("animated meshes need the GPU renderer".into())
    }
    /// The matrices of the nodes `names` of mesh `mesh` (from `mesh()`),
    /// posed as `posed_mesh` poses it (at rest without `layers`), `pose`
    /// included, in the mesh's own space: where `attach` hangs things.
    fn mesh_nodes(&mut self, _mesh: u32, _layers: Option<&[AnimLayer]>, _looping: bool, _pose: &[BonePose], _names: &[&str]) -> Result<Vec<crate::mesh::Mat4>, String> {
        Err("3D meshes need the GPU renderer".into())
    }
    /// What a `{"pick" "mesh" "mesh" name}` effect (`ask`) answers: the
    /// mesh's clips and their lengths in seconds, its rest bounds and its
    /// node and morph target names, `{"anims" {name seconds} "bounds"
    /// [[x y z] [x y z]] "nodes" [name ...] "morphs" [name ...]}`, and with `"joints" [name ...]` (and `anim`,
    /// `time`, `loop` as on a draw) those nodes' matrices then.
    fn mesh_info(&mut self, _ask: &Value) -> Result<Value, String> {
        Err("3D meshes need the GPU renderer".into())
    }
    /// Is canvas `name` (scoped) already drawn at `size` from what `key`
    /// hashes? Either way it counts as used this frame (`canvas_draw`). A
    /// `feedback` one is instead drawn once per game tick, whatever `key` is.
    fn canvas_fresh(&mut self, _name: &str, _size: (u32, u32), _key: u64, _feedback: bool) -> bool {
        true
    }
    /// Draw the commands `cmds` (a list) into canvas `name` (scoped) of
    /// `size` pixels over `background` (linear RGBA), so `sprite(name)` finds
    /// it, and remember `key` (`canvas_fresh`). While a `feedback` one is
    /// drawn, its own name is the picture it had a tick before. Returns what
    /// could not be drawn.
    #[allow(clippy::too_many_arguments, reason = "the keys of one canvas command")]
    fn canvas_draw(&mut self, _name: &str, _size: (u32, u32), _background: [f32; 4], _cmds: &Value, _scope: &str, _linear: bool, _key: u64, _feedback: bool) -> Vec<String> {
        Vec::new()
    }
}

/// One clip of an animated `mesh` draw (`anim`): its name, the time in it
/// in seconds, and its share of the pose.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimLayer<'a> {
    pub clip: &'a str,
    pub time: f32,
    pub weight: f32,
    /// This clip's own `loop` in a blend; `None` takes the command's.
    pub looping: Option<bool>,
}

/// A `mesh` command's `morph`: `{target weight}`, morph target weights by
/// name (the file's `extras.targetNames`), each a finite number.
pub fn mesh_morph<'v, N: Node<'v>>(cmd: N) -> Result<Vec<(std::borrow::Cow<'v, str>, f32)>, String> {
    let Some(m) = cmd.get("morph") else { return Ok(Vec::new()) };
    let shape = "mesh morph wants a map of target name to weight";
    let mut out = Vec::new();
    for (k, v) in m.entries().ok_or(shape)? {
        let w = v.as_f64().filter(|w| w.is_finite()).ok_or(shape)?;
        out.push((k, w as f32));
    }
    if out.len() > 256 {
        return Err("mesh morph: at most 256 targets".into());
    }
    Ok(out)
}

/// One node of a `mesh` command's (or mesh pick's) `pose`: `{node: {rot
/// turn pos scale}}`, set from code over what the clips give
/// (`rig::NodePose`). `rot` and `turn` take a yaw, [x y z] radians or a
/// quaternion [x y z w], as a mesh's `rot`.
#[derive(Clone, Debug, PartialEq)]
pub struct BonePose<'a> {
    pub node: std::borrow::Cow<'a, str>,
    pub rot: Option<crate::mesh::Mat4>,
    pub turn: Option<crate::mesh::Mat4>,
    pub pos: Option<[f32; 3]>,
    pub scale: Option<[f32; 3]>,
}

/// Most nodes one `pose` may set.
pub const MAX_POSE_NODES: usize = 512;

/// A `mesh` command's `pose`, empty without one.
pub fn mesh_pose<'v, N: Node<'v>>(cmd: N) -> Result<Vec<BonePose<'v>>, String> {
    let Some(p) = cmd.get("pose").filter(|p| !p.is_null()) else { return Ok(Vec::new()) };
    let shape = "mesh pose wants a map of node name to {rot turn pos scale}";
    let mut out = Vec::new();
    for (node, v) in p.entries().ok_or(shape)? {
        if !v.is_map() {
            return Err(format!("mesh pose {node}: give {{rot turn pos scale}}, not {}", v.to_json()));
        }
        let what = format!("mesh pose {node}");
        let rot = v.get("rot").map(|r| crate::mesh::parse_rot(r, &what)).transpose()?;
        let turn = v.get("turn").map(|r| crate::mesh::parse_rot(r, &format!("{what} turn")).map_err(|e| e.replacen(" rot ", " ", 1))).transpose()?;
        let pos = match v.get("pos") {
            None => None,
            Some(p) => Some(crate::node::fixed(Some(p)).ok_or(format!("{what} pos needs [x y z]"))?),
        };
        let scale = v.get("scale").map(|s| crate::mesh::parse_scale(s, &what)).transpose()?;
        for (k, _) in v.entries().into_iter().flatten() {
            if !["rot", "turn", "pos", "scale"].contains(&k.as_ref()) {
                return Err(format!("{what}: no key {k:?} (rot turn pos scale)"));
            }
        }
        out.push(BonePose { node, rot, turn, pos, scale });
    }
    if out.len() > MAX_POSE_NODES {
        return Err(format!("mesh pose: at most {MAX_POSE_NODES} nodes"));
    }
    Ok(out)
}

/// A `mesh` command's (or mesh pick's) `retarget`: `{mesh bones rest
/// turn}`, play mesh `mesh`'s clips (the command's `anim`) on this mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct RetargetAsk<'a> {
    /// The mesh whose clips play (scoped by the draw, as its own name is).
    pub mesh: std::borrow::Cow<'a, str>,
    /// (source node, this mesh's node); None: the names both have.
    pub bones: Option<Vec<(std::borrow::Cow<'a, str>, std::borrow::Cow<'a, str>)>>,
    /// The source clip whose first frame matches this mesh's rest pose
    /// (a T-pose clip); None: the source's rest pose.
    pub rest: Option<std::borrow::Cow<'a, str>>,
    /// Radians about y from the source's facing to this mesh's.
    pub turn: f32,
}

/// A `mesh` command's `retarget`, None without one.
pub fn mesh_retarget<'v, N: Node<'v>>(cmd: N) -> Result<Option<RetargetAsk<'v>>, String> {
    let Some(r) = cmd.get("retarget").filter(|r| !r.is_null()) else { return Ok(None) };
    let shape = "mesh retarget wants {mesh: name, bones: {source-node: node}, rest: clip, turn: radians}";
    if !r.is_map() {
        return Err(shape.into());
    }
    for (k, _) in r.entries().into_iter().flatten() {
        if !["mesh", "bones", "rest", "turn"].contains(&k.as_ref()) {
            return Err(format!("mesh retarget: no key {k:?} (mesh bones rest turn)"));
        }
    }
    let mesh = r.get("mesh").and_then(N::as_str).ok_or(shape)?;
    let bones = match r.get("bones").filter(|b| !b.is_null()) {
        None => None,
        Some(b) => {
            let mut out = Vec::new();
            for (k, v) in b.entries().ok_or("mesh retarget bones wants a map of the source's node name to this mesh's")? {
                let to = v.as_str().ok_or_else(|| format!("mesh retarget bones {k}: give a node name, not {}", v.to_json()))?;
                out.push((k, std::borrow::Cow::Owned(to.to_string())));
            }
            if out.len() > MAX_POSE_NODES {
                return Err(format!("mesh retarget: at most {MAX_POSE_NODES} bones"));
            }
            Some(out)
        }
    };
    let rest = match r.get("rest").filter(|v| !v.is_null()) {
        None => None,
        Some(v) => Some(v.as_str().ok_or("mesh retarget rest wants a clip name of the source")?),
    };
    let turn = match r.get("turn") {
        None => 0.0,
        Some(t) => t.as_f64().filter(|t| t.is_finite()).ok_or("mesh retarget turn wants radians")? as f32,
    };
    Ok(Some(RetargetAsk { mesh: mesh.into(), bones, rest: rest.map(Into::into), turn }))
}

/// `dst`'s nodes set so they move as `src`'s do at `layers` of `src`'s
/// clips (`rig::retarget`), by `dst`'s node names, for a pose.
pub fn retarget_of(dst: &crate::mesh::rig::Rig, src: &crate::mesh::rig::Rig, how: &RetargetAsk, layers: &[AnimLayer], looping: bool) -> Result<Vec<BonePose<'static>>, String> {
    let resolved = rig_layers(src, layers, looping)?;
    let rest = match &how.rest {
        None => Vec::new(),
        Some(clip) => rig_layers(src, &[AnimLayer { clip, time: 0.0, weight: 1.0, looping: None }], false).map_err(|e| format!("retarget rest: {e}"))?,
    };
    let bones: Vec<(usize, usize)> = match &how.bones {
        Some(list) => list
            .iter()
            .map(|(s, d)| {
                let s = src.node(s).ok_or_else(|| format!("retarget: {} has no node {s:?} (nodes: {})", how.mesh, some_nodes(src)))?;
                let d = dst.node(d).ok_or_else(|| format!("retarget: no node {d:?} (nodes: {})", some_nodes(dst)))?;
                Ok((s, d))
            })
            .collect::<Result<_, String>>()?,
        None => src.names.iter().enumerate().filter_map(|(s, n)| dst.node(n).map(|d| (s, d))).collect(),
    };
    if bones.is_empty() {
        return Err(format!("retarget: {} and this mesh have no node names in common: give bones (source node: node)", how.mesh));
    }
    let how = crate::mesh::rig::Retarget { bones, rest, turn: how.turn };
    Ok(crate::mesh::rig::retarget(src, &resolved, dst, &how)
        .into_iter()
        .map(|p| BonePose { node: dst.names[p.node].clone().into(), rot: p.rot, turn: p.turn, pos: p.pos, scale: p.scale })
        .collect())
}

/// `pose` as `rig`'s nodes; an unknown name is an error that lists them.
pub fn rig_pose(rig: &crate::mesh::rig::Rig, pose: &[BonePose]) -> Result<Vec<crate::mesh::rig::NodePose>, String> {
    pose.iter()
        .map(|p| match rig.node(&p.node) {
            Some(node) => Ok(crate::mesh::rig::NodePose { node, rot: p.rot, turn: p.turn, pos: p.pos, scale: p.scale }),
            None => Err(format!("pose: no node {:?} (nodes: {})", p.node, some_nodes(rig))),
        })
        .collect()
}

/// The first 40 of `rig`'s node names, for an error.
fn some_nodes(rig: &crate::mesh::rig::Rig) -> String {
    let mut known: Vec<&str> = rig.names.iter().map(String::as_str).collect();
    known.truncate(40);
    format!("{}{}", known.join(", "), if rig.names.len() > 40 { ", ..." } else { "" })
}

/// The error for `anim`, `morph` or `pose` on a mesh without a rig.
pub fn no_rig(layers: &[AnimLayer], morph: &[(&str, f32)], pose: &[BonePose]) -> String {
    if layers.is_empty() && morph.is_empty() && !pose.is_empty() {
        "pose: this mesh has no nodes (a glTF file with animations or skins)".into()
    } else if layers.is_empty() && !morph.is_empty() {
        "morph: this mesh has no morph targets".into()
    } else {
        "anim: this mesh has no animations (a glTF file with animations or skins)".into()
    }
}

/// A `mesh` command's (or mesh pick's) `loop`: true unless it says false.
pub fn mesh_looping<'v, N: Node<'v>>(cmd: N) -> Result<bool, String> {
    match cmd.get("loop") {
        None => Ok(true),
        Some(l) => l.as_bool().ok_or_else(|| "mesh loop must be true or false".to_string()),
    }
}

/// The clips of a `mesh` command's `anim`: a clip name played at `time`
/// (seconds, default 0), or a list of `[name time weight loop]` to blend
/// (the weight defaults to 1, and weights are shared out over their sum;
/// `loop`, true or false, overrides the command's for that clip).
pub fn anim_layers<'v, N: Node<'v>>(cmd: N, anim: N) -> Result<Vec<AnimLayer<'v>>, String> {
    let finite = |v: Option<N>, what: &str, d: f64| match v {
        None => Ok(d as f32),
        Some(x) => x.as_f64().filter(|x| x.is_finite()).map(|x| x as f32).ok_or(format!("anim {what} must be a number")),
    };
    if let Some(name) = anim.as_str() {
        return Ok(vec![AnimLayer { clip: name, time: finite(cmd.get("time"), "time", 0.0)?, weight: 1.0, looping: None }]);
    }
    let shape = "anim wants a clip name or a list of [name time weight loop]";
    let items = anim.items().ok_or(shape)?;
    let mut out = Vec::new();
    for item in items {
        let mut parts = item.items().ok_or(shape)?;
        let clip = parts.next().and_then(N::as_str).ok_or(shape)?;
        let time = finite(parts.next(), "time", 0.0)?;
        let weight = finite(parts.next(), "weight", 1.0)?;
        let looping = match parts.next() {
            None => None,
            Some(l) if l.is_null() => None,
            Some(l) => Some(l.as_bool().ok_or("anim: a clip's loop must be true or false")?),
        };
        if parts.next().is_some() || weight < 0.0 {
            return Err(format!("{shape} (weights 0 or more)"));
        }
        out.push(AnimLayer { clip, time, weight, looping });
    }
    if out.is_empty() || out.iter().all(|l| l.weight == 0.0) {
        return Err("anim: a blend needs a clip with a weight over 0".into());
    }
    if out.len() > 8 {
        return Err("anim: at most 8 clips in a blend".into());
    }
    Ok(out)
}

/// `layers` as the rig's own: clips by index, times wrapped around each
/// clip (or, not `looping`, held at its ends).
pub fn rig_layers(rig: &crate::mesh::rig::Rig, layers: &[AnimLayer], looping: bool) -> Result<Vec<crate::mesh::rig::Layer>, String> {
    let mut resolved = Vec::with_capacity(layers.len());
    for l in layers {
        let Some(clip) = rig.clip(l.clip) else {
            let names: Vec<&str> = rig.clips.iter().map(|c| c.name.as_str()).collect();
            return Err(format!("anim: no clip {:?} (the mesh has {})", l.clip, if names.is_empty() { "none".into() } else { names.join(", ") }));
        };
        let d = rig.clips[clip].duration;
        let time = match (d > 0.0, l.looping.unwrap_or(looping)) {
            (false, _) => 0.0,
            (true, true) => l.time.rem_euclid(d),
            (true, false) => l.time.clamp(0.0, d),
        };
        resolved.push(crate::mesh::rig::Layer { clip, time, weight: l.weight });
    }
    Ok(resolved)
}

/// The matrices of nodes `names` of `rig` posed at `layers` (rest without)
/// with `pose` set over them.
pub fn mesh_node_matrices(rig: &crate::mesh::rig::Rig, layers: Option<&[AnimLayer]>, looping: bool, pose: &[BonePose], names: &[&str]) -> Result<Vec<crate::mesh::Mat4>, String> {
    let resolved = match layers {
        Some(l) => rig_layers(rig, l, looping)?,
        None => Vec::new(),
    };
    let global = rig.globals(&resolved, &rig_pose(rig, pose)?);
    names
        .iter()
        .map(|n| match rig.node(n) {
            Some(i) => Ok(unscaled(global[i])),
            None => Err(format!("attach: no node {n:?} (nodes: {})", some_nodes(rig))),
        })
        .collect()
}

/// `m` without its scale (each axis made unit length): where a node is and
/// how it is turned. Rigs exported from Blender often scale the armature by
/// 100 (or 0.01) and their bones inherit it; a sword in a hand shouldn't.
pub(super) fn unscaled(mut m: crate::mesh::Mat4) -> crate::mesh::Mat4 {
    for c in 0..3 {
        let len = (m[c * 4] * m[c * 4] + m[c * 4 + 1] * m[c * 4 + 1] + m[c * 4 + 2] * m[c * 4 + 2]).sqrt();
        if len > 1e-12 {
            for r in 0..3 {
                m[c * 4 + r] /= len;
            }
        }
    }
    m
}

/// The answer to a mesh pick (`Textures::mesh_info`) for a mesh with rest
/// `bounds` and, when animated, `rig`.
/// `retargeted`: the pose a `retarget` in `ask` comes to (`retarget_of`),
/// which takes the place of `anim` on this mesh.
pub fn mesh_info_of(rig: Option<&crate::mesh::rig::Rig>, bounds: ([f32; 3], [f32; 3]), ask: &serde_json::Value, retargeted: Option<&[BonePose]>) -> Result<serde_json::Value, String> {
    use serde_json::{json, Value};
    // Seconds to the microsecond, not f32 noise (0.9583333 not 0.95833331346).
    let round = |x: f32| (x as f64 * 1e6).round() / 1e6;
    let anims: serde_json::Map<String, Value> = rig.map(|r| r.clips.iter().map(|c| (c.name.clone(), json!(round(c.duration)))).collect()).unwrap_or_default();
    let nodes: Vec<&str> = rig.map(|r| r.names.iter().map(String::as_str).collect()).unwrap_or_default();
    let morphs: Vec<&str> = rig.map(|r| r.morph_names()).unwrap_or_default();
    let mut out = json!({"anims": anims, "bounds": [bounds.0, bounds.1], "nodes": nodes, "morphs": morphs});
    if let Some(want) = ask.get("joints") {
        let names: Vec<&str> = want.as_array().and_then(|a| a.iter().map(Value::as_str).collect()).ok_or("pick mesh joints wants a list of node names")?;
        let rig = rig.ok_or("pick mesh joints: this mesh has no nodes (a glTF file with animations or skins)")?;
        let (layers, pose) = asked_pose(ask, retargeted)?;
        let ms = mesh_node_matrices(rig, layers.as_deref(), mesh_looping(ask)?, &pose, &names)?;
        let joints: serde_json::Map<String, Value> = names.iter().zip(ms).map(|(n, m)| (n.to_string(), json!(m.map(round)))).collect();
        out["joints"] = Value::Object(joints);
    }
    Ok(out)
}

/// The clips and pose a mesh pick `ask` poses this mesh at: its `anim`
/// and `pose`, or with a `retarget` (`retargeted`), no clips of its own and
/// the retargeted pose under `pose`.
pub fn asked_pose<'v>(ask: &'v Value, retargeted: Option<&[BonePose]>) -> Result<(Option<Vec<AnimLayer<'v>>>, Vec<BonePose<'v>>), String> {
    let pose = mesh_pose(ask)?;
    match retargeted {
        None => Ok((ask.get("anim").map(|a| anim_layers(ask, a)).transpose()?, pose)),
        Some(r) => Ok((None, r.iter().map(|p| BonePose { node: p.node.to_string().into(), ..p.clone() }).chain(pose).collect())),
    }
}

/// Mesh files read on the CPU, for where there is no GPU (`gay-engine
/// test`, a headless run): nothing is drawn, but mesh picks get the same
/// answers as on the GPU (clips, bounds, nodes, joints) and point picks
/// find meshes by their rest bounds. `read` gives `assets/<file>`.
pub struct MeshFiles<'a> {
    read: Box<AssetRead<'a>>,
    /// Hosted games' folders by id: a scoped name (`scope_prefix(id)` +
    /// name, what a `host-asset` mesh question becomes) reads from that
    /// game's `assets/`, as the GPU renderer's mounts do.
    mounts: Vec<(String, std::path::PathBuf)>,
    meshes: Vec<(String, Result<MeshFile, String>)>,
}

/// Reads `assets/<file>` (`Ok(None)`: still loading).
pub(super) type AssetRead<'a> = dyn FnMut(&str) -> Result<Option<Vec<u8>>, String> + 'a;
/// A mesh file's rest bounds, and its rig when it is animated.
pub(super) type MeshFile = (([f32; 3], [f32; 3]), Option<crate::mesh::rig::Rig>);

impl<'a> MeshFiles<'a> {
    pub fn new(read: impl FnMut(&str) -> Result<Option<Vec<u8>>, String> + 'a) -> MeshFiles<'a> {
        MeshFiles { read: Box::new(read), mounts: Vec::new(), meshes: Vec::new() }
    }

    /// The meshes of the game in folder `dir`, from its `assets/`, plus
    /// the hosted games in `mounts` (id, folder) for scoped names.
    pub fn of_dir_with_mounts(dir: &std::path::Path, mounts: Vec<(String, std::path::PathBuf)>) -> MeshFiles<'static> {
        let mut files = MeshFiles::of_dir(dir);
        files.mounts = mounts;
        files
    }

    /// The meshes of the game in folder `dir`, from its `assets/`.
    pub fn of_dir(dir: &std::path::Path) -> MeshFiles<'static> {
        let assets = dir.join("assets");
        MeshFiles::new(move |f: &str| {
            let path = assets.join(f);
            std::fs::read(&path).map(Some).map_err(|e| format!("{}: {e}", path.display()))
        })
    }

    /// The mesh named `name`, scoped or not, loaded from its game's files.
    fn load(&mut self, name: &str) -> Result<(crate::mesh::MeshData, Option<crate::mesh::rig::Rig>), String> {
        load_mesh(&mut self.read, &self.mounts, name)
    }

    fn loaded(&self, mesh: u32) -> Result<&MeshFile, String> {
        match self.meshes.get(mesh as usize) {
            Some((_, r)) => r.as_ref().map_err(Clone::clone),
            None => Err("no such mesh".into()),
        }
    }
}

/// The mesh named `name`, scoped (a hosted game's, read from its folder in
/// `mounts`) or not (read by `read`), loaded from its game's files.
fn load_mesh(read: &mut Box<AssetRead<'_>>, mounts: &[(String, std::path::PathBuf)], name: &str) -> Result<(crate::mesh::MeshData, Option<crate::mesh::rig::Rig>), String> {
    read_mesh(read, mounts, name, super::mesh_geometry::load_named)
}

/// `load` (`load_named` or `gltf_named`) on mesh `name`, scoped or not, as
/// `load_mesh` reads it.
fn read_mesh<T>(read: &mut Box<AssetRead<'_>>, mounts: &[(String, std::path::PathBuf)], name: &str, load: fn(&str, crate::mesh::Read) -> Result<T, crate::mesh::LoadError>) -> Result<T, String> {
    use super::mesh_geometry::load_message;
    match super::unscope(name) {
        Some((id, bare)) => match mounts.iter().find(|(m, _)| m == id).map(|(_, d)| d.join("assets")) {
            Some(assets) => load(bare, &mut |f: &str| {
                let path = assets.join(f);
                std::fs::read(&path).map(Some).map_err(|e| format!("{}: {e}", path.display()))
            })
            .map_err(load_message),
            // Not mounted: a built-in mesh still answers; a file mesh
            // says whose it is instead of reading the wrong folder.
            None => load(bare, &mut |_: &str| Err(format!("no hosted game {id:?} here to read mesh {bare:?} from"))).map_err(load_message),
        },
        None => load(name, &mut |f: &str| read(f)).map_err(load_message),
    }
}

impl Textures for MeshFiles<'_> {
    fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
        None
    }
    fn mesh(&mut self, name: &str) -> Result<u32, String> {
        if let Some(i) = self.meshes.iter().position(|m| m.0 == name) {
            return self.meshes[i].1.as_ref().map(|_| i as u32).map_err(Clone::clone);
        }
        let r = self.load(name).map(|(m, rig)| (m.bounds(), rig));
        self.meshes.push((name.to_string(), r));
        let i = self.meshes.len() - 1;
        self.meshes[i].1.as_ref().map(|_| i as u32).map_err(Clone::clone)
    }
    fn mesh_bounds(&mut self, mesh: u32) -> Option<([f32; 3], [f32; 3])> {
        self.loaded(mesh).ok().map(|m| m.0)
    }
    fn mesh_rigged(&mut self, mesh: u32) -> bool {
        self.loaded(mesh).map_or(true, |m| m.1.is_some())
    }
    fn posed_mesh(&mut self, mesh: u32, layers: &[AnimLayer], looping: bool, morph: &[(&str, f32)], pose: &[BonePose], _smooth: bool) -> Result<u32, String> {
        // Checked as the GPU checks it; picked by its rest bounds.
        match &self.loaded(mesh)?.1 {
            Some(rig) => {
                let resolved = rig_layers(rig, layers, looping)?;
                rig_pose(rig, pose)?;
                rig.morph_weights(&resolved, morph).map(|_| mesh)
            }
            None => Err(no_rig(layers, morph, pose)),
        }
    }
    fn retarget_pose(&mut self, dst: u32, how: &RetargetAsk, layers: &[AnimLayer], looping: bool) -> Result<Vec<BonePose<'static>>, String> {
        let src = self.mesh(&how.mesh)?;
        match (&self.loaded(dst)?.1, &self.loaded(src)?.1) {
            (Some(d), Some(s)) => retarget_of(d, s, how, layers, looping),
            (None, _) => Err("retarget: this mesh has no nodes (a glTF file with animations or skins)".into()),
            (_, None) => Err(format!("retarget: {} has no clips (a glTF file with animations)", how.mesh)),
        }
    }
    fn mesh_nodes(&mut self, mesh: u32, layers: Option<&[AnimLayer]>, looping: bool, pose: &[BonePose], names: &[&str]) -> Result<Vec<crate::mesh::Mat4>, String> {
        match &self.loaded(mesh)?.1 {
            Some(rig) => mesh_node_matrices(rig, layers, looping, pose, names),
            None => Err("attach: this mesh has no nodes to attach to (a glTF file with animations or skins)".into()),
        }
    }
    fn mesh_info(&mut self, ask: &Value) -> Result<Value, String> {
        let name = ask.get("mesh").and_then(Value::as_str).ok_or("pick mesh needs mesh: name")?;
        let id = self.mesh(name)?;
        // The rest geometry reloads the mesh by name (scoped names
        // included), only when `add` needs it: an animated ask poses from
        // the rig instead.
        let retargeted = match mesh_retarget(ask)? {
            Some(how) => {
                let layers = ask.get("anim").map(|a| anim_layers(ask, a)).transpose()?.unwrap_or_default();
                Some(self.retarget_pose(id, &how, &layers, mesh_looping(ask)?)?)
            }
            None => None,
        };
        let MeshFiles { read, mounts, meshes } = self;
        let (bounds, rig) = meshes[id as usize].1.as_ref().map_err(Clone::clone)?;
        let mut out = mesh_info_of(rig.as_ref(), *bounds, ask, retargeted.as_deref())?;
        super::mesh_geometry::add(&mut out, ask, rig.as_ref(), retargeted.as_deref(), || load_mesh(read, mounts, name).map(|m| m.0))?;
        super::mesh_geometry::add_gltf(&mut out, ask, || read_mesh(read, mounts, name, super::mesh_geometry::gltf_named))?;
        Ok(out)
    }
}

/// Textures for when there are none: sprites, fonts and meshes are unknown,
/// so only shapes and bitmap text have a size.
pub struct NoTextures;

impl Textures for NoTextures {
    fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
        None
    }
}
