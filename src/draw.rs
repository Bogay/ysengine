//! Turn view() draw commands into textured triangle batches. Commands are
//! read through `Node` (src/node.rs): JSON, or on the desktop ysc's own
//! values (src/view.rs), so a ysc view is drawn without becoming JSON.
//!
//! Commands (one map each; coordinates in logical pixels, origin top-left):
//!   {rect: [x y w h], color, fill: true, line: 2, rot: 0}
//!   {rects: [x y w h ...], colors, rots}  {circles: [x y r ...], colors}
//!   {circle: [cx cy r], color, fill: true, line: 2}
//!   {line: [x1 y1 x2 y2], color, width: 2}
//!   {poly: [[x y] ...], color, fill: true, line: 2}     (convex when filled)
//!   {text: "hi", x, y, size: 2, color, align: left|center|right}
//!   {text: "hi", font: "name", size: 24, ...}          (assets/name.ttf, size in px)
//!   {sprite: "name", x, y, w, h, rot, color,           (assets/name.png)
//!    region: "run-1", flip-x, flip-y, pivot: [px py],  (assets/name.atlas.json)
//!    fit: true,     keep the image's shape inside w x h, centred in that box
//!    slice: [l t r b], slice-mode: stretch|tile,   nine-slice (sprite_pieces)
//!    repeat: true|x|y, offset: [u v]}   tile the image across w x h
//!   {sprites: [x y w h ...], sprite: "name", colors, rots, regions,
//!    color, rot, region, pivot, flip-x, flip-y, filter}  (Builder::sprites)
//!   {tilemap: [[i ...] ...], sheet: "name", tile: [tw th],   (one batch)
//!    size: [w h], x, y, color}     cells: sheet index, region name,
//!                                   [col row] in sheet tiles, or nil;
//!                                   [col row flip] and {region: name, flip}
//!                                   flip a cell (1 X, 2 Y, 3 both)
//!   {group: [cmd ...], x, y, scale, rot, origin: [ox oy]}
//!     draws its commands moved by (x, y), scaled by `scale` (a number or
//!     [sx sy]) and rotated by `rot` radians around `origin`. Groups nest.
//!     `clip: [x y w h]` (in the group's parent coordinates, like its x y)
//!     keeps its commands inside the screen box of that rect; nested clips
//!     intersect. A clipped group holding 3D commands gets its own 3D pass
//!     (camera, light, depth) drawn into the clip rect.
//!   {post: "shader", params: {...}}
//!     after the frame is drawn, runs a `defshader` shader over all of it
//!     (`sample(uv)` reads the frame). Several run in view order. A `post`
//!     among a group's own commands covers only that group: the group is
//!     drawn into a frame of its own (`Layer`), its posts run over that, and
//!     the result is drawn where the group stands. Inside a `canvas`, a post
//!     covers the canvas.
//!   {camera3d: [x y z], target: [x y z], up, fov: 60, near, far, ortho: h}
//!   {light3d: [dx dy dz], color, ambient, shadows}  (a sun shining along [dx dy dz])
//!   {light3d: true, pos: [x y z], color, range: 5, energy: 1}  (a point light)
//!   camera3d's `fog: {color, near, far}`: linear fog by distance
//!   {mesh: "name", pos: [x y z], rot, scale, color, unlit: true, matrix}
//!     3D, see src/mesh.rs. 2D commands before the first 3D command draw
//!     behind the 3D scene; the ones after it draw on top (a HUD).
//!   {viewport: id, rect: [x y w h], camera: {x y zoom}, camera3d, input}
//!     a hosted game's last view (src/host.rs), fitted into the rect.
//!   {particles: "name", t, seed, x, y, rot, scale, with: {param: v}, path, burst, rate, until}
//!     the live particles of particles/<name>.yaml, `t` seconds after it
//!     started (crates/gay-particles); drawn as rects, circles or sprites.
//!   {group: [...], ambient: color}   a lit group: what it draws is lit by
//!     `ambient` plus every `light2d` inside it (LightSet)
//!   {light2d: [x y], radius: 100, color, energy: 1, cone, rot, soft: 0.2, height, shadows, penumbra}
//!     a point light, or with `cone` (its width in radians) a cone pointing
//!     along `rot`; `unlit: true` on a command in a lit group skips lights,
//!     `occluder: true` makes its outline block them (LightSet::edges).
//!     `normal: name` on a sprite, sprites or tilemap in one names its
//!     normal map (Batch::normal), lit from the lights' `height`.
//! Colors: "#rgb", "#rrggbb", "#rrggbbaa", a few names, or [r g b a] in 0..1.
//! `blend: add` on any command (or group) adds instead of covering (Blend).
//!
//! Any command may carry `id: "name"`. Drawing ignores it; picking
//! (`pick_view`) uses it: the `pick` effect asks which ids are under a point.

use crate::node::{fixed, nums, Node};
use bytemuck::{Pod, Zeroable};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

/// How the logical canvas fills the window (`scale` in config).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Scaling {
    /// As large as fits, aspect kept, letterboxed.
    #[default]
    Fit,
    /// The largest whole multiple that fits (pixel-perfect), letterboxed.
    /// Falls back to `Fit` when the window is smaller than the canvas.
    Integer,
    /// Fills the window, aspect not kept.
    Stretch,
}

impl Scaling {
    pub fn parse(s: &str) -> Option<Scaling> {
        match s {
            "fit" => Some(Scaling::Fit),
            "integer" | "pixel" | "pixel-perfect" => Some(Scaling::Integer),
            "stretch" => Some(Scaling::Stretch),
            _ => None,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Vertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

/// The name of the built-in `post` step that makes bright parts glow.
pub const BLOOM: &str = "bloom";

/// The shader id `posts` holds for the built-in bloom step (gpu.rs
/// `bloom_pass`): params 0 threshold, 1 strength, 2 radius. Built-in post
/// steps take ids from the top, so they never meet a defshader's.
pub const BLOOM_POST: u32 = u32::MAX;

/// The name of the built-in `post` step that brings colours past white
/// (an `hdr` frame's) back into range.
pub const TONEMAP: &str = "tonemap";

/// The shader id `posts` holds for the built-in tone map: param 0 exposure.
pub const TONEMAP_POST: u32 = u32::MAX - 1;

/// The built-in post steps: name, id, and each param's name, default,
/// least and most.
type BuiltinParam = (&'static str, f32, f32, f32);
const BUILTIN_POSTS: [(&str, u32, &[BuiltinParam]); 2] = [
    (BLOOM, BLOOM_POST, &[("threshold", 0.8, 0.0, 1.0), ("strength", 0.8, 0.0, 10.0), ("radius", 1.0, 0.0, 1.0)]),
    (TONEMAP, TONEMAP_POST, &[("exposure", 1.0, 0.0, 100.0)]),
];

/// A built-in post step's params (`BUILTIN_POSTS`), with defaults, and a
/// message for any that are unknown or not numbers (those keep their default).
fn builtin_params<'v, N: Node<'v>>(cmd: N, name: &str, keys: &[BuiltinParam]) -> ([f32; MAX_PARAMS], Result<(), String>) {
    let mut p = [0.0; MAX_PARAMS];
    for (i, k) in keys.iter().enumerate() {
        p[i] = k.1;
    }
    let mut bad = Vec::new();
    if let Some(given) = cmd.get("params") {
        match given.entries() {
            None => bad.push("params should be a map".to_string()),
            Some(entries) => {
                for (k, v) in entries {
                    let Some((i, &(_, _, lo, hi))) = keys.iter().enumerate().find(|(_, p)| p.0 == &*k) else {
                        let names: Vec<&str> = keys.iter().map(|p| p.0).collect();
                        bad.push(format!("unknown param {k} ({name} takes {})", names.join(", ")));
                        continue;
                    };
                    match v.as_f64().filter(|x| x.is_finite()) {
                        Some(x) => p[i] = (x as f32).clamp(lo, hi),
                        None => bad.push(format!("{k} should be a number")),
                    }
                }
            }
        }
    }
    let problem = if bad.is_empty() { Ok(()) } else { Err(format!("post {name}: {}", bad.join("; "))) };
    (p, problem)
}

pub struct Batch {
    pub texture: u32,
    /// Pipeline index: 0 is the built-in shader, others come from `defshader`.
    pub shader: u32,
    /// Values for the shader's parameters, in the order the shader lists them.
    pub params: [f32; MAX_PARAMS],
    pub verts: Vec<Vertex>,
    /// Scissor box x0 y0 x1 y1 in logical pixels (None: the whole target).
    pub clip: Option<[f32; 4]>,
    /// Sample the texture smoothly (bilinear, with mipmaps) instead of
    /// nearest: `filter: linear` on a sprite or tilemap, or in `config()`.
    pub linear: bool,
    /// How the batch mixes with what is under it (`blend:`).
    pub blend: Blend,
    /// Particles the GPU works out (src/particles_gpu.rs) instead of
    /// `verts`, which is then empty.
    pub particles: Option<Box<ParticleDraw>>,
    /// Lit by this entry of `Builder::lights` (drawn in a lit group), or
    /// None: unlit.
    pub lit: Option<u32>,
    /// A lit batch's normal map (`normal:` on a sprite, sprites or
    /// tilemap): a texture laid out like `texture`, whose colours are
    /// surface directions the lights shade by. None: lit flat.
    pub normal: Option<u32>,
    /// The images its shader reads by name (`image("glow" uv)`), in the
    /// shader's slots; 0: none (reads clear).
    pub images: [u32; IMAGE_SLOTS],
}

/// Most images one shader reads by name (`image("name" uv)`).
pub const IMAGE_SLOTS: usize = 4;

/// A `post` pass: its shader, params and the images it reads (see `Batch`).
pub type Post = (u32, [f32; MAX_PARAMS], [u32; IMAGE_SLOTS]);

/// Most `light2d` lights one frame can have: the size of the renderer's
/// light array (src/gpu.rs). Lights past it are left out, with a message.
pub const MAX_LIGHTS: usize = 128;

/// A `light2d` command, in logical canvas pixels after group transforms
/// and with its colour in linear light (times `energy`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light2d {
    pub pos: [f32; 2],
    pub radius: f32,
    pub color: [f32; 3],
    /// The way a cone points (a unit vector; [1 0] for a point light).
    pub dir: [f32; 2],
    /// Cosines of the cone's half width and of where its soft edge starts:
    /// fully lit where the angle's cosine is above the second, dark below
    /// the first. A point light has [-2 -1] (always lit).
    pub cone: [f32; 2],
    /// How far above the canvas the light is, in pixels: only normal-mapped
    /// sprites use it (the lower, the more their bumps catch it sideways).
    pub height: f32,
    /// Whether its group's occluders cast shadows from it (`shadows`).
    pub shadows: bool,
    /// How wide the lamp is, in pixels (`penumbra`): 0 casts hard shadows,
    /// wider lamps soft edges that widen away from the occluder.
    pub penumbra: f32,
}

/// Most occluder edges one frame can have (the renderer's edge texture,
/// src/gpu.rs). Edges past it are left out, with a message.
pub const MAX_EDGES: usize = 4096;

/// The lights of one lit group (`group` with `ambient`): what it draws is
/// multiplied by `ambient` plus the sum of `lights` at each pixel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LightSet {
    /// Linear RGB.
    pub ambient: [f32; 3],
    pub lights: Vec<Light2d>,
    /// The outlines of its `occluder: true` commands, in logical canvas
    /// pixels: [ax ay bx by] each, one-sided. An edge blocks a light only
    /// when the light is on its left (the side of a closed outline's
    /// inside, see `closed_edges`), so an occluder's own body stays lit
    /// and its shadow starts at its far side. Open lines have both
    /// directions.
    pub edges: Vec<[f32; 4]>,
}

/// One output block of a `{particles ...}` command, drawn on the GPU: its
/// program (`gay_particles::gpu::program`) and how many quad instances.
#[derive(Clone, Debug, PartialEq)]
pub struct ParticleDraw {
    pub words: Vec<u32>,
    pub count: u32,
}

/// What the renderer gives `Builder` to draw a `{particles ...}` command on
/// the GPU (`Textures::particle_plan`).
pub struct ParticlePlan {
    pub sys: std::sync::Arc<gay_particles::Sys>,
    pub inst: gay_particles::Instance,
    pub runs: Vec<gay_particles::eval::Run>,
    pub quality: f64,
}

/// How a draw command mixes with what is already drawn: `blend: alpha` (the
/// default, normal see-through) or `blend: add` (adds its colour, scaled by
/// its alpha: glows, sparks, light).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Blend {
    #[default]
    Alpha,
    Add,
    /// The renderer's own (never a command's `blend:`), for frames of their
    /// own (`Layer`), whose colours are already multiplied by their alpha:
    /// `Copy` writes what the shader returns as it is (a post pass inside a
    /// layer), `Over` draws a layer over what is below, `Plus` adds one
    /// (a group with `blend: add`, or bloom's glow) and keeps the alpha.
    Copy,
    Over,
    Plus,
}

impl Blend {
    /// Every blend mode a command can name, in pipeline order (see
    /// `index`). The renderer makes the others' pipelines when it needs them.
    pub const ALL: [Blend; 2] = [Blend::Alpha, Blend::Add];

    /// Which of a shader's pipelines draws this blend.
    pub fn index(self) -> usize {
        self as usize
    }

    /// A command's `blend:`, or None when it has none.
    pub fn of<'a, N: Node<'a>>(cmd: N) -> Result<Option<Blend>, String> {
        match cmd.get("blend").filter(|b| !b.is_null()) {
            None => Ok(None),
            Some(b) => match b.as_str() {
                Some("alpha") => Ok(Some(Blend::Alpha)),
                Some("add") => Ok(Some(Blend::Add)),
                _ => Err(format!("blend is alpha or add, not {}", b.to_json())),
            },
        }
    }
}

/// Floats a draw's shader parameters can take: with the lit groups' 8 after
/// them, one 256-byte uniform slot (`gpu::PARAMS_SIZE`).
pub const MAX_PARAMS: usize = 56;

/// One parameter of a `defshader` shader, and where its floats go in a
/// batch's `params` (laid out by `gpu::compile_shaders` as WGSL lays out the
/// uniform struct).
#[derive(Clone, Debug, PartialEq)]
pub struct ShaderParam {
    pub name: String,
    /// Floats per value: 1 for a float, 2 to 4 for vec2 to vec4.
    pub width: usize,
    /// How many values in an array param; 0 for a single value.
    pub len: usize,
    /// Where its first float goes in `params`.
    pub offset: usize,
}

impl ShaderParam {
    /// What the parameter takes, for messages: "a number", "[x y]", ...
    fn wants(&self) -> String {
        let one = match self.width {
            1 => "a number",
            2 => "[x y]",
            3 => "[x y z]",
            _ => "[x y z w]",
        };
        match (self.len, self.width) {
            (0, _) => one.to_string(),
            (n, 1) => format!("a list of up to {n} numbers"),
            (n, _) => format!("a list of up to {n} {one}"),
        }
    }

    /// Write a draw command's value for this parameter into `params`.
    /// Floats of an array param go one after another; vectors one per vec4.
    pub fn fill<'v, N: Node<'v>>(&self, v: N, params: &mut [f32; MAX_PARAMS]) -> Result<(), String> {
        let bad = || format!("param {} needs {}, not {}", self.name, self.wants(), v.to_json());
        let one = |x: N, at: usize, params: &mut [f32; MAX_PARAMS]| -> Option<()> {
            if self.width == 1 {
                params[at] = x.as_f64()? as f32;
                return Some(());
            }
            if x.len()? != self.width {
                return None;
            }
            for (i, c) in x.items()?.enumerate() {
                params[at + i] = c.as_f64()? as f32;
            }
            Some(())
        };
        if self.len == 0 {
            return one(v, self.offset, params).ok_or_else(bad);
        }
        if v.len().is_none_or(|n| n > self.len) {
            return Err(bad());
        }
        let stride = if self.width == 1 { 1 } else { 4 };
        for (i, x) in v.items().into_iter().flatten().enumerate() {
            one(x, self.offset + i * stride, params).ok_or_else(bad)?;
        }
        Ok(())
    }
}

/// Texture 0 is the built-in atlas: 8x8 font glyphs (16x8 grid) plus a white
/// block used for untextured shapes.
pub const ATLAS_W: u32 = 128;
pub const ATLAS_H: u32 = 72;
const WHITE_UV: [f32; 2] = [4.0 / ATLAS_W as f32, 68.0 / ATLAS_H as f32];

pub fn font_atlas() -> Vec<u8> {
    let mut px = vec![0u8; (ATLAS_W * ATLAS_H * 4) as usize];
    for (c, glyph) in font8x8::legacy::BASIC_LEGACY.iter().enumerate() {
        let (gx, gy) = ((c % 16) as u32 * 8, (c / 16) as u32 * 8);
        for (row, bits) in glyph.iter().enumerate() {
            for col in 0..8u32 {
                if bits & (1 << col) != 0 {
                    let i = (((gy + row as u32) * ATLAS_W + gx + col) * 4) as usize;
                    px[i..i + 4].copy_from_slice(&[255; 4]);
                }
            }
        }
    }
    for y in 64..72 {
        for x in 0..8 {
            let i = ((y * ATLAS_W + x) * 4) as usize;
            px[i..i + 4].copy_from_slice(&[255; 4]);
        }
    }
    px
}

/// Parse a color (sRGB, as written by the game) into linear RGBA for the GPU.
/// A `camera3d` command's `fog: {color near far}` (linear RGB; `near`
/// default 0, `far` default the camera's `far`, `color` default black).
/// Absent, nil or false: no fog.
fn parse_fog<'a, N: Node<'a>>(cmd: N, cam_far: f32) -> Result<Option<crate::mesh::Fog>, String> {
    let Some(f) = cmd.get("fog") else { return Ok(None) };
    if f.is_null() || f.as_bool() == Some(false) {
        return Ok(None);
    }
    if !f.is_map() {
        return Err(format!("camera3d fog needs {{color near far}}, not {}", f.to_json()));
    }
    let n = |k: &str, d: f32| match f.get(k) {
        None => Ok(d),
        Some(v) => v.as_f64().filter(|x| x.is_finite()).map(|x| x as f32).ok_or(format!("camera3d fog {k} needs a number, not {}", v.to_json())),
    };
    let (near, far) = (n("near", 0.0)?, n("far", cam_far)?);
    if !(near >= 0.0 && far > near) {
        return Err("camera3d fog needs 0 <= near < far".into());
    }
    let color = match f.get("color") {
        None => [0.0; 3],
        Some(v) => parse_color(v).map(|c| [c[0], c[1], c[2]]).ok_or(format!("camera3d fog: bad color {}", v.to_json()))?,
    };
    Ok(Some(crate::mesh::Fog { color, near, far }))
}

pub fn parse_color<'a, N: Node<'a>>(v: N) -> Option<[f32; 4]> {
    let lin = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    parse_srgb(v).map(|[r, g, b, a]| [lin(r), lin(g), lin(b), a])
}

fn parse_srgb<'a, N: Node<'a>>(v: N) -> Option<[f32; 4]> {
    if let Some(s) = v.as_str() {
            let named = match s {
                "white" => Some([1.0, 1.0, 1.0, 1.0]),
                "black" => Some([0.0, 0.0, 0.0, 1.0]),
                "red" => Some([0.9, 0.2, 0.2, 1.0]),
                "green" => Some([0.2, 0.8, 0.3, 1.0]),
                "blue" => Some([0.25, 0.45, 0.95, 1.0]),
                "yellow" => Some([0.95, 0.85, 0.2, 1.0]),
                "gray" | "grey" => Some([0.5, 0.5, 0.5, 1.0]),
                "transparent" => Some([0.0; 4]),
                _ => None,
            };
            if named.is_some() {
                return named;
            }
            let h = s.strip_prefix('#')?;
            let hex = |s: &str| u8::from_str_radix(s, 16).ok().map(|b| b as f32 / 255.0);
            match h.len() {
                3 | 4 => {
                    let c: Vec<f32> = h
                        .chars()
                        .map(|c| hex(&format!("{c}{c}")))
                        .collect::<Option<_>>()?;
                    Some([c[0], c[1], c[2], *c.get(3).unwrap_or(&1.0)])
                }
                6 | 8 => Some([
                    hex(&h[0..2])?,
                    hex(&h[2..4])?,
                    hex(&h[4..6])?,
                    if h.len() == 8 { hex(&h[6..8])? } else { 1.0 },
                ]),
                _ => None,
            }
    } else if v.len()? >= 3 {
        let mut it = v.items()?.map(|x| x.as_f64().map(|x| x as f32));
        Some([it.next()??, it.next()??, it.next()??, it.next().flatten().unwrap_or(1.0)])
    } else {
        None
    }
}

/// The flat number list of a batch command (`rects`, `circles`): `per`
/// numbers for each item, all of them numbers.
fn batch_nums<'a, N: Node<'a>>(v: N, per: usize, what: &str) -> Result<Vec<f32>, String> {
    let (Some(n), Some(a)) = (v.len(), v.items()) else { return Err(format!("{what} needs a flat list of numbers")) };
    if n % per != 0 {
        return Err(format!("{what} needs {per} numbers per item, got {n} numbers"));
    }
    a.map(|x| x.as_f64().map(|x| x as f32).ok_or_else(|| format!("{what}: {} is not a number", x.to_json()))).collect()
}

/// The points of a flat list `[x0 y0 x1 y1 ...]` (a list whose first item
/// is a number): None for any other list. One vector for a whole shape, where
/// `[[x y] ...]` costs one per point.
fn flat_points<'a, N: Node<'a>>(v: N, what: &str) -> Option<Result<Vec<[f32; 2]>, String>> {
    v.items()?.next()?.as_f64()?;
    let n = v.len()?;
    if n % 2 != 0 {
        return Some(Err(format!("{what} needs x y pairs of numbers, got {n} numbers")));
    }
    Some(batch_nums(v, 2, what).map(|a| a.chunks_exact(2).map(|q| [q[0], q[1]]).collect()))
}

/// A `poly`'s points: flat, or `[[x y] ...]` (skipping what isn't a point).
fn poly_points<'a, N: Node<'a>>(v: N) -> Result<Vec<[f32; 2]>, String> {
    match flat_points(v, "poly") {
        Some(r) => r,
        None => Ok(v.items().into_iter().flatten().filter_map(|q| fixed(Some(q))).collect()),
    }
}

/// A `polyline`'s points: flat, or `[[x y] ...]`, every one a point.
fn line_points<'a, N: Node<'a>>(v: N, what: &str) -> Result<Vec<[f32; 2]>, String> {
    if let Some(r) = flat_points(v, what) {
        return r;
    }
    let Some(items) = v.items() else { return Err(format!("{what} needs [x0 y0 x1 y1 ...] or [[x y] ...]")) };
    items.map(|q| fixed(Some(q)).ok_or_else(|| format!("{what}: {} is not [x y]", q.to_json()))).collect()
}

/// A polyline's `joint`, `cap` and `closed`.
fn line_style<'a, N: Node<'a>>(cmd: N, what: &str) -> Result<(Joint, Cap, bool), String> {
    let joint = match cmd.get("joint").filter(|j| !j.is_null()).map(|j| j.as_str()) {
        None | Some(Some("miter")) => Joint::Miter,
        Some(Some("round")) => Joint::Round,
        Some(Some("bevel")) => Joint::Bevel,
        Some(_) => return Err(format!("{what} joint is miter, round or bevel, not {}", cmd.get("joint").unwrap().to_json())),
    };
    let cap = match cmd.get("cap").filter(|j| !j.is_null()).map(|j| j.as_str()) {
        None | Some(Some("butt")) => Cap::Butt,
        Some(Some("square")) => Cap::Square,
        Some(Some("round")) => Cap::Round,
        Some(_) => return Err(format!("{what} cap is butt, square or round, not {}", cmd.get("cap").unwrap().to_json())),
    };
    Ok((joint, cap, cmd.get("closed").and_then(N::as_bool).unwrap_or(false)))
}

/// A batch command's `colors`: one color per item, or None to use `color`.
fn batch_colors<'a, N: Node<'a>>(cmd: N, what: &str) -> Result<Option<Vec<[f32; 4]>>, String> {
    let Some(cs) = cmd.get("colors").filter(|c| !c.is_null()) else { return Ok(None) };
    let (Some(len), Some(cs)) = (cs.len(), cs.items()) else { return Err(format!("{what}: colors needs a list")) };
    let per = if matches!(what, "circles" | "meshes" | "billboards") { 3 } else { 4 };
    let n = cmd.get(what).and_then(N::len).map_or(0, |len| len / per);
    if len != n {
        return Err(format!("{what}: {n} items but {len} colors"));
    }
    cs.map(|c| parse_color(c).ok_or_else(|| format!("{what}: bad color {}", c.to_json()))).collect::<Result<_, _>>().map(Some)
}

/// A batch command's `rots`: one turn (radians) per item, or None to use `rot`.
fn batch_rots<'a, N: Node<'a>>(cmd: N, n: usize, what: &str) -> Result<Option<Vec<f32>>, String> {
    batch_each(cmd, "rots", n, what)
}

/// A batch command's per-item numbers under `key` (`rots`, `ws`): one per
/// item, or None when not given.
fn batch_each<'a, N: Node<'a>>(cmd: N, key: &str, n: usize, what: &str) -> Result<Option<Vec<f32>>, String> {
    Ok(batch_spread(cmd, key, n, &[1], what)?.map(|(v, _)| v))
}

/// A batch command's flat per-item numbers under `key`, with as many numbers
/// for each item as one of `per` (`rots` on `meshes`: a yaw, [x y z] or a
/// quaternion): the numbers and how many each item has. None when not given.
fn batch_spread<'a, N: Node<'a>>(cmd: N, key: &str, n: usize, per: &[usize], what: &str) -> Result<Option<(Vec<f32>, usize)>, String> {
    let Some(v) = cmd.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
    let r = batch_nums(v, 1, &format!("{what} {key}"))?;
    match per.iter().find(|&&k| r.len() == k * n) {
        Some(&k) => Ok(Some((r, k))),
        None if per.len() == 1 => Err(format!("{what}: {n} items but {} {key}", r.len())),
        None => {
            let each: Vec<String> = per.iter().map(|k| k.to_string()).collect();
            Err(format!("{what}: {n} items but {} numbers in {key} ({} each)", r.len(), each.join(" or ")))
        }
    }
}

/// A billboard's shared `pivot` (default the middle), `lock: y` and `flip-x`.
fn billboard_keys<'a, N: Node<'a>>(cmd: N, what: &str) -> Result<([f32; 2], bool, bool), String> {
    let pivot = match cmd.get("pivot").filter(|p| !p.is_null()) {
        None => [0.5, 0.5],
        Some(p) => fixed(Some(p)).ok_or(format!("{what} pivot needs [px py]"))?,
    };
    let lock_y = match cmd.get("lock") {
        None => false,
        Some(l) if l.is_null() => false,
        Some(l) if l.as_str() == Some("y") => true,
        Some(l) => return Err(format!("{what} lock needs \"y\", not {}", l.to_json())),
    };
    Ok((pivot, lock_y, cmd.get("flip-x").and_then(N::as_bool).unwrap_or(false)))
}

/// `unlit: true` on a command: drawn without the lit group's lights.
fn unlit<'a, N: Node<'a>>(cmd: N) -> bool {
    cmd.get("unlit").and_then(N::as_bool).unwrap_or(false)
}

fn num<'a, N: Node<'a>>(cmd: N, k: &str, d: f32) -> f32 {
    cmd.get(k).and_then(N::as_f64).map(|x| x as f32).unwrap_or(d)
}

pub use crate::atlas::{parse_atlas, Region};

/// A glyph of a TTF font, as `Textures::glyph` returns it.
pub struct Glyph {
    /// Horizontal advance for a 1px em.
    pub advance: f32,
    /// None for blank glyphs such as space.
    pub image: Option<GlyphImage>,
}

#[derive(Clone, Copy)]
pub struct GlyphImage {
    pub texture: u32,
    /// u0 v0 u1 v1 in the texture.
    pub uv: [f32; 4],
    /// Top-left relative to the pen on the baseline, in physical pixels.
    pub offset: [f32; 2],
    /// Width and height in physical pixels.
    pub size: [f32; 2],
}

/// Looks up (texture id, width, height) for a sprite name.
pub trait Textures {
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
    /// What a `{particles ...}` command (its name already scoped) has alive
    /// now and at `times` (`gay_particles::Library::info`), with `"ms"`, the
    /// time one evaluation of it took where the renderer can tell: the
    /// answer to a `{"pick" "particles"}` effect (`host-particles`).
    fn particle_info(&mut self, _cmd: &Value, _times: &[f64]) -> Result<Value, String> {
        Err("no particle systems here".into())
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
    /// The image mesh `mesh` (from `mesh()`) brings from its file (its
    /// materials' base colour textures), drawn when a draw names no
    /// `texture`: (image name for `sprite`, whether it may repeat).
    fn mesh_texture(&mut self, _mesh: u32) -> Option<(String, bool)> {
        None
    }
    /// Mesh `mesh` (from `mesh()`) posed at the blend of `layers` of its
    /// animation clips (at rest without any), with morph target weights
    /// `morph` set by name, as a mesh id for this frame: an `anim` or
    /// `morph` mesh draw. With `looping` times wrap around each clip, else
    /// they stop at its ends.
    fn posed_mesh(&mut self, _mesh: u32, _layers: &[AnimLayer], _looping: bool, _morph: &[(&str, f32)]) -> Result<u32, String> {
        Err("animated meshes need the GPU renderer".into())
    }
    /// The matrices of the nodes `names` of mesh `mesh` (from `mesh()`),
    /// posed as `posed_mesh` poses it (at rest without `layers`), in the
    /// mesh's own space: where `attach` hangs things.
    fn mesh_nodes(&mut self, _mesh: u32, _layers: Option<&[AnimLayer]>, _looping: bool, _names: &[&str]) -> Result<Vec<crate::mesh::Mat4>, String> {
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
    /// hashes? Either way it counts as used this frame (`canvas_draw`).
    fn canvas_fresh(&mut self, _name: &str, _size: (u32, u32), _key: u64) -> bool {
        true
    }
    /// Draw the commands `cmds` (a list) into canvas `name` (scoped) of
    /// `size` pixels over `background` (linear RGBA), so `sprite(name)` finds
    /// it, and remember `key` (`canvas_fresh`). Returns what could not be drawn.
    #[allow(clippy::too_many_arguments)]
    fn canvas_draw(&mut self, _name: &str, _size: (u32, u32), _background: [f32; 4], _cmds: &Value, _scope: &str, _linear: bool, _key: u64) -> Vec<String> {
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

/// The error for `anim` or `morph` on a mesh without a rig.
pub fn no_rig(layers: &[AnimLayer], morph: &[(&str, f32)]) -> String {
    if layers.is_empty() && !morph.is_empty() {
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

/// The matrices of nodes `names` of `rig` posed at `layers` (rest without).
pub fn mesh_node_matrices(rig: &crate::mesh::rig::Rig, layers: Option<&[AnimLayer]>, looping: bool, names: &[&str]) -> Result<Vec<crate::mesh::Mat4>, String> {
    let resolved = match layers {
        Some(l) => rig_layers(rig, l, looping)?,
        None => Vec::new(),
    };
    let global = rig.globals(&resolved);
    names
        .iter()
        .map(|n| match rig.node(n) {
            Some(i) => Ok(unscaled(global[i])),
            None => {
                let mut known: Vec<&str> = rig.names.iter().map(String::as_str).collect();
                known.truncate(40);
                Err(format!("attach: no node {n:?} (nodes: {}{})", known.join(", "), if rig.names.len() > 40 { ", ..." } else { "" }))
            }
        })
        .collect()
}

/// `m` without its scale (each axis made unit length): where a node is and
/// how it is turned. Rigs exported from Blender often scale the armature by
/// 100 (or 0.01) and their bones inherit it; a sword in a hand shouldn't.
fn unscaled(mut m: crate::mesh::Mat4) -> crate::mesh::Mat4 {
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
pub fn mesh_info_of(rig: Option<&crate::mesh::rig::Rig>, bounds: ([f32; 3], [f32; 3]), ask: &serde_json::Value) -> Result<serde_json::Value, String> {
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
        let layers = ask.get("anim").map(|a| anim_layers(ask, a)).transpose()?;
        let ms = mesh_node_matrices(rig, layers.as_deref(), mesh_looping(ask)?, &names)?;
        let joints: serde_json::Map<String, Value> = names.iter().zip(ms).map(|(n, m)| (n.to_string(), json!(m.map(round)))).collect();
        out["joints"] = Value::Object(joints);
    }
    Ok(out)
}

/// Mesh files read on the CPU, for where there is no GPU (`gay-engine
/// test`, a headless run): nothing is drawn, but mesh picks get the same
/// answers as on the GPU (clips, bounds, nodes, joints) and point picks
/// find meshes by their rest bounds. `read` gives `assets/<file>`.
pub struct MeshFiles<'a> {
    read: Box<AssetRead<'a>>,
    meshes: Vec<(String, Result<MeshFile, String>)>,
}

/// Reads `assets/<file>` (`Ok(None)`: still loading).
type AssetRead<'a> = dyn FnMut(&str) -> Result<Option<Vec<u8>>, String> + 'a;
/// A mesh file's rest bounds, and its rig when it is animated.
type MeshFile = (([f32; 3], [f32; 3]), Option<crate::mesh::rig::Rig>);

impl<'a> MeshFiles<'a> {
    pub fn new(read: impl FnMut(&str) -> Result<Option<Vec<u8>>, String> + 'a) -> MeshFiles<'a> {
        MeshFiles { read: Box::new(read), meshes: Vec::new() }
    }

    /// The meshes of the game in folder `dir`, from its `assets/`.
    pub fn of_dir(dir: &std::path::Path) -> MeshFiles<'static> {
        let assets = dir.join("assets");
        MeshFiles::new(move |f: &str| {
            let path = assets.join(f);
            std::fs::read(&path).map(Some).map_err(|e| format!("{}: {e}", path.display()))
        })
    }

    fn loaded(&self, mesh: u32) -> Result<&MeshFile, String> {
        match self.meshes.get(mesh as usize) {
            Some((_, r)) => r.as_ref().map_err(Clone::clone),
            None => Err("no such mesh".into()),
        }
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
        let r = match crate::mesh::builtin(name) {
            Some(m) => Ok((m.bounds(), None)),
            None => {
                let has_ext = ["glb", "gltf", "obj"].iter().any(|e| name.to_ascii_lowercase().ends_with(&format!(".{e}")));
                let files: Vec<String> = if has_ext { vec![name.to_string()] } else { ["glb", "gltf", "obj"].map(|e| format!("{name}.{e}")).to_vec() };
                let read = &mut self.read;
                let mut r = Err(format!("no mesh {name:?}: not built in, and no assets/{}", files.join(" or assets/")));
                for f in &files {
                    if read(f).is_err() && !has_ext {
                        continue;
                    }
                    r = match crate::mesh::load_rigged(f, &mut |x: &str| read(x)) {
                        Ok((m, rig)) => Ok((m.bounds(), rig)),
                        Err(crate::mesh::LoadError::Pending(p)) => Err(format!("assets/{p} is still loading")),
                        Err(crate::mesh::LoadError::Bad(e)) => Err(e),
                    };
                    break;
                }
                r
            }
        };
        self.meshes.push((name.to_string(), r));
        let i = self.meshes.len() - 1;
        self.meshes[i].1.as_ref().map(|_| i as u32).map_err(Clone::clone)
    }
    fn mesh_bounds(&mut self, mesh: u32) -> Option<([f32; 3], [f32; 3])> {
        self.loaded(mesh).ok().map(|m| m.0)
    }
    fn posed_mesh(&mut self, mesh: u32, layers: &[AnimLayer], looping: bool, morph: &[(&str, f32)]) -> Result<u32, String> {
        // Checked as the GPU checks it; picked by its rest bounds.
        match &self.loaded(mesh)?.1 {
            Some(rig) => {
                let resolved = rig_layers(rig, layers, looping)?;
                rig.morph_weights(&resolved, morph).map(|_| mesh)
            }
            None => Err(no_rig(layers, morph)),
        }
    }
    fn mesh_nodes(&mut self, mesh: u32, layers: Option<&[AnimLayer]>, looping: bool, names: &[&str]) -> Result<Vec<crate::mesh::Mat4>, String> {
        match &self.loaded(mesh)?.1 {
            Some(rig) => mesh_node_matrices(rig, layers, looping, names),
            None => Err("attach: this mesh has no nodes to attach to (a glTF file with animations or skins)".into()),
        }
    }
    fn mesh_info(&mut self, ask: &Value) -> Result<Value, String> {
        let name = ask.get("mesh").and_then(Value::as_str).ok_or("pick mesh needs mesh: name")?;
        let id = self.mesh(name)?;
        let (bounds, rig) = self.loaded(id)?;
        mesh_info_of(rig.as_ref(), *bounds, ask)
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

/// One `mesh` command, ready to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Draw3d {
    pub mesh: u32,
    pub model: crate::mesh::Mat4,
    /// Linear RGBA multiplied into the mesh's own colours.
    pub tint: [f32; 4],
    pub unlit: bool,
    /// The texture drawn (1: plain white), smooth or nearest, and the part
    /// of it the mesh's uvs span: u offset, v offset, u scale, v scale.
    pub texture: u32,
    pub linear: bool,
    pub uv_rect: [f32; 4],
    /// `repeat`: the texture wraps around (rather than taking its edge
    /// pixels) outside 0..1 along x, y. Never with an atlas `region`.
    pub repeat: [bool; 2],
    /// `offset`, in uvs (the command's image pixels over the image's size):
    /// added to the mesh's uvs before `uv_rect` places them.
    pub uv_offset: [f32; 2],
    /// A `billboard`: the mesh is a quad turned to the camera when drawn.
    pub billboard: Option<Billboard>,
    /// The `meshes` or `billboards` command it came from (counted from 1 in
    /// a frame), 0 for a single `mesh` or `billboard`: an opaque batch's
    /// items stay together when sorted, so they draw as one instanced call.
    pub batch: u32,
    /// `blend: add` (its own, or its group's): adds its colour, scaled by
    /// its alpha, to what is behind. Drawn after everything else, tested
    /// against the depth buffer but not writing to it, so glows overlap in
    /// any order and never hide each other.
    pub blend: Blend,
    /// A `ribbon`: its strip is built from the camera when drawn (`mesh`
    /// is `RIBBON_MESH`, `model` the identity).
    pub ribbon: Option<Box<crate::mesh::Ribbon>>,
    /// A `defshader` shader's id and its params, None for the built-in one.
    pub shader: Option<Box<(u32, [f32; MAX_PARAMS])>>,
}

/// The `Draw3d::mesh` of a ribbon: no stored mesh.
pub const RIBBON_MESH: u32 = u32::MAX;

/// The image a `mesh` or `billboard` draws, as `texture3d` reads it.
struct Tex3d {
    texture: u32,
    linear: bool,
    uv_rect: [f32; 4],
    /// The size in pixels of the part drawn (the region, or the image).
    size: [f32; 2],
    repeat: [bool; 2],
    uv_offset: [f32; 2],
    /// The whole image's size and the `offset` in pixels, for a batch's
    /// per-item regions (`region_uv`).
    sheet: [f32; 2],
    offset: [f32; 2],
    /// Drawn, but something in the command was ignored (repeat on a region).
    problem: Option<String>,
}

/// The uvs a 3D draw spans of a `sheet`-sized image for the pixel rect
/// `[x y w h]` (a region, or the whole image), and its pixel `offset` in
/// uvs of that rect.
fn region_uv(sheet: [f32; 2], [rx, ry, rw, rh]: [f32; 4], [ox, oy]: [f32; 2]) -> ([f32; 4], [f32; 2]) {
    let uv_offset = [if rw > 0.0 { ox / rw } else { 0.0 }, if rh > 0.0 { oy / rh } else { 0.0 }];
    ([rx / sheet[0], ry / sheet[1], rw / sheet[0], rh / sheet[1]], uv_offset)
}

/// Where and how big a camera-facing sprite is, in world units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Billboard {
    pub pos: [f32; 3],
    pub size: [f32; 2],
    /// Where `pos` is in the image: fractions of its width and height from
    /// the top left.
    pub pivot: [f32; 2],
    /// Turn about the vertical only, so it stays upright.
    pub lock_y: bool,
}

/// The 3D part of a view: drawn with a depth buffer, after the 2D commands
/// that came before the first 3D command and before the rest. The view's own
/// scene covers the canvas; each `group` with `clip` that holds 3D commands
/// has a scene of its own, drawn into its clip rect.
#[derive(Clone, Debug, Default)]
pub struct Scene3d {
    pub camera: crate::mesh::Camera,
    pub light: crate::mesh::Light,
    /// Its `light3d` commands with `pos`, in command order (the renderer
    /// lights with the nearest `MAX_POINT_LIGHTS`, `Scene3d::point_lights`).
    pub points: Vec<crate::mesh::PointLight>,
    pub draws: Vec<Draw3d>,
    /// How many 2D batches draw behind the 3D scene (None: no 3D command).
    pub split: Option<usize>,
    /// The clip rect x0 y0 x1 y1 in logical pixels (None: the whole canvas).
    pub clip: Option<[f32; 4]>,
    /// The group's own clip rect before enclosing clips cut it: the camera
    /// projects into this, so a view scrolled partly out is cut, not squeezed.
    pub rect: Option<[f32; 4]>,
    /// When it started among the view's scenes: scenes that split at the same
    /// batch draw in this order.
    pub order: u32,
    /// A viewport's `cut-y` (`View3d`): pixels above this world height are
    /// not drawn, and meshes wholly above it are not picked. None: all.
    pub cut_y: Option<f32>,
    /// A viewport's `full-bright` (`View3d`): faces shaded by which way they
    /// turn and how high they are, in place of the scene's lights.
    pub face_shade: bool,
}

/// How a host's `viewport` shows a hosted game's 3D, for an editor's view
/// of an indoor level (the editor's 3D tool): `cut-y: h` leaves out what is
/// above world height h, and `full-bright: true` draws the scene in plain
/// light: every `color` tint white (its alpha kept), each face a grey by
/// which way it turns and how high it is (`Scene3d::face_shade`, so a box's
/// top stands out from the floor), no point lights and no fog. The game
/// itself never sees it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct View3d {
    pub cut_y: Option<f32>,
    pub full_bright: bool,
}

impl View3d {
    /// A viewport command's `cut-y` (a number; nil: none) and `full-bright`.
    pub fn of<'v, N: Node<'v>>(cmd: N) -> Result<View3d, String> {
        let cut_y = match cmd.get("cut-y") {
            None => None,
            Some(v) if v.is_null() => None,
            Some(v) => Some(v.as_f64().filter(|x| x.is_finite()).ok_or(format!("viewport cut-y needs a number, not {}", v.to_json()))? as f32),
        };
        let full_bright = match cmd.get("full-bright") {
            None => false,
            Some(v) if v.is_null() => false,
            Some(v) => v.as_bool().ok_or(format!("viewport full-bright needs true or false, not {}", v.to_json()))?,
        };
        Ok(View3d { cut_y, full_bright })
    }

    /// Full bright's light: the default sun's direction, dimmer than the
    /// default (a top face about two thirds white, the sides darker), so
    /// white meshes keep their shape and the editor's grid shows over them.
    pub fn full_bright_light() -> crate::mesh::Light {
        crate::mesh::Light { color: [0.45; 3], ambient: [0.25; 3], ..Default::default() }
    }

    /// Apply to a scene built from the hosted game's view.
    pub fn apply(self, scene: &mut Scene3d) {
        scene.cut_y = self.cut_y;
        if self.full_bright {
            scene.light = View3d::full_bright_light();
            scene.face_shade = true;
            scene.points.clear();
            scene.camera.fog = None;
            for d in &mut scene.draws {
                d.tint = [1.0, 1.0, 1.0, d.tint[3]];
            }
        }
    }
}

/// What the renderer knows about a draw's mesh and image, for `Scene3d::plan`.
#[derive(Clone, Copy, Debug, Default)]
pub struct DrawInfo {
    /// The mesh's model-space (min, max); None draws it whatever it is.
    pub bounds: Option<([f32; 3], [f32; 3])>,
    /// Its vertex colours or image have see-through parts, so it blends with
    /// what is behind it and is not sorted with the opaque meshes.
    pub see_through: bool,
}

impl Scene3d {
    /// The point lights the renderer lights this scene with: the
    /// `MAX_POINT_LIGHTS` nearest the camera, ties in command order.
    pub fn point_lights(&self) -> Vec<crate::mesh::PointLight> {
        crate::mesh::nearest_points(&self.points, self.camera.pos)
    }

    /// The camera's view-projection for the aspect it is drawn at, before
    /// it is squeezed into a clip rect: its view volume is what shows.
    fn camera_proj(&self, logical: (u32, u32)) -> crate::mesh::Mat4 {
        self.camera.view_proj(self.aspect(logical))
    }

    /// The width over height the camera is drawn at: its clip rect's, or the canvas's.
    pub fn aspect(&self, logical: (u32, u32)) -> f32 {
        let (w, h) = (logical.0.max(1) as f32, logical.1.max(1) as f32);
        match self.rect.or(self.clip) {
            None => w / h,
            Some([x0, y0, x1, y1]) => (x1 - x0).max(1e-3) / (y1 - y0).max(1e-3),
        }
    }

    /// What to draw and in what order, on a canvas of `logical` size, with
    /// each draw's model matrix (a billboard's turned to the camera): the
    /// indices in `draws` of
    /// - the opaque meshes near to far, so the depth test throws away hidden
    ///   pixels early; a batch's items stay together (one instanced call),
    ///   placed by its nearest item. The depth buffer decides what shows, so
    ///   this order changes no pixels (bar exactly coplanar faces);
    /// - then the see-through ones (`color` alpha under 1, or `info` says
    ///   so), in command order;
    /// - then the billboards far to near, so soft edges blend over what is
    ///   behind;
    /// - then the `blend: add` draws (meshes and billboards), in command
    ///   order: adding doesn't depend on order, and the renderer draws them
    ///   without writing depth, so they glow over what is behind them and
    ///   through each other.
    ///
    /// Draws whose bounding box (`info`) is wholly outside the camera's view
    /// volume, behind it or past `far` included, are left out: they could not
    /// show. Only drawing: picking projects every mesh as before.
    pub fn plan(&self, logical: (u32, u32), info: impl Fn(&Draw3d) -> DrawInfo) -> Vec<(usize, crate::mesh::Mat4)> {
        use crate::mesh;
        let vp = self.camera_proj(logical);
        let cam = &self.camera;
        // Distance (squared) for a perspective camera; depth along the view
        // for an orthographic one, where every ray is parallel.
        let ahead = mesh::sub(cam.target, cam.pos);
        let ortho = cam.ortho.is_some();
        let dist = |p: [f32; 3]| {
            let v = mesh::sub(p, cam.pos);
            mesh::dot(v, if ortho { ahead } else { v })
        };
        let mut opaque: Vec<(f32, u64, f32, usize, mesh::Mat4)> = Vec::new();
        let mut clear = Vec::new();
        let mut boards: Vec<(f32, usize, mesh::Mat4)> = Vec::new();
        let mut glow = Vec::new();
        for (i, d) in self.draws.iter().enumerate() {
            let model = match d.billboard {
                Some(b) => mesh::billboard_matrix(cam, b.pos, b.size, b.pivot, b.lock_y),
                None => d.model,
            };
            let inf = info(d);
            let centre = match inf.bounds {
                Some((lo, hi)) => {
                    if mesh::outside_view(&mesh::mul(&vp, &model), lo, hi) {
                        continue;
                    }
                    mesh::transform_point(&model, [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0))
                }
                None => [model[12], model[13], model[14]],
            };
            match d.billboard {
                _ if d.blend == Blend::Add => glow.push((i, model)),
                Some(b) => boards.push((dist(b.pos), i, model)),
                // A shader may make any pixel see-through.
                None if inf.see_through || d.tint[3] < 1.0 || d.ribbon.is_some() || d.shader.is_some() => clear.push((i, model)),
                // A single mesh is a unit of its own; a batch's items share one.
                None => opaque.push((0.0, if d.batch > 0 { d.batch as u64 } else { (1 << 32) + i as u64 }, dist(centre), i, model)),
            }
        }
        // A batch is as near as its nearest item.
        let mut nearest: HashMap<u64, f32> = HashMap::new();
        for o in &opaque {
            nearest.entry(o.1).and_modify(|d| *d = d.min(o.2)).or_insert(o.2);
        }
        for o in &mut opaque {
            o.0 = nearest[&o.1];
        }
        opaque.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.total_cmp(&b.2)).then(a.3.cmp(&b.3)));
        // Stable: billboards as far as each other keep their command order.
        boards.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out: Vec<(usize, mesh::Mat4)> = opaque.into_iter().map(|o| (o.3, o.4)).collect();
        out.extend(clear);
        out.extend(boards.into_iter().map(|b| (b.1, b.2)));
        out.extend(glow);
        out
    }

    /// The camera's view-projection on a canvas of `logical` size: over the
    /// whole canvas, or with the aspect of the clip rect and squeezed into it.
    pub fn view_proj(&self, logical: (u32, u32)) -> crate::mesh::Mat4 {
        let (w, h) = (logical.0.max(1) as f32, logical.1.max(1) as f32);
        let vp = self.camera_proj(logical);
        let Some([x0, y0, x1, y1]) = self.rect.or(self.clip) else { return vp };
        // Clip space -> the rect's part of the canvas's clip space (y up).
        let (l, r) = (x0 / w * 2.0 - 1.0, x1 / w * 2.0 - 1.0);
        let (t, b) = (1.0 - y0 / h * 2.0, 1.0 - y1 / h * 2.0);
        #[rustfmt::skip]
        let squeeze = [
            (r - l) / 2.0, 0.0, 0.0, 0.0,
            0.0, (t - b) / 2.0, 0.0, 0.0,
            0.0, 0.0, 1.0, 0.0,
            (r + l) / 2.0, (t + b) / 2.0, 0.0, 1.0,
        ];
        crate::mesh::mul(&squeeze, &vp)
    }
}

pub struct Builder<'a> {
    pub batches: Vec<Batch>,
    /// Physical pixels per logical pixel. TTF text is rasterized at this
    /// scale so it stays sharp in a big window.
    pub scale: f32,
    textures: &'a mut dyn Textures,
    shader: u32,
    params: [f32; MAX_PARAMS],
    /// While drawing a polygon or circle with a custom shader: its bounding
    /// box (x0 y0 x1 y1), so `uv` runs 0..1 across the whole shape.
    bbox: Option<[f32; 4]>,
    /// The current group transform, an affine map [a b c d e f]:
    /// x' = a*x + c*y + e, y' = b*x + d*y + f.
    xf: [f32; 6],
    /// The enclosing 3D groups' transform (#550), applied to meshes and
    /// billboards; None outside any.
    xf3: Option<crate::mesh::Mat4>,
    /// `post` commands in view order: (pipeline, params) for each
    /// full-screen pass run over the finished frame.
    pub posts: Vec<Post>,
    pub scene: Scene3d,
    /// The 3D scenes of clipped groups, in the order they started.
    pub clipped: Vec<Scene3d>,
    /// The current clip (x0 y0 x1 y1, logical pixels), from enclosing groups.
    clip: Option<[f32; 4]>,
    /// The innermost clipped group's own rect, before enclosing clips.
    rect: Option<[f32; 4]>,
    /// Where 3D commands go: None for the view's scene; inside a clipped
    /// group, Some(the index of its scene in `clipped`, once it has one).
    pass: Option<Option<usize>>,
    /// The next 2D vertex starts a new batch (a 3D scene starts here).
    cut: bool,
    /// Counts 2D layers and 3D scenes in draw order (2D layers even, scenes
    /// odd), to sort ids bottom first.
    stage: u32,
    /// Where commands with an `id` were drawn, in draw order (Some: record
    /// them, see `record_ids`).
    ids: Option<Vec<IdRecord>>,
    /// Corners of the measured boxes of text and tilemaps (when recording
    /// ids), so a text's id covers its spaces and line gaps too.
    extra: Vec<[f32; 2]>,
    /// Meshes with an id: (index in ids, mesh, model matrix, scene: None for
    /// the view's, else an index in `clipped`). Projected once the camera is
    /// known, in `take_ids`.
    id_meshes: Vec<(usize, u32, crate::mesh::Mat4, Option<usize>)>,
    /// Hosted games' last views, for `viewport` commands (see HostedView).
    pub hosted: Hosted,
    /// Inside a viewport: the prefix (`scope_prefix`) that asset and shader
    /// names get, so they come from the hosted game's own folder.
    pub scope: String,
    /// Inside a viewport: ids are not recorded (the hosted game's ids are
    /// picked through the viewport, see `pick_view_with`).
    no_ids: bool,
    /// Sprites and tilemaps without a `filter:` of their own draw smoothly
    /// (the game's `config: filter: linear`).
    pub linear: bool,
    /// The blend of the command being drawn (a group's for its children).
    blend: Blend,
    /// The lit groups' lights, in the order the groups started (see
    /// `Batch::lit`).
    pub lights: Vec<LightSet>,
    /// The lit group being drawn into (None: unlit, or `unlit: true`).
    lit: Option<u32>,
    /// The lit group `light2d` commands add to now (`unlit: true` doesn't
    /// change it: an unlit lamp sprite can still hold its light).
    light_set: Option<u32>,
    /// The normal map of the sprite being drawn into a lit group (`normal:`).
    normal: Option<u32>,
    /// `meshes` and `billboards` commands drawn so far (`Draw3d::batch`).
    batch3d: u32,
    /// Groups drawn into frames of their own (`Layer`), inner ones first.
    pub layers: Vec<Layer>,
    /// The images groups were drawn `into` so far this frame, by name: the
    /// layer each one is (`LAYER_TEXTURE + k`). Later commands draw them by
    /// that name, as they would a canvas.
    pub targets: HashMap<String, u32>,
    /// By shader id: the images it reads, as found when it was last used
    /// (`use_shader`), for the batches drawn with it.
    shader_imgs: HashMap<u32, [u32; IMAGE_SLOTS]>,
    /// The canvas size, set by a renderer that draws layers: without it a
    /// group holding a `post` draws in place and its posts cover the frame.
    pub logical: Option<(u32, u32)>,
}

/// Where a command with an `id` was drawn: the convex hull of everything it
/// drew, in logical pixels, after group transforms (for a mesh, its bounding
/// box projected through the camera).
#[derive(Clone, Debug, PartialEq)]
pub struct IdShape {
    pub id: String,
    pub hull: Vec<[f32; 2]>,
    /// For `poly` and `polyline`: the triangles it covers. A point is under
    /// it when it is in the hull (which carries the clip) and in one of
    /// these. Empty: the hull alone.
    pub tris: Vec<[[f32; 2]; 3]>,
}

struct IdRecord {
    shape: IdShape,
    /// The `stage` it was drawn in: even for 2D, odd for a mesh (its scene's).
    layer: u32,
    /// For meshes: depth (bigger is farther).
    depth: f32,
}

const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// `outer` applied after `inner`.
fn compose(o: [f32; 6], i: [f32; 6]) -> [f32; 6] {
    [
        o[0] * i[0] + o[2] * i[1],
        o[1] * i[0] + o[3] * i[1],
        o[0] * i[2] + o[2] * i[3],
        o[1] * i[2] + o[3] * i[3],
        o[0] * i[4] + o[2] * i[5] + o[4],
        o[1] * i[4] + o[3] * i[5] + o[5],
    ]
}

fn apply(m: [f32; 6], [x, y]: [f32; 2]) -> [f32; 2] {
    [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
}

/// The transform of a `group` command: p -> (x, y) + origin + R*S*(p - origin).
/// A 3D group (see `group_is_3d`) leaves 2D drawing where it is.
fn group_transform<'a, N: Node<'a>>(cmd: N) -> [f32; 6] {
    if group_is_3d(cmd) {
        return IDENTITY;
    }
    let (sx, sy) = match cmd.get("scale") {
        Some(v) if v.is_list() => match fixed(Some(v)) {
            Some([sx, sy]) => (sx, sy),
            _ => (1.0, 1.0),
        },
        Some(v) => v.as_f64().map(|k| (k as f32, k as f32)).unwrap_or((1.0, 1.0)),
        None => (1.0, 1.0),
    };
    let [ox, oy] = fixed(cmd.get("origin")).unwrap_or([0.0, 0.0]);
    let (s, c) = num(cmd, "rot", 0.0).sin_cos();
    let (a, b, cc, d) = (c * sx, s * sx, -s * sy, c * sy);
    let (tx, ty) = (num(cmd, "x", 0.0) + ox, num(cmd, "y", 0.0) + oy);
    [a, b, cc, d, tx - (a * ox + cc * oy), ty - (b * ox + d * oy)]
}

/// Is this `group` a 3D one (#550)? It is when it has a `matrix`, a `pos` or
/// `scale` of three numbers, or a `rot` of three (euler) or four (a
/// quaternion). Its `pos`, `rot`, `scale` and `matrix` then read as a `mesh`
/// command's (a number `rot` is a yaw, a number `scale` uniform) and move the
/// meshes and billboards inside it; its 2D children are not moved (`x`, `y`
/// and `origin` are not read). Every other group is 2D, as before.
pub fn group_is_3d<'a, N: Node<'a>>(cmd: N) -> bool {
    let len = |k: &str| cmd.get(k).and_then(N::len);
    cmd.get("matrix").is_some_and(|m| !m.is_null()) || len("pos") == Some(3) || len("scale") == Some(3) || matches!(len("rot"), Some(3 | 4))
}

/// A 3D group's own matrix: `matrix`, else T * R * S from `pos`, `rot` and
/// `scale`, as a `mesh` command reads them.
fn group_matrix<'a, N: Node<'a>>(cmd: N) -> Result<crate::mesh::Mat4, String> {
    crate::mesh::model_matrix(cmd).map_err(|e| e.replacen("mesh", "group", 1))
}

/// A group drawn into a frame of its own because it holds a `post`
/// (`Builder::layer`): what it draws, as a view draws it, and its post
/// passes. The group's place draws texture `LAYER_TEXTURE + k`, k its
/// index in `Builder::layers`, over the whole canvas; a layer inside it
/// comes earlier in that list.
pub struct Layer {
    pub batches: Vec<Batch>,
    pub scenes3d: Vec<Scene3d>,
    pub lights: Vec<LightSet>,
    pub posts: Vec<Post>,
    /// Its frame's size as a share of the canvas's on screen (a group
    /// `into` a named image can ask for less, `into: {size: 0.5}`).
    pub size: f32,
}

/// A group's `into`: `name`, or `{name: n, size: s}` (s from 1/16 to 1,
/// default 1: the image's size as a share of the canvas on screen).
fn into_target<'v, N: Node<'v>>(v: N) -> Result<(String, f32), String> {
    let (name, size) = match v.as_str() {
        Some(n) => (Some(n.to_string()), None),
        None => (v.get("name").and_then(|n| n.as_str().map(str::to_string)), v.get("size")),
    };
    let Some(name) = name.filter(|n| !n.is_empty()) else { return Err("group into needs an image name (into: glow, or into: {name: glow, size: 0.5})".into()) };
    let size = match size.filter(|s| !s.is_null()) {
        None => 1.0,
        Some(s) => match s.as_f64().filter(|x| x.is_finite()) {
            Some(x) => (x as f32).clamp(1.0 / 16.0, 1.0),
            None => return Err(format!("group into {name}: size should be a number from 1/16 to 1")),
        },
    };
    Ok((name, size))
}

/// Texture ids from here up stand for layers (`Layer`); the renderer puts
/// the frame each one was drawn into in their place.
pub const LAYER_TEXTURE: u32 = 0xFFFF_8000;

/// Texture 1 is plain white: untextured shapes bind it under a custom
/// shader, so `sample(uv)` returns white instead of part of the font atlas.
pub const WHITE_TEXTURE: u32 = 1;

impl<'a> Builder<'a> {
    pub fn new(textures: &'a mut dyn Textures) -> Self {
        Builder {
            batches: Vec::new(),
            textures,
            shader: 0,
            params: [0.0; MAX_PARAMS],
            bbox: None,
            xf: IDENTITY,
            xf3: None,
            scale: 1.0,
            posts: Vec::new(),
            scene: Scene3d::default(),
            clipped: Vec::new(),
            clip: None,
            rect: None,
            pass: None,
            cut: false,
            stage: 0,
            ids: None,
            extra: Vec::new(),
            id_meshes: Vec::new(),
            hosted: Hosted::new(),
            scope: String::new(),
            no_ids: false,
            linear: false,
            blend: Blend::Alpha,
            lights: Vec::new(),
            lit: None,
            light_set: None,
            normal: None,
            batch3d: 0,
            layers: Vec::new(),
            targets: HashMap::new(),
            shader_imgs: HashMap::new(),
            logical: None,
        }
    }

    /// Record where commands with an `id` are drawn (see `take_ids`).
    pub fn record_ids(&mut self) {
        self.ids = Some(Vec::new());
    }

    /// The shapes of the ids drawn so far, bottom first: 2D drawn before the
    /// first 3D command, then meshes far to near, then the 2D drawn after.
    /// `logical` is the canvas size, for projecting meshes.
    pub fn take_ids(&mut self, logical: (u32, u32)) -> Vec<IdShape> {
        let Some(mut recs) = self.ids.take() else { return Vec::new() };
        let (w, h) = (logical.0.max(1) as f32, logical.1.max(1) as f32);
        for (i, mesh, model, pass) in std::mem::take(&mut self.id_meshes) {
            let Some((lo, hi)) = self.textures.mesh_bounds(mesh) else { continue };
            let scene = pass.map_or(&self.scene, |k| &self.clipped[k]);
            if let Some(cut) = scene.cut_y
                && world_min_y(&model, lo, hi) > cut
            {
                continue;
            }
            let m = crate::mesh::mul(&scene.view_proj(logical), &model);
            let clip = |p: [f32; 3]| {
                let c = |r: usize| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r];
                let cw = c(3);
                // Corners behind the camera are left out.
                (cw > 1e-6).then(|| [(c(0) / cw + 1.0) / 2.0 * w, (1.0 - c(1) / cw) / 2.0 * h, c(2) / cw])
            };
            let mut pts = Vec::new();
            for k in 0..8 {
                let p = [
                    if k & 1 == 0 { lo[0] } else { hi[0] },
                    if k & 2 == 0 { lo[1] } else { hi[1] },
                    if k & 4 == 0 { lo[2] } else { hi[2] },
                ];
                if let Some(q) = clip(p) {
                    pts.push([q[0], q[1]]);
                }
            }
            let mid = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0];
            recs[i].depth = clip(mid).map_or(f32::MAX, |q| q[2]);
            recs[i].shape.hull = clip_hull(convex_hull(pts), scene.clip);
        }
        // Stable: 2D keeps its draw order.
        recs.sort_by(|a, b| {
            a.layer.cmp(&b.layer).then(if a.layer % 2 == 1 { b.depth.total_cmp(&a.depth) } else { std::cmp::Ordering::Equal })
        });
        recs.into_iter().map(|r| r.shape).filter(|s| !s.hull.is_empty()).collect()
    }

    /// Where the vertex stream is now, for `points_since`.
    fn mark(&self) -> (usize, usize, usize) {
        (self.batches.len(), self.batches.last().map_or(0, |b| b.verts.len()), self.extra.len())
    }

    /// The vertices drawn since `mark`, in order.
    fn verts_since(&self, (nb, nv, _): (usize, usize, usize)) -> Vec<[f32; 2]> {
        let mut pts = Vec::new();
        for (i, b) in self.batches.iter().enumerate().skip(nb.saturating_sub(1)) {
            let from = if nb > 0 && i == nb - 1 { nv } else { 0 };
            pts.extend(b.verts[from..].iter().map(|v| v.pos));
        }
        pts
    }

    /// Every point drawn since `mark` (vertices and measured boxes).
    fn points_since(&self, (nb, nv, ne): (usize, usize, usize)) -> Vec<[f32; 2]> {
        let mut pts: Vec<[f32; 2]> = self.extra[ne..].to_vec();
        for (i, b) in self.batches.iter().enumerate().skip(nb.saturating_sub(1)) {
            let from = if nb > 0 && i == nb - 1 { nv } else { 0 };
            pts.extend(b.verts[from..].iter().map(|v| v.pos));
        }
        pts
    }

    /// The triangles a `poly` or `polyline` drew since `mark` (an outlined
    /// poly's inside too), for picking; empty for anything else.
    fn pick_tris<'v, N: Node<'v>>(&self, cmd: N, (nb, nv, _): (usize, usize, usize)) -> Vec<[[f32; 2]; 3]> {
        // The same test as `shape`'s: the first of these keys a command has.
        let first = ["group", "viewport", "camera3d", "light3d", "mesh", "post", "rect", "circle", "rects", "circles", "sprites", "line", "poly", "polyline", "polylines"]
            .into_iter()
            .find(|&k| cmd.get(k).is_some_and(|v| k != "line" || v.is_list()));
        if !matches!(first, Some("poly" | "polyline" | "polylines")) {
            return Vec::new();
        }
        let poly = cmd.get("poly").filter(|_| first == Some("poly"));
        let mut tris = Vec::new();
        for (i, b) in self.batches.iter().enumerate().skip(nb.saturating_sub(1)) {
            let from = if nb > 0 && i == nb - 1 { nv } else { 0 };
            tris.extend(b.verts[from..].chunks_exact(3).map(|t| [t[0].pos, t[1].pos, t[2].pos]));
        }
        if let Some(Ok(pts)) = poly.filter(|p| p.is_list()).map(poly_points)
            && !cmd.get("fill").and_then(N::as_bool).unwrap_or(true)
        {
            let pts: Vec<[f32; 2]> = pts.into_iter().map(|q| apply(self.xf, q)).collect();
            tris.extend(triangulate(&pts).into_iter().map(|[a, b, c]| [pts[a], pts[b], pts[c]]));
        }
        tris
    }

    /// Note a measured box (x y w h, before the group transform) for ids.
    fn measured(&mut self, [x, y, w, h]: [f32; 4]) {
        if self.ids.is_some() {
            let xf = self.xf;
            self.extra.extend([[x, y], [x + w, y], [x + w, y + h], [x, y + h]].map(|p| apply(xf, p)));
        }
    }

    fn out(&mut self, texture: u32) -> &mut Vec<Vertex> {
        self.out_filtered(texture, false)
    }

    /// The batch to add vertices to, sampling `texture` smoothly or not.
    fn out_filtered(&mut self, texture: u32, linear: bool) -> &mut Vec<Vertex> {
        // Only lit batches shade by a normal map.
        let normal = self.normal.filter(|_| self.lit.is_some());
        let images = self.shader_images();
        let key = (texture, self.shader, self.params, self.clip, linear, self.blend, self.lit, normal, images);
        // 2D after a 3D scene starts a new batch: it draws on top.
        if std::mem::take(&mut self.cut)
            || self.batches.last().filter(|b| b.particles.is_none()).map(|b| (b.texture, b.shader, b.params, b.clip, b.linear, b.blend, b.lit, b.normal, b.images)) != Some(key)
        {
            let (shader, params, clip, blend, lit) = (self.shader, self.params, self.clip, self.blend, self.lit);
            self.batches.push(Batch { texture, shader, params, verts: Vec::new(), clip, linear, blend, particles: None, lit, normal, images });
        }
        &mut self.batches.last_mut().unwrap().verts
    }

    fn tri(&mut self, p: [[f32; 2]; 3], color: [f32; 4]) {
        let (custom, bbox, xf) = (self.shader != 0, self.bbox, self.xf);
        let v = self.out(if custom { WHITE_TEXTURE } else { 0 });
        for pos in p {
            let uv = match (custom, bbox) {
                (true, Some(b)) => bbox_uv(pos, b),
                (true, None) => [0.0, 0.0],
                (false, _) => WHITE_UV,
            };
            v.push(Vertex { pos: apply(xf, pos), uv, color });
        }
    }

    fn quad(&mut self, tex: u32, p: [[f32; 2]; 4], uv: [[f32; 2]; 4], color: [f32; 4]) {
        self.quad_filtered(tex, p, uv, color, false);
    }

    fn quad_filtered(&mut self, tex: u32, p: [[f32; 2]; 4], uv: [[f32; 2]; 4], color: [f32; 4], linear: bool) {
        let xf = self.xf;
        let v = self.out_filtered(tex, linear);
        for i in [0, 1, 2, 0, 2, 3] {
            v.push(Vertex { pos: apply(xf, p[i]), uv: uv[i], color });
        }
    }

    /// Under a custom shader, `uv` runs 0..1 across the quad's corners, or
    /// across the enclosing shape when one is being drawn.
    fn solid_quad(&mut self, p: [[f32; 2]; 4], color: [f32; 4]) {
        if self.shader == 0 {
            return self.quad(0, p, [WHITE_UV; 4], color);
        }
        let uv = match self.bbox {
            Some(b) => p.map(|q| bbox_uv(q, b)),
            None => [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        };
        self.quad(WHITE_TEXTURE, p, uv, color);
    }

    pub fn line(&mut self, a: [f32; 2], b: [f32; 2], width: f32, color: [f32; 4]) {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = (dx * dx + dy * dy).sqrt().max(1e-6);
        let (nx, ny) = (-dy / len * width / 2.0, dx / len * width / 2.0);
        self.solid_quad(
            [[a[0] + nx, a[1] + ny], [b[0] + nx, b[1] + ny], [b[0] - nx, b[1] - ny], [a[0] - nx, a[1] - ny]],
            color,
        );
    }

    fn polygon(&mut self, pts: &[[f32; 2]], fill: bool, width: f32, color: [f32; 4]) {
        if pts.len() < 2 {
            return;
        }
        let mut bbox = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for p in pts {
            bbox = [bbox[0].min(p[0]), bbox[1].min(p[1]), bbox[2].max(p[0]), bbox[3].max(p[1])];
        }
        self.bbox = Some(bbox);
        if fill && pts.len() >= 3 {
            for [a, b, c] in triangulate(pts) {
                self.tri([pts[a], pts[b], pts[c]], color);
            }
        } else {
            for i in 0..pts.len() {
                self.line(pts[i], pts[(i + 1) % pts.len()], width, color);
            }
        }
        self.bbox = None;
    }

    /// A thick line through `pts` (see `polyline_pieces`), each corner in
    /// its point's color.
    fn polyline(&mut self, pts: &[[f32; 2]], colors: &[[f32; 4]], width: f32, joint: Joint, cap: Cap, closed: bool) {
        let k = (self.xf[0] * self.xf[3] - self.xf[1] * self.xf[2]).abs().sqrt();
        let pieces = polyline_pieces(pts, width, joint, cap, closed, k);
        let mut bbox = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for (p, _) in pieces.iter().flatten() {
            bbox = [bbox[0].min(p[0]), bbox[1].min(p[1]), bbox[2].max(p[0]), bbox[3].max(p[1])];
        }
        let (custom, xf) = (self.shader != 0, self.xf);
        let v = self.out(if custom { WHITE_TEXTURE } else { 0 });
        for piece in &pieces {
            for i in 1..piece.len().saturating_sub(1) {
                for (pos, c) in [piece[0], piece[i], piece[i + 1]] {
                    let uv = if custom { bbox_uv(pos, bbox) } else { WHITE_UV };
                    v.push(Vertex { pos: apply(xf, pos), uv, color: colors[c] });
                }
            }
        }
    }

    pub fn text(&mut self, s: &str, x: f32, y: f32, size: f32, color: [f32; 4]) {
        self.styled_text(s, x, y, size, color, false, false);
    }

    /// Bitmap-font text, faux bold (each glyph again one font pixel to the
    /// right) and/or faux italic (slanted by ITALIC_SLANT about the cell's
    /// bottom).
    #[allow(clippy::too_many_arguments)]
    fn styled_text(&mut self, s: &str, x: f32, y: f32, size: f32, color: [f32; 4], bold: bool, italic: bool) {
        let g = 8.0 * size;
        let k = if italic { ITALIC_SLANT * g } else { 0.0 };
        let copies: &[f32] = if bold { &[0.0, 1.0] } else { &[0.0] };
        let (mut cx, mut cy) = (x, y);
        for ch in s.chars() {
            if ch == '\n' {
                cx = x;
                cy += g * 1.25;
                continue;
            }
            let c = if (ch as u32) < 128 { ch as u32 } else { '?' as u32 };
            if c != b' ' as u32 {
                let (u0, v0) = ((c % 16) as f32 * 8.0 / ATLAS_W as f32, (c / 16) as f32 * 8.0 / ATLAS_H as f32);
                let (u1, v1) = (u0 + 8.0 / ATLAS_W as f32, v0 + 8.0 / ATLAS_H as f32);
                for &b in copies {
                    let bx = cx + b * size;
                    self.quad(
                        0,
                        [[bx + k, cy], [bx + g + k, cy], [bx + g, cy + g], [bx, cy + g]],
                        [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
                        color,
                    );
                }
            }
            cx += g;
        }
    }

    /// Text in a TTF font. `size` is the em size in logical pixels; `y` is the
    /// top of the first line, and lines are the font's line height apart.
    /// Like the bitmap font, the block is aligned by its widest line.
    /// With `fx`, the whole text's shadow is drawn first, then its outline,
    /// then the text, so no glyph's outline covers its neighbour.
    #[allow(clippy::too_many_arguments)]
    fn font_text(&mut self, s: &str, font: &str, x: f32, y: f32, size: f32, align: Option<&str>, color: [f32; 4], fx: TextFx) -> Result<(), String> {
        let scoped = self.sc(font);
        let Some((ascent, line_h)) = self.textures.font(&scoped) else {
            return Err(format!("no font assets/{font}.ttf"));
        };
        // Rasterize at the size the text ends up on screen: the window scale
        // times the scale of any enclosing groups.
        let xf = self.xf;
        let zoom = (xf[0] * xf[3] - xf[1] * xf[2]).abs().sqrt().max(1e-3);
        let (scale, rs) = (self.scale.max(0.01), self.scale.max(0.01) * zoom);
        // Quarter-pixel steps keep the glyph cache small when sizes animate.
        let em_px = ((size * rs * 4.0).round() / 4.0).max(1.0);
        // Each line as (char, pen x, plain glyph image), and its width.
        let mut lines: Vec<(Vec<PlacedChar>, f32)> = Vec::new();
        for l in s.split('\n') {
            let mut pen = 0.0;
            let mut chars = Vec::new();
            for c in l.chars() {
                if let Some(g) = self.textures.glyph(&scoped, c, em_px, 0.0) {
                    chars.push((c, pen, g.image));
                    pen += g.advance * size;
                }
            }
            lines.push((chars, pen));
        }
        let width = lines.iter().map(|l| l.1).fold(0.0, f32::max);
        let x = match align {
            Some("center") => x - width / 2.0,
            Some("right") => x - width,
            _ => x,
        };
        self.measured([x, y, width, lines.len() as f32 * line_h * size]);
        // Snap pen positions and baselines to physical pixels, unless a group
        // rotates, skews or mirrors the text.
        let snap = xf[1] == 0.0 && xf[2] == 0.0 && xf[0] > 0.0 && xf[3] > 0.0;
        let snap_axis = |v: f32, a: f32, e: f32| if snap { (((a * v + e) * scale).round() / scale - e) / a } else { v };
        // Passes: (offset, outline in physical pixels, colour). A shadow
        // has the outline's shape when there is one.
        let grow = fx.outline.map_or(0.0, |(w, _)| (w * rs).clamp(0.0, crate::fonts::MAX_OUTLINE_PX));
        let mut passes = Vec::with_capacity(3);
        if let Some((d, c)) = fx.shadow {
            passes.push((d, grow, c));
        }
        if let Some((_, c)) = fx.outline.filter(|_| grow > 0.0) {
            passes.push(([0.0, 0.0], grow, c));
        }
        passes.push(([0.0, 0.0], 0.0, color));
        let slant = if fx.italic { ITALIC_SLANT } else { 0.0 };
        let bold = [0.0, bold_offset(size)];
        let copies: &[f32] = if fx.bold { &bold } else { &bold[..1] };
        for ([dx, dy], outline, c) in passes {
            for (row, (chars, _)) in lines.iter().enumerate() {
                let base = snap_axis(y + dy + ascent * size + row as f32 * line_h * size, xf[3], xf[5]);
                for &(ch, pen, plain) in chars {
                    let im = if outline > 0.0 { self.textures.glyph(&scoped, ch, em_px, outline).and_then(|g| g.image) } else { plain };
                    let Some(im) = im else { continue };
                    let gx = snap_axis(x + dx + pen, xf[0], xf[4]) + im.offset[0] / rs;
                    let gy = base + im.offset[1] / rs;
                    let (w, h) = (im.size[0] / rs, im.size[1] / rs);
                    let [u0, v0, u1, v1] = im.uv;
                    // Italic slants about the baseline: x moves right by
                    // ITALIC_SLANT per pixel above it.
                    let (kt, kb) = (slant * (base - gy), slant * (base - gy - h));
                    for &b in copies {
                        let bx = gx + b;
                        self.quad(
                            im.texture,
                            [[bx + kt, gy], [bx + w + kt, gy], [bx + w + kb, gy + h], [bx + kb, gy + h]],
                            [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
                            c,
                        );
                    }
                }
            }
        }
        Ok(())
    }

    /// A grid of tiles from one sheet, drawn as quads into a single batch.
    /// A cell is an index into the sheet (read in rows of `tile`-sized
    /// cells, left to right, top to bottom), the name of an atlas region,
    /// or nil / a negative number / "" for an empty cell. `[col row flip]`
    /// and `{region: name, flip: n}` mirror the cell: bit 1 in X, bit 2 in Y
    /// (LDtk's `f` bits).
    fn tilemap<'v, N: Node<'v>>(&mut self, cmd: N, grid: N, color: [f32; 4]) -> Result<(), String> {
        let (Some(nrows), Some(rows)) = (grid.len(), grid.items()) else { return Err("tilemap needs a list of rows".into()) };
        let Some(name) = cmd.get("sheet").and_then(N::as_str) else {
            return Err("tilemap needs a sheet".into());
        };
        let linear = self.filter(cmd, "tilemap")?;
        let sheet = self.sc(name);
        let Some((tex, sw, sh)) = self.image(&sheet) else {
            return Err(format!("no sprite {}", asset_file(name, "png")));
        };
        let pair = |k: &str| match cmd.get(k) {
            Some(v) if v.is_list() => match fixed(Some(v)) {
                Some([w, h]) => Ok(Some([w, h])),
                _ => Err(format!("tilemap {k} needs a number or [w h]")),
            },
            Some(v) => v.as_f64().map(|n| Some([n as f32; 2])).ok_or(format!("tilemap {k} needs a number or [w h]")),
            None => Ok(None),
        };
        let tile = pair("tile")?;
        let [cw, ch] = pair("size")?.or(tile).ok_or("tilemap needs tile: [w h] or size: [w h]")?;
        let cols = tile.map(|[tw, _]| (sw / tw).floor().max(1.0) as i64);
        let (x0, y0) = (num(cmd, "x", 0.0), num(cmd, "y", 0.0));
        // Its id covers the whole grid, empty cells too.
        let cols_drawn = grid.items().into_iter().flatten().filter_map(N::len).max().unwrap_or(0);
        self.measured([x0, y0, cols_drawn as f32 * cw, nrows as f32 * ch]);
        let mut problem = Ok(());
        for (r, row) in rows.enumerate() {
            let Some(row) = row.items() else {
                problem = problem.and(Err(format!("tilemap row {r} is not a list")));
                continue;
            };
            for (c, cell) in row.enumerate() {
                let mut flip = 0;
                let cr_len = cell.len();
                let src = if cell.is_null() {
                    None
                } else if let Some(s) = cell.as_str() {
                    if s.is_empty() {
                        None
                    } else {
                        match self.textures.region(&sheet, s) {
                            Ok(reg) => Some(reg.rect),
                            Err(e) => {
                                problem = problem.and(Err(format!("tilemap {name}: {e}")));
                                None
                            }
                        }
                    }
                } else if let Some(n) = cell.as_f64() {
                    match (Some(n as i64), tile, cols) {
                        (Some(i), _, _) if i < 0 => None,
                        (Some(i), Some([tw, th]), Some(cols)) => {
                            Some([(i % cols) as f32 * tw, (i / cols) as f32 * th, tw, th])
                        }
                        _ => {
                            problem = problem.and(Err("tilemap: index cells need tile: [w h]".into()));
                            None
                        }
                    }
                } else if cr_len == Some(2) || cr_len == Some(3) {
                    let cr = |i: usize| cell.at(i);
                    match (cr(0).and_then(N::as_f64), cr(1).and_then(N::as_f64), tile) {
                        (Some(c), Some(r), Some([tw, th])) if cr_len == Some(2) || cr(2).and_then(N::as_u64).is_some() => {
                            flip = cr(2).and_then(N::as_u64).unwrap_or(0);
                            Some([c.floor() as f32 * tw, r.floor() as f32 * th, tw, th])
                        }
                        (Some(_), Some(_), None) => {
                            problem = problem.and(Err("tilemap: [col row] cells need tile: [w h]".into()));
                            None
                        }
                        _ => {
                            problem = problem.and(Err(format!("tilemap: bad cell {}", cell.to_json())));
                            None
                        }
                    }
                } else if cell.is_map() {
                    match (cell.get("region").and_then(N::as_str), cell.get("flip").map(N::as_u64)) {
                        (Some(""), _) => None,
                        (Some(s), None | Some(Some(_))) => {
                            flip = cell.get("flip").and_then(N::as_u64).unwrap_or(0);
                            match self.textures.region(&sheet, s) {
                                Ok(reg) => Some(reg.rect),
                                Err(e) => {
                                    problem = problem.and(Err(format!("tilemap {name}: {e}")));
                                    None
                                }
                            }
                        }
                        _ => {
                            problem = problem.and(Err(format!("tilemap: bad cell {}", cell.to_json())));
                            None
                        }
                    }
                } else {
                    problem = problem.and(Err(format!("tilemap: bad cell {}", cell.to_json())));
                    None
                };
                let Some([rx, ry, rw, rh]) = src else { continue };
                let (x, y) = (x0 + c as f32 * cw, y0 + r as f32 * ch);
                let (mut u0, mut v0, mut u1, mut v1) = (rx / sw, ry / sh, (rx + rw) / sw, (ry + rh) / sh);
                if flip & 1 != 0 {
                    (u0, u1) = (u1, u0);
                }
                if flip & 2 != 0 {
                    (v0, v1) = (v1, v0);
                }
                self.quad_filtered(
                    tex,
                    [[x, y], [x + cw, y], [x + cw, y + ch], [x, y + ch]],
                    [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
                    color,
                    linear,
                );
            }
        }
        problem
    }

    /// Returns an error message for a malformed command (skipped, not fatal).
    pub fn command<'v, N: Node<'v>>(&mut self, cmd: N) -> Result<(), String> {
        match self.light_set {
            Some(set) if cmd.get("occluder").and_then(N::as_bool) == Some(true) => {
                let mark = self.mark();
                let r = self.command_ids(cmd);
                let r2 = self.occluder(cmd, mark, set as usize);
                r.and(r2)
            }
            _ => self.command_ids(cmd),
        }
    }

    /// `command`, recording where a command with an `id` was drawn.
    fn command_ids<'v, N: Node<'v>>(&mut self, cmd: N) -> Result<(), String> {
        let id = match (&self.ids, cmd.get("id").and_then(N::as_str)) {
            (Some(_), Some(id)) if !self.no_ids => id.to_string(),
            _ => return self.draw_command(cmd),
        };
        if cmd.get("mesh").is_some() {
            // Its shape is known once the camera is (see take_ids).
            return self.draw_command(cmd);
        }
        let layer = self.stage;
        // What it draws is cut to the clip, a clipped group's own included.
        let clip = self.group_clip(cmd).ok().flatten().map(|(_, c)| c).or(self.clip);
        let ids = self.ids.as_mut().unwrap();
        // The slot is taken before drawing, so a group comes below its children.
        let slot = ids.len();
        ids.push(IdRecord { shape: IdShape { id, hull: Vec::new(), tris: Vec::new() }, layer, depth: 0.0 });
        let mark = self.mark();
        let r = self.draw_command(cmd);
        let hull = clip_hull(convex_hull(self.points_since(mark)), clip);
        let tris = self.pick_tris(cmd, mark);
        if let Some(ids) = &mut self.ids {
            ids[slot].shape.hull = hull;
            ids[slot].shape.tris = tris;
        }
        r
    }

    fn draw_command<'v, N: Node<'v>>(&mut self, cmd: N) -> Result<(), String> {
        if let Some(v) = cmd.get("viewport") {
            return self.viewport(v, cmd);
        }
        if let Some(g) = cmd.get("group") {
            let Some(children) = g.items() else { return Err("group needs a list of commands".into()) };
            let own = self.group_clip(cmd)?;
            // A group's blend is its children's, unless they name their own.
            let blend = Blend::of(cmd)?;
            let ambient = match cmd.get("ambient").filter(|a| !a.is_null()) {
                None => None,
                Some(a) => Some(parse_color(a).ok_or_else(|| format!("group ambient: bad color {}", a.to_json()))?),
            };
            let own3 = if group_is_3d(cmd) { Some(group_matrix(cmd)?) } else { None };
            let (outer, outer_clip, outer_rect, outer_pass, outer_blend) = (self.xf, self.clip, self.rect, self.pass, self.blend);
            let (outer_lit, outer_set, outer3) = (self.lit, self.light_set, self.xf3);
            self.blend = blend.unwrap_or(outer_blend);
            self.xf = compose(outer, group_transform(cmd));
            if let Some(m) = own3 {
                self.xf3 = Some(outer3.map_or(m, |o| crate::mesh::mul(&o, &m)));
            }
            if let Some((rect, clip)) = own {
                (self.clip, self.rect, self.pass) = (Some(clip), Some(rect), Some(None));
            }
            if let Some([r, g, b, _]) = ambient {
                // A lit group: its own lights, the outer group's don't reach in.
                self.lights.push(LightSet { ambient: [r, g, b], lights: Vec::new(), edges: Vec::new() });
                let k = (self.lights.len() - 1) as u32;
                (self.lit, self.light_set) = (Some(k), Some(k));
            }
            if unlit(cmd) {
                self.lit = None;
            }
            let into = match cmd.get("into").filter(|v| !v.is_null()) {
                None => None,
                Some(v) => Some(into_target(v)?),
            };
            // Picking and hosted games draw it in place (their posts don't run).
            let layered = self.logical.is_some()
                && self.ids.is_none()
                && self.scope.is_empty()
                && g.items().is_some_and(|mut cs| cs.any(|c| c.get("post").is_some()));
            let mut problem = Ok(());
            if let Some((name, size)) = into {
                // Drawn into an image, not here: nothing of it is on screen to pick.
                if self.ids.is_none() {
                    problem = if self.logical.is_none() || !self.scope.is_empty() {
                        Err(format!("group into {name}: a hosted game's view can't draw into an image"))
                    } else {
                        let (k, problem) = self.layer_frame(children, size);
                        self.targets.insert(name, LAYER_TEXTURE + k);
                        problem
                    };
                }
            } else if layered {
                problem = self.layer(children);
            } else {
                for c in children {
                    if let Err(e) = self.command(c)
                        && problem.is_ok() {
                        problem = Err(e);
                    }
                }
            }
            (self.xf, self.clip, self.rect, self.pass, self.blend) = (outer, outer_clip, outer_rect, outer_pass, outer_blend);
            (self.lit, self.light_set, self.xf3) = (outer_lit, outer_set, outer3);
            return problem;
        }
        if let Some(p) = cmd.get("light2d") {
            return self.light2d(p, cmd);
        }
        if let Some(c) = cmd.get("canvas") {
            return self.canvas(c, cmd);
        }
        if cmd.get("particles").is_some() {
            return self.particles(cmd);
        }
        if ["camera3d", "light3d", "mesh", "billboard", "meshes", "billboards", "ribbon"].iter().any(|k| cmd.get(k).is_some()) {
            return self.command3d(cmd);
        }
        if let Some(post) = cmd.get("post") {
            // A post-process pass over the whole frame: {post: name, params: {...}}.
            let Some(name) = post.as_str() else { return Err("post needs a shader name".into()) };
            if !self.scope.is_empty() {
                // A hosted game's post passes would cover the whole frame.
                return Ok(());
            }
            (self.shader, self.params) = (0, [0.0; MAX_PARAMS]);
            // A game's own defshader named bloom or tonemap wins over the built-in step.
            if let Some(&(_, id, keys)) = BUILTIN_POSTS.iter().find(|b| b.0 == name)
                && self.textures.shader(&self.sc(name)).is_none()
            {
                let (params, problem) = builtin_params(cmd, name, keys);
                self.posts.push((id, params, [0; IMAGE_SLOTS]));
                return problem;
            }
            let problem = self.use_shader(name, cmd, false);
            if self.shader != 0 {
                self.posts.push((self.shader, self.params, self.shader_images()));
            }
            (self.shader, self.params) = (0, [0.0; MAX_PARAMS]);
            return problem;
        }
        (self.shader, self.params) = (0, [0.0; MAX_PARAMS]);
        let mut problem = Ok(());
        if let Some(name) = cmd.get("shader").and_then(N::as_str) {
            problem = self.use_shader(name, cmd, false);
        }
        let (outer_blend, outer_lit, outer_normal) = (self.blend, self.lit, self.normal);
        if unlit(cmd) {
            self.lit = None;
        }
        // A normal map that can't be read: drawn flat, and said.
        let (normal, bad_normal) = match self.normal_map(cmd) {
            Ok(n) => (n, Ok(())),
            Err(e) => (None, Err(e)),
        };
        let r = match Blend::of(cmd) {
            Ok(b) => {
                self.blend = b.unwrap_or(outer_blend);
                self.normal = normal;
                self.shape(cmd).and(bad_normal)
            }
            Err(e) => Err(e),
        };
        (self.blend, self.lit, self.normal) = (outer_blend, outer_lit, outer_normal);
        (self.shader, self.params) = (0, [0.0; MAX_PARAMS]);
        r.and(problem)
    }

    /// A group holding a `post` (`Layer`): `children` drawn by a builder of
    /// their own, as this one would draw them here (transform, clip, blend,
    /// the 3D camera and lights so far), then the layer's frame drawn over
    /// the whole canvas, blended as the group is. A lit group's lights don't
    /// reach into it.
    fn layer<'v, N: Node<'v>>(&mut self, children: impl Iterator<Item = N>) -> Result<(), String> {
        let (k, problem) = self.layer_frame(children, 1.0);
        let logical = self.logical.unwrap_or((1, 1));
        let (clip, blend) = (self.clip, self.blend);
        let (w, h) = (logical.0 as f32, logical.1 as f32);
        let verts = [([0.0, 0.0], [0.0, 0.0]), ([w, 0.0], [1.0, 0.0]), ([w, h], [1.0, 1.0]), ([0.0, 0.0], [0.0, 0.0]), ([w, h], [1.0, 1.0]), ([0.0, h], [0.0, 1.0])]
            .map(|(pos, uv)| Vertex { pos, uv, color: [1.0; 4] })
            .to_vec();
        let blend = if blend == Blend::Add { Blend::Plus } else { Blend::Over };
        self.cut = false;
        // A clipped group's posts stay inside its clip, as its draws do.
        self.batches.push(Batch { texture: LAYER_TEXTURE + k, shader: 0, params: [0.0; MAX_PARAMS], verts, clip, linear: false, blend, particles: None, lit: None, normal: None, images: [0; IMAGE_SLOTS] });
        problem
    }

    /// The `Layer` of a group's `children`, drawn by a builder of their own
    /// as this one would draw them here, at `size` times the canvas on
    /// screen: its index in `layers`, and the first problem.
    fn layer_frame<'v, N: Node<'v>>(&mut self, children: impl Iterator<Item = N>, size: f32) -> (u32, Result<(), String>) {
        let logical = self.logical.unwrap_or((1, 1));
        let scene = Scene3d {
            camera: self.scene.camera.clone(),
            light: self.scene.light.clone(),
            points: self.scene.points.clone(),
            ..Default::default()
        };
        let (scale, xf, xf3, clip, rect, linear, blend, batch3d) = (self.scale, self.xf, self.xf3, self.clip, self.rect, self.linear, self.blend, self.batch3d);
        // In a clipped group its 3D gets a clipped scene of its own.
        let pass = self.pass.map(|_| None);
        let (hosted, layers, targets) = (self.hosted.clone(), std::mem::take(&mut self.layers), std::mem::take(&mut self.targets));
        let mut problem = Ok(());
        let mut b = Builder::new(&mut *self.textures);
        (b.scale, b.xf, b.xf3, b.clip, b.rect, b.pass, b.linear, b.blend) = (scale, xf, xf3, clip, rect, pass, linear, blend);
        (b.hosted, b.layers, b.targets, b.logical, b.batch3d, b.scene) = (hosted, layers, targets, Some(logical), batch3d, scene);
        for c in children {
            if let Err(e) = b.command(c)
                && problem.is_ok() {
                problem = Err(e);
            }
        }
        let mut scenes3d = vec![b.scene];
        scenes3d.append(&mut b.clipped);
        let layer = Layer { batches: b.batches, scenes3d, lights: b.lights, posts: b.posts, size };
        (self.layers, self.targets, self.batch3d) = (b.layers, b.targets, b.batch3d);
        let k = self.layers.len() as u32;
        self.layers.push(layer);
        (k, problem)
    }

    /// The images the current shader reads (`shader_imgs`).
    fn shader_images(&self) -> [u32; IMAGE_SLOTS] {
        if self.shader == 0 { [0; IMAGE_SLOTS] } else { self.shader_imgs.get(&self.shader).copied().unwrap_or_default() }
    }

    /// An image by name: one a group was drawn `into` this frame (the
    /// canvas's size), else a canvas or `assets/<name>.png`.
    fn image(&mut self, name: &str) -> Option<(u32, f32, f32)> {
        if let Some(&id) = self.targets.get(name) {
            let (w, h) = self.logical.unwrap_or((1, 1));
            return Some((id, w as f32, h as f32));
        }
        self.textures.sprite(name)
    }

    /// `{canvas: name, size: [w h], draw: [cmd ...], background: color}`:
    /// draws its commands into an image of `size` pixels that `sprite`,
    /// `sprites`, a tilemap `sheet`, a mesh `texture` or a `billboard` can
    /// name, from here on in this frame. It draws nothing where it stands.
    /// The image is drawn again only when what it holds changes (its
    /// commands, size or background): the GPU copy is a cache of the view,
    /// so a canvas missing from a frame's view is gone.
    fn canvas<'v, N: Node<'v>>(&mut self, name: N, cmd: N) -> Result<(), String> {
        let Some(name) = name.as_str().filter(|n| !n.is_empty()) else {
            return Err(format!("canvas needs a name, not {}", name.to_json()));
        };
        let size = match fixed::<N, 2>(cmd.get("size")) {
            Some([w, h]) if (1.0..=MAX_CANVAS).contains(&w) && (1.0..=MAX_CANVAS).contains(&h) => (w.round() as u32, h.round() as u32),
            _ => return Err(format!("canvas {name} needs size: [w h], 1 to {MAX_CANVAS} pixels each")),
        };
        let draw = match cmd.get("draw").filter(|d| !d.is_null()) {
            None => None,
            Some(d) if d.is_list() => Some(d),
            Some(d) => return Err(format!("canvas {name}: draw needs a list of commands, not {}", d.to_json())),
        };
        let background = match cmd.get("background").filter(|c| !c.is_null()) {
            None => [0.0; 4],
            Some(c) => parse_color(c).ok_or_else(|| format!("canvas {name}: bad background {}", c.to_json()))?,
        };
        if self.ids.is_some() {
            // Picking draws nothing: the frame's canvases are already there.
            return Ok(());
        }
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (size, background.map(f32::to_bits), self.linear).hash(&mut h);
        if let Some(d) = draw {
            hash_node(d, &mut h);
        }
        let key = h.finish();
        let scoped = self.sc(name).into_owned();
        if self.textures.canvas_fresh(&scoped, size, key) {
            return Ok(());
        }
        let cmds = draw.map_or(Value::Array(Vec::new()), N::to_json);
        let scope = self.scope.clone();
        match self.textures.canvas_draw(&scoped, size, background, &cmds, &scope, self.linear, key).first() {
            None => Ok(()),
            Some(e) => Err(format!("canvas {name}: {e}")),
        }
    }

    /// The boxes (x0 y0 x1 y1, logical pixels) of a `group` with `clip`: the
    /// screen box of its rect, and that box within any enclosing clip. None
    /// without one.
    fn group_clip<'v, N: Node<'v>>(&self, cmd: N) -> Result<Option<([f32; 4], [f32; 4])>, String> {
        let Some(c) = cmd.get("clip").filter(|c| !c.is_null() && cmd.get("group").is_some()) else { return Ok(None) };
        let Some([x, y, w, h]) = fixed(Some(c)) else { return Err("group clip needs [x y w h]".into()) };
        let pts = [[x, y], [x + w, y], [x + w, y + h], [x, y + h]].map(|p| apply(self.xf, p));
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for [px, py] in pts {
            b = [b[0].min(px), b[1].min(py), b[2].max(px), b[3].max(py)];
        }
        let rect = b;
        if let Some(o) = self.clip {
            b = [b[0].max(o[0]), b[1].max(o[1]), b[2].min(o[2]), b[3].min(o[3])];
        }
        // An empty clip keeps its corner, so nothing draws.
        Ok(Some((rect, [b[0], b[1], b[2].max(b[0]), b[3].max(b[1])])))
    }

    /// The scene 3D commands go to now (started here if it is new), and its
    /// index in `clipped` (None: the view's own).
    fn scene3d(&mut self) -> (&mut Scene3d, Option<usize>) {
        let start = |b: &mut Self| {
            b.cut = true;
            b.stage += 2;
            Scene3d { split: Some(b.batches.len()), clip: b.clip, rect: b.rect, order: b.stage - 1, ..Default::default() }
        };
        match self.pass {
            None => {
                if self.scene.split.is_none() {
                    let s = start(self);
                    (self.scene.split, self.scene.order) = (s.split, s.order);
                }
                (&mut self.scene, None)
            }
            Some(Some(k)) => (&mut self.clipped[k], Some(k)),
            Some(None) => {
                let s = start(self);
                self.clipped.push(s);
                let k = self.clipped.len() - 1;
                self.pass = Some(Some(k));
                (&mut self.clipped[k], Some(k))
            }
        }
    }

    fn command3d<'v, N: Node<'v>>(&mut self, cmd: N) -> Result<(), String> {
        use crate::mesh;
        if cmd.get("camera3d").is_some() {
            let mut camera = mesh::Camera::parse(cmd)?;
            camera.fog = parse_fog(cmd, camera.far)?;
            self.scene3d().0.camera = camera;
        } else if let Some(dir) = cmd.get("light3d") {
            let d = mesh::Light::default();
            let lin3 = |v: Option<N>, d: [f32; 3]| match v {
                None => Ok(d),
                Some(v) => parse_color(v).map(|c| [c[0], c[1], c[2]]).ok_or(format!("light3d: bad color {}", v.to_json())),
            };
            if let Some(pos) = cmd.get("pos") {
                // A point light. `light3d` itself only says so: true, nil or a name.
                if !(dir.is_null() || dir.as_bool() == Some(true) || dir.as_str().is_some()) {
                    return Err("light3d with pos is a point light: give light3d: true (not a direction)".into());
                }
                let Some(p) = fixed::<N, 3>(Some(pos)) else { return Err("light3d pos needs [x y z]".into()) };
                let p = match self.xf3 {
                    Some(g) => mesh::transform_point(&g, p),
                    None => p,
                };
                let positive = |k: &str, d: f32| match cmd.get(k) {
                    None => Ok(d),
                    Some(v) => match v.as_f64() {
                        Some(x) if x > 0.0 && x.is_finite() => Ok(x as f32),
                        _ => Err(format!("light3d {k} needs a number above 0, not {}", v.to_json())),
                    },
                };
                let range = positive("range", 5.0)?;
                let energy = match cmd.get("energy") {
                    None => 1.0,
                    Some(v) => match v.as_f64() {
                        Some(x) if x >= 0.0 && x.is_finite() => x as f32,
                        _ => return Err(format!("light3d energy needs a number, 0 or more, not {}", v.to_json())),
                    },
                };
                let color = lin3(cmd.get("color"), [1.0; 3])?.map(|c| c * energy);
                self.scene3d().0.points.push(mesh::PointLight { pos: p, color, range });
                return Ok(());
            }
            let dir = match fixed(Some(dir)) {
                Some([x, y, z]) if x != 0.0 || y != 0.0 || z != 0.0 => mesh::normalize([x, y, z]),
                _ if dir.is_null() || dir.as_bool() == Some(true) => d.dir,
                _ => return Err("light3d needs a direction [x y z]".into()),
            };
            let shadows = match cmd.get("shadows") {
                None => None,
                Some(v) if v.as_bool() == Some(false) || v.is_null() => None,
                Some(v) if v.as_bool() == Some(true) => Some(mesh::Shadows::default()),
                Some(v) if v.get("size").is_some() || v.get("distance").is_some() || v.get("soft").is_some() => {
                    let dflt = mesh::Shadows::default();
                    let num = |k: &str, d: f32, lo: f32, hi: f32| match v.get(k) {
                        None => Ok(d),
                        Some(x) => match x.as_f64() {
                            Some(x) if x >= lo as f64 && x <= hi as f64 => Ok(x as f32),
                            _ => Err(format!("light3d shadows {k} needs a number from {lo} to {hi}, not {}", x.to_json())),
                        },
                    };
                    Some(mesh::Shadows {
                        size: num("size", dflt.size as f32, 64.0, 8192.0)?.round() as u32,
                        distance: num("distance", dflt.distance, 0.01, 1e6)?,
                        soft: num("soft", dflt.soft, 0.0, 8.0)?,
                    })
                }
                Some(v) => return Err(format!("light3d shadows is true or {{size distance soft}}, not {}", v.to_json())),
            };
            let light = mesh::Light { dir, color: lin3(cmd.get("color"), d.color)?, ambient: lin3(cmd.get("ambient"), d.ambient)?, shadows };
            self.scene3d().0.light = light;
        } else if let Some(list) = cmd.get("meshes") {
            return self.meshes(cmd, list);
        } else if let Some(list) = cmd.get("billboards") {
            return self.billboards(cmd, list);
        } else if let Some(list) = cmd.get("ribbon") {
            return self.ribbon(cmd, list);
        } else if let Some(name) = cmd.get("mesh") {
            let Some(name) = name.as_str() else { return Err("mesh needs a name".into()) };
            let model = mesh::model_matrix(cmd)?;
            let model = self.xf3.map_or(model, |g| mesh::mul(&g, &model));
            let tint = cmd.get("color").and_then(parse_color).unwrap_or([1.0; 4]);
            let unlit = cmd.get("unlit").and_then(N::as_bool).unwrap_or(false);
            let base = self.textures.mesh(&self.sc(name))?;
            let mut id = base;
            let looping = mesh_looping(cmd)?;
            let layers = cmd.get("anim").map(|a| anim_layers(cmd, a)).transpose()?;
            let morph_named = mesh_morph(cmd)?;
            let morph: Vec<(&str, f32)> = morph_named.iter().map(|(k, w)| (k.as_ref(), *w)).collect();
            if layers.is_some() || !morph.is_empty() {
                id = self.textures.posed_mesh(id, layers.as_deref().unwrap_or(&[]), looping, &morph)?;
            }
            let t = self.mesh_texture3d(cmd, "mesh", base)?;
            let blend = self.blend3(cmd)?;
            let (shader, shader_problem) = self.shader3(cmd);
            let (scene, pass) = self.scene3d();
            scene.draws.push(Draw3d {
                mesh: id,
                model,
                tint,
                unlit,
                texture: t.texture,
                linear: t.linear,
                uv_rect: t.uv_rect,
                repeat: t.repeat,
                uv_offset: t.uv_offset,
                billboard: None,
                batch: 0,
                blend,
                ribbon: None,
                shader: shader.clone(),
            });
            let layer = scene.order;
            if let (Some(ids), Some(name), false) = (&mut self.ids, cmd.get("id").and_then(N::as_str), self.no_ids) {
                self.id_meshes.push((ids.len(), id, model, pass));
                let shape = IdShape { id: name.to_string(), hull: Vec::new(), tris: Vec::new() };
                ids.push(IdRecord { shape, layer, depth: 0.0 });
            }
            if let Some(attach) = cmd.get("attach") {
                self.attach(attach, base, layers.as_deref(), looping, model)?;
            }
            return shader_problem.and(t.problem.map_or(Ok(()), Err));
        } else if cmd.get("billboard").is_some() {
            let t = self.texture3d(cmd, "billboard", "billboard")?;
            let (texture, mut uv_rect, [rw, rh]) = (t.texture, t.uv_rect, t.size);
            if texture == 1 {
                return Err("billboard needs an image name".into());
            }
            let w = num(cmd, "w", 1.0);
            let h = num(cmd, "h", if rw > 0.0 { w * rh / rw } else { w });
            let pos = match cmd.get("pos") {
                None => [0.0; 3],
                Some(p) => fixed(Some(p)).ok_or("billboard pos needs [x y z]")?,
            };
            let (pivot, lock_y, flip) = billboard_keys(cmd, "billboard")?;
            if flip {
                uv_rect[0] += uv_rect[2];
                uv_rect[2] = -uv_rect[2];
            }
            let tint = cmd.get("color").and_then(parse_color).unwrap_or([1.0; 4]);
            let unlit = cmd.get("unlit").and_then(N::as_bool).unwrap_or(false);
            let id = self.textures.mesh("billboard")?;
            let (pos, size) = self.board_in_group(pos, [w, h]);
            let billboard = Some(Billboard { pos, size, pivot, lock_y });
            let (linear, repeat, uv_offset) = (t.linear, t.repeat, t.uv_offset);
            let model = crate::mesh::IDENTITY;
            let blend = self.blend3(cmd)?;
            let (shader, shader_problem) = self.shader3(cmd);
            self.scene3d().0.draws.push(Draw3d { mesh: id, model, tint, unlit, texture, linear, uv_rect, repeat, uv_offset, billboard, batch: 0, blend, ribbon: None, shader });
            return shader_problem.and(t.problem.map_or(Ok(()), Err));
        }
        Ok(())
    }

    /// A 3D draw's `shader:` with its `params:` (None: the built-in), and
    /// what was wrong with them (drawn with the built-in shader then).
    fn shader3<'v, N: Node<'v>>(&mut self, cmd: N) -> (Option<Box<(u32, [f32; MAX_PARAMS])>>, Result<(), String>) {
        let Some(name) = cmd.get("shader").filter(|v| !v.is_null()) else { return (None, Ok(())) };
        let Some(name) = name.as_str() else { return (None, Err(format!("shader needs a name, not {}", name.to_json()))) };
        let saved = (self.shader, self.params);
        (self.shader, self.params) = (0, [0.0; MAX_PARAMS]);
        let r = self.use_shader(name, cmd, true);
        let out = (self.shader != 0).then(|| Box::new((self.shader, self.params)));
        (self.shader, self.params) = saved;
        (out, r)
    }

    /// A 3D draw's blend: its own `blend:`, else its group's.
    fn blend3<'v, N: Node<'v>>(&self, cmd: N) -> Result<Blend, String> {
        Ok(Blend::of(cmd)?.unwrap_or(self.blend))
    }

    /// A mesh's `attach` {node [commands]}: each node's commands drawn as
    /// in a 3D group whose matrix is where that node of the posed mesh is
    /// (`model` times the node's matrix), so a sword follows a hand.
    fn attach<'v, N: Node<'v>>(&mut self, attach: N, mesh: u32, layers: Option<&[AnimLayer]>, looping: bool, model: crate::mesh::Mat4) -> Result<(), String> {
        let shape = "mesh attach wants a map of node name to a list of commands";
        let entries: Vec<(std::borrow::Cow<'v, str>, N)> = attach.entries().ok_or(shape)?.collect();
        let names: Vec<&str> = entries.iter().map(|(k, _)| k.as_ref()).collect();
        let at = self.textures.mesh_nodes(mesh, layers, looping, &names)?;
        let outer = self.xf3;
        let mut problem = Ok(());
        for ((_, cmds), m) in entries.iter().zip(at) {
            let Some(cmds) = cmds.items() else {
                problem = problem.and(Err(shape.to_string()));
                continue;
            };
            self.xf3 = Some(crate::mesh::mul(&model, &m));
            for c in cmds {
                if let Err(e) = self.command(c)
                    && problem.is_ok() {
                    problem = Err(e);
                }
            }
        }
        self.xf3 = outer;
        problem
    }

    /// A billboard at `pos`, `size` big, inside the enclosing 3D groups: its
    /// position moves with them, and its width and height scale by their x
    /// and y scale (the lengths of the first two columns); it still faces the
    /// camera, so their rotation doesn't turn it.
    fn board_in_group(&self, pos: [f32; 3], [w, h]: [f32; 2]) -> ([f32; 3], [f32; 2]) {
        let Some(g) = self.xf3 else { return (pos, [w, h]) };
        let sx = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt();
        let sy = (g[4] * g[4] + g[5] * g[5] + g[6] * g[6]).sqrt();
        (crate::mesh::transform_point(&g, pos), [w * sx, h * sy])
    }

    /// `{meshes: [x y z ...], mesh: name}`: many copies of one mesh in one
    /// command, each at its own position, with its own `rots` (a yaw,
    /// `[x y z]` or `[x y z w]` each), `scales` (a number or `[x y z]` each)
    /// and `colors` when given, else the command's `rot`, `scale` and `color`.
    /// `texture`, `region`, `filter`, `repeat`, `offset`, `unlit` and `id`
    /// are shared. The renderer draws the batch as one instanced call.
    fn meshes<'v, N: Node<'v>>(&mut self, cmd: N, list: N) -> Result<(), String> {
        use crate::mesh;
        let a = batch_nums(list, 3, "meshes")?;
        let n = a.len() / 3;
        let Some(name) = cmd.get("mesh").and_then(N::as_str) else { return Err("meshes needs mesh: name".into()) };
        for k in ["pos", "matrix"] {
            if cmd.get(k).is_some_and(|v| !v.is_null()) {
                return Err(format!("meshes: no {k}; the list holds the positions, and a 3D group moves the whole batch"));
            }
        }
        let rot = match cmd.get("rot").filter(|v| !v.is_null()) {
            None => mesh::IDENTITY,
            Some(r) => mesh::parse_rot(r, "meshes")?,
        };
        let scale = match cmd.get("scale").filter(|v| !v.is_null()) {
            None => [1.0; 3],
            Some(v) => mesh::parse_scale(v, "meshes")?,
        };
        let rots = batch_spread(cmd, "rots", n, &[1, 3, 4], "meshes")?.map(|(r, per)| {
            r.chunks_exact(per)
                .map(|q| match *q {
                    [y] => mesh::euler_matrix([0.0, y, 0.0]),
                    [x, y, z] => mesh::euler_matrix([x, y, z]),
                    _ => mesh::quat_matrix([q[0], q[1], q[2], q[3]]),
                })
                .collect::<Vec<_>>()
        });
        let scales = batch_spread(cmd, "scales", n, &[1, 3], "meshes")?;
        let colors = batch_colors(cmd, "meshes")?;
        let tint = cmd.get("color").and_then(parse_color).unwrap_or([1.0; 4]);
        let unlit = unlit(cmd);
        let id = self.textures.mesh(&self.sc(name))?;
        let t = self.mesh_texture3d(cmd, "meshes", id)?;
        let blend = self.blend3(cmd)?;
        let (shader, shader_problem) = self.shader3(cmd);
        self.batch3d += 1;
        let (batch, xf3) = (self.batch3d, self.xf3);
        let pick = cmd.get("id").and_then(N::as_str).filter(|_| self.ids.is_some() && !self.no_ids).map(str::to_string);
        let (scene, pass) = self.scene3d();
        let layer = scene.order;
        scene.draws.reserve(n);
        let mut models = Vec::new();
        for (i, p) in a.chunks_exact(3).enumerate() {
            let s = match &scales {
                None => scale,
                Some((v, 1)) => [v[i]; 3],
                Some((v, _)) => [v[3 * i], v[3 * i + 1], v[3 * i + 2]],
            };
            let model = mesh::compose([p[0], p[1], p[2]], rots.as_ref().map_or(&rot, |r| &r[i]), s);
            let model = xf3.map_or(model, |g| mesh::mul(&g, &model));
            scene.draws.push(Draw3d {
                mesh: id,
                model,
                tint: colors.as_ref().map_or(tint, |c| c[i]),
                unlit,
                texture: t.texture,
                linear: t.linear,
                uv_rect: t.uv_rect,
                repeat: t.repeat,
                uv_offset: t.uv_offset,
                billboard: None,
                batch,
                blend,
                ribbon: None,
                shader: shader.clone(),
            });
            if pick.is_some() {
                models.push(model);
            }
        }
        if let (Some(name), Some(ids)) = (pick, &mut self.ids) {
            // Every item is picked as the batch's id, where it is drawn.
            for model in models {
                self.id_meshes.push((ids.len(), id, model, pass));
                ids.push(IdRecord { shape: IdShape { id: name.clone(), hull: Vec::new(), tris: Vec::new() }, layer, depth: 0.0 });
            }
        }
        shader_problem.and(t.problem.map_or(Ok(()), Err))
    }

    /// `{billboards: [x y z ...], billboard: image}`: many billboards of one
    /// image in one command, each at its own position, with its own `ws`,
    /// `hs`, `colors` and `regions` when given, else the command's `w`, `h`,
    /// `color` and `region`. `pivot`, `lock`, `flip-x`, `filter`, `repeat`,
    /// `offset` and `unlit` are shared. Each still sorts far to near with
    /// the other billboards; the renderer draws runs of them as one call.
    fn billboards<'v, N: Node<'v>>(&mut self, cmd: N, list: N) -> Result<(), String> {
        let a = batch_nums(list, 3, "billboards")?;
        let n = a.len() / 3;
        let Some(name) = cmd.get("billboard").and_then(N::as_str) else { return Err("billboards needs billboard: image".into()) };
        let mut t = self.texture3d(cmd, "billboards", "billboard")?;
        let colors = batch_colors(cmd, "billboards")?;
        let ws = batch_each(cmd, "ws", n, "billboards")?;
        let hs = batch_each(cmd, "hs", n, "billboards")?;
        let (pivot, lock_y, flip) = billboard_keys(cmd, "billboards")?;
        // Per-item regions: (uv rect, uv offset, size in pixels) each.
        type Part = ([f32; 4], [f32; 2], [f32; 2]);
        let regions: Option<Vec<Part>> = match cmd.get("regions").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => {
                let (Some(len), Some(items)) = (v.len(), v.items()) else { return Err("billboards: regions needs a list".into()) };
                if len != n {
                    return Err(format!("billboards: {n} items but {len} regions"));
                }
                if t.repeat != [false, false] {
                    t.problem = Some(format!("billboards {name}: an atlas region can't repeat (repeat ignored); give the image a file of its own"));
                    t.repeat = [false, false];
                }
                let sheet = self.sc(name).into_owned();
                let mut seen: HashMap<String, Part> = HashMap::new();
                let mut out = Vec::with_capacity(n);
                for r in items {
                    let Some(r) = r.as_str() else { return Err(format!("billboards {name}: region {} is not a name", r.to_json())) };
                    if let Some(&u) = seen.get(r) {
                        out.push(u);
                        continue;
                    }
                    let rect = self.textures.region(&sheet, r).map_err(|e| format!("billboards {name}: {e}"))?.rect;
                    let (uv, off) = region_uv(t.sheet, rect, t.offset);
                    seen.insert(r.to_string(), (uv, off, [rect[2], rect[3]]));
                    out.push((uv, off, [rect[2], rect[3]]));
                }
                Some(out)
            }
        };
        let tint = cmd.get("color").and_then(parse_color).unwrap_or([1.0; 4]);
        let unlit = unlit(cmd);
        let id = self.textures.mesh("billboard")?;
        let blend = self.blend3(cmd)?;
        let (shader, shader_problem) = self.shader3(cmd);
        self.batch3d += 1;
        let batch = self.batch3d;
        let (w0, h0) = (cmd.get("w").and_then(N::as_f64).map(|x| x as f32), cmd.get("h").and_then(N::as_f64).map(|x| x as f32));
        let mut items = Vec::with_capacity(n);
        for (i, p) in a.chunks_exact(3).enumerate() {
            let (mut uv_rect, uv_offset, [rw, rh]) = regions.as_ref().map_or((t.uv_rect, t.uv_offset, t.size), |r| r[i]);
            if flip {
                uv_rect[0] += uv_rect[2];
                uv_rect[2] = -uv_rect[2];
            }
            let w = ws.as_ref().map_or(w0.unwrap_or(1.0), |v| v[i]);
            let h = match (&hs, h0) {
                (Some(v), _) => v[i],
                (None, Some(h)) => h,
                (None, None) if rw > 0.0 => w * rh / rw,
                _ => w,
            };
            let (pos, size) = self.board_in_group([p[0], p[1], p[2]], [w, h]);
            items.push(Draw3d {
                mesh: id,
                model: crate::mesh::IDENTITY,
                tint: colors.as_ref().map_or(tint, |c| c[i]),
                unlit,
                texture: t.texture,
                linear: t.linear,
                uv_rect,
                repeat: t.repeat,
                uv_offset,
                billboard: Some(Billboard { pos, size, pivot, lock_y }),
                batch,
                blend,
                ribbon: None,
                shader: shader.clone(),
            });
        }
        self.scene3d().0.draws.extend(items);
        shader_problem.and(t.problem.map_or(Ok(()), Err))
    }

    /// `{ribbon: [x y z ...]}`: a strip through two or more points, turned
    /// to the camera as it bends (or lying across `facing: [x y z]`):
    /// `width` (default 0.2) or `widths` (one per point), `color` or
    /// `colors` (one per point, multiplied by `color`), `texture` (u along
    /// the strip, 0..1 or one image every `uv-length` units; v across) with
    /// `region`, `filter`, `repeat` and `offset`, and `blend`. Not lit; fog
    /// applies. 3D groups move its points and scale its width.
    fn ribbon<'v, N: Node<'v>>(&mut self, cmd: N, list: N) -> Result<(), String> {
        use crate::mesh;
        let a = batch_nums(list, 3, "ribbon")?;
        let n = a.len() / 3;
        if n < 2 {
            return Err(format!("ribbon needs two or more points [x y z ...], got {n}"));
        }
        let width = match cmd.get("width").filter(|v| !v.is_null()) {
            None => 0.2,
            Some(v) => v.as_f64().filter(|w| w.is_finite()).ok_or(format!("ribbon width needs a number, not {}", v.to_json()))? as f32,
        };
        let mut widths = batch_each(cmd, "widths", n, "ribbon")?.unwrap_or_else(|| vec![width; n]);
        let colors = match cmd.get("colors").filter(|c| !c.is_null()) {
            None => vec![[1.0; 4]; n],
            Some(cs) => {
                let (Some(len), Some(items)) = (cs.len(), cs.items()) else { return Err("ribbon: colors needs a list".into()) };
                if len != n {
                    return Err(format!("ribbon: {n} points but {len} colors"));
                }
                items.map(|c| parse_color(c).ok_or_else(|| format!("ribbon: bad color {}", c.to_json()))).collect::<Result<_, _>>()?
            }
        };
        let facing = match cmd.get("facing").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => match fixed::<N, 3>(Some(v)) {
                Some(f) if f != [0.0; 3] => Some(f),
                _ => return Err(format!("ribbon facing needs [x y z], not {}", v.to_json())),
            },
        };
        let uv_length = match cmd.get("uv-length").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => Some(v.as_f64().filter(|l| *l > 0.0 && l.is_finite()).ok_or(format!("ribbon uv-length needs a number over 0, not {}", v.to_json()))? as f32),
        };
        let mut points: Vec<[f32; 3]> = a.chunks_exact(3).map(|p| [p[0], p[1], p[2]]).collect();
        let mut facing = facing;
        if let Some(g) = self.xf3 {
            points = points.into_iter().map(|p| mesh::transform_point(&g, p)).collect();
            let sx = (g[0] * g[0] + g[1] * g[1] + g[2] * g[2]).sqrt();
            widths.iter_mut().for_each(|w| *w *= sx);
            // A direction: the matrix's turn only (no translation).
            facing = facing.map(|f| mesh::normalize([0, 1, 2].map(|r| g[r] * f[0] + g[4 + r] * f[1] + g[8 + r] * f[2])));
        }
        let t = self.texture3d(cmd, "ribbon", "texture")?;
        let tint = cmd.get("color").and_then(parse_color).unwrap_or([1.0; 4]);
        let blend = self.blend3(cmd)?;
        let (shader, shader_problem) = self.shader3(cmd);
        let ribbon = Some(Box::new(mesh::Ribbon { points, widths, colors, facing, uv_length }));
        self.scene3d().0.draws.push(Draw3d {
            mesh: RIBBON_MESH,
            model: mesh::IDENTITY,
            tint,
            unlit: true,
            texture: t.texture,
            linear: t.linear,
            uv_rect: t.uv_rect,
            repeat: t.repeat,
            uv_offset: t.uv_offset,
            billboard: None,
            batch: 0,
            blend,
            ribbon,
            shader,
        });
        shader_problem.and(t.problem.map_or(Ok(()), Err))
    }

    /// The image a 3D draw names under `key` (with the command's `region` and
    /// `filter`, `repeat` and `offset`). No image is the white texture, so a
    /// mesh keeps its own colours.
    fn texture3d<'v, N: Node<'v>>(&mut self, cmd: N, what: &str, key: &str) -> Result<Tex3d, String> {
        let Some(name) = cmd.get(key).filter(|v| !v.is_null() && v.as_bool() != Some(false)) else {
            return Ok(Tex3d {
                texture: 1,
                linear: false,
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                size: [1.0, 1.0],
                repeat: [false; 2],
                uv_offset: [0.0; 2],
                sheet: [1.0, 1.0],
                offset: [0.0; 2],
                problem: None,
            });
        };
        let Some(name) = name.as_str() else { return Err(format!("{what} {key} needs an image name")) };
        let linear = self.filter(cmd, what)?;
        let sheet = self.sc(name);
        let Some((tex, tw, th)) = self.image(&sheet) else {
            return Err(format!("no sprite {}", asset_file(name, "png")));
        };
        let region = match cmd.get("region").and_then(N::as_str) {
            Some(r) => Some(self.textures.region(&sheet, r).map_err(|e| format!("{what} {name}: {e}"))?),
            None => None,
        };
        let [rx, ry, rw, rh] = region.map_or([0.0, 0.0, tw, th], |r| r.rect);
        let mut repeat = parse_repeat(cmd, what)?;
        let mut problem = None;
        if repeat != [false, false] && region.is_some() {
            // Wrapping happens on the whole sheet, so a region would repeat
            // its neighbours: drawn without repeat, and said.
            problem = Some(format!("{what} {name}: an atlas region can't repeat (repeat ignored); give the image a file of its own"));
            repeat = [false, false];
        }
        let [ox, oy] = parse_offset(cmd, what)?;
        if !(ox.is_finite() && oy.is_finite()) {
            return Err(format!("{what} offset needs [u v]"));
        }
        let (uv_rect, uv_offset) = region_uv([tw, th], [rx, ry, rw, rh], [ox, oy]);
        Ok(Tex3d { texture: tex, linear, uv_rect, size: [rw, rh], repeat, uv_offset, sheet: [tw, th], offset: [ox, oy], problem })
    }

    /// A mesh draw's image: the `texture` it names, else the image its file
    /// brings (a glTF file's base colour textures), else none (`texture:
    /// false` too). A file's image is drawn smooth unless `filter` says
    /// otherwise, and repeats only when it is the file's one image.
    fn mesh_texture3d<'v, N: Node<'v>>(&mut self, cmd: N, what: &str, mesh: u32) -> Result<Tex3d, String> {
        if cmd.get("texture").is_some_and(|v| !v.is_null()) {
            return self.texture3d(cmd, what, "texture");
        }
        let Some((name, repeat)) = self.textures.mesh_texture(mesh) else {
            return self.texture3d(cmd, what, "texture");
        };
        let Some((texture, tw, th)) = self.textures.sprite(&name) else {
            return self.texture3d(cmd, what, "texture");
        };
        let linear = match cmd.get("filter").filter(|f| !f.is_null()) {
            Some(_) => self.filter(cmd, what)?,
            None => true,
        };
        let (uv_rect, uv_offset) = region_uv([tw, th], [0.0, 0.0, tw, th], [0.0, 0.0]);
        Ok(Tex3d {
            texture,
            linear,
            uv_rect,
            size: [tw, th],
            repeat: [repeat; 2],
            uv_offset,
            sheet: [tw, th],
            offset: [0.0; 2],
            problem: None,
        })
    }

    /// `{particles: name, t, seed, x, y, rot, scale, with, path}`: a
    /// particle system's live particles, worked out by the renderer
    /// (crates/gay-particles) and drawn as ordinary batches, one per output
    /// block. The command's `blend` is its outputs' unless they name one.
    fn particles<'v, N: Node<'v>>(&mut self, cmd: N) -> Result<(), String> {
        let mut v = cmd.to_json();
        let Some(name) = v.get("particles").and_then(Value::as_str) else { return Err("particles needs a system name".into()) };
        let scoped = self.sc(name).into_owned();
        // A hosted game's system drawn by its host ("id:name", host-asset):
        // its sprites are that game's assets too.
        let hosted_scope = match name.split_once(':') {
            Some((id, _)) if self.scope.is_empty() && self.hosted.contains_key(id) => Some(scope_prefix(id)),
            _ => None,
        };
        v["particles"] = Value::String(scoped);
        let (outer, outer_lit) = (self.blend, self.lit);
        self.blend = Blend::of(cmd)?.unwrap_or(outer);
        if unlit(cmd) {
            self.lit = None;
        }
        // Swapped only past the last early return, so it is always put back.
        let saved_scope = hosted_scope.map(|p| std::mem::replace(&mut self.scope, p));
        // Picking needs the particles' vertices: a command with an id is
        // worked out on the CPU.
        let picked = self.ids.is_some() && !self.no_ids && cmd.get("id").is_some();
        // The GPU particle shader has no lights: lit particles are worked
        // out on the CPU too.
        let lit = self.lit.is_some();
        let r = match self.textures.particle_plan(&v).filter(|_| !picked && !lit) {
            Some(Err(e)) => Err(e),
            Some(Ok(plan)) => match self.gpu_particles(&plan) {
                Some(r) => r,
                None => self.cpu_particles(&v),
            },
            None => self.cpu_particles(&v),
        };
        (self.blend, self.lit) = (outer, outer_lit);
        if let Some(sc) = saved_scope {
            self.scope = sc;
        }
        r
    }

    /// The particles of command `v`, worked out on the CPU and drawn as
    /// ordinary batches, one per output block.
    fn cpu_particles(&mut self, v: &Value) -> Result<(), String> {
        let cmds = self.textures.particles(v)?;
        let mut problem = Ok(());
        for c in &cmds {
            if let Err(e) = self.draw_command(c)
                && problem.is_ok() {
                problem = Err(e);
            }
        }
        problem
    }

    /// One GPU batch per output block of a planned `{particles ...}`
    /// command, or None when it has to be drawn on the CPU after all (draw
    /// order would show, or a sprite isn't loaded).
    fn gpu_particles(&mut self, plan: &ParticlePlan) -> Option<Result<(), String>> {
        use gay_particles::system::Look;
        let sys = &plan.sys;
        let mut draws = Vec::new();
        for (i, o) in sys.outputs.iter().enumerate() {
            let blend = match o.blend.as_deref() {
                Some("add") => Blend::Add,
                Some("alpha") => Blend::Alpha,
                _ => self.blend,
            };
            // Several spawn blocks interleave by spawn time on the CPU,
            // block by block on the GPU: only additive blending hides that.
            if blend == Blend::Alpha && gay_particles::gpu::order_differs(sys) {
                return None;
            }
            let (texture, linear, uvs) = match &o.look {
                Look::Sprite { image, region, clip, .. } => {
                    let sheet = self.sc(image).into_owned();
                    let (tex, tw, th) = self.image(&sheet)?;
                    let uv = |b: &mut Self, r: Option<&str>| -> Option<[f32; 4]> {
                        let [x, y, w, h] = match r {
                            Some(r) => b.textures.region(&sheet, r).ok()?.rect,
                            None => [0.0, 0.0, tw, th],
                        };
                        Some([x / tw, y / th, (x + w) / tw, (y + h) / th])
                    };
                    let uvs: Option<Vec<[f32; 4]>> = match clip.as_ref().filter(|c| !c.frames.is_empty()) {
                        Some(c) => c.frames.iter().map(|f| uv(self, Some(f))).collect(),
                        None => uv(self, region.as_deref()).map(|u| vec![u]),
                    };
                    (tex, self.linear, uvs?)
                }
                _ => (WHITE_TEXTURE, false, Vec::new()),
            };
            let p = gay_particles::gpu::program(sys, &plan.runs, &plan.inst, plan.quality, self.xf, i, &uvs).ok()?;
            draws.push((texture, linear, blend, p));
        }
        for (texture, linear, blend, p) in draws {
            if p.count == 0 {
                continue;
            }
            self.cut = false;
            self.batches.push(Batch {
                texture,
                shader: 0,
                params: [0.0; MAX_PARAMS],
                verts: Vec::new(),
                clip: self.clip,
                linear,
                blend,
                particles: Some(Box::new(ParticleDraw { words: p.words, count: p.count })),
                lit: self.lit,
                normal: None,
                images: [0; IMAGE_SLOTS],
            });
        }
        Some(Ok(()))
    }

    /// An asset or shader name as the textures know it: inside a viewport,
    /// with the hosted game's prefix. Outside one, "id:name" names hosted
    /// game id's asset (the prelude's `host-asset`, for an editor's palette).
    fn sc<'n>(&self, name: &'n str) -> std::borrow::Cow<'n, str> {
        if self.scope.is_empty() {
            match name.split_once(':') {
                Some((id, bare)) if self.hosted.contains_key(id) => {
                    std::borrow::Cow::Owned(format!("{}{bare}", scope_prefix(id)))
                }
                _ => std::borrow::Cow::Borrowed(name),
            }
        } else {
            std::borrow::Cow::Owned(format!("{}{name}", self.scope))
        }
    }

    /// `{viewport: id, rect: [x y w h], camera: {x y zoom}, camera3d: {...}}`:
    /// the hosted game's last view, fitted into the rect (see
    /// `viewport_transform`). It is drawn as a `group` with `clip: rect`
    /// (its 3D projected into the fitted canvas, not the whole rect), the
    /// game's background behind it, its assets and shaders from its
    /// own folder, and its ids left out of the editor's picks.
    fn viewport<'v, N: Node<'v>>(&mut self, v: N, cmd: N) -> Result<(), String> {
        let Some(id) = v.as_str() else { return Err("viewport needs a game id".into()) };
        let Some([x, y, w, h]) = fixed(cmd.get("rect")) else { return Err("viewport needs rect: [x y w h]".into()) };
        if !self.scope.is_empty() {
            return Err("a hosted game can't draw a viewport".into());
        }
        // Not open yet (or closed): nothing to draw.
        let Some(game) = self.hosted.get(id).cloned() else { return Ok(()) };
        let m = viewport_transform([x, y, w, h], game.size, &game.scale, cmd.get("camera"));
        let camera3d = viewport_camera3d(cmd)?;
        let view3d = View3d::of(cmd)?;
        let mut children = Vec::with_capacity(game.view.len() + 2);
        children.push(serde_json::json!({"rect": [0, 0, game.size.0, game.size.1], "color": game.background}));
        children.extend(with_camera3d(&game.view, camera3d.as_ref()));
        // Drawn like a `group` with `clip: rect`, except that its 3D projects
        // into the game's own (fitted) canvas, as in a window, and not over
        // the whole rect: the rect only cuts it.
        let clip_cmd = serde_json::json!({"group": [], "clip": [x, y, w, h]});
        let (_, clip) = self.group_clip(&clip_cmd)?.expect("a clip");
        let (outer, outer_clip, outer_rect, outer_pass) = (self.xf, self.clip, self.rect, self.pass);
        self.xf = compose(outer, m);
        let (gw, gh) = (game.size.0.max(1) as f32, game.size.1.max(1) as f32);
        let mut canvas = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for p in [[0.0, 0.0], [gw, 0.0], [gw, gh], [0.0, gh]].map(|p| apply(self.xf, p)) {
            canvas = [canvas[0].min(p[0]), canvas[1].min(p[1]), canvas[2].max(p[0]), canvas[3].max(p[1])];
        }
        (self.clip, self.rect, self.pass) = (Some(clip), Some(canvas), Some(None));
        let saved = (std::mem::replace(&mut self.scope, scope_prefix(id)), self.no_ids, self.linear, self.blend);
        (self.no_ids, self.linear, self.blend) = (true, game.linear, Blend::Alpha);
        // The host's lights don't reach into a hosted game's view.
        let saved_lit = (self.lit.take(), self.light_set.take());
        let mut r = Ok(());
        let first_scene = self.clipped.len();
        for c in &children {
            if let Err(e) = self.command(c)
                && r.is_ok() {
                r = Err(e);
            }
        }
        // Its 3D went to scenes of its own (pass Some(None) above).
        if view3d != View3d::default() {
            for scene in &mut self.clipped[first_scene..] {
                view3d.apply(scene);
            }
        }
        (self.scope, self.no_ids, self.linear, self.blend) = saved;
        (self.lit, self.light_set) = saved_lit;
        (self.xf, self.clip, self.rect, self.pass) = (outer, outer_clip, outer_rect, outer_pass);
        if let Some(e) = &game.error {
            // The hosted game's error, on a red bar along the top of the rect.
            let line = e.lines().next().unwrap_or("");
            let size = 1.0;
            let fit = ((w - 8.0) / (8.0 * size)).max(0.0) as usize;
            let shown: String = line.chars().take(fit).collect();
            self.solid_quad([[x, y], [x + w, y], [x + w, y + 14.0], [x, y + 14.0]], [0.6, 0.02, 0.02, 0.9]);
            self.text(&shown, x + 4.0, y + 3.0, size, [1.0; 4]);
        }
        r
    }

    /// `occluder: true` on a command in a lit group: its outline, placed by
    /// the group transforms, blocks its group's lights (`LightSet::edges`).
    /// Polys, polylines and lines use their own points (a poly may be
    /// concave; an open polyline or line blocks from both sides), rects and
    /// circles their shapes, and sprites, tilemaps and anything else the
    /// boxes they drew: each quad of a `sprites` or `tilemap` its own box,
    /// with the edges two touching boxes share left out, so a wall of
    /// tiles is one outline.
    fn occluder<'v, N: Node<'v>>(&mut self, cmd: N, mark: (usize, usize, usize), set: usize) -> Result<(), String> {
        let m = self.xf;
        let at = |ps: &[[f32; 2]]| ps.iter().map(|&p| apply(m, p)).collect::<Vec<_>>();
        let rot = num(cmd, "rot", 0.0);
        // The same polygon circle_shape draws, so the outline hugs the body.
        let k = (m[0] * m[3] - m[1] * m[2]).abs().sqrt();
        let ring = |[x, y, r]: [f32; 3]| {
            let n = ((r * k * 0.8) as usize).clamp(12, 64);
            (0..n).map(|i| {
                let a = i as f32 / n as f32 * std::f32::consts::TAU;
                [x + r * a.cos(), y + r * a.sin()]
            }).collect::<Vec<_>>()
        };
        let mut edges = Vec::new();
        if let Some(r) = cmd.get("rect").filter(|r| r.is_list()) {
            if let Some(r) = fixed(Some(r)) {
                closed_edges(&at(&rotated(r, rot)), &mut edges);
            }
        } else if let Some(c) = cmd.get("circle").filter(|c| c.is_list()) {
            if let Some(c) = fixed(Some(c)) {
                closed_edges(&at(&ring(c)), &mut edges);
            }
        } else if let Some(r) = cmd.get("rects") {
            let a = batch_nums(r, 4, "rects")?;
            let rots = batch_rots(cmd, a.len() / 4, "rects")?;
            let mut boxes = Vec::new();
            for (i, q) in a.chunks_exact(4).enumerate() {
                closed_edges(&at(&rotated([q[0], q[1], q[2], q[3]], rots.as_ref().map_or(rot, |r| r[i]))), &mut boxes);
            }
            edges.extend(without_shared(boxes));
        } else if let Some(c) = cmd.get("circles") {
            for q in batch_nums(c, 3, "circles")?.chunks_exact(3) {
                closed_edges(&at(&ring([q[0], q[1], q[2]])), &mut edges);
            }
        } else if let Some(l) = cmd.get("line").filter(|l| l.is_list()) {
            if let Some([x1, y1, x2, y2]) = fixed(Some(l)) {
                open_edges(&at(&[[x1, y1], [x2, y2]]), &mut edges);
            }
        } else if let Some(p) = cmd.get("poly").filter(|p| p.is_list()) {
            closed_edges(&at(&poly_points(p)?), &mut edges);
        } else if let Some(p) = cmd.get("polyline") {
            let pts = at(&line_points(p, "polyline")?);
            if cmd.get("closed").and_then(N::as_bool).unwrap_or(false) {
                closed_edges(&pts, &mut edges);
            } else {
                open_edges(&pts, &mut edges);
            }
        } else if cmd.get("sprites").is_some() || cmd.get("tilemap").is_some() {
            // Every quad drawn (6 vertices each, already transformed).
            let mut boxes = Vec::new();
            for q in self.verts_since(mark).chunks_exact(6) {
                closed_edges(&convex_hull(q.to_vec()), &mut boxes);
            }
            edges.extend(without_shared(boxes));
        } else if cmd.get("group").is_some() {
            return Err("occluder: true works on shapes, sprites and tilemaps, not a group: put it on its children".into());
        } else {
            closed_edges(&convex_hull(self.verts_since(mark)), &mut edges);
        }
        let total: usize = self.lights.iter().map(|s| s.edges.len()).sum();
        let room = MAX_EDGES.saturating_sub(total);
        let over = edges.len() > room;
        edges.truncate(room);
        self.lights[set].edges.extend(edges);
        if over {
            return Err(format!("more than {MAX_EDGES} occluder edges in one frame: the rest cast no shadow"));
        }
        Ok(())
    }

    /// `{light2d: [x y], radius, color, energy, cone, rot, soft}`: a light
    /// for the lit group it is in, placed by the group transforms.
    fn light2d<'v, N: Node<'v>>(&mut self, p: N, cmd: N) -> Result<(), String> {
        let Some([x, y]) = fixed(Some(p)) else { return Err("light2d needs [x y]".into()) };
        let Some(set) = self.light_set else {
            return Err("light2d outside a lit group does nothing: put it in a group with ambient".into());
        };
        let color = match cmd.get("color").filter(|c| !c.is_null()) {
            None => [1.0; 4],
            Some(c) => parse_color(c).ok_or_else(|| format!("light2d: bad color {}", c.to_json()))?,
        };
        let energy = num(cmd, "energy", 1.0).max(0.0);
        let radius = num(cmd, "radius", 100.0);
        if !(radius > 0.0) {
            return Err(format!("light2d radius must be above 0, not {radius}"));
        }
        let cone = num(cmd, "cone", 0.0);
        let soft = num(cmd, "soft", 0.2).clamp(0.0, 1.0);
        let rot = num(cmd, "rot", 0.0);
        let total: usize = self.lights.iter().map(|s| s.lights.len()).sum();
        if total >= MAX_LIGHTS {
            return Err(format!("more than {MAX_LIGHTS} light2d lights in one frame: the rest are left out"));
        }
        let m = self.xf;
        // The radius grows with the group's scale (its average, when the
        // two axes differ); the direction turns and flips with it.
        let k = (m[0] * m[3] - m[1] * m[2]).abs().sqrt();
        let (s, c) = rot.sin_cos();
        let d = [m[0] * c + m[2] * s, m[1] * c + m[3] * s];
        let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
        let dir = if len > 1e-9 { [d[0] / len, d[1] / len] } else { [1.0, 0.0] };
        let half = cone / 2.0;
        let cone = if cone > 0.0 && half < std::f32::consts::PI {
            [half.cos(), (half * (1.0 - soft)).cos().max(half.cos() + 1e-4)]
        } else {
            [-2.0, -1.0]
        };
        self.lights[set as usize].lights.push(Light2d {
            pos: apply(m, [x, y]),
            radius: radius * k,
            color: [color[0] * energy, color[1] * energy, color[2] * energy],
            dir,
            cone,
            height: num(cmd, "height", radius / 4.0).max(0.0) * k,
            shadows: cmd.get("shadows").and_then(N::as_bool).unwrap_or(true),
            penumbra: num(cmd, "penumbra", 0.0).max(0.0) * k,
        });
        Ok(())
    }

    /// `normal: name` on a sprite, sprites or tilemap: assets/name.png, laid
    /// out like the command's image (same regions, same tiles), whose
    /// colours are the surface's directions for the lit group's lights
    /// (OpenGL style: red right, green up, blue out of the screen). Outside
    /// a lit group it changes nothing.
    fn normal_map<'v, N: Node<'v>>(&mut self, cmd: N) -> Result<Option<u32>, String> {
        let Some(v) = cmd.get("normal").filter(|v| !v.is_null()) else { return Ok(None) };
        let Some(name) = v.as_str() else { return Err(format!("normal needs an image name, not {}", v.to_json())) };
        if !["sprite", "sprites", "tilemap"].iter().any(|k| cmd.get(k).is_some()) {
            return Err(format!("normal: {name} only works on sprite, sprites and tilemap"));
        }
        let scoped = self.sc(name);
        match self.image(&scoped) {
            Some((tex, _, _)) => Ok(Some(tex)),
            None => Err(format!("no normal map {}", asset_file(name, "png"))),
        }
    }

    /// A sprite or tilemap's `filter:` (`nearest` or `linear`), else the
    /// game's default (`config: filter`): true for smooth sampling.
    fn filter<'v, N: Node<'v>>(&self, cmd: N, what: &str) -> Result<bool, String> {
        match cmd.get("filter") {
            None => Ok(self.linear),
            Some(f) if f.is_null() => Ok(self.linear),
            Some(f) => match f.as_str() {
                Some("nearest") => Ok(false),
                Some("linear") => Ok(true),
                _ => Err(format!("{what} filter needs nearest or linear, not {}", f.to_json())),
            },
        }
    }

    /// Select shader `name` for the next shape, with params from `cmd`.
    fn use_shader<'v, N: Node<'v>>(&mut self, name: &str, cmd: N, three: bool) -> Result<(), String> {
        let Some((id, params)) = self.textures.shader(&self.sc(name)) else {
            return Err(format!("unknown or broken shader {name:?}"));
        };
        if let Err(e) = self.textures.shader_works(id, three) {
            return Err(format!("shader {name}: {e}"));
        }
        self.shader = id;
        self.params = [0.0; MAX_PARAMS];
        let mut images = [0; IMAGE_SLOTS];
        let mut unseen = Vec::new();
        for (slot, img) in self.textures.shader_images(id).iter().enumerate().take(IMAGE_SLOTS) {
            match self.image(&self.sc(img)) {
                Some((t, _, _)) => images[slot] = t,
                None => unseen.push(img.clone()),
            }
        }
        self.shader_imgs.insert(id, images);
        let given = cmd.get("params").filter(|g| g.is_map());
        let (mut missing, mut bad) = (Vec::new(), Vec::new());
        for p in params.iter() {
            match given.and_then(|g| g.get(&p.name)) {
                Some(v) => {
                    if let Err(e) = p.fill(v, &mut self.params) {
                        bad.push(e);
                    }
                }
                None => missing.push(p.name.as_str()),
            }
        }
        // Free names in a shader become parameters, so a typo shows
        // up here as a missing or unknown parameter.
        let unknown: Vec<String> = given
            .and_then(N::entries)
            .into_iter()
            .flatten()
            .map(|(k, _)| k.into_owned())
            .filter(|k| !params.iter().any(|p| &p.name == k))
            .collect();
        if !unseen.is_empty() {
            Err(format!("shader {name}: no image {} (draw a group into it first, or a canvas, or add assets/<name>.png); it reads clear", unseen.join(", ")))
        } else if !missing.is_empty() {
            Err(format!("shader {name}: missing params {} (using 0)", missing.join(", ")))
        } else if !unknown.is_empty() {
            Err(format!("shader {name}: unknown params {}", unknown.join(", ")))
        } else if !bad.is_empty() {
            Err(format!("shader {name}: {}", bad.join("; ")))
        } else {
            Ok(())
        }
    }

    fn rect_shape(&mut self, r: [f32; 4], rot: f32, fill: bool, lw: f32, color: [f32; 4]) {
        let pts = rotated(r, rot);
        if fill {
            self.solid_quad(pts, color);
        } else {
            self.polygon(&pts, false, lw, color);
        }
    }

    fn circle_shape(&mut self, [x, y, r]: [f32; 3], fill: bool, lw: f32, color: [f32; 4]) {
        // More segments when a group scales the circle up.
        let k = (self.xf[0] * self.xf[3] - self.xf[1] * self.xf[2]).abs().sqrt();
        let n = ((r * k * 0.8) as usize).clamp(12, 64);
        let pts: Vec<[f32; 2]> = (0..n)
            .map(|i| {
                let a = i as f32 / n as f32 * std::f32::consts::TAU;
                [x + r * a.cos(), y + r * a.sin()]
            })
            .collect();
        self.polygon(&pts, fill, lw, color);
    }

    /// `{sprites: [x y w h ...], sprite: name}`: many copies of one image in
    /// one command, each placed like a plain `sprite` (no fit, slice or
    /// repeat), with its own `rots`, `regions` and `colors` when given (else
    /// the command's `rot`, `region` and `color`). `pivot`, `flip-x`,
    /// `flip-y` and `filter` are shared.
    fn sprites<'v, N: Node<'v>>(&mut self, cmd: N, list: N, color: [f32; 4], rot: f32) -> Result<(), String> {
        let a = batch_nums(list, 4, "sprites")?;
        let n = a.len() / 4;
        let Some(name) = cmd.get("sprite").and_then(N::as_str) else { return Err("sprites needs sprite: name".into()) };
        let linear = self.filter(cmd, "sprites")?;
        let sheet = self.sc(name);
        let Some((tex, tw, th)) = self.image(&sheet) else {
            return Err(format!("no sprite {}", asset_file(name, "png")));
        };
        let colors = batch_colors(cmd, "sprites")?;
        let rots = batch_rots(cmd, n, "sprites")?;
        let mut regions: HashMap<String, Region> = HashMap::new();
        let mut region_of = |b: &mut Self, r: N| -> Result<Region, String> {
            let Some(r) = r.as_str() else { return Err(format!("sprites {name}: region {} is not a name", r.to_json())) };
            if let Some(&reg) = regions.get(r) {
                return Ok(reg);
            }
            let reg = b.textures.region(&sheet, r).map_err(|e| format!("sprites {name}: {e}"))?;
            regions.insert(r.to_string(), reg);
            Ok(reg)
        };
        let shared = match cmd.get("region").filter(|v| !v.is_null()) {
            Some(r) => Some(region_of(self, r)?),
            None => None,
        };
        let each: Option<Vec<N>> = match cmd.get("regions").filter(|v| !v.is_null()) {
            None => None,
            Some(v) => {
                let (Some(len), Some(items)) = (v.len(), v.items()) else { return Err("sprites: regions needs a list".into()) };
                if len != n {
                    return Err(format!("sprites: {n} items but {len} regions"));
                }
                Some(items.collect())
            }
        };
        let flip = |k: &str| cmd.get(k).and_then(N::as_bool).unwrap_or(false);
        let (fx, fy) = (flip("flip-x"), flip("flip-y"));
        let pivot = match cmd.get("pivot").filter(|p| !p.is_null()) {
            Some(p) => match fixed(Some(p)) {
                Some([px, py]) => Some([px, py]),
                _ => return Err("sprites pivot needs [px py]".into()),
            },
            None => None,
        };
        for (i, q) in a.chunks_exact(4).enumerate() {
            let region = match &each {
                Some(rs) => Some(region_of(self, rs[i])?),
                None => shared,
            };
            let src = region.map_or([0.0, 0.0, tw, th], |r| r.rect);
            let pivot = pivot.or(region.and_then(|r| r.pivot));
            let pts = sprite_corners([q[0], q[1], q[2], q[3]], pivot, fx, fy, rots.as_ref().map_or(rot, |r| r[i]));
            let c = colors.as_ref().map_or(color, |cs| cs[i]);
            self.quad_filtered(tex, pts, region_uvs(src, [tw, th], fx, fy), c, linear);
        }
        Ok(())
    }

    fn shape<'v, N: Node<'v>>(&mut self, cmd: N) -> Result<(), String> {
        let color = cmd.get("color").and_then(parse_color).unwrap_or([1.0; 4]);
        let fill = cmd.get("fill").and_then(N::as_bool).unwrap_or(true);
        let lw = num(cmd, "line", 2.0);
        let rot = num(cmd, "rot", 0.0);
        if let Some(r) = cmd.get("rect") {
            let Some([x, y, w, h]) = fixed(Some(r)) else { return Err("rect needs [x y w h]".into()) };
            self.rect_shape([x, y, w, h], rot, fill, lw, color);
        } else if let Some(c) = cmd.get("circle") {
            let Some([x, y, r]) = fixed(Some(c)) else { return Err("circle needs [x y r]".into()) };
            self.circle_shape([x, y, r], fill, lw, color);
        } else if let Some(r) = cmd.get("rects") {
            // Many rects in one command: [x y w h x y w h ...], each in its
            // own `colors` entry if given. Far cheaper for a game to build
            // (and to send as JSON) than one map per rect.
            let colors = batch_colors(cmd, "rects")?;
            let a = batch_nums(r, 4, "rects")?;
            let rots = batch_rots(cmd, a.len() / 4, "rects")?;
            for (i, q) in a.chunks_exact(4).enumerate() {
                let c = colors.as_ref().map_or(color, |cs| cs[i]);
                self.rect_shape([q[0], q[1], q[2], q[3]], rots.as_ref().map_or(rot, |r| r[i]), fill, lw, c);
            }
        } else if let Some(r) = cmd.get("circles") {
            let colors = batch_colors(cmd, "circles")?;
            for (i, q) in batch_nums(r, 3, "circles")?.chunks_exact(3).enumerate() {
                let c = colors.as_ref().map_or(color, |cs| cs[i]);
                self.circle_shape([q[0], q[1], q[2]], fill, lw, c);
            }
        } else if let Some(list) = cmd.get("sprites") {
            self.sprites(cmd, list, color, rot)?;
        } else if let Some(l) = cmd.get("line").filter(|l| l.is_list()) {
            // (A number is the outline width of a `poly`, below.)
            let Some([x1, y1, x2, y2]) = fixed(Some(l)) else { return Err("line needs [x1 y1 x2 y2]".into()) };
            self.line([x1, y1], [x2, y2], num(cmd, "width", 2.0), color);
        } else if let Some(p) = cmd.get("poly").filter(|p| p.is_list()) {
            let pts = poly_points(p)?;
            self.polygon(&pts, fill, lw, color);
        } else if let Some(p) = cmd.get("polyline") {
            let pts = line_points(p, "polyline")?;
            let colors = match cmd.get("colors").filter(|c| !c.is_null()) {
                None => vec![color; pts.len()],
                Some(cs) => {
                    let (Some(len), Some(cs)) = (cs.len(), cs.items()) else { return Err("polyline: colors needs a list".into()) };
                    if len != pts.len() {
                        return Err(format!("polyline: {} points but {len} colors", pts.len()));
                    }
                    cs.map(|c| parse_color(c).ok_or_else(|| format!("polyline: bad color {}", c.to_json()))).collect::<Result<_, _>>()?
                }
            };
            let (joint, cap, closed) = line_style(cmd, "polyline")?;
            self.polyline(&pts, &colors, num(cmd, "width", 2.0), joint, cap, closed);
        } else if let Some(ls) = cmd.get("polylines") {
            // Many lines of one style in one command, each its own list of
            // points (flat or pairs), each in its own `colors` entry if given.
            let Some(items) = ls.items() else { return Err("polylines needs a list of point lists".into()) };
            let lines = items.map(|l| line_points(l, "polylines")).collect::<Result<Vec<_>, _>>()?;
            let colors = match cmd.get("colors").filter(|c| !c.is_null()) {
                None => None,
                Some(cs) => {
                    let (Some(len), Some(cs)) = (cs.len(), cs.items()) else { return Err("polylines: colors needs a list".into()) };
                    if len != lines.len() {
                        return Err(format!("polylines: {} lines but {len} colors", lines.len()));
                    }
                    Some(cs.map(|c| parse_color(c).ok_or_else(|| format!("polylines: bad color {}", c.to_json()))).collect::<Result<Vec<_>, _>>()?)
                }
            };
            let (joint, cap, closed) = line_style(cmd, "polylines")?;
            let width = num(cmd, "width", 2.0);
            for (i, pts) in lines.iter().enumerate() {
                let c = colors.as_ref().map_or(color, |cs| cs[i]);
                self.polyline(pts, &vec![c; pts.len()], width, joint, cap, closed);
            }
        } else if let Some(t) = cmd.get("text") {
            let s = match t.as_str() {
                Some(s) => s.to_string(),
                None => t.to_json().to_string(),
            };
            let align = cmd.get("align").and_then(N::as_str);
            let fx = text_fx(cmd)?;
            if let Some(font) = cmd.get("font").and_then(N::as_str) {
                let size = num(cmd, "size", 16.0);
                return self.font_text(&s, font, num(cmd, "x", 0.0), num(cmd, "y", 0.0), size, align, color, fx);
            }
            let size = num(cmd, "size", 2.0);
            let width = s.lines().map(|l| l.chars().count()).max().unwrap_or(0) as f32 * 8.0 * size;
            let mut x = num(cmd, "x", 0.0);
            match align {
                Some("center") => x -= width / 2.0,
                Some("right") => x -= width,
                _ => {}
            }
            let y = num(cmd, "y", 0.0);
            let rows = s.split('\n').count() as f32;
            self.measured([x, y, width, 8.0 * size * (1.0 + 1.25 * (rows - 1.0))]);
            // The bitmap font has no outline shape of its own, so outlines
            // and shadows are copies of the text, offset around it.
            let ring = fx.outline.map(|(w, _)| bitmap_ring(w, size)).unwrap_or_default();
            if let Some(([dx, dy], c)) = fx.shadow {
                for [ox, oy] in ring.iter().copied().chain([[0.0, 0.0]]) {
                    self.styled_text(&s, x + dx + ox, y + dy + oy, size, c, fx.bold, fx.italic);
                }
            }
            if let Some((_, c)) = fx.outline {
                for &[ox, oy] in &ring {
                    self.styled_text(&s, x + ox, y + oy, size, c, fx.bold, fx.italic);
                }
            }
            self.styled_text(&s, x, y, size, color, fx.bold, fx.italic);
        } else if let Some(grid) = cmd.get("tilemap") {
            self.tilemap(cmd, grid, color)?;
        } else if let Some(name) = cmd.get("sprite").and_then(N::as_str) {
            let linear = self.filter(cmd, "sprite")?;
            let sheet = self.sc(name);
            let Some((tex, tw, th)) = self.image(&sheet) else {
                return Err(format!("no sprite {}", asset_file(name, "png")));
            };
            let region = match cmd.get("region").and_then(N::as_str) {
                Some(r) => Some(self.textures.region(&sheet, r).map_err(|e| format!("sprite {name}: {e}"))?),
                None => None,
            };
            let [rx, ry, rw, rh] = region.map_or([0.0, 0.0, tw, th], |r| r.rect);
            let (mut w, mut h) = (num(cmd, "w", rw), num(cmd, "h", rh));
            let flip = |k: &str| cmd.get(k).and_then(N::as_bool).unwrap_or(false);
            let (fx, fy) = (flip("flip-x"), flip("flip-y"));
            let (mut x, mut y) = (num(cmd, "x", 0.0), num(cmd, "y", 0.0));
            // fit: the image keeps its shape inside the w x h box, centred
            // (x y is the box's top left; the pivot doesn't apply).
            let fit = flip("fit") && rw > 0.0 && rh > 0.0;
            if fit {
                let k = (w / rw).min(h / rh);
                (x, y) = (x + (w - rw * k) / 2.0, y + (h - rh * k) / 2.0);
                (w, h) = (rw * k, rh * k);
            }
            let pivot = match cmd.get("pivot").filter(|p| !p.is_null() && !fit) {
                Some(p) => match fixed(Some(p)) {
                    Some([px, py]) => Some([px, py]),
                    _ => return Err("sprite pivot needs [px py]".into()),
                },
                None => region.and_then(|r| r.pivot).filter(|_| !fit),
            };
            let pts = sprite_corners([x, y, w, h], pivot, fx, fy, rot);
            let slice = match cmd.get("slice").filter(|v| !v.is_null()) {
                Some(v) => match fixed(Some(v)) {
                    Some(b) => Some(b),
                    None => return Err("sprite slice needs [left top right bottom]".into()),
                },
                None => region.and_then(|r| r.slice),
            };
            let repeat = parse_repeat(cmd, "sprite")?;
            if slice.is_none() && repeat == [false, false] {
                self.quad_filtered(tex, pts, region_uvs([rx, ry, rw, rh], [tw, th], fx, fy), color, linear);
                return Ok(());
            }
            let offset = parse_offset(cmd, "sprite")?;
            let tile = match cmd.get("slice-mode").filter(|v| !v.is_null()).map(|v| v.as_str()) {
                None | Some(Some("stretch")) => false,
                Some(Some("tile")) => true,
                Some(m) => return Err(format!("sprite slice-mode {}: use stretch or tile", m.map_or("(not a string)".into(), |m| format!("{m:?}")))),
            };
            let pieces = sprite_pieces([rx, ry, rw, rh], [w, h], slice, tile, repeat, offset).map_err(|e| format!("sprite {name}: {e}"))?;
            // Each piece is a part of the w x h box in the art's own
            // orientation; flips mirror where it lands (as the uvs do above).
            let at = |s: f32, t: f32| {
                let [a, b, _, d] = pts;
                [a[0] + s * (b[0] - a[0]) + t * (d[0] - a[0]), a[1] + s * (b[1] - a[1]) + t * (d[1] - a[1])]
            };
            for ([dx, dy, dw, dh], [sx, sy, sw, sh]) in pieces {
                let (mut s0, mut s1, mut u0, mut u1) = (dx / w, (dx + dw) / w, sx / tw, (sx + sw) / tw);
                let (mut t0, mut t1, mut v0, mut v1) = (dy / h, (dy + dh) / h, sy / th, (sy + sh) / th);
                if fx {
                    (s0, s1, u0, u1) = (1.0 - s1, 1.0 - s0, u1, u0);
                }
                if fy {
                    (t0, t1, v0, v1) = (1.0 - t1, 1.0 - t0, v1, v0);
                }
                self.quad_filtered(tex, [at(s0, t0), at(s1, t0), at(s1, t1), at(s0, t1)], [[u0, v0], [u1, v0], [u1, v1], [u0, v1]], color, linear);
            }
        } else {
            return Err(format!("unknown draw command: {}", cmd.to_json()));
        }
        Ok(())
    }
}

/// A text command's `outline: [width color]` and `shadow: [dx dy color]`,
/// in logical pixels, and its faux `bold` and `italic`.
#[derive(Clone, Copy, Default)]
pub struct TextFx {
    pub outline: Option<(f32, [f32; 4])>,
    pub shadow: Option<([f32; 2], [f32; 4])>,
    pub bold: bool,
    pub italic: bool,
}

/// How far `italic: true` slants text: x moves this much right per pixel
/// above the baseline (about 11 degrees). web/engine.js uses the same.
pub const ITALIC_SLANT: f32 = 0.2;

/// A command's `repeat`: `true` (both axes), `false`, `"x"` or `"y"`, as
/// [repeat x, repeat y]. Sprites, meshes and billboards share it.
fn parse_repeat<'v, N: Node<'v>>(cmd: N, what: &str) -> Result<[bool; 2], String> {
    match cmd.get("repeat").filter(|v| !v.is_null()) {
        None => Ok([false, false]),
        Some(v) => match (v.as_bool(), v.as_str()) {
            (Some(b), _) => Ok([b, b]),
            (_, Some("x")) => Ok([true, false]),
            (_, Some("y")) => Ok([false, true]),
            _ => Err(format!("{what} repeat needs true, false, \"x\" or \"y\"")),
        },
    }
}

/// A command's `offset: [u v]` in image pixels ([0 0] when not given).
fn parse_offset<'v, N: Node<'v>>(cmd: N, what: &str) -> Result<[f32; 2], String> {
    match cmd.get("offset").filter(|v| !v.is_null()) {
        Some(v) => fixed(Some(v)).ok_or(format!("{what} offset needs [u v]")),
        None => Ok([0.0, 0.0]),
    }
}

/// How far right `bold: true` draws each TTF glyph again, for em size
/// `size`. The bitmap font uses one font pixel. web/engine.js uses the same.
pub fn bold_offset(size: f32) -> f32 {
    size / 16.0
}

/// An effect's numbers and colour.
type FxPart = (Vec<f32>, [f32; 4]);

/// A character of laid-out TTF text: the char, its pen x and its plain glyph.
type PlacedChar = (char, f32, Option<GlyphImage>);

fn text_fx<'v, N: Node<'v>>(cmd: N) -> Result<TextFx, String> {
    let black = [0.0, 0.0, 0.0, 1.0];
    let part = |key: &str, n: usize, what: &str| -> Result<Option<FxPart>, String> {
        let Some(v) = cmd.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
        let bad = || format!("text {key} needs {what}");
        let Some(items) = v.items() else { return Err(bad()) };
        let items: Vec<N> = items.collect();
        if items.len() < n || items.len() > n + 1 {
            return Err(bad());
        }
        let nums: Vec<f32> = items[..n].iter().map(|i| i.as_f64().map(|f| f as f32).filter(|f| f.is_finite())).collect::<Option<_>>().ok_or_else(bad)?;
        let color = match items.get(n) {
            Some(c) => parse_color(*c).ok_or_else(bad)?,
            None => black,
        };
        Ok(Some((nums, color)))
    };
    Ok(TextFx {
        outline: part("outline", 1, "[width color]")?.filter(|(n, _)| n[0] > 0.0).map(|(n, c)| (n[0], c)),
        shadow: part("shadow", 2, "[dx dy color]")?.map(|(n, c)| ([n[0], n[1]], c)),
        bold: cmd.get("bold").and_then(N::as_bool).unwrap_or(false),
        italic: cmd.get("italic").and_then(N::as_bool).unwrap_or(false),
    })
}

/// Offsets for a bitmap-font outline `w` logical pixels wide at font scale
/// `size` (one font pixel is `size` logical pixels): a square ring of copies
/// at most one font pixel apart, up to 4 copies out per side.
fn bitmap_ring(w: f32, size: f32) -> Vec<[f32; 2]> {
    let n = (w / size.max(0.01)).ceil().clamp(1.0, 4.0) as i32;
    let step = w / n as f32;
    (-n..=n)
        .flat_map(|j| (-n..=n).map(move |i| (i, j)))
        .filter(|&(i, j)| (i, j) != (0, 0))
        .map(|(i, j)| [i as f32 * step, j as f32 * step])
        .collect()
}

/// The most pieces one sliced or repeated sprite may draw.
pub const MAX_SPRITE_PIECES: usize = 16384;

/// One axis of a sliced or repeated sprite: (box start, box length, sheet
/// start, sheet length) runs.
type Runs = Vec<[f32; 4]>;

/// Runs that repeat `len` sheet pixels from `src` at their own size across
/// `span` box units starting at `start`; `off` is the sheet pixel the span
/// starts on (so a growing offset scrolls the image backwards).
fn tile_runs(out: &mut Runs, start: f32, span: f32, src: f32, len: f32, off: f32) -> Result<(), String> {
    if span <= 0.0 {
        return Ok(());
    }
    if len <= 0.0 || !len.is_finite() || !off.is_finite() {
        out.push([start, span, src, len.max(0.0)]);
        return Ok(());
    }
    if span / len > MAX_SPRITE_PIECES as f32 {
        return Err(format!("{} repeats of a {len} px image is too many (at most {MAX_SPRITE_PIECES})", (span / len).ceil()));
    }
    let mut pos = -off.rem_euclid(len);
    while pos < span {
        let (a, b) = (pos.max(0.0), (pos + len).min(span));
        if b > a {
            out.push([start + a, b - a, src + (a - pos), b - a]);
        }
        pos += len;
    }
    Ok(())
}

/// One axis: `box_len` units drawn from `len` sheet pixels at `src`, with
/// borders `lead` and `trail` (sheet pixels kept at their size; scaled down
/// together when the box is smaller than both) and a middle that stretches
/// or tiles, or the whole image repeated with `repeat`.
fn axis_runs(box_len: f32, src: f32, len: f32, border: Option<[f32; 2]>, tile: bool, repeat: bool, off: f32) -> Result<Runs, String> {
    let mut out = Vec::new();
    let Some([lead, trail]) = border else {
        if repeat {
            tile_runs(&mut out, 0.0, box_len, src, len, off)?;
        } else {
            out.push([0.0, box_len, src, len]);
        }
        return Ok(out);
    };
    if lead < 0.0 || trail < 0.0 || lead + trail > len {
        return Err(format!("slice borders {lead} + {trail} don't fit in {len} px"));
    }
    let k = if lead + trail > box_len { box_len / (lead + trail) } else { 1.0 };
    let (dl, dt) = (lead * k, trail * k);
    let mid = (box_len - dl - dt).max(0.0);
    if dl > 0.0 {
        out.push([0.0, dl, src, lead]);
    }
    if mid > 0.0 {
        let (ms, ml) = (src + lead, len - lead - trail);
        if tile {
            tile_runs(&mut out, dl, mid, ms, ml, 0.0)?;
        } else {
            out.push([dl, mid, ms, ml]);
        }
    }
    if dt > 0.0 {
        out.push([box_len - dt, dt, src + len - trail, trail]);
    }
    Ok(out)
}

/// A piece of a sliced or repeated sprite: (box [x y w h], sheet [x y w h]).
pub type SpritePiece = ([f32; 4], [f32; 4]);

/// The pieces a sprite with `slice` or `repeat` draws: (box [x y w h], sheet
/// [x y w h]) pairs, the box in the art's own orientation (before flips) with
/// its top left at 0 0. `src` is the region in the sheet and `size` the box.
/// Nine-slice keeps the corners at their pixel size, stretches (or with
/// `tile` repeats) the edges and middle; repeat tiles the whole region from
/// `offset`.
pub fn sprite_pieces(
    src: [f32; 4],
    size: [f32; 2],
    slice: Option<[f32; 4]>,
    tile: bool,
    repeat: [bool; 2],
    offset: [f32; 2],
) -> Result<Vec<SpritePiece>, String> {
    let [sx, sy, sw, sh] = src;
    let [w, h] = size;
    if !(w > 0.0 && h > 0.0) {
        return Ok(Vec::new());
    }
    let xs = axis_runs(w, sx, sw, slice.map(|s| [s[0], s[2]]), tile, repeat[0], offset[0])?;
    let ys = axis_runs(h, sy, sh, slice.map(|s| [s[1], s[3]]), tile, repeat[1], offset[1])?;
    if xs.len() * ys.len() > MAX_SPRITE_PIECES {
        return Err(format!("{} pieces is too many (at most {MAX_SPRITE_PIECES})", xs.len() * ys.len()));
    }
    Ok(ys.iter().flat_map(|y| xs.iter().map(move |x| ([x[0], y[0], x[1], y[1]], [x[2], y[2], x[3], y[3]]))).collect())
}

/// A closed outline's edges, wound so that its inside is on each edge's
/// left (`LightSet::edges`), whichever way the points go round.
fn closed_edges(pts: &[[f32; 2]], out: &mut Vec<[f32; 4]>) {
    let pts: Vec<[f32; 2]> = pts.iter().copied().filter(|p| p[0].is_finite() && p[1].is_finite()).collect();
    if pts.len() < 2 {
        return;
    }
    let n = pts.len();
    let area: f32 = (0..n).map(|i| {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        a[0] * b[1] - b[0] * a[1]
    }).sum();
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        if a == b || (n == 2 && i == 1) {
            continue;
        }
        out.push(if area >= 0.0 { [a[0], a[1], b[0], b[1]] } else { [b[0], b[1], a[0], a[1]] });
    }
    if n == 2 {
        // Two points: a line, blocking from both sides.
        let [ax, ay, bx, by] = out[out.len() - 1];
        out.push([bx, by, ax, ay]);
    }
}

/// An open line's edges, each both ways round (it blocks from both sides).
fn open_edges(pts: &[[f32; 2]], out: &mut Vec<[f32; 4]>) {
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a != b && a.iter().chain(&b).all(|v| v.is_finite()) {
            out.push([a[0], a[1], b[0], b[1]]);
            out.push([b[0], b[1], a[0], a[1]]);
        }
    }
}

/// Edges without those two touching boxes share (the same edge, once each
/// way round, to within 1/64 pixel): what is left outlines the boxes' union.
fn without_shared(edges: Vec<[f32; 4]>) -> Vec<[f32; 4]> {
    let key = |e: [f32; 4]| e.map(|v| (v * 64.0).round() as i64);
    let all: std::collections::HashSet<[i64; 4]> = edges.iter().map(|&e| key(e)).collect();
    edges.into_iter().filter(|&[ax, ay, bx, by]| !all.contains(&key([bx, by, ax, ay]))).collect()
}

/// The convex hull of `pts`, counter-clockwise in screen coordinates (y
/// down), without repeated points. Non-finite points are dropped.
pub fn convex_hull(mut pts: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    pts.retain(|p| p[0].is_finite() && p[1].is_finite());
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut hull: Vec<[f32; 2]> = Vec::with_capacity(pts.len() + 1);
    for pass in 0..2 {
        let start = hull.len();
        let it: Box<dyn Iterator<Item = &[f32; 2]>> = if pass == 0 { Box::new(pts.iter()) } else { Box::new(pts.iter().rev()) };
        for &p in it {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
    }
    hull
}

/// A convex hull cut to a clip box x0 y0 x1 y1 (None: as it is).
pub fn clip_hull(hull: Vec<[f32; 2]>, clip: Option<[f32; 4]>) -> Vec<[f32; 2]> {
    let Some([x0, y0, x1, y1]) = clip else { return hull };
    if x1 <= x0 || y1 <= y0 {
        return Vec::new();
    }
    // Sutherland-Hodgman against each edge; a dot or a segment (one or two
    // points) goes through as a degenerate polygon.
    let mut pts = hull;
    for (axis, bound, keep_below) in [(0, x0, false), (0, x1, true), (1, y0, false), (1, y1, true)] {
        if pts.is_empty() {
            break;
        }
        let inside = |p: &[f32; 2]| if keep_below { p[axis] <= bound } else { p[axis] >= bound };
        let cut = |a: [f32; 2], b: [f32; 2]| {
            let t = (bound - a[axis]) / (b[axis] - a[axis]);
            let mut p = [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
            p[axis] = bound;
            p
        };
        let mut out = Vec::with_capacity(pts.len() + 2);
        for i in 0..pts.len() {
            let (prev, cur) = (pts[(i + pts.len() - 1) % pts.len()], pts[i]);
            match (inside(&prev), inside(&cur)) {
                (true, true) => out.push(cur),
                (true, false) => out.push(cut(prev, cur)),
                (false, true) => out.extend([cut(prev, cur), cur]),
                (false, false) => {}
            }
        }
        pts = out;
    }
    convex_hull(pts)
}

/// Is `p` inside (or on the edge of) a convex hull? A hull of one or two
/// points (a dot, a zero-width line) counts within half a pixel.
pub fn hull_contains(hull: &[[f32; 2]], p: [f32; 2]) -> bool {
    let near_segment = |a: [f32; 2], b: [f32; 2]| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let (ex, ey) = (a[0] + t * dx - p[0], a[1] + t * dy - p[1]);
        ex * ex + ey * ey <= 0.25
    };
    match hull.len() {
        0 => false,
        1 => near_segment(hull[0], hull[0]),
        2 => near_segment(hull[0], hull[1]),
        n => (0..n).all(|i| {
            let (a, b) = (hull[i], hull[(i + 1) % n]);
            (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]) >= -1e-3
        }),
    }
}

/// Triangles (as indices into `pts`) that fill a polygon. A polygon whose
/// corners all turn the same way gets the fan from its first point (as
/// `poly` always drew); any other simple polygon is cut by ear clipping.
/// One that crosses itself still fills, though not by any fill rule.
/// web/engine.js `triangulate` is the same.
pub fn triangulate(pts: &[[f32; 2]]) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let cross = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let (mut pos, mut neg) = (false, false);
    for i in 0..n {
        let c = cross(pts[i], pts[(i + 1) % n], pts[(i + 2) % n]);
        pos |= c > 0.0;
        neg |= c < 0.0;
    }
    if !(pos && neg) {
        return (1..n - 1).map(|i| [0, i, i + 1]).collect();
    }
    // Repeated points are dropped; the rest go counter-clockwise (in y-up
    // terms: positive area), so a convex corner has a positive cross.
    let mut idx: Vec<usize> = (0..n).filter(|&i| pts[i] != pts[(i + n - 1) % n]).collect();
    let m = idx.len();
    let area: f32 = (0..m).map(|i| {
        let (a, b) = (pts[idx[i]], pts[idx[(i + 1) % m]]);
        a[0] * b[1] - b[0] * a[1]
    }).sum();
    if area < 0.0 {
        idx.reverse();
    }
    let inside = |p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]| {
        cross(a, b, p) >= 0.0 && cross(b, c, p) >= 0.0 && cross(c, a, p) >= 0.0
    };
    let mut out = Vec::with_capacity(n - 2);
    let (mut i, mut misses) = (0, 0);
    while idx.len() > 3 {
        let m = idx.len();
        let (a, b, c) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
        let (pa, pb, pc) = (pts[a], pts[b], pts[c]);
        let ear = cross(pa, pb, pc) > 0.0
            && !idx.iter().any(|&j| {
                let p = pts[j];
                p != pa && p != pb && p != pc && inside(p, pa, pb, pc)
            });
        // Gone all the way round without an ear (it crosses itself, or
        // what is left has no area): cut one anyway, so it ends.
        if ear || misses >= m {
            out.push([a, b, c]);
            idx.remove(i);
            if i >= idx.len() {
                i = 0;
            }
            misses = 0;
        } else {
            i = (i + 1) % m;
            misses += 1;
        }
    }
    if idx.len() == 3 {
        out.push([idx[0], idx[1], idx[2]]);
    }
    out
}

/// How a `polyline` turns a corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Joint {
    Miter,
    Round,
    Bevel,
}

/// How an open `polyline` ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cap {
    Butt,
    Square,
    Round,
}

/// A miter longer than this many half widths is cut to a bevel.
pub const MITER_LIMIT: f32 = 4.0;

/// The pieces of a thick polyline: each a convex polygon (filled as a fan
/// from its first point), each corner tagged with the index of the input
/// point whose color it takes. `k` is how much a group scales it up (for
/// round joints' and caps' segments). Points repeated one after another
/// count once; a closed line ending where it starts drops the last. The
/// segments come first, then each point's joint or cap.
/// web/engine.js `polylinePieces` is the same.
pub fn polyline_pieces(pts: &[[f32; 2]], width: f32, joint: Joint, cap: Cap, closed: bool, k: f32) -> Vec<Vec<([f32; 2], usize)>> {
    let mut keep: Vec<usize> = Vec::with_capacity(pts.len());
    for (i, p) in pts.iter().enumerate() {
        if p[0].is_finite() && p[1].is_finite() && keep.last().is_none_or(|&j| pts[j] != *p) {
            keep.push(i);
        }
    }
    if closed && keep.len() > 1 && pts[keep[0]] == pts[keep[keep.len() - 1]] {
        keep.pop();
    }
    let n = keep.len();
    let hw = width.abs() / 2.0;
    if n < 2 || !(hw > 0.0) {
        return Vec::new();
    }
    let closed = closed && n >= 3;
    let at = |i: usize| pts[keep[i % n]];
    let add = |a: [f32; 2], b: [f32; 2], s: f32| [a[0] + b[0] * s, a[1] + b[1] * s];
    // The unit direction and length of segment s (from point s to s + 1).
    let seg = |s: usize| {
        let (a, b) = (at(s), at(s + 1));
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = (dx * dx + dy * dy).sqrt();
        ([dx / len, dy / len], len)
    };
    let normal = |d: [f32; 2]| [-d[1] * hw, d[0] * hw];
    // Segments of a full circle of this radius, as `circle` uses.
    let full = ((hw * k * 0.8) as usize).clamp(12, 64) as f32;
    let fan = |c: [f32; 2], v0: [f32; 2], sweep: f32| -> Vec<[f32; 2]> {
        let m = ((full * sweep.abs() / std::f32::consts::TAU).ceil() as usize).max(1);
        (0..=m)
            .map(|j| {
                let (s, co) = (sweep * j as f32 / m as f32).sin_cos();
                [c[0] + v0[0] * co - v0[1] * s, c[1] + v0[0] * s + v0[1] * co]
            })
            .collect()
    };
    // Where the segment arriving at each point ends and the one leaving it
    // starts: [its +normal side, its -normal side].
    let mut ends = vec![[[0.0; 2]; 2]; n];
    let mut starts = vec![[[0.0; 2]; 2]; n];
    let mut extra: Vec<Vec<([f32; 2], usize)>> = Vec::new();
    for v in 0..n {
        let c = at(v);
        let tag = |q: Vec<[f32; 2]>| q.into_iter().map(|p| (p, keep[v])).collect::<Vec<_>>();
        if closed || (v > 0 && v < n - 1) {
            let (d0, l0) = seg((v + n - 1) % n);
            let (d1, l1) = seg(v);
            let (n0, n1) = (normal(d0), normal(d1));
            let cr = d0[0] * d1[1] - d0[1] * d1[0];
            let dt = d0[0] * d1[0] + d0[1] * d1[1];
            if cr.abs() < 1e-6 && dt > 0.0 {
                // Straight on.
                ends[v] = [add(c, n0, 1.0), add(c, n0, -1.0)];
                starts[v] = [add(c, n1, 1.0), add(c, n1, -1.0)];
                continue;
            }
            // The outside of the turn: -normal when it turns toward +normal.
            let s = if cr.abs() < 1e-6 || cr < 0.0 { 1.0 } else { -1.0 };
            let (o0, o1) = (add(c, n0, s), add(c, n1, s));
            // The inner edges meet `along` from the point on each segment;
            // when that fits, both segments end there and nothing overlaps.
            let along = if 1.0 + dt > 1e-6 { hw * cr.abs() / (1.0 + dt) } else { f32::INFINITY };
            let (ux, uy) = (n0[0] + n1[0], n0[1] + n1[1]);
            let ul = (ux * ux + uy * uy).sqrt();
            let u = [ux / ul, uy / ul];
            // From the point to where the edges meet, inside or outside.
            let dist = if 1.0 + dt > 1e-6 { hw / ((1.0 + dt) / 2.0).sqrt() } else { f32::INFINITY };
            let inner = (along <= l0.min(l1) / 2.0).then(|| add(c, u, -s * dist));
            let hub = inner.unwrap_or(c);
            let (a0, a1) = (inner.unwrap_or(add(c, n0, -s)), inner.unwrap_or(add(c, n1, -s)));
            (ends[v], starts[v]) = if s > 0.0 { ([o0, a0], [o1, a1]) } else { ([a0, o0], [a1, o1]) };
            let piece = match joint {
                Joint::Miter if dist <= MITER_LIMIT * hw => vec![hub, o0, add(c, u, s * dist), o1],
                Joint::Round => {
                    let (v0, v1) = ([o0[0] - c[0], o0[1] - c[1]], [o1[0] - c[0], o1[1] - c[1]]);
                    let sweep = if cr.abs() < 1e-6 {
                        -std::f32::consts::PI * s
                    } else {
                        (v0[0] * v1[1] - v0[1] * v1[0]).atan2(v0[0] * v1[0] + v0[1] * v1[1])
                    };
                    let mut q = vec![hub];
                    q.extend(fan(c, v0, sweep));
                    q
                }
                _ => vec![hub, o0, o1],
            };
            extra.push(tag(piece));
        } else {
            // An end of an open line.
            let first = v == 0;
            let (d, _) = seg(if first { 0 } else { n - 2 });
            let nn = normal(d);
            let e = if first { [-d[0] * hw, -d[1] * hw] } else { [d[0] * hw, d[1] * hw] };
            let base = if cap == Cap::Square { add(c, e, 1.0) } else { c };
            let side = [add(base, nn, 1.0), add(base, nn, -1.0)];
            (ends[v], starts[v]) = (side, side);
            if cap == Cap::Round {
                // From +normal round through e to -normal.
                let sweep = if first { std::f32::consts::PI } else { -std::f32::consts::PI };
                let mut q = vec![c];
                q.extend(fan(c, nn, sweep));
                extra.push(tag(q));
            }
        }
    }
    let segs = if closed { n } else { n - 1 };
    let mut out: Vec<Vec<([f32; 2], usize)>> = (0..segs)
        .map(|s| {
            let (a, b) = (s, (s + 1) % n);
            vec![(starts[a][0], keep[a]), (ends[b][0], keep[b]), (ends[b][1], keep[b]), (starts[a][1], keep[a])]
        })
        .collect();
    out.extend(extra);
    out
}

/// Is `p` inside (or on the edge of) a triangle, either way round?
pub fn tri_contains([a, b, c]: &[[f32; 2]; 3], p: [f32; 2]) -> bool {
    let cross = |o: [f32; 2], q: [f32; 2]| (q[0] - o[0]) * (p[1] - o[1]) - (q[1] - o[1]) * (p[0] - o[0]);
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if area == 0.0 {
        return false;
    }
    let s = area.signum();
    [(*a, *b), (*b, *c), (*c, *a)].iter().all(|&(o, q)| cross(o, q) * s >= -1e-3)
}

/// The ids under `p`, topmost first, each once.
pub fn pick(shapes: &[IdShape], p: [f32; 2]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in shapes.iter().rev() {
        if !out.contains(&s.id) && hull_contains(&s.hull, p) && (s.tris.is_empty() || s.tris.iter().any(|t| tri_contains(t, p))) {
            out.push(s.id.clone());
        }
    }
    out
}

/// The tag a `pick` effect is answered under: its `tag`, or "pick".
fn pick_tag(e: &Value) -> String {
    match e.get("tag") {
        None | Some(Value::Null) => "pick".to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => v.to_string(),
    }
}

/// Answer `pick` effects (`{"pick" [x y] "tag" t}`) against the shapes:
/// `{t: [id ...]}`, topmost first. A later effect with the same tag wins.
pub fn answer_picks(shapes: &[IdShape], picks: &[Value]) -> Value {
    let mut out = serde_json::Map::new();
    for e in picks {
        let ids = match nums(e.get("pick"))[..] {
            [x, y] => pick(shapes, [x, y]),
            _ => Vec::new(),
        };
        out.insert(pick_tag(e), Value::from(ids));
    }
    Value::Object(out)
}

/// Draw `view` without a GPU, only to see where its ids land, and answer
/// `picks` against it (see `answer_picks`). `scale` is the renderer's
/// physical pixels per logical pixel (TTF glyphs are cached per size).
/// A view with `viewport` commands uses `pick_view_with`.
#[allow(dead_code)] // the engine itself always goes through pick_view_with
pub fn pick_view<'v, N: Node<'v>>(
    textures: &mut dyn Textures,
    view: impl IntoIterator<Item = N> + Clone,
    scale: f32,
    logical: (u32, u32),
    picks: &[Value],
) -> Value {
    pick_view_with(textures, view, scale, logical, picks, &Hosted::new())
}

/// A hosted game as the renderer needs it (see src/host.rs): its last view,
/// its canvas size, how it fits a rect (`scale` in its config: fit, integer
/// or stretch), its background, and its error if it has one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HostedView {
    pub view: Vec<Value>,
    pub size: (u32, u32),
    pub scale: String,
    pub background: Value,
    pub error: Option<String>,
    /// The game's `config: filter` is `linear`.
    pub linear: bool,
}

/// Hosted games by id. Shared, so a frame takes a copy cheaply.
pub type Hosted = HashMap<String, std::sync::Arc<HostedView>>;

/// The largest `canvas` side in pixels (WebGL2 promises at least 2048;
/// the GPU's own limit is checked when it is drawn).
pub const MAX_CANVAS: f32 = 4096.0;

/// Feeds a view value into a hasher: what a `canvas` holds, to tell
/// whether it changed since it was drawn.
pub fn hash_node<'v, N: Node<'v>>(n: N, h: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    if let Some(s) = n.as_str() {
        (1u8, s).hash(h);
    } else if let Some(f) = n.as_f64() {
        (2u8, f.to_bits()).hash(h);
    } else if let Some(b) = n.as_bool() {
        (3u8, b).hash(h);
    } else if let Some(items) = n.items() {
        4u8.hash(h);
        for i in items {
            hash_node(i, h);
        }
        5u8.hash(h);
    } else if let Some(entries) = n.entries() {
        6u8.hash(h);
        for (k, v) in entries {
            k.hash(h);
            hash_node(v, h);
        }
        7u8.hash(h);
    } else {
        0u8.hash(h);
    }
}

/// What a hosted game's asset and shader names start with inside the
/// renderer, so `gpu::Mounts` reads them from the game's own folder.
pub fn scope_prefix(id: &str) -> String {
    format!("\u{1}{id}\u{1}")
}

/// How a message names asset `name`'s file: `assets/<name>.<ext>`, or a
/// package's address as it is (`pack://ui/blue.png`, src/packs.rs).
pub fn asset_file(name: &str, ext: &str) -> String {
    if name.starts_with("pack://") { format!("{name}.{ext}") } else { format!("assets/{name}.{ext}") }
}

/// Split a scoped name (`scope_prefix(id) + name`) into (id, name).
pub fn unscope(name: &str) -> Option<(&str, &str)> {
    name.strip_prefix('\u{1}')?.split_once('\u{1}')
}

/// A viewport command's `camera3d`: a whole camera3d command, or just its
/// position [x y z] (None: the hosted game's own camera).
pub fn viewport_camera3d<'v, N: Node<'v>>(cmd: N) -> Result<Option<Value>, String> {
    match cmd.get("camera3d") {
        Some(c) if c.is_map() && c.get("camera3d").is_some() => Ok(Some(c.to_json())),
        Some(c) if c.is_list() => Ok(Some(serde_json::json!({"camera3d": c.to_json()}))),
        None => Ok(None),
        Some(c) if c.is_null() => Ok(None),
        Some(_) => Err("viewport camera3d needs a camera3d command or [x y z]".into()),
    }
}

/// A hosted game's view with its own camera3d commands swapped for `camera`
/// when there is one: in their place, so the 2D before the game's 3D still
/// draws behind it (first, when the game has none).
fn with_camera3d(view: &[Value], camera: Option<&Value>) -> Vec<Value> {
    let Some(c) = camera else { return view.to_vec() };
    let own = view.iter().any(|v| v.get("camera3d").is_some());
    let swapped = view.iter().map(|v| if v.get("camera3d").is_some() { c.clone() } else { v.clone() });
    if own {
        swapped.collect()
    } else {
        std::iter::once(c.clone()).chain(swapped).collect()
    }
}

/// The map from a hosted game's canvas to the rect [x y w h] that shows it:
/// fitted like a window (`scale`: fit, integer, stretch), then the 2D
/// camera `{x y zoom}` on top: the game point (x, y) pixels from the
/// canvas's centre sits at the rect's centre, `zoom` times as big. The
/// prelude's `host-to-game` / `host-from-game` (88-host.ys) do the same.
pub fn viewport_transform<'v, N: Node<'v>>(rect: [f32; 4], size: (u32, u32), scale: &str, camera: Option<N>) -> [f32; 6] {
    let [x, y, w, h] = rect;
    let (gw, gh) = (size.0.max(1) as f32, size.1.max(1) as f32);
    let fit = (w / gw).min(h / gh);
    let (sx, sy) = match scale {
        "stretch" => (w / gw, h / gh),
        "integer" | "pixel" | "pixel-perfect" if fit >= 1.0 => (fit.floor(), fit.floor()),
        _ => (fit, fit),
    };
    let cam = |k: &str, d: f32| camera.and_then(|c| c.get(k)).and_then(N::as_f64).map_or(d, |v| v as f32);
    let zoom = Some(cam("zoom", 1.0)).filter(|z| *z > 0.0).unwrap_or(1.0);
    let (px, py) = (cam("x", 0.0), cam("y", 0.0));
    // canvas point p -> rect centre + zoom * s * (p - canvas centre - pan)
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let (a, d) = (zoom * sx, zoom * sy);
    [a, 0.0, 0.0, d, cx - a * (gw / 2.0 + px), cy - d * (gh / 2.0 + py)]
}

/// The lowest world y of the box (lo, hi) placed by `model`.
fn world_min_y(model: &crate::mesh::Mat4, lo: [f32; 3], hi: [f32; 3]) -> f32 {
    (0..8)
        .map(|k| {
            let p = [if k & 1 == 0 { lo[0] } else { hi[0] }, if k & 2 == 0 { lo[1] } else { hi[1] }, if k & 4 == 0 { lo[2] } else { hi[2] }];
            crate::mesh::transform_point(model, p)[1]
        })
        .fold(f32::MAX, f32::min)
}

/// The inverse of an affine map, None when it squashes the plane flat.
pub fn invert(m: [f32; 6]) -> Option<[f32; 6]> {
    let det = m[0] * m[3] - m[1] * m[2];
    if det.abs() < 1e-12 {
        return None;
    }
    let (a, b, c, d) = (m[3] / det, -m[1] / det, -m[2] / det, m[0] / det);
    Some([a, b, c, d, -(a * m[4] + c * m[5]), -(b * m[4] + d * m[5])])
}

/// Where a `viewport` command of a view lands: its rect (in the
/// coordinates of the group around it), the map from those coordinates to
/// the canvas, and the map from the hosted game's canvas to the canvas.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub id: String,
    pub rect: [f32; 4],
    pub outer: [f32; 6],
    pub game: [f32; 6],
    /// `input: true`: the hosted game gets the mouse, keys and text.
    pub input: bool,
    /// The viewport's `camera3d` (picks through it see what it shows).
    pub camera3d: Option<Value>,
    /// Its `cut-y` and `full-bright` (picks leave out what is cut away).
    pub view3d: View3d,
}

impl Placement {
    /// Is canvas point p inside the rect?
    pub fn contains(&self, p: [f32; 2]) -> bool {
        let Some(inv) = invert(self.outer) else { return false };
        let [x, y] = apply(inv, p);
        let [rx, ry, rw, rh] = self.rect;
        x >= rx && y >= ry && x < rx + rw && y < ry + rh
    }

    /// Canvas point p in the hosted game's canvas.
    pub fn to_game(&self, p: [f32; 2]) -> [f32; 2] {
        invert(self.game).map_or(p, |inv| apply(inv, p))
    }
}

/// The `viewport` commands of a view (inside groups too), in draw order,
/// for the hosted games in `hosted`.
pub fn viewports<'v, N: Node<'v>>(view: impl IntoIterator<Item = N>, hosted: &Hosted) -> Vec<Placement> {
    fn walk<'v, N: Node<'v>>(cmds: impl IntoIterator<Item = N>, xf: [f32; 6], hosted: &Hosted, out: &mut Vec<Placement>) {
        for c in cmds {
            if let Some(children) = c.get("group").and_then(N::items) {
                walk(children, compose(xf, group_transform(c)), hosted, out);
            } else if let Some(id) = c.get("viewport").and_then(N::as_str) {
                let Some(game) = hosted.get(id) else { continue };
                let Some([x, y, w, h]) = fixed(c.get("rect")) else { continue };
                let m = viewport_transform([x, y, w, h], game.size, &game.scale, c.get("camera"));
                out.push(Placement {
                    id: id.to_string(),
                    rect: [x, y, w, h],
                    outer: xf,
                    game: compose(xf, m),
                    input: c.get("input").and_then(N::as_bool).unwrap_or(false),
                    camera3d: viewport_camera3d(c).ok().flatten(),
                    view3d: View3d::of(c).unwrap_or_default(),
                });
            }
        }
    }
    let mut out = Vec::new();
    walk(view, IDENTITY, hosted, &mut out);
    out
}

/// `pick_view` for a view that may show hosted games: a pick effect with
/// `"viewport" id` picks among that game's own ids, at a point of this
/// canvas (outside the rect: nothing). The topmost viewport with the id
/// is the one picked through.
pub fn pick_view_with<'v, N: Node<'v>>(
    textures: &mut dyn Textures,
    view: impl IntoIterator<Item = N> + Clone,
    scale: f32,
    logical: (u32, u32),
    picks: &[Value],
    hosted: &Hosted,
) -> Value {
    let (asks, picks): (Vec<&Value>, Vec<&Value>) = picks.iter().partition(|e| is_particle_ask(e) || is_mesh_ask(e));
    let mut asked = serde_json::Map::new();
    for e in asks {
        let answer = if is_mesh_ask(e) { mesh_answer(textures, e) } else { particle_answer(textures, e, hosted) };
        asked.insert(pick_tag(e), answer);
    }
    let (through, plain): (Vec<&Value>, Vec<&Value>) =
        picks.into_iter().partition(|e| e.get("viewport").is_some_and(|v| !v.is_null()));
    let plain: Vec<Value> = plain.into_iter().cloned().collect();
    let mut out = if plain.is_empty() {
        serde_json::Map::new()
    } else {
        let mut b = Builder::new(textures);
        b.scale = scale;
        b.hosted = hosted.clone();
        b.record_ids();
        for cmd in view.clone() {
            let _ = b.command(cmd);
        }
        let shapes = b.take_ids(logical);
        match answer_picks(&shapes, &plain) {
            Value::Object(m) => m,
            _ => serde_json::Map::new(),
        }
    };
    out.extend(asked);
    if through.is_empty() {
        return Value::Object(out);
    }
    let places = viewports(view, hosted);
    for e in through {
        let id = e.get("viewport").and_then(Value::as_str).unwrap_or("");
        let at = match nums(e.get("pick"))[..] {
            [x, y] => Some([x, y]),
            _ => None,
        };
        let ids = match (places.iter().rev().find(|p| p.id == id), hosted.get(id), at) {
            (Some(place), Some(game), Some(p)) if place.contains(p) => {
                let q = place.to_game(p);
                let k = (place.game[0] * place.game[3] - place.game[1] * place.game[2]).abs().sqrt();
                let one = [serde_json::json!({"pick": [q[0], q[1]]})];
                let shown;
                let game = match &place.camera3d {
                    None => game.as_ref(),
                    Some(c) => {
                        shown = HostedView { view: with_camera3d(&game.view, Some(c)), ..game.as_ref().clone() };
                        &shown
                    }
                };
                pick_hosted_in(textures, game, id, scale * k, &one, place.view3d).get("pick").cloned().unwrap_or(Value::Null)
            }
            _ => Value::from(Vec::<String>::new()),
        };
        out.insert(pick_tag(e), ids);
    }
    Value::Object(out)
}

/// Answer picks (points in the hosted game's own canvas) against a hosted
/// game's view, with its own assets: for the game's own `pick` effects, and
/// for picks through a viewport.
pub fn pick_hosted(textures: &mut dyn Textures, game: &HostedView, id: &str, scale: f32, picks: &[Value]) -> Value {
    pick_hosted_in(textures, game, id, scale, picks, View3d::default())
}

/// `pick_hosted` as a viewport with `view3d` shows the game: what its
/// `cut-y` cuts away is not picked.
pub fn pick_hosted_in(textures: &mut dyn Textures, game: &HostedView, id: &str, scale: f32, picks: &[Value], view3d: View3d) -> Value {
    let mut b = Builder::new(textures);
    b.scale = scale;
    b.scope = scope_prefix(id);
    b.record_ids();
    for cmd in &game.view {
        let _ = b.command(cmd);
    }
    view3d.apply(&mut b.scene);
    for scene in &mut b.clipped {
        view3d.apply(scene);
    }
    let shapes = b.take_ids(game.size);
    answer_picks(&shapes, picks)
}

/// A `{"pick" "particles" "tag" t "particles" name ...}` effect: not a
/// point to pick but a question about a particle system (`host-particles`).
pub fn is_particle_ask(e: &Value) -> bool {
    e.get("pick").and_then(Value::as_str) == Some("particles")
}

/// A `{"pick" "mesh" "mesh" name "tag" t}` effect: a question about a 3D
/// mesh, its animation clips and bounds (`Textures::mesh_info`).
pub fn is_mesh_ask(e: &Value) -> bool {
    e.get("pick").and_then(Value::as_str) == Some("mesh")
}

/// The answer to a mesh question, or `{"error" why}` (also while the file
/// is still loading in the browser: ask again).
fn mesh_answer(textures: &mut dyn Textures, e: &Value) -> Value {
    let r = match e.get("mesh").and_then(Value::as_str) {
        Some(_) => textures.mesh_info(e),
        None => Err("pick mesh needs mesh: name".into()),
    };
    r.unwrap_or_else(|why| serde_json::json!({"error": why}))
}

/// The answer to a particle question: `Textures::particle_info` for the
/// command it carries (`"id:name"` names hosted game id's system, as
/// `host-asset` does), or `{"error" why}`.
fn particle_answer(textures: &mut dyn Textures, e: &Value, hosted: &Hosted) -> Value {
    let mut cmd = e.clone();
    if let Some(o) = cmd.as_object_mut() {
        for k in ["pick", "tag", "times"] {
            o.remove(k);
        }
    }
    let name = cmd.get("particles").and_then(Value::as_str).unwrap_or("").to_string();
    if let Some((id, bare)) = name.split_once(':')
        && hosted.contains_key(id) {
        cmd["particles"] = Value::String(format!("{}{bare}", scope_prefix(id)));
    }
    let times: Vec<f64> = e.get("times").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).take(256).collect()).unwrap_or_default();
    match textures.particle_info(&cmd, &times) {
        Ok(v) => v,
        Err(why) => serde_json::json!({"error": why}),
    }
}

/// `Textures::particle_info` from a particle library: its counts, and on
/// the desktop what one evaluation at the command's t costs.
pub fn particle_info_with(lib: &gay_particles::Library, cmd: &Value, times: &[f64]) -> Result<Value, String> {
    let mut v = lib.info(cmd, times)?;
    // Timed where there is a clock (not in the browser's wasm).
    #[cfg(not(target_arch = "wasm32"))]
    {
        let start = std::time::Instant::now();
        let mut n = 0u32;
        while n < 50 && (n == 0 || start.elapsed().as_secs_f64() < 0.002) {
            lib.expand(cmd, 1.0)?;
            n += 1;
        }
        v["ms"] = serde_json::json!(start.elapsed().as_secs_f64() * 1000.0 / f64::from(n));
    }
    Ok(v)
}

/// Textures that know only particle systems: for answering particle
/// questions (`host-particles`) without a renderer (the editor's `--cmd`
/// runs before its first shot).
pub struct ParticlesOnly(pub gay_particles::Library);

impl Textures for ParticlesOnly {
    fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
        None
    }

    fn particle_info(&mut self, cmd: &Value, times: &[f64]) -> Result<Value, String> {
        let mut v = particle_info_with(&self.0, cmd, times)?;
        v["gpu-used"] = Value::Bool(false);
        Ok(v)
    }
}

/// Is this effect a `pick` (answered by the engine in the next input)?
pub fn is_pick(e: &Value) -> bool {
    // A sound's "pick" list is fx's to choose from (00-core.ys); one that
    // got past it is a sound, not a picking request.
    e.get("pick").is_some() && e.get("sound").is_none()
}

/// The corners of a sprite drawn at x y w h: with a pivot, x y is where
/// the pivot lands and rot turns around it (flipping mirrors the image
/// around its pivot, so the pivot stays on the same pixel of the art);
/// without, x y is the top-left corner and rot turns around the centre.
fn sprite_corners([x, y, w, h]: [f32; 4], pivot: Option<[f32; 2]>, fx: bool, fy: bool, rot: f32) -> [[f32; 2]; 4] {
    match pivot {
        Some([px, py]) => {
            let px = if fx { 1.0 - px } else { px };
            let py = if fy { 1.0 - py } else { py };
            pivoted([x, y], [w, h], [px, py], rot)
        }
        None => rotated([x, y, w, h], rot),
    }
}

/// The texture coordinates of the corners of `[rx ry rw rh]` in a
/// `tw` x `th` image, mirrored by the flips.
fn region_uvs([rx, ry, rw, rh]: [f32; 4], [tw, th]: [f32; 2], fx: bool, fy: bool) -> [[f32; 2]; 4] {
    let (mut u0, mut v0) = (rx / tw, ry / th);
    let (mut u1, mut v1) = ((rx + rw) / tw, (ry + rh) / th);
    if fx {
        (u0, u1) = (u1, u0);
    }
    if fy {
        (v0, v1) = (v1, v0);
    }
    [[u0, v0], [u1, v0], [u1, v1], [u0, v1]]
}

fn bbox_uv(p: [f32; 2], [x0, y0, x1, y1]: [f32; 4]) -> [f32; 2] {
    [(p[0] - x0) / (x1 - x0).max(1e-6), (p[1] - y0) / (y1 - y0).max(1e-6)]
}

/// Corners of a rect rotated by `rot` radians around its centre.
fn rotated([x, y, w, h]: [f32; 4], rot: f32) -> [[f32; 2]; 4] {
    pivoted([x + w / 2.0, y + h / 2.0], [w, h], [0.5, 0.5], rot)
}

/// Corners of a w x h quad whose pivot point (0..1 of its size) sits on
/// `at`, rotated by `rot` radians around that point.
fn pivoted(at: [f32; 2], [w, h]: [f32; 2], [px, py]: [f32; 2], rot: f32) -> [[f32; 2]; 4] {
    let (s, c) = rot.sin_cos();
    let (l, t) = (-px * w, -py * h);
    [[l, t], [l + w, t], [l + w, t + h], [l, t + h]].map(|[dx, dy]| [at[0] + dx * c - dy * s, at[1] + dx * s + dy * c])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn canvas_checks_its_fields_and_hashes_what_it_holds() {
        let mut t = NoTextures;
        let mut b = Builder::new(&mut t);
        assert!(b.command(&json!({"canvas": "c", "size": [8, 8], "draw": [{"rect": [0, 0, 1, 1]}]})).is_ok());
        assert!(b.batches.is_empty(), "draws nothing where it stands");
        for (cmd, want) in [
            (json!({"canvas": "", "size": [8, 8]}), "canvas needs a name"),
            (json!({"canvas": "c"}), "canvas c needs size"),
            (json!({"canvas": "c", "size": [0, 8]}), "canvas c needs size"),
            (json!({"canvas": "c", "size": [8, 99999]}), "canvas c needs size"),
            (json!({"canvas": "c", "size": [8, 8], "draw": {"rect": [0, 0, 1, 1]}}), "draw needs a list"),
            (json!({"canvas": "c", "size": [8, 8], "background": "nope"}), "bad background"),
        ] {
            let e = b.command(&cmd).unwrap_err();
            assert!(e.contains(want), "{e}");
        }
        let key = |v: Value| {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            hash_node(&v, &mut h);
            std::hash::Hasher::finish(&h)
        };
        assert_eq!(key(json!([{"rect": [0, 0, 1, 1]}])), key(json!([{"rect": [0, 0, 1, 1]}])));
        assert_ne!(key(json!([{"rect": [0, 0, 1, 1]}])), key(json!([{"rect": [0, 0, 1, 2]}])));
        assert_ne!(key(json!([[1], 2])), key(json!([[1, 2]])), "lists are delimited");
        assert_ne!(key(json!(["1"])), key(json!([1])));
    }

    #[test]
    fn colors() {
        assert_eq!(parse_srgb(&json!("#fff")), Some([1.0, 1.0, 1.0, 1.0]));
        assert_eq!(parse_srgb(&json!("#ff000080")).map(|c| (c[0], c[1])), Some((1.0, 0.0)));
        assert_eq!(parse_srgb(&json!([0.5, 0.5, 0.5])), Some([0.5, 0.5, 0.5, 1.0]));
        assert_eq!(parse_srgb(&json!("nope")), None);
        // sRGB mid-gray becomes darker in linear space
        assert!(parse_color(&json!("#808080")).unwrap()[0] < 0.25);
    }

    struct NoTex;
    impl Textures for NoTex {
        fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
            None
        }
    }

    #[test]
    fn commands() {
        let mut t = NoTex;
        let mut b = Builder::new(&mut t);
        b.command(&json!({"rect": [0, 0, 10, 10]})).unwrap();
        b.command(&json!({"text": "ab", "x": 0, "y": 0})).unwrap();
        b.command(&json!({"circle": [5, 5, 3], "fill": false})).unwrap();
        assert!(b.command(&json!({"rect": [1, 2]})).is_err());
        assert!(b.command(&json!({"sprite": "missing"})).is_err());
        assert!(b.command(&json!({"bogus": 1})).is_err());
        assert_eq!(b.batches.len(), 1);
        assert_eq!(b.batches[0].verts.len(), 6 + 12 + 12 * 6);
    }

    struct Sheet;
    impl Textures for Sheet {
        fn sprite(&mut self, name: &str) -> Option<(u32, f32, f32)> {
            (name == "hero").then_some((2, 64.0, 32.0))
        }
        fn region(&mut self, _: &str, region: &str) -> Result<Region, String> {
            let atlas = parse_atlas(&json!({"regions": {
                "idle": [0, 0, 16, 32],
                "run-1": {"rect": [16, 0, 16, 32], "pivot": [0.25, 1]},
                "panel": {"rect": [32, 0, 30, 30], "slice": [10, 10, 10, 10]}}}))?;
            atlas.get(region).copied().ok_or_else(|| format!("no region {region:?}"))
        }
    }

    fn quads_of(cmd: Value) -> Vec<([[f32; 2]; 4], [[f32; 2]; 4])> {
        let mut t = Sheet;
        let mut b = Builder::new(&mut t);
        b.command(&cmd).unwrap();
        b.batches[0].verts.chunks(6).map(|q| ([0, 1, 2, 5].map(|i| q[i].pos), [0, 1, 2, 5].map(|i| q[i].uv))).collect()
    }

    #[test]
    fn nine_slice_pieces() {
        // A 30 px region with 10 px borders in a 100 x 50 box: 3 x 3 pieces,
        // corners kept at 10 px, the middle stretched.
        let p = sprite_pieces([32.0, 0.0, 30.0, 30.0], [100.0, 50.0], Some([10.0; 4]), false, [false; 2], [0.0; 2]).unwrap();
        assert_eq!(p.len(), 9);
        assert_eq!(p[0], ([0.0, 0.0, 10.0, 10.0], [32.0, 0.0, 10.0, 10.0]));
        assert_eq!(p[4], ([10.0, 10.0, 80.0, 30.0], [42.0, 10.0, 10.0, 10.0]));
        assert_eq!(p[8], ([90.0, 40.0, 10.0, 10.0], [52.0, 20.0, 10.0, 10.0]));
        // Tiled: the 80 px middle is 8 copies of 10 px, the 30 px one 3.
        let p = sprite_pieces([32.0, 0.0, 30.0, 30.0], [100.0, 50.0], Some([10.0; 4]), true, [false; 2], [0.0; 2]).unwrap();
        assert_eq!(p.len(), (1 + 8 + 1) * (1 + 3 + 1));
        // A box smaller than both borders scales the borders down together.
        let p = sprite_pieces([0.0, 0.0, 30.0, 30.0], [10.0, 30.0], Some([10.0, 0.0, 10.0, 0.0]), false, [false; 2], [0.0; 2]).unwrap();
        assert_eq!(p.iter().map(|q| q.0[2]).collect::<Vec<_>>(), [5.0, 5.0]);
        assert!(sprite_pieces([0.0, 0.0, 30.0, 30.0], [10.0, 10.0], Some([20.0, 0.0, 20.0, 0.0]), false, [false; 2], [0.0; 2]).is_err());
        assert!(sprite_pieces([0.0, 0.0, 30.0, 30.0], [0.0, 10.0], Some([10.0; 4]), false, [false; 2], [0.0; 2]).unwrap().is_empty());
    }

    #[test]
    fn repeat_pieces() {
        // 16 px wide image over 40 px, scrolled by 4: 12 + 16 + 12.
        let p = sprite_pieces([0.0, 0.0, 16.0, 8.0], [40.0, 8.0], None, false, [true, false], [4.0, 0.0]).unwrap();
        assert_eq!(p.iter().map(|q| (q.0[0], q.0[2], q.1[0], q.1[2])).collect::<Vec<_>>(), [(0.0, 12.0, 4.0, 12.0), (12.0, 16.0, 0.0, 16.0), (28.0, 12.0, 0.0, 12.0)]);
        // Negative offsets wrap the same way; y stretches when only x repeats.
        let p = sprite_pieces([0.0, 0.0, 16.0, 8.0], [16.0, 20.0], None, false, [true, false], [-4.0, 0.0]).unwrap();
        assert_eq!(p.iter().map(|q| (q.0[0], q.0[2], q.0[3], q.1[0], q.1[2])).collect::<Vec<_>>(), [(0.0, 4.0, 20.0, 12.0, 4.0), (4.0, 12.0, 20.0, 0.0, 12.0)]);
        assert!(sprite_pieces([0.0, 0.0, 1.0, 1.0], [1e6, 1.0], None, false, [true, true], [0.0; 2]).is_err());
    }

    #[test]
    fn sliced_sprite_commands() {
        // The atlas's slice applies; a region drawn at its own size looks the same.
        let q = quads_of(json!({"sprite": "hero", "region": "panel", "x": 0, "y": 0, "w": 100, "h": 50}));
        assert_eq!(q.len(), 9);
        assert_eq!(q[4].0, [[10.0, 10.0], [90.0, 10.0], [90.0, 40.0], [10.0, 40.0]]);
        assert_eq!(q[4].1, [[42.0 / 64.0, 10.0 / 32.0], [52.0 / 64.0, 10.0 / 32.0], [52.0 / 64.0, 20.0 / 32.0], [42.0 / 64.0, 20.0 / 32.0]]);
        // flip-x mirrors the layout: the art's left column lands on the right.
        let q = quads_of(json!({"sprite": "hero", "region": "panel", "x": 0, "y": 0, "w": 100, "h": 50, "flip-x": true}));
        assert_eq!(q[0].0[0], [90.0, 0.0]);
        assert_eq!(q[0].1[0], [42.0 / 64.0, 0.0]);
        // The command's slice wins over the atlas's; repeat tiles the image.
        assert_eq!(quads_of(json!({"sprite": "hero", "region": "panel", "w": 100, "h": 50, "slice": [0, 0, 0, 0]})).len(), 1);
        assert_eq!(quads_of(json!({"sprite": "hero", "w": 128, "h": 64, "repeat": true})).len(), 4);
        assert_eq!(quads_of(json!({"sprite": "hero", "w": 128, "h": 64, "repeat": "y"})).len(), 2);
        // Plain sprites are one quad, as before.
        assert_eq!(quads_of(json!({"sprite": "hero", "w": 128, "h": 64})).len(), 1);
        let mut t = Sheet;
        let mut b = Builder::new(&mut t);
        assert!(b.command(&json!({"sprite": "hero", "repeat": "z"})).is_err());
        assert!(b.command(&json!({"sprite": "hero", "slice": [1, 2]})).is_err());
        assert!(b.command(&json!({"sprite": "hero", "slice": [1, 1, 1, 1], "slice-mode": "wrap"})).is_err());
        assert!(b.command(&json!({"sprite": "hero", "slice": [1, 1, 1, 1], "slice-mode": 1})).is_err());
        assert!(b.command(&json!({"sprite": "hero", "slice": [40, 1, 40, 1]})).is_err());
        assert!(parse_atlas(&json!({"regions": {"a": {"rect": [0, 0, 1, 1], "slice": [1]}}})).is_err());
    }

    fn quad_of(cmd: Value) -> (Vec<[f32; 2]>, Vec<[f32; 2]>) {
        let mut t = Sheet;
        let mut b = Builder::new(&mut t);
        b.command(&cmd).unwrap();
        let v = &b.batches[0].verts;
        // quad() emits corners 0 1 2 0 2 3: tl tr br _ _ bl
        let idx = [0, 1, 2, 5];
        (idx.iter().map(|&i| v[i].pos).collect(), idx.iter().map(|&i| v[i].uv).collect())
    }

    #[test]
    fn sprite_filter() {
        let mut t = Sheet;
        let mut b = Builder::new(&mut t);
        let tm = |f: Value| json!({"tilemap": [[0]], "sheet": "hero", "tile": 16, "filter": f});
        b.command(&json!({"sprite": "hero"})).unwrap();
        b.command(&json!({"sprite": "hero", "filter": "nearest"})).unwrap();
        b.command(&json!({"sprite": "hero", "filter": "linear"})).unwrap();
        b.command(&tm(json!("linear"))).unwrap();
        b.command(&tm(Value::Null)).unwrap();
        // Nearest is the default; smooth and sharp draws don't share a batch.
        assert_eq!(b.batches.iter().map(|x| (x.linear, x.verts.len())).collect::<Vec<_>>(), [(false, 12), (true, 12), (false, 6)]);
        let e = b.command(&json!({"sprite": "hero", "filter": "bilinear"})).unwrap_err();
        assert!(e.contains("sprite filter needs nearest or linear"), "{e}");
        assert!(b.command(&tm(json!(1))).unwrap_err().contains("tilemap filter"));
        // config: filter: linear makes it the default; a command still says nearest.
        let mut b = Builder::new(&mut t);
        b.linear = true;
        b.command(&json!({"sprite": "hero"})).unwrap();
        b.command(&json!({"sprite": "hero", "filter": "nearest"})).unwrap();
        b.command(&json!({"rect": [0, 0, 1, 1]})).unwrap();
        assert_eq!(b.batches.iter().map(|x| x.linear).collect::<Vec<_>>(), [true, false, false], "shapes stay nearest");
    }

    #[test]
    fn atlas_regions_flip_and_pivot() {
        assert!(parse_atlas(&json!({"regions": {"a": [1, 2, 3]}})).is_err());
        assert!(parse_atlas(&json!({"regions": {"a": {"rect": [0, 0, 1, 1], "pivot": [1]}}})).is_err());
        assert!(parse_atlas(&json!({})).is_err());

        // Whole sheet, unchanged behaviour.
        let (p, uv) = quad_of(json!({"sprite": "hero", "x": 10, "y": 20}));
        assert_eq!(p, vec![[10.0, 20.0], [74.0, 20.0], [74.0, 52.0], [10.0, 52.0]]);
        assert_eq!(uv, vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);

        // A region: its size by default, its part of the texture.
        let (p, uv) = quad_of(json!({"sprite": "hero", "region": "idle", "x": 10, "y": 20}));
        assert_eq!(p, vec![[10.0, 20.0], [26.0, 20.0], [26.0, 52.0], [10.0, 52.0]]);
        assert_eq!(uv, vec![[0.0, 0.0], [0.25, 0.0], [0.25, 1.0], [0.0, 1.0]]);

        // flip-x swaps u, flip-y swaps v.
        let (_, uv) = quad_of(json!({"sprite": "hero", "region": "idle", "flip-x": true, "flip-y": true}));
        assert_eq!(uv, vec![[0.25, 1.0], [0.0, 1.0], [0.0, 0.0], [0.25, 0.0]]);

        // The region's pivot puts its bottom, a quarter in, on x y ...
        let (p, _) = quad_of(json!({"sprite": "hero", "region": "run-1", "x": 100, "y": 100}));
        assert_eq!(p[0], [96.0, 68.0]);
        // ... mirrored when flipped, so the same pixel of the art stays on x y.
        let (p, _) = quad_of(json!({"sprite": "hero", "region": "run-1", "x": 100, "y": 100, "flip-x": true}));
        assert_eq!(p[0], [88.0, 68.0]);
        // A command's pivot overrides the region's, and rot turns around it.
        let (p, _) = quad_of(json!({"sprite": "hero", "region": "idle", "x": 0, "y": 0, "pivot": [0, 0],
                                    "rot": std::f32::consts::FRAC_PI_2}));
        assert_eq!(p[0], [0.0, 0.0]);
        assert!((p[1][0]).abs() < 1e-4 && (p[1][1] - 16.0).abs() < 1e-4, "{:?}", p[1]);

        let mut t = Sheet;
        let mut b = Builder::new(&mut t);
        let e = b.command(&json!({"sprite": "hero", "region": "jump"})).unwrap_err();
        assert!(e.contains("no region \"jump\""), "{e}");
        assert!(b.command(&json!({"sprite": "hero", "pivot": [1, 2, 3]})).is_err());
        // pivot: nil (e.g. from an `if` without else) falls back to the region's, as on the web.
        let (p, _) = quad_of(json!({"sprite": "hero", "region": "run-1", "x": 100, "y": 100, "pivot": null}));
        assert_eq!(p[0], [96.0, 68.0]);
        assert!(NoTex.region("x", "y").unwrap_err().contains("assets/x.atlas.json"));

        // fit: the 64x32 sheet in a 40x40 box is 40x20, centred; a region
        // fits the same way and its pivot doesn't move it.
        let (p, _) = quad_of(json!({"sprite": "hero", "x": 0, "y": 0, "w": 40, "h": 40, "fit": true}));
        assert_eq!(p, vec![[0.0, 10.0], [40.0, 10.0], [40.0, 30.0], [0.0, 30.0]]);
        let (p, _) = quad_of(json!({"sprite": "hero", "region": "run-1", "x": 0, "y": 0, "w": 40, "h": 40, "fit": true}));
        assert_eq!(p, vec![[10.0, 0.0], [30.0, 0.0], [30.0, 40.0], [10.0, 40.0]]);
    }

    /// `occluder: true` adds a command's outline to its lit group, wound
    /// with the inside on each edge's left; touching boxes share no edge;
    /// open lines go both ways; outside a lit group it does nothing.
    #[test]
    fn occluder_edges() {
        let mut t = Sheet;
        let mut b = Builder::new(&mut t);
        b.command(&json!({"group": [
            {"rect": [0, 0, 10, 10], "occluder": true},
            {"rects": [20, 0, 10, 10, 30, 0, 10, 10], "occluder": true},
            {"line": [0, 20, 10, 20], "occluder": true},
            {"poly": [[0, 30], [0, 40], [10, 40]], "occluder": true},
            {"rect": [50, 50, 5, 5]},
        ], "ambient": "black", "x": 100})).unwrap();
        let e = &b.lights[0].edges;
        assert_eq!(e.len(), 4 + 6 + 2 + 3, "{e:?}");
        // The inside of every closed outline is on its edges' left.
        let left = |[ax, ay, bx, by]: [f32; 4], [px, py]: [f32; 2]| (bx - ax) * (py - ay) - (by - ay) * (px - ax) > 0.0;
        assert!(e[..4].iter().all(|&ed| left(ed, [105.0, 5.0])), "{:?}", &e[..4]);
        assert!(e[4..10].iter().all(|&ed| left(ed, [130.0, 5.0])), "{:?}", &e[4..10]);
        assert!(!e[4..10].iter().any(|&[ax, _, bx, _]| ax == 130.0 && bx == 130.0), "the shared edge is gone");
        assert_eq!(e[10], [100.0, 20.0, 110.0, 20.0]);
        assert_eq!(e[11], [110.0, 20.0, 100.0, 20.0]);
        assert!(e[12..].iter().all(|&ed| left(ed, [103.0, 37.0])), "{:?}", &e[12..]);
        // Two tiles side by side and one empty cell: one 32 x 16 outline.
        b.command(&json!({"group": [{"tilemap": [[0, 5, null]], "sheet": "hero", "tile": 16, "occluder": true}], "ambient": "black"})).unwrap();
        let e = &b.lights[1].edges;
        assert_eq!(e.len(), 6, "{e:?}");
        assert!(e.iter().all(|&ed| left(ed, [16.0, 8.0])), "{e:?}");
        let mut b = Builder::new(&mut t);
        b.command(&json!({"rect": [0, 0, 10, 10], "occluder": true})).unwrap();
        assert!(b.lights.is_empty());
        let e = b.command(&json!({"group": [{"group": [], "occluder": true}], "ambient": "black"})).unwrap_err();
        assert!(e.contains("not a group"), "{e}");
    }

    #[test]
    fn tilemap_batches_indices_and_regions() {
        let mut t = Sheet;
        let mut b = Builder::new(&mut t);
        // The sheet is 64x32, so 16x16 tiles make 4 columns: index 5 is (16, 16).
        b.command(&json!({"tilemap": [[0, 5, null], [-1, "run-1", ""]], "sheet": "hero", "tile": 16, "size": [10, 20], "x": 100, "y": 50}))
            .unwrap();
        assert_eq!(b.batches.len(), 1);
        let v = &b.batches[0].verts;
        assert_eq!(v.len(), 3 * 6);
        let at = |q: usize| (v[q * 6].pos, v[q * 6].uv, v[q * 6 + 2].pos);
        assert_eq!(at(0), ([100.0, 50.0], [0.0, 0.0], [110.0, 70.0]));
        assert_eq!(at(1), ([110.0, 50.0], [0.25, 0.5], [120.0, 70.0]));
        assert_eq!(at(2).0, [110.0, 70.0]);
        assert!(b.command(&json!({"tilemap": [[0]], "sheet": "hero"})).is_err());
        assert!(b.command(&json!({"tilemap": [[0]], "sheet": "nope", "tile": 16})).is_err());
        assert!(b.command(&json!({"tilemap": [["missing"]], "sheet": "hero", "tile": 16})).is_err());
    }

    #[test]
    fn tilemap_cells_by_col_and_row() {
        let mut t = Sheet;
        let mut b = Builder::new(&mut t);
        // [col row] in sheet tiles: [1 1] is the same tile as index 5 above.
        b.command(&json!({"tilemap": [[[1, 1], [3, 0]]], "sheet": "hero", "tile": 16, "x": 0, "y": 0})).unwrap();
        let v = &b.batches[0].verts;
        assert_eq!(v.len(), 2 * 6);
        assert_eq!((v[0].pos, v[0].uv), ([0.0, 0.0], [0.25, 0.5]));
        assert_eq!((v[6].pos, v[6].uv), ([16.0, 0.0], [0.75, 0.0]));
        assert!(b.command(&json!({"tilemap": [[[1, 1]]], "sheet": "hero", "size": 16})).is_err());
        assert!(b.command(&json!({"tilemap": [[[1, "x"]]], "sheet": "hero", "tile": 16})).is_err());
    }

    #[test]
    fn tilemap_cells_flip() {
        let mut t = Sheet;
        let mut b = Builder::new(&mut t);
        // [col row flip]: 0 none, 1 X, 2 Y, 3 both. Tile [1 1] spans u 0.25..0.5, v 0.5..1.
        b.command(&json!({"tilemap": [[[1, 1, 0], [1, 1, 1], [1, 1, 2], [1, 1, 3]]], "sheet": "hero", "tile": 16, "x": 0, "y": 0}))
            .unwrap();
        let v = &b.batches[0].verts;
        assert_eq!(v.len(), 4 * 6);
        // Each quad's first and third corners (top-left, bottom-right).
        let uv = |q: usize| (v[q * 6].uv, v[q * 6 + 2].uv);
        assert_eq!(uv(0), ([0.25, 0.5], [0.5, 1.0]));
        assert_eq!(uv(1), ([0.5, 0.5], [0.25, 1.0]));
        assert_eq!(uv(2), ([0.25, 1.0], [0.5, 0.5]));
        assert_eq!(uv(3), ([0.5, 1.0], [0.25, 0.5]));
        assert_eq!(v[6].pos, [16.0, 0.0]);
        // {region, flip}: the region's rect, mirrored; without flip it matches the name cell.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"tilemap": [["run-1", {"region": "run-1"}, {"region": "run-1", "flip": 1}, {"region": ""}]], "sheet": "hero", "tile": 16, "x": 0, "y": 0}))
            .unwrap();
        let v = &b.batches[0].verts;
        assert_eq!(v.len(), 3 * 6);
        assert_eq!((v[0].uv, v[2].uv), (v[6].uv, v[8].uv));
        assert_eq!((v[12].uv, v[14].uv), ([v[2].uv[0], v[0].uv[1]], [v[0].uv[0], v[2].uv[1]]));
        assert!(b.command(&json!({"tilemap": [[[1, 1, "x"]]], "sheet": "hero", "tile": 16})).is_err());
        assert!(b.command(&json!({"tilemap": [[{"flip": 1}]], "sheet": "hero", "tile": 16})).is_err());
        assert!(b.command(&json!({"tilemap": [[{"region": "run-1", "flip": "x"}]], "sheet": "hero", "tile": 16})).is_err());
    }

    #[test]
    fn batches_draw_like_single_commands() {
        let mut t = NoTex;
        let verts = |cmds: &[Value]| {
            let mut t = NoTex;
            let mut b = Builder::new(&mut t);
            for c in cmds {
                b.command(c).unwrap();
            }
            b.batches.iter().flat_map(|x| x.verts.iter().map(|v| (v.pos, v.color))).collect::<Vec<_>>()
        };
        let one = verts(&[json!({"rect": [0, 0, 10, 10], "color": "red"}), json!({"rect": [20, 5, 4, 4], "color": "blue"})]);
        let batch = verts(&[json!({"rects": [0, 0, 10, 10, 20, 5, 4, 4], "colors": ["red", "blue"]})]);
        assert_eq!(one, batch);
        let one = verts(&[json!({"circle": [5, 5, 3], "fill": false}), json!({"circle": [9, 9, 2], "fill": false})]);
        assert_eq!(one, verts(&[json!({"circles": [5, 5, 3, 9, 9, 2], "fill": false})]));
        let mut b = Builder::new(&mut t);
        assert!(b.command(&json!({"rects": []})).is_ok());
        assert!(b.command(&json!({"rects": [1, 2, 3]})).unwrap_err().contains("4 numbers per item"));
        assert!(b.command(&json!({"circles": [1, 2, "x"]})).unwrap_err().contains("not a number"));
        assert!(b.command(&json!({"rects": [0, 0, 1, 1], "colors": ["red", "blue"]})).unwrap_err().contains("1 items but 2 colors"));
        assert!(b.command(&json!({"circles": [0, 0, 1], "colors": ["nope"]})).unwrap_err().contains("bad color"));
    }

    /// A group with `ambient` is lit: its batches name its light set, which
    /// holds its `light2d` lights placed by the group transforms.
    #[test]
    fn lit_groups_and_lights() {
        let mut t = NoTextures;
        let mut b = Builder::new(&mut t);
        b.command(&json!({"rect": [0, 0, 4, 4]})).unwrap();
        b.command(&json!({"group": [
            {"rect": [0, 0, 4, 4]},
            {"light2d": [10, 0], "radius": 20, "color": "white", "energy": 2},
            {"rect": [0, 0, 4, 4], "unlit": true},
            {"group": [{"light2d": [0, 0], "cone": 1.0, "rot": 0, "soft": 0}, {"rect": [0, 0, 1, 1]}], "unlit": true},
        ], "ambient": "black", "x": 100, "y": 50, "scale": 2, "rot": std::f32::consts::FRAC_PI_2})).unwrap();
        b.command(&json!({"text": "hud"})).unwrap();
        // The unlit rect, the unlit group's rect and the HUD share a batch.
        let lit: Vec<Option<u32>> = b.batches.iter().map(|x| x.lit).collect();
        assert_eq!(lit, [None, Some(0), None]);
        assert_eq!(b.lights.len(), 1);
        let set = &b.lights[0];
        assert_eq!(set.ambient, [0.0; 3]);
        assert_eq!(set.lights.len(), 2, "an unlit group's light still counts");
        let [p, c] = [&set.lights[0], &set.lights[1]];
        // Turned a quarter and doubled: [10 0] lands 20 below the origin.
        assert!((p.pos[0] - 100.0).abs() < 1e-4 && (p.pos[1] - 70.0).abs() < 1e-4, "{:?}", p.pos);
        assert!((p.radius - 40.0).abs() < 1e-4);
        assert_eq!((p.color, p.cone), ([2.0; 3], [-2.0, -1.0]));
        // A cone pointing along +x turns to point down.
        assert!(c.dir[0].abs() < 1e-6 && (c.dir[1] - 1.0).abs() < 1e-6, "{:?}", c.dir);
        assert!((c.cone[0] - 0.5f32.cos()).abs() < 1e-6);
        // Each lit group has its own set; the inner one's lights stay inside.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"group": [
            {"light2d": [0, 0]},
            {"group": [{"light2d": [1, 1]}, {"rect": [0, 0, 1, 1]}], "ambient": "#808080"},
            {"rect": [0, 0, 1, 1], "color": "red"},
        ], "ambient": [0.1, 0.1, 0.1]})).unwrap();
        assert_eq!(b.lights.iter().map(|s| s.lights.len()).collect::<Vec<_>>(), [1, 1]);
        assert_eq!(b.batches.iter().map(|x| x.lit).collect::<Vec<_>>(), [Some(1), Some(0)]);
        // Mistakes.
        let mut b = Builder::new(&mut t);
        let e = b.command(&json!({"light2d": [0, 0]})).unwrap_err();
        assert!(e.contains("outside a lit group"), "{e}");
        assert!(b.command(&json!({"group": [{"light2d": 3}], "ambient": "black"})).unwrap_err().contains("needs [x y]"));
        assert!(b.command(&json!({"group": [{"light2d": [0, 0], "radius": 0}], "ambient": "black"})).unwrap_err().contains("radius"));
        assert!(b.command(&json!({"group": [{"light2d": [0, 0], "color": "nope"}], "ambient": "black"})).unwrap_err().contains("bad color"));
        assert!(b.command(&json!({"group": [], "ambient": "nope"})).unwrap_err().contains("ambient"));
        let many: Vec<Value> = (0..MAX_LIGHTS + 2).map(|i| json!({"light2d": [i, 0]})).collect();
        let e = b.command(&json!({"group": many, "ambient": "black"})).unwrap_err();
        assert!(e.contains(&format!("more than {MAX_LIGHTS}")), "{e}");
        assert_eq!(b.lights.iter().map(|s| s.lights.len()).sum::<usize>(), MAX_LIGHTS);
    }

    /// `normal:` names a lit batch's normal map; sprites with different
    /// ones (or none) don't share a batch, and outside a lit group it is
    /// left out. A light's height defaults to a quarter of its radius and
    /// grows with the group's scale.
    #[test]
    fn normal_maps() {
        struct Two;
        impl Textures for Two {
            fn sprite(&mut self, name: &str) -> Option<(u32, f32, f32)> {
                match name {
                    "hero" => Some((2, 8.0, 8.0)),
                    "hero-n" => Some((3, 8.0, 8.0)),
                    _ => None,
                }
            }
        }
        let mut t = Two;
        let mut b = Builder::new(&mut t);
        b.command(&json!({"sprite": "hero", "normal": "hero-n"})).unwrap();
        b.command(&json!({"group": [
            {"sprite": "hero", "normal": "hero-n"},
            {"sprites": [0, 0, 8, 8], "sprite": "hero", "normal": "hero-n"},
            {"tilemap": [[0]], "sheet": "hero", "tile": 8, "normal": "hero-n"},
            {"sprite": "hero"},
            {"sprite": "hero", "normal": "hero-n", "unlit": true},
            {"light2d": [0, 0], "radius": 40},
            {"light2d": [0, 0], "radius": 40, "height": 3},
        ], "ambient": "black", "scale": 2})).unwrap();
        let got: Vec<(Option<u32>, Option<u32>, usize)> = b.batches.iter().map(|x| (x.lit, x.normal, x.verts.len())).collect();
        assert_eq!(got, [(None, None, 6), (Some(0), Some(3), 18), (Some(0), None, 6), (None, None, 6)]);
        let heights: Vec<f32> = b.lights[0].lights.iter().map(|l| l.height).collect();
        assert_eq!(heights, [20.0, 6.0]);
        // Mistakes: still drawn, flat.
        let mut b = Builder::new(&mut t);
        let e = b.command(&json!({"group": [{"sprite": "hero", "normal": "nope"}], "ambient": "black"})).unwrap_err();
        assert!(e.contains("no normal map assets/nope.png"), "{e}");
        assert_eq!(b.batches.iter().map(|x| (x.normal, x.verts.len())).collect::<Vec<_>>(), [(None, 6)]);
        assert!(b.command(&json!({"rect": [0, 0, 1, 1], "normal": "hero-n"})).unwrap_err().contains("only works on sprite"));
        assert!(b.command(&json!({"sprite": "hero", "normal": 3})).unwrap_err().contains("needs an image name"));
    }

    #[test]
    fn sprites_batch_draws_like_single_sprites() {
        let verts = |cmds: &[Value]| {
            let mut t = Sheet;
            let mut b = Builder::new(&mut t);
            for c in cmds {
                b.command(c).unwrap();
            }
            assert!(b.batches.iter().all(|x| x.texture == 2));
            b.batches.iter().flat_map(|x| x.verts.iter().map(|v| (v.pos, v.uv, v.color))).collect::<Vec<_>>()
        };
        // Plain: x y is the top left, rot turns around the centre.
        let one = verts(&[
            json!({"sprite": "hero", "x": 0, "y": 0, "w": 10, "h": 10, "color": "red", "rot": 0.5}),
            json!({"sprite": "hero", "x": 20, "y": 5, "w": 4, "h": 8, "color": "blue", "rot": 1}),
        ]);
        let batch = verts(&[json!({"sprites": [0, 0, 10, 10, 20, 5, 4, 8], "sprite": "hero", "colors": ["red", "blue"], "rots": [0.5, 1]})]);
        assert_eq!(one, batch);
        // Regions, each with its own pivot; flips and a shared color.
        let one = verts(&[
            json!({"sprite": "hero", "region": "idle", "x": 3, "y": 4, "w": 16, "h": 32, "flip-x": true, "color": "#ff000080"}),
            json!({"sprite": "hero", "region": "run-1", "x": 50, "y": 60, "w": 8, "h": 16, "flip-x": true, "color": "#ff000080"}),
        ]);
        let batch = verts(&[json!({"sprites": [3, 4, 16, 32, 50, 60, 8, 16], "sprite": "hero", "regions": ["idle", "run-1"],
                                   "flip-x": true, "color": "#ff000080"})]);
        assert_eq!(one, batch);
        // A shared region and pivot.
        let one = verts(&[json!({"sprite": "hero", "region": "run-1", "x": 1, "y": 2, "w": 4, "h": 4, "pivot": [0.5, 0.5]})]);
        let batch = verts(&[json!({"sprites": [1, 2, 4, 4], "sprite": "hero", "region": "run-1", "pivot": [0.5, 0.5]})]);
        assert_eq!(one, batch);
        // A thousand sprites are one batch.
        let mut t = Sheet;
        let mut b = Builder::new(&mut t);
        let many: Vec<f32> = (0..1000).flat_map(|i| [i as f32, 0.0, 4.0, 4.0]).collect();
        b.command(&json!({"sprites": many, "sprite": "hero"})).unwrap();
        assert_eq!((b.batches.len(), b.batches[0].verts.len()), (1, 6000));

        let mut b = Builder::new(&mut t);
        assert!(b.command(&json!({"sprites": [], "sprite": "hero"})).is_ok());
        assert!(b.command(&json!({"sprites": [0, 0, 1, 1]})).unwrap_err().contains("sprites needs sprite: name"));
        assert!(b.command(&json!({"sprites": [0, 0, 1], "sprite": "hero"})).unwrap_err().contains("4 numbers per item"));
        assert!(b.command(&json!({"sprites": [0, 0, 1, 1], "sprite": "nope"})).unwrap_err().contains("assets/nope.png"));
        let e = b.command(&json!({"sprites": [0, 0, 1, 1], "sprite": "hero", "colors": ["red", "blue"]})).unwrap_err();
        assert!(e.contains("1 items but 2 colors"), "{e}");
        let e = b.command(&json!({"sprites": [0, 0, 1, 1], "sprite": "hero", "rots": [1, 2]})).unwrap_err();
        assert!(e.contains("1 items but 2 rots"), "{e}");
        let e = b.command(&json!({"sprites": [0, 0, 1, 1], "sprite": "hero", "regions": ["idle", "idle"]})).unwrap_err();
        assert!(e.contains("1 items but 2 regions"), "{e}");
        let e = b.command(&json!({"sprites": [0, 0, 1, 1], "sprite": "hero", "regions": ["jump"]})).unwrap_err();
        assert!(e.contains("no region \"jump\""), "{e}");
        assert!(b.command(&json!({"sprites": [0, 0, 1, 1], "sprite": "hero", "filter": "x"})).is_err());
    }

    struct Sparks(gay_particles::Library, f64);
    impl Textures for Sparks {
        fn sprite(&mut self, name: &str) -> Option<(u32, f32, f32)> {
            (name == "hero").then_some((2, 64.0, 32.0))
        }
        fn particles(&mut self, cmd: &Value) -> Result<Vec<Value>, String> {
            self.0.expand(cmd, self.1)
        }
    }

    #[test]
    fn particles_draw_as_batches_with_their_blends() {
        let mut lib = gay_particles::Library::new();
        lib.set(&json!({"spark": {
            "spawn": [{"burst": 10}], "init": [{"velocity": {"speed": 20}}, {"life": 1}, {"size": 4}],
            "output": [{"sprite": {"image": "hero", "size": 2}}, {"shape": {"kind": "rect", "blend": "add"}}]}}));
        let mut t = Sparks(lib, 1.0);
        let mut b = Builder::new(&mut t);
        b.command(&json!({"particles": "spark", "t": 0.5, "seed": 3, "x": 50, "y": 50, "blend": "add"})).unwrap();
        // The command's blend reaches the sprites; the rects name their own.
        assert_eq!(b.batches.iter().map(|x| (x.texture, x.blend, x.verts.len())).collect::<Vec<_>>(), vec![(2, Blend::Add, 60), (0, Blend::Add, 60)]);
        // Rects turn by their own rots.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"rects": [0, 0, 2, 2, 10, 0, 2, 2], "rots": [0, std::f64::consts::FRAC_PI_2], "colors": ["red", "blue"]})).unwrap();
        let v = &b.batches[0].verts;
        assert!((v[0].pos[0] - 0.0).abs() < 1e-4 && (v[6].pos[0] - 12.0).abs() < 1e-4, "{:?}", v[6].pos);
        assert!(b.command(&json!({"rects": [0, 0, 1, 1], "rots": [1, 2]})).unwrap_err().contains("1 items but 2 rots"));
        assert!(b.command(&json!({"particles": "nope"})).unwrap_err().contains("no particle system"));
        assert!(b.command(&json!({"particles": 3})).unwrap_err().contains("needs a system name"));
        // Quality 0 draws none; a renderer without systems draws nothing.
        t.1 = 0.0;
        let mut b = Builder::new(&mut t);
        b.command(&json!({"particles": "spark", "t": 0.5})).unwrap();
        assert!(b.batches.is_empty());
        let mut none = NoTex;
        let mut b = Builder::new(&mut none);
        b.command(&json!({"particles": "spark", "t": 0.5})).unwrap();
        assert!(b.batches.is_empty());
    }

    #[test]
    fn blend_splits_batches_and_groups_pass_it_on() {
        let blends = |cmds: &[Value]| {
            let mut t = Sheet;
            let mut b = Builder::new(&mut t);
            for c in cmds {
                b.command(c).unwrap();
            }
            b.batches.iter().map(|x| (x.blend, x.verts.len())).collect::<Vec<_>>()
        };
        let r = json!({"rect": [0, 0, 1, 1]});
        let add = json!({"rect": [0, 0, 1, 1], "blend": "add"});
        assert_eq!(blends(&[r.clone(), r.clone()]), vec![(Blend::Alpha, 12)]);
        // A change of blend starts a batch; the same blend again joins it.
        assert_eq!(blends(&[r.clone(), add.clone(), add.clone(), r.clone()]), vec![(Blend::Alpha, 6), (Blend::Add, 12), (Blend::Alpha, 6)]);
        assert_eq!(blends(&[json!({"rect": [0, 0, 1, 1], "blend": "alpha"}), json!({"rect": [0, 0, 1, 1], "blend": null})]), vec![(Blend::Alpha, 12)]);
        // A group's blend is its children's, unless one names its own; it
        // ends with the group.
        let g = json!({"group": [r, {"rect": [0, 0, 1, 1], "blend": "alpha"}, {"group": [r]}], "blend": "add"});
        assert_eq!(blends(&[g, r.clone()]), vec![(Blend::Add, 6), (Blend::Alpha, 6), (Blend::Add, 6), (Blend::Alpha, 6)]);
        // Every kind of command takes it: batches, text, sprites, tilemaps.
        for cmd in [
            json!({"rects": [0, 0, 1, 1, 2, 2, 1, 1], "blend": "add"}),
            json!({"circles": [0, 0, 1], "blend": "add"}),
            json!({"text": "hi", "blend": "add"}),
            json!({"sprite": "hero", "blend": "add"}),
            json!({"sprites": [0, 0, 1, 1], "sprite": "hero", "blend": "add"}),
            json!({"tilemap": [[0]], "sheet": "hero", "tile": 16, "blend": "add"}),
            json!({"polyline": [[0, 0], [5, 5]], "blend": "add"}),
        ] {
            let bs = blends(std::slice::from_ref(&cmd));
            assert!(!bs.is_empty() && bs.iter().all(|&(b, _)| b == Blend::Add), "{cmd} {bs:?}");
        }
        // Inside a clipped group too, and the clip and blend both split.
        let mut t = Sheet;
        let mut b = Builder::new(&mut t);
        b.command(&json!({"group": [r, add], "clip": [0, 0, 4, 4]})).unwrap();
        assert_eq!(b.batches.iter().map(|x| (x.blend, x.clip.is_some())).collect::<Vec<_>>(), vec![(Blend::Alpha, true), (Blend::Add, true)]);
        // A bad blend skips the command (and its group) with a message.
        let e = b.command(&json!({"rect": [0, 0, 1, 1], "blend": "multiply"})).unwrap_err();
        assert!(e.contains("blend is alpha or add, not \"multiply\""), "{e}");
        assert!(b.command(&json!({"group": [], "blend": 1})).is_err());
        assert_eq!(b.batches.len(), 2);
        assert_eq!(b.blend, Blend::Alpha);
    }

    /// The area a set of triangles covers (they don't overlap here).
    fn tris_area(tris: impl IntoIterator<Item = [[f32; 2]; 3]>) -> f32 {
        tris.into_iter().map(|[a, b, c]| ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() / 2.0).sum()
    }

    fn poly_tris(pts: &[[f32; 2]]) -> Vec<[[f32; 2]; 3]> {
        triangulate(pts).into_iter().map(|[a, b, c]| [pts[a], pts[b], pts[c]]).collect()
    }

    #[test]
    fn triangulate_any_simple_polygon() {
        // Convex: the fan from the first point, as poly always drew.
        let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        assert_eq!(triangulate(&square), [[0, 1, 2], [0, 2, 3]]);
        // An L, both ways round: n - 2 triangles covering its area, none outside.
        let ell = [[0.0, 0.0], [30.0, 0.0], [30.0, 10.0], [10.0, 10.0], [10.0, 30.0], [0.0, 30.0]];
        let mut back = ell;
        back.reverse();
        for pts in [&ell[..], &back[..]] {
            let tris = poly_tris(pts);
            assert_eq!(tris.len(), 4);
            assert!((tris_area(tris.clone()) - 500.0).abs() < 1e-3);
            assert!(!tris.iter().any(|t| tri_contains(t, [20.0, 20.0])));
        }
        // A star: ten points, eight triangles, the notches left out.
        let star: Vec<[f32; 2]> = (0..10)
            .map(|i| {
                let a = i as f32 * std::f32::consts::TAU / 10.0;
                let r = if i % 2 == 0 { 50.0 } else { 20.0 };
                [r * a.cos(), r * a.sin()]
            })
            .collect();
        let tris = poly_tris(&star);
        assert_eq!(tris.len(), 8);
        let notch = [35.0 * 0.31f32.cos(), 35.0 * 0.31f32.sin()];
        assert!(!tris.iter().any(|t| tri_contains(t, notch)));
        assert!(tris.iter().any(|t| tri_contains(t, [0.0, 0.0])));
        // Repeated points, a bow tie (crosses itself) and a flat one end.
        let dup = [[0.0, 0.0], [30.0, 0.0], [30.0, 0.0], [30.0, 10.0], [10.0, 10.0], [10.0, 30.0], [0.0, 30.0], [0.0, 0.0]];
        assert!((tris_area(poly_tris(&dup)) - 500.0).abs() < 1e-3);
        assert!(!poly_tris(&[[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 10.0], [5.0, -3.0]]).is_empty());
        assert_eq!(triangulate(&[[0.0, 0.0], [1.0, 1.0], [2.0, 2.0]]).len(), 1);
        assert!(triangulate(&[[0.0, 0.0], [1.0, 1.0]]).is_empty());
    }

    fn line_tris(pts: &[[f32; 2]], width: f32, joint: Joint, cap: Cap, closed: bool) -> Vec<[[f32; 2]; 3]> {
        polyline_pieces(pts, width, joint, cap, closed, 1.0)
            .into_iter()
            .flat_map(|q| (1..q.len() - 1).map(move |i| [q[0].0, q[i].0, q[i + 1].0]).collect::<Vec<_>>())
            .collect()
    }

    #[test]
    fn polyline_pieces_joints_and_caps() {
        let (m, b, r) = (Joint::Miter, Joint::Bevel, Joint::Round);
        // One segment: a 10 x 4 box, longer by the square caps, rounder by round ones.
        let seg = [[0.0, 0.0], [10.0, 0.0]];
        assert!((tris_area(line_tris(&seg, 4.0, m, Cap::Butt, false)) - 40.0).abs() < 1e-3);
        assert!((tris_area(line_tris(&seg, 4.0, m, Cap::Square, false)) - 56.0).abs() < 1e-3);
        let round = tris_area(line_tris(&seg, 4.0, m, Cap::Round, false));
        assert!(round > 40.0 + 11.9 && round < 40.0 + 4.0 * std::f32::consts::PI);
        // A right angle: the miter fills the corner square, the bevel half of it.
        let corner = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0]];
        assert!((tris_area(line_tris(&corner, 4.0, m, Cap::Butt, false)) - 4.0 * 40.0).abs() < 1e-3);
        assert!((tris_area(line_tris(&corner, 4.0, b, Cap::Butt, false)) - (4.0 * 40.0 - 2.0)).abs() < 1e-3);
        let rounded = tris_area(line_tris(&corner, 4.0, r, Cap::Butt, false));
        assert!(rounded > 158.0 && rounded < 160.0 - 4.0 + std::f32::consts::PI);
        // A sharp turn is cut to a bevel past the miter limit.
        let sharp = [[0.0, 0.0], [20.0, 0.0], [0.0, 1.0]];
        let far = line_tris(&sharp, 4.0, m, Cap::Butt, false).iter().flatten().map(|p| p[0]).fold(f32::MIN, f32::max);
        assert!(far < 20.0 + 2.0 * MITER_LIMIT);
        // Closed: a ring around a square, every corner mitred.
        let sq = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]];
        assert!((tris_area(line_tris(&sq, 2.0, m, Cap::Round, true)) - (144.0 - 64.0)).abs() < 1e-2);
        // Each corner takes its own point's color index; repeated points count once.
        let pieces = polyline_pieces(&[[0.0, 0.0], [0.0, 0.0], [10.0, 0.0]], 2.0, m, Cap::Butt, false, 1.0);
        assert_eq!(pieces.len(), 1);
        assert_eq!(pieces[0].iter().map(|c| c.1).collect::<Vec<_>>(), [0, 2, 2, 0]);
        assert!(polyline_pieces(&[[1.0, 1.0], [1.0, 1.0]], 2.0, m, Cap::Round, false, 1.0).is_empty());
        assert!(polyline_pieces(&seg, 0.0, m, Cap::Round, false, 1.0).is_empty());
        // Back on itself: nothing breaks.
        assert!(!line_tris(&[[0.0, 0.0], [10.0, 0.0], [0.0, 0.0]], 2.0, r, Cap::Butt, false).is_empty());
    }

    #[test]
    fn polyline_command() {
        let mut t = NoTex;
        let mut b = Builder::new(&mut t);
        b.command(&json!({"polyline": [[0, 0], [10, 0], [10, 10]], "width": 2, "colors": ["red", "blue", "#00ff00"]})).unwrap();
        let verts: Vec<_> = b.batches.iter().flat_map(|x| x.verts.iter()).collect();
        let mut colors: Vec<[f32; 4]> = verts.iter().map(|v| v.color).collect();
        colors.dedup();
        colors.sort_by(|a, b| a.partial_cmp(b).unwrap());
        colors.dedup();
        assert_eq!(colors.len(), 3);
        let err = |c: Value| Builder::new(&mut NoTex).command(&c).unwrap_err();
        assert!(err(json!({"polyline": [[0, 0], [1, 1]], "colors": ["red"]})).contains("2 points but 1 colors"));
        assert!(err(json!({"polyline": [[0, 0], [1, 1]], "joint": "sharp"})).contains("miter, round or bevel"));
        assert!(err(json!({"polyline": [[0, 0], [1, 1]], "cap": 3})).contains("butt, square or round"));
        assert!(err(json!({"polyline": [[0, 0], 4]})).contains("is not [x y]"));
        assert!(err(json!({"polyline": 3})).contains("polyline needs"));
        // A poly's `line` is its outline width, not a line command.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"poly": [[0, 0], [10, 0], [0, 10]], "fill": false, "line": 3})).unwrap();
        assert_eq!(b.batches[0].verts.len(), 18);
    }

    #[test]
    fn flat_point_lists() {
        let verts = |cmds: &[Value]| {
            let mut t = NoTex;
            let mut b = Builder::new(&mut t);
            for c in cmds {
                b.command(c).unwrap();
            }
            b.batches.iter().flat_map(|x| x.verts.iter().map(|v| (v.pos, v.color))).collect::<Vec<_>>()
        };
        // A flat list draws the same as its pairs.
        let star = json!([[0, 0], [10, 0], [10, 10], [5, 4], [0, 10]]);
        let flat = json!([0, 0, 10, 0, 10, 10, 5, 4, 0, 10]);
        for extra in [json!({}), json!({"fill": false, "line": 3})] {
            let with = |pts: &Value| {
                let mut c = extra.clone();
                c["poly"] = pts.clone();
                c
            };
            assert_eq!(verts(&[with(&star)]), verts(&[with(&flat)]));
        }
        let style = json!({"width": 3, "joint": "round", "cap": "square", "colors": ["red", "blue", "#0f0", "white", "black"]});
        let line = |pts: &Value| {
            let mut c = style.clone();
            c["polyline"] = pts.clone();
            c
        };
        assert_eq!(verts(&[line(&star)]), verts(&[line(&flat)]));
        // polylines: one command for many lines of one style, a color each.
        let many = verts(&[json!({"polylines": [[0, 0, 10, 0], [[0, 5], [10, 5], [10, 9]]], "width": 2, "closed": true, "colors": ["red", "blue"]})]);
        let each = verts(&[
            json!({"polyline": [0, 0, 10, 0], "width": 2, "closed": true, "color": "red"}),
            json!({"polyline": [[0, 5], [10, 5], [10, 9]], "width": 2, "closed": true, "color": "blue"}),
        ]);
        assert_eq!(many, each);
        assert!(verts(&[json!({"polylines": []})]).is_empty());
        let err = |c: Value| Builder::new(&mut NoTex).command(&c).unwrap_err();
        assert!(err(json!({"poly": [0, 0, 10, 0, 10]})).contains("poly needs x y pairs of numbers, got 5 numbers"));
        assert!(err(json!({"polyline": [0, 0, 1]})).contains("got 3 numbers"));
        assert!(err(json!({"polyline": [0, 0, "a", 1]})).contains("\"a\" is not a number"));
        assert!(err(json!({"polylines": [[0, 0, 1, 1]], "colors": ["red", "blue"]})).contains("1 lines but 2 colors"));
        assert!(err(json!({"polylines": [[0, 0, 1]]})).contains("polylines needs x y pairs"));
        assert!(err(json!({"polylines": [[0, 0, 1, 1]], "cap": "x"})).contains("polylines cap is"));
        assert!(err(json!({"polylines": 4})).contains("polylines needs a list"));
    }

    #[test]
    fn pick_concave_polys_and_polylines() {
        let mut t = NoTex;
        let view = json!([
            {"rect": [0, 0, 200, 100], "id": "back"},
            {"poly": [[0, 0], [30, 0], [30, 10], [10, 10], [10, 30], [0, 30]], "id": "ell"},
            {"poly": [[40, 0], [70, 0], [70, 10], [50, 10], [50, 30], [40, 30]], "fill": false, "line": 2, "id": "hollow"},
            {"polyline": [[100, 10], [100, 50], [140, 50], [140, 10]], "width": 6, "id": "u"},
            {"group": [{"poly": [[0, 0], [30, 0], [30, 10], [10, 10], [10, 30], [0, 30]], "id": "moved"}], "x": 150, "y": 60, "scale": 2},
        ]);
        assert_eq!(picks_of(&mut t, view.clone(), [5.0, 5.0]), ["ell", "back"]);
        // Inside the hull, outside the L.
        assert_eq!(picks_of(&mut t, view.clone(), [20.0, 20.0]), ["back"]);
        // An outlined polygon covers its inside, not the rest of its hull.
        assert_eq!(picks_of(&mut t, view.clone(), [45.0, 20.0]), ["hollow", "back"]);
        assert_eq!(picks_of(&mut t, view.clone(), [60.0, 20.0]), ["back"]);
        // A polyline by its stroke: not the inside of the U.
        assert_eq!(picks_of(&mut t, view.clone(), [101.0, 30.0]), ["u", "back"]);
        assert_eq!(picks_of(&mut t, view.clone(), [120.0, 30.0]), ["back"]);
        assert_eq!(picks_of(&mut t, view.clone(), [120.0, 52.0]), ["u", "back"]);
        // Through a group transform.
        assert_eq!(picks_of(&mut t, view.clone(), [155.0, 95.0]), ["moved", "back"]);
        assert_eq!(picks_of(&mut t, view.clone(), [180.0, 95.0]), ["back"]);
        // Flat point lists pick the same, and a polylines batch by its strokes.
        let flat = json!([
            {"rect": [0, 0, 200, 100], "id": "back"},
            {"poly": [40, 0, 70, 0, 70, 10, 50, 10, 50, 30, 40, 30], "fill": false, "line": 2, "id": "hollow"},
            {"polylines": [[100, 10, 100, 50, 140, 50, 140, 10], [[160, 10], [190, 10]]], "width": 6, "id": "us"},
        ]);
        assert_eq!(picks_of(&mut t, flat.clone(), [45.0, 20.0]), ["hollow", "back"]);
        assert_eq!(picks_of(&mut t, flat.clone(), [60.0, 20.0]), ["back"]);
        assert_eq!(picks_of(&mut t, flat.clone(), [101.0, 30.0]), ["us", "back"]);
        assert_eq!(picks_of(&mut t, flat.clone(), [120.0, 30.0]), ["back"]);
        assert_eq!(picks_of(&mut t, flat.clone(), [175.0, 11.0]), ["us", "back"]);
    }

    #[test]
    fn groups_transform_and_nest() {
        let mut t = NoTex;
        let mut b = Builder::new(&mut t);
        let r = json!({"rect": [0, 0, 10, 10]});
        // Offset only.
        b.command(&json!({"group": [r.clone()], "x": 5, "y": 7})).unwrap();
        assert_eq!(b.batches[0].verts[0].pos, [5.0, 7.0]);
        assert_eq!(b.batches[0].verts[2].pos, [15.0, 17.0]);
        // Scale 2 around origin (10 10): (0 0) -> (-10 -10), (10 10) stays.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"group": [r.clone()], "scale": 2, "origin": [10, 10]})).unwrap();
        assert_eq!(b.batches[0].verts[0].pos, [-10.0, -10.0]);
        assert_eq!(b.batches[0].verts[2].pos, [10.0, 10.0]);
        // Quarter turn around (0 0), nested inside an offset: (10 0) -> (0 10) -> (100 10).
        let mut b = Builder::new(&mut t);
        let inner = json!({"group": [{"line": [0, 0, 10, 0], "width": 0}], "rot": std::f32::consts::FRAC_PI_2});
        b.command(&json!({"group": [inner], "x": 100})).unwrap();
        let p = b.batches[0].verts[1].pos;
        assert!((p[0] - 100.0).abs() < 1e-4 && (p[1] - 10.0).abs() < 1e-4, "{p:?}");
        // Non-uniform scale, and the transform ends with the group.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"group": [r.clone()], "scale": [2, 3]})).unwrap();
        b.command(&r).unwrap();
        assert_eq!(b.batches[0].verts[2].pos, [20.0, 30.0]);
        assert_eq!(b.batches[0].verts[8].pos, [10.0, 10.0]);
        // A bad child is reported, and its siblings still draw.
        let mut b = Builder::new(&mut t);
        assert!(b.command(&json!({"group": [{"bogus": 1}, r]})).is_err());
        assert_eq!(b.batches[0].verts.len(), 6);
        assert!(b.command(&json!({"group": 3})).is_err());
    }

    /// A font whose glyphs are all 0.5em wide, 4x6 physical pixels, sitting
    /// on the baseline.
    struct FakeFont(f32);
    impl Textures for FakeFont {
        fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
            None
        }
        fn font(&mut self, name: &str) -> Option<(f32, f32)> {
            (name == "f").then_some((0.75, 1.5))
        }
        fn glyph(&mut self, font: &str, c: char, em_px: f32, o: f32) -> Option<Glyph> {
            self.0 = em_px;
            let image = (c != ' ').then_some(GlyphImage { texture: 7, uv: [0.0; 4], offset: [-o, -6.0 - o], size: [4.0 + 2.0 * o, 6.0 + 2.0 * o] });
            (font == "f").then_some(Glyph { advance: 0.5, image })
        }
    }

    #[test]
    fn font_text_layout() {
        let mut t = FakeFont(0.0);
        let mut b = Builder::new(&mut t);
        b.command(&json!({"text": "a b\nc", "font": "f", "size": 20, "x": 100, "y": 10, "align": "right"})).unwrap();
        let v = &b.batches[0].verts;
        assert_eq!((b.batches[0].texture, v.len()), (7, 3 * 6));
        // Widest line "a b" is 30px, so the block starts at x 70. The first
        // baseline is at y 10 + 0.75 * 20 = 25, the next 1.5 * 20 below.
        assert_eq!(v[0].pos, [70.0, 19.0]);
        assert_eq!(v[6].pos, [90.0, 19.0]);
        assert_eq!(v[12].pos, [70.0, 49.0]);
        // At 2x the quads keep their logical size and position.
        let mut b = Builder::new(&mut t);
        b.scale = 2.0;
        b.command(&json!({"text": "a", "font": "f", "size": 20, "x": 0, "y": 0})).unwrap();
        assert_eq!((b.batches[0].verts[0].pos, b.batches[0].verts[2].pos), ([0.0, 12.0], [2.0, 15.0]));
        assert_eq!(t.0, 40.0);
        // Inside a group zoomed 2x, glyphs are rasterized at 2x too, and the
        // quads land where the zoomed text goes: baseline 15 * 2 = 30.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"group": [{"text": "a", "font": "f", "size": 20, "x": 0, "y": 0}], "scale": 2})).unwrap();
        assert_eq!((b.batches[0].verts[0].pos, b.batches[0].verts[2].pos), ([0.0, 24.0], [4.0, 30.0]));
        assert_eq!(t.0, 40.0);
        let mut b = Builder::new(&mut t);
        b.command(&json!({"group": [{"text": "a", "font": "f", "size": 20}], "scale": 0.5})).unwrap();
        assert_eq!(t.0, 10.0);
        // Rotated groups skip pixel snapping but keep the glyph's size.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"group": [{"text": "a", "font": "f", "size": 20}], "scale": 2, "rot": 0.3})).unwrap();
        let v = &b.batches[0].verts;
        let d = |i: usize, j: usize| ((v[i].pos[0] - v[j].pos[0]).powi(2) + (v[i].pos[1] - v[j].pos[1]).powi(2)).sqrt();
        assert!((d(0, 1) - 4.0).abs() < 1e-3 && (d(1, 2) - 6.0).abs() < 1e-3, "{} {}", d(0, 1), d(1, 2));
        let mut b = Builder::new(&mut t);
        assert!(b.command(&json!({"text": "a", "font": "nope"})).unwrap_err().contains("assets/nope.ttf"));
    }

    #[test]
    fn text_outline_and_shadow() {
        let mut t = FakeFont(0.0);
        // TTF: shadow, then outline, then the text, each a pass over the
        // whole string. The outline glyph is grown by 1.5 px each side.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"text": "ab", "font": "f", "size": 20, "x": 0, "y": 0,
                          "outline": [1.5, "red"], "shadow": [2, 3, "#00000080"]}))
            .unwrap();
        let v = &b.batches[0].verts;
        assert_eq!(v.len(), 3 * 2 * 6);
        // Shadow of the outlined "a": baseline 15 + 3, grown, x moved by 2.
        assert_eq!((v[0].pos, v[2].pos), ([2.0 - 1.5, 18.0 - 7.5], [2.0 + 5.5, 18.0 + 1.5]));
        assert!((v[0].color[3] - 128.0 / 255.0).abs() < 1e-3);
        // Outline: at the text, grown.
        assert_eq!(v[12].pos, [-1.5, 15.0 - 7.5]);
        assert_eq!(v[12].color, parse_color(&json!("red")).unwrap());
        // The text itself last, as without outline, in its own colour.
        assert_eq!((v[24].pos, v[30].pos), ([0.0, 9.0], [10.0, 9.0]));
        assert_eq!(v[24].color, [1.0; 4]);
        // At 2x the outline is grown in physical pixels: 3 px, so 1.5 logical.
        let mut b = Builder::new(&mut t);
        b.scale = 2.0;
        b.command(&json!({"text": "a", "font": "f", "size": 20, "outline": [1.5]})).unwrap();
        assert_eq!(b.batches[0].verts[0].pos, [-1.5, 12.0 - 1.5]);
        // Bitmap font: a ring of 8 copies 1 px out, the shadow under it as
        // the ring plus the centre, then the text: 9 + 8 + 1 copies.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"text": "A", "size": 1, "x": 10, "y": 10, "outline": [1, "black"], "shadow": [2, 2]})).unwrap();
        let v = &b.batches[0].verts;
        assert_eq!(v.len(), 18 * 6);
        assert_eq!(v[17 * 6].pos, [10.0, 10.0]);
        assert_eq!(v[8 * 6].pos, [12.0, 12.0]);
        // Bad shapes are errors; outline 0 is no outline.
        let mut b = Builder::new(&mut t);
        assert!(b.command(&json!({"text": "a", "outline": "red"})).unwrap_err().contains("[width color]"));
        assert!(b.command(&json!({"text": "a", "shadow": [1, "red"]})).unwrap_err().contains("[dx dy color]"));
        assert!(b.command(&json!({"text": "a", "outline": [1, "nope"]})).is_err());
        b.command(&json!({"text": "a", "outline": [0, "red"]})).unwrap();
        assert_eq!(b.batches[0].verts.len(), 6);
    }

    #[test]
    fn text_bold_and_italic() {
        let mut t = FakeFont(0.0);
        // TTF bold: each glyph twice, the copy size/16 px to the right.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"text": "a", "font": "f", "size": 32, "bold": true})).unwrap();
        let v = &b.batches[0].verts;
        assert_eq!(v.len(), 2 * 6);
        assert_eq!(v[6].pos[0] - v[0].pos[0], 2.0);
        // TTF italic: the top edge moves right by 0.2 per pixel above the
        // baseline, the bottom by its own height above it.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"text": "a", "font": "f", "size": 20})).unwrap();
        let plain: Vec<[f32; 2]> = b.batches[0].verts.iter().map(|v| v.pos).collect();
        let mut b = Builder::new(&mut t);
        b.command(&json!({"text": "a", "font": "f", "size": 20, "italic": true})).unwrap();
        let v = &b.batches[0].verts;
        let base = 15.0;
        for (p, q) in plain.iter().zip(v.iter().map(|v| v.pos)) {
            assert_eq!(q[1], p[1]);
            assert!((q[0] - (p[0] + ITALIC_SLANT * (base - p[1]))).abs() < 1e-4, "{p:?} {q:?}");
        }
        // Bitmap: bold is a copy one font pixel right; italic slants the
        // 8px cell about its bottom.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"text": "A", "size": 2, "x": 10, "y": 10, "bold": true, "italic": true})).unwrap();
        let v = &b.batches[0].verts;
        assert_eq!(v.len(), 2 * 6);
        assert_eq!(v[0].pos, [10.0 + 0.2 * 16.0, 10.0]);
        assert_eq!(v[6].pos, [12.0 + 0.2 * 16.0, 10.0]);
    }

    struct OneShader;
    impl Textures for OneShader {
        fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
            None
        }
        fn shader(&mut self, name: &str) -> Option<(u32, Arc<[ShaderParam]>)> {
            let p = |name: &str, width, len, offset| ShaderParam { name: name.into(), width, len, offset };
            match name {
                "glow" => Some((1, vec![p("glow-amt", 1, 0, 0)].into())),
                "shapes" => Some((2, vec![p("pts", 3, 4, 0), p("dir", 2, 0, 16), p("ws", 1, 6, 20), p("k", 1, 0, 28)].into())),
                _ => None,
            }
        }
    }

    #[test]
    fn shader_params_and_uv() {
        let mut t = OneShader;
        let mut b = Builder::new(&mut t);
        b.command(&json!({"rect": [0, 0, 10, 10], "shader": "glow", "params": {"glow-amt": 0.5}})).unwrap();
        assert_eq!((b.batches[0].shader, b.batches[0].params[0], b.batches[0].texture), (1, 0.5, WHITE_TEXTURE));
        let e = b.command(&json!({"rect": [0, 0, 1, 1], "shader": "glow"})).unwrap_err();
        assert!(e.contains("missing params glow-amt"), "{e}");
        let e = b.command(&json!({"rect": [0, 0, 1, 1], "shader": "glow", "params": {"glow-amt": 1, "glow-amnt": 1}})).unwrap_err();
        assert!(e.contains("unknown params glow-amnt"), "{e}");
        assert!(b.command(&json!({"rect": [0, 0, 1, 1], "shader": "nope"})).is_err());

        // An outlined circle: uv spans the whole shape, not each edge.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"circle": [50, 50, 40], "fill": false, "shader": "glow", "params": {"glow-amt": 1}}))
            .unwrap();
        let us: Vec<f32> = b.batches[0].verts.iter().map(|v| v.uv[0]).collect();
        let (lo, hi) = us.iter().fold((f32::MAX, f32::MIN), |(l, h), &u| (l.min(u), h.max(u)));
        // Spans about 0..1 (line width pokes slightly past the box) ...
        assert!(lo > -0.1 && lo < 0.1 && hi > 0.9 && hi < 1.1, "{lo} {hi}");
        // ... with vertices in between; per-edge uv would only give 0 or 1.
        assert!(us.iter().any(|u| (0.3..0.7).contains(u)));
    }

    /// Vector and array params land where the shader's struct has them;
    /// a short array leaves the rest 0, a wrong shape is reported.
    #[test]
    fn shader_vector_and_array_params() {
        let mut t = OneShader;
        let mut b = Builder::new(&mut t);
        let cmd = json!({"rect": [0, 0, 10, 10], "shader": "shapes",
            "params": {"pts": [[1, 2, 3], [4, 5, 6]], "dir": [7, 8], "ws": [0.5, 0.25, 9], "k": 2}});
        b.command(&cmd).unwrap();
        let p = b.batches[0].params;
        assert_eq!(p[..8], [1.0, 2.0, 3.0, 0.0, 4.0, 5.0, 6.0, 0.0]);
        assert_eq!(p[8..16], [0.0; 8]);
        assert_eq!((p[16], p[17]), (7.0, 8.0));
        assert_eq!(p[20..26], [0.5, 0.25, 9.0, 0.0, 0.0, 0.0]);
        assert_eq!(p[28], 2.0);
        for (params, msg) in [
            (json!({"pts": [], "dir": [1, 2, 3], "ws": [], "k": 0}), "param dir needs [x y], not [1,2,3]"),
            (json!({"pts": [[1, 2]], "dir": [1, 2], "ws": [], "k": 0}), "param pts needs a list of up to 4 [x y z]"),
            (json!({"pts": [], "dir": [1, 2], "ws": [1, 2, 3, 4, 5, 6, 7], "k": 0}), "param ws needs a list of up to 6 numbers"),
            (json!({"pts": [], "dir": [1, 2], "ws": [], "k": [1]}), "param k needs a number"),
        ] {
            let e = b.command(&json!({"rect": [0, 0, 1, 1], "shader": "shapes", "params": params})).unwrap_err();
            assert!(e.contains(msg), "{e}");
        }
        // Each draw starts from zeros, not the last draw's values.
        b.command(&json!({"rect": [0, 0, 10, 10], "shader": "shapes", "params": {"pts": [], "dir": [0, 0], "ws": [], "k": 1}})).unwrap();
        assert_eq!(b.batches.last().unwrap().params[..8], [0.0; 8]);
    }

    #[test]
    fn post_commands() {
        let mut t = OneShader;
        let mut b = Builder::new(&mut t);
        b.command(&json!({"rect": [0, 0, 10, 10]})).unwrap();
        b.command(&json!({"post": "glow", "params": {"glow-amt": 0.25}})).unwrap();
        b.command(&json!({"group": [{"post": "glow", "params": {"glow-amt": 1}}]})).unwrap();
        // Posts draw nothing themselves; they are collected in view order.
        assert_eq!(b.batches.len(), 1);
        assert_eq!(b.posts.iter().map(|p| (p.0, p.1[0])).collect::<Vec<_>>(), [(1, 0.25), (1, 1.0)]);
        assert!(b.command(&json!({"post": "nope"})).unwrap_err().contains("nope"));
        assert!(b.command(&json!({"post": "glow"})).unwrap_err().contains("missing params"));
        assert!(b.command(&json!({"post": 3})).is_err());
        // A broken name adds no pass; a missing param still runs it (with 0).
        assert_eq!(b.posts.len(), 3);
        // The next shape is back on the built-in shader.
        b.command(&json!({"rect": [0, 0, 1, 1]})).unwrap();
        assert_eq!(b.batches.last().unwrap().shader, 0);
    }

    fn picks_of(t: &mut dyn Textures, view: Value, at: [f32; 2]) -> Vec<String> {
        let view = view.as_array().unwrap().clone();
        let a = pick_view(t, &view, 1.0, (200, 100), &[json!({"pick": at, "tag": "t"})]);
        serde_json::from_value(a["t"].clone()).unwrap()
    }

    /// A group drawn `into` an image is not on screen, so nothing in it picks.
    #[test]
    fn group_into_does_not_pick() {
        let mut t = NoTex;
        let view = json!([{"rect": [0, 0, 100, 100], "id": "back"}, {"group": [{"rect": [0, 0, 100, 100], "id": "hidden"}], "into": "img"}]);
        assert_eq!(picks_of(&mut t, view, [10.0, 10.0]), ["back"]);
    }

    #[test]
    fn ids_pick_topmost_first() {
        let mut t = NoTex;
        let view = json!([
            {"rect": [0, 0, 100, 100], "id": "back"},
            {"rect": [40, 40, 10, 10], "id": "front", "color": "red"},
            {"rect": [60, 60, 10, 10]},
            {"circle": [80, 20, 10], "id": "ring", "fill": false},
            {"line": [0, 90, 100, 90], "width": 4, "id": "line"},
            {"text": "a b", "x": 120, "y": 10, "id": "label"},
            {"group": [{"rect": [0, 0, 10, 10], "id": "child"}], "x": 150, "y": 50, "scale": 2, "id": "parent"},
            {"rect": [0, 0, 10, 10], "id": "back"},
        ]);
        assert_eq!(picks_of(&mut t, view.clone(), [45.0, 45.0]), ["front", "back"]);
        // Each id once, at its topmost: the later "back" is drawn last.
        assert_eq!(picks_of(&mut t, view.clone(), [5.0, 5.0]), ["back"]);
        assert_eq!(picks_of(&mut t, view.clone(), [65.0, 65.0]), ["back"]);
        // An outlined circle's hull is the whole disc.
        assert_eq!(picks_of(&mut t, view.clone(), [80.0, 20.0]), ["ring", "back"]);
        assert_eq!(picks_of(&mut t, view.clone(), [50.0, 91.5]), ["line", "back"]);
        assert_eq!(picks_of(&mut t, view.clone(), [50.0, 93.0]), ["back"]);
        // Text by its measured box: the space between "a" and "b" too.
        assert_eq!(picks_of(&mut t, view.clone(), [140.0, 15.0]), ["label"]);
        assert!(picks_of(&mut t, view.clone(), [170.0, 15.0]).is_empty());
        // A group's id covers its children, and comes below them.
        assert_eq!(picks_of(&mut t, view.clone(), [165.0, 65.0]), ["child", "parent"]);
        assert!(picks_of(&mut t, view.clone(), [149.0, 65.0]).is_empty());
        assert!(picks_of(&mut t, view, [300.0, 300.0]).is_empty());
    }

    #[test]
    fn pick_rotated_sprites_and_tilemaps() {
        let mut t = Sheet;
        // A 16x32 region turned a quarter around its top-left pivot covers
        // x -32..0, y 0..16 from (100, 100).
        let view = json!([
            {"sprite": "hero", "region": "idle", "x": 100, "y": 100, "pivot": [0, 0],
             "rot": std::f32::consts::FRAC_PI_2, "id": "hero"},
            {"tilemap": [[0, null, null], [null]], "sheet": "hero", "tile": 16, "x": 0, "y": 0, "id": "map"},
        ]);
        assert_eq!(picks_of(&mut t, view.clone(), [80.0, 110.0]), ["hero"]);
        assert!(picks_of(&mut t, view.clone(), [105.0, 110.0]).is_empty());
        // The whole grid, empty cells too: 3 columns by 2 rows of 16.
        assert_eq!(picks_of(&mut t, view.clone(), [40.0, 20.0]), ["map"]);
        assert!(picks_of(&mut t, view, [50.0, 20.0]).is_empty());
    }

    #[test]
    fn several_picks_and_bad_ones() {
        let mut t = NoTex;
        let view = vec![json!({"rect": [0, 0, 10, 10], "id": "a"})];
        let a = pick_view(&mut t, &view, 1.0, (100, 100), &[
            json!({"pick": [5, 5]}),
            json!({"pick": [50, 50], "tag": "miss"}),
            json!({"pick": "nope", "tag": "bad"}),
        ]);
        assert_eq!(a, json!({"pick": ["a"], "miss": [], "bad": []}));
        // Ids are only recorded when asked for, and only strings count.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"rect": [0, 0, 1, 1], "id": "x"})).unwrap();
        assert!(b.take_ids((10, 10)).is_empty());
        let mut b = Builder::new(&mut t);
        b.record_ids();
        b.command(&json!({"rect": [0, 0, 1, 1], "id": 3})).unwrap();
        assert!(b.take_ids((10, 10)).is_empty());
    }

    #[test]
    fn hulls() {
        let h = convex_hull(vec![[0.0, 0.0], [10.0, 0.0], [5.0, 5.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]]);
        assert_eq!(h.len(), 4);
        assert!(hull_contains(&h, [5.0, 5.0]) && hull_contains(&h, [10.0, 5.0]));
        assert!(!hull_contains(&h, [10.5, 5.0]));
        assert!(hull_contains(&[[0.0, 0.0], [10.0, 0.0]], [5.0, 0.4]));
        assert!(!hull_contains(&[[0.0, 0.0], [10.0, 0.0]], [5.0, 1.0]));
        assert!(!hull_contains(&[], [0.0, 0.0]));
    }

    /// One unit cube, as the GPU's Textures would give it.
    struct Cube;
    impl Textures for Cube {
        fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
            None
        }
        fn mesh(&mut self, _: &str) -> Result<u32, String> {
            Ok(0)
        }
        fn mesh_bounds(&mut self, _: u32) -> Option<([f32; 3], [f32; 3])> {
            Some(([-0.5; 3], [0.5; 3]))
        }
    }

    #[test]
    fn pick_meshes_through_the_camera() {
        let mut t = Cube;
        // Looking down -z from z 5: a cube at the origin is in the middle,
        // one nearer (z 2) in front of it, one to the right at x 3.
        let view = json!([
            {"rect": [0, 0, 200, 100], "id": "sky"},
            {"camera3d": [0, 0, 5], "target": [0, 0, 0], "fov": 60},
            {"mesh": "cube", "pos": [0, 0, 2], "id": "near"},
            {"mesh": "cube", "pos": [0, 0, 0], "id": "far"},
            {"mesh": "cube", "pos": [3, 0, 0], "id": "right"},
            {"mesh": "cube", "pos": [0, 0, 9], "id": "behind"},
            {"rect": [0, 0, 20, 20], "id": "hud"},
        ]);
        assert_eq!(picks_of(&mut t, view.clone(), [100.0, 50.0]), ["near", "far", "sky"]);
        assert_eq!(picks_of(&mut t, view.clone(), [10.0, 10.0]), ["hud", "sky"]);
        let right = picks_of(&mut t, view.clone(), [100.0 + 3.0 / 5.0 / (30f32.to_radians().tan()) * 50.0, 50.0]);
        assert_eq!(right, ["right", "sky"]);
        // The near cube's front face, 2.5 away, reaches about 17 px from the
        // middle; a cube behind the camera is never picked.
        assert_eq!(picks_of(&mut t, view.clone(), [100.0, 65.0]), ["near", "sky"]);
        assert_eq!(picks_of(&mut t, view, [100.0, 80.0]), ["sky"]);
    }

    /// A cube mesh and a 16x32 image, for 3D groups' billboards.
    struct CubeAndImage;
    impl Textures for CubeAndImage {
        fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
            Some((2, 16.0, 32.0))
        }
        fn mesh(&mut self, _: &str) -> Result<u32, String> {
            Ok(0)
        }
        fn mesh_bounds(&mut self, _: u32) -> Option<([f32; 3], [f32; 3])> {
            Some(([-0.5; 3], [0.5; 3]))
        }
    }

    /// A mesh whose node "hand" sits 2 up at rest and, with any clip, 2 up
    /// and turned a quarter about y; it records the layers it was asked for.
    struct Armed(Vec<String>);
    impl Textures for Armed {
        fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
            None
        }
        fn mesh(&mut self, name: &str) -> Result<u32, String> {
            Ok(if name == "bot" { 7 } else { 0 })
        }
        fn posed_mesh(&mut self, mesh: u32, _: &[AnimLayer], _: bool, _: &[(&str, f32)]) -> Result<u32, String> {
            Ok(mesh + 100)
        }
        fn mesh_nodes(&mut self, mesh: u32, layers: Option<&[AnimLayer]>, looping: bool, names: &[&str]) -> Result<Vec<crate::mesh::Mat4>, String> {
            assert_eq!(mesh, 7, "nodes of the file's mesh, not the posed copy");
            self.0.push(format!("{:?} {looping}", layers.map(|l| l.iter().map(|l| (l.clip, l.time)).collect::<Vec<_>>())));
            names
                .iter()
                .map(|n| match *n {
                    "hand" => {
                        let mut m = if layers.is_some() { crate::mesh::compose([0.0; 3], &crate::mesh::quat_matrix([0.0, std::f32::consts::FRAC_1_SQRT_2, 0.0, std::f32::consts::FRAC_1_SQRT_2]), [1.0; 3]) } else { crate::mesh::IDENTITY };
                        m[13] = 2.0;
                        Ok(m)
                    }
                    _ => Err(format!("attach: no node {n:?}")),
                })
                .collect()
        }
    }

    #[test]
    fn attach_hangs_commands_on_mesh_nodes() {
        let mut t = Armed(Vec::new());
        let sword = json!({"mesh": "sword", "pos": [1, 0, 0], "id": "sword"});
        let view = json!([{"mesh": "bot", "pos": [10, 0, 0], "attach": {"hand": [sword]}}]);
        let (d, r) = draws3d(&mut t, view);
        r.unwrap();
        assert_eq!(d.len(), 2);
        // The sword: bot at x 10, hand 2 up, then the sword's own 1 along x.
        let at = |m: &crate::mesh::Mat4| [m[12], m[13], m[14]];
        assert_eq!(at(&d[1].model), [11.0, 2.0, 0.0]);
        // With a clip the hand is turned, so the sword's x goes to -z.
        let view = json!([{"mesh": "bot", "pos": [10, 0, 0], "anim": "Wave", "time": 0.5, "loop": false, "attach": {"hand": [sword]}}]);
        let (d, r) = draws3d(&mut t, view);
        r.unwrap();
        assert_eq!(d[0].mesh, 107);
        let p = at(&d[1].model);
        assert!((p[0] - 10.0).abs() < 1e-5 && (p[1] - 2.0).abs() < 1e-5 && (p[2] + 1.0).abs() < 1e-5, "{p:?}");
        assert_eq!(t.0, ["None true", "Some([(\"Wave\", 0.5)]) false"]);
        // Inside a 3D group the group moves the bot and what it holds.
        let view = json!([{"group": [{"mesh": "bot", "attach": {"hand": [sword]}}], "pos": [0, 0, 5]}]);
        assert_eq!(at(&draws3d(&mut t, view).0[1].model), [1.0, 2.0, 5.0]);
        // Unknown nodes and wrong shapes are errors; the bot still draws.
        let (d, r) = draws3d(&mut t, json!([{"mesh": "bot", "attach": {"foot": [sword]}}]));
        assert_eq!((d.len(), r.unwrap_err()), (1, "attach: no node \"foot\"".to_string()));
        let (_, r) = draws3d(&mut t, json!([{"mesh": "bot", "attach": [sword]}]));
        assert!(r.unwrap_err().contains("map of node name"));
        // Without a renderer that knows nodes: an error, not a crash.
        let (_, r) = draws3d(&mut CubeAndImage, json!([{"mesh": "bot", "attach": {"hand": [sword]}}]));
        assert!(r.is_err());
    }

    /// `Sheet`'s image and regions, and a cube.
    struct SheetAndCube;
    impl Textures for SheetAndCube {
        fn sprite(&mut self, name: &str) -> Option<(u32, f32, f32)> {
            Sheet.sprite(name)
        }
        fn region(&mut self, sheet: &str, region: &str) -> Result<Region, String> {
            Sheet.region(sheet, region)
        }
        fn mesh(&mut self, _: &str) -> Result<u32, String> {
            Ok(0)
        }
    }

    #[test]
    fn mesh_and_billboard_repeat_and_offset() {
        let mut t = SheetAndCube;
        let draw = |t: &mut SheetAndCube, cmd: Value| {
            let mut b = Builder::new(t);
            let r = b.command(&cmd);
            (b.scene.draws.first().cloned(), r)
        };
        // Spelled as on a sprite: true, x, y (false and null: no repeat).
        for (rep, want) in [(json!(true), [true, true]), (json!("x"), [true, false]), (json!("y"), [false, true]), (json!(false), [false; 2]), (Value::Null, [false; 2])] {
            let (d, r) = draw(&mut t, json!({"mesh": "plane", "texture": "hero", "repeat": rep}));
            r.unwrap();
            assert_eq!(d.unwrap().repeat, want);
            let (d, r) = draw(&mut t, json!({"billboard": "hero", "repeat": rep}));
            r.unwrap();
            assert_eq!(d.unwrap().repeat, want);
        }
        // offset is in image pixels, so it becomes uvs over the 64 x 32 image.
        let (d, _) = draw(&mut t, json!({"mesh": "plane", "texture": "hero", "repeat": true, "offset": [16, 8]}));
        let d = d.unwrap();
        assert_eq!((d.uv_offset, d.uv_rect), ([0.25, 0.25], [0.0, 0.0, 1.0, 1.0]));
        let (d, _) = draw(&mut t, json!({"billboard": "hero", "offset": [-32, 64]}));
        assert_eq!(d.unwrap().uv_offset, [-0.5, 2.0]);
        // No offset (or no texture): none.
        assert_eq!(draw(&mut t, json!({"mesh": "plane", "texture": "hero"})).0.unwrap().uv_offset, [0.0; 2]);
        let (d, _) = draw(&mut t, json!({"mesh": "plane", "repeat": true, "offset": [3, 3]}));
        assert_eq!((d.as_ref().unwrap().repeat, d.unwrap().uv_offset), ([false; 2], [0.0; 2]));
        // Bad values are errors, as on a sprite.
        let e = draw(&mut t, json!({"mesh": "plane", "texture": "hero", "repeat": "z"})).1.unwrap_err();
        assert_eq!(e, "mesh repeat needs true, false, \"x\" or \"y\"");
        let e = draw(&mut t, json!({"billboard": "hero", "offset": [1]})).1.unwrap_err();
        assert_eq!(e, "billboard offset needs [u v]");
        // An atlas region can't repeat: drawn without it, and said. Its offset
        // is in the region's pixels.
        let (d, r) = draw(&mut t, json!({"mesh": "plane", "texture": "hero", "region": "idle", "repeat": true, "offset": [8, 0]}));
        let d = d.unwrap();
        assert_eq!((d.repeat, d.uv_offset, d.uv_rect), ([false; 2], [0.5, 0.0], [0.0, 0.0, 0.25, 1.0]));
        assert!(r.unwrap_err().contains("an atlas region can't repeat"));
        let (d, r) = draw(&mut t, json!({"billboard": "hero", "region": "idle", "repeat": "x"}));
        assert_eq!(d.unwrap().repeat, [false; 2]);
        assert!(r.unwrap_err().starts_with("billboard hero: an atlas region can't repeat"));
    }

    fn near3(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5)
    }

    #[test]
    fn group_3d_moves_meshes_and_nests() {
        use crate::mesh::{compose as m4, euler_matrix, mul, IDENTITY as I4};
        use std::f32::consts::FRAC_PI_2;
        let mut t = CubeAndImage;
        let mut b = Builder::new(&mut t);
        // Outer: moved 1 along x. Inner: turned a quarter (yaw) and doubled.
        // The mesh at [1 0 0] in the inner group's space: doubled to [2 0 0],
        // turned to [0 0 -2], moved to [1 0 -2].
        let inner = json!({"group": [{"mesh": "cube", "pos": [1, 0, 0]}], "pos": [0, 0, 0], "rot": FRAC_PI_2, "scale": 2});
        b.command(&json!({"group": [inner, {"mesh": "cube", "matrix": I4}], "pos": [1, 0, 0]})).unwrap();
        let at = |m: &crate::mesh::Mat4| [m[12], m[13], m[14]];
        assert!(near3(at(&b.scene.draws[0].model), [1.0, 0.0, -2.0]), "{:?}", b.scene.draws[0].model);
        // The same as the mesh's own transform composed under the groups'.
        let want = mul(
            &m4([1.0, 0.0, 0.0], &I4, [1.0; 3]),
            &mul(&m4([0.0; 3], &euler_matrix([0.0, FRAC_PI_2, 0.0]), [2.0; 3]), &m4([1.0, 0.0, 0.0], &I4, [1.0; 3])),
        );
        assert_eq!(b.scene.draws[0].model, want);
        // A `matrix` mesh in the outer group only.
        assert!(near3(at(&b.scene.draws[1].model), [1.0, 0.0, 0.0]));
        // A group `matrix`, and a quaternion rot, make a group 3D too.
        let mut b = Builder::new(&mut t);
        let m = m4([0.0, 5.0, 0.0], &I4, [1.0; 3]);
        b.command(&json!({"group": [{"group": [{"mesh": "cube"}], "rot": [0, 0, 0, 1]}], "matrix": m})).unwrap();
        assert!(near3(at(&b.scene.draws[0].model), [0.0, 5.0, 0.0]));
        // A mesh after the group is not moved.
        b.command(&json!({"mesh": "cube"})).unwrap();
        assert_eq!(b.scene.draws[1].model, I4);
        // Bad keys are the group's error.
        let e = Builder::new(&mut t).command(&json!({"group": [], "matrix": [1, 2]})).unwrap_err();
        assert!(e.contains("group matrix needs 16 numbers"), "{e}");
        let e = Builder::new(&mut t).command(&json!({"group": [], "pos": [0, 0, 0], "rot": [1, 2, 3, 4, 5]})).unwrap_err();
        assert!(e.starts_with("group rot needs"), "{e}");
    }

    #[test]
    fn group_3d_moves_and_scales_billboards() {
        let mut t = CubeAndImage;
        let mut b = Builder::new(&mut t);
        let bb = json!({"billboard": "tree", "pos": [1, 0, 0], "w": 1, "pivot": [0.5, 1]});
        b.command(&json!({"group": [{"group": [bb], "rot": [0, std::f32::consts::PI, 0]}], "pos": [0, 2, 0], "scale": [2, 3, 1]})).unwrap();
        let bb = b.scene.draws[0].billboard.unwrap();
        // [1 0 0] turned half round to [-1 0 0], scaled to [-2 0 0], moved up 2.
        assert!(near3(bb.pos, [-2.0, 2.0, 0.0]), "{:?}", bb.pos);
        // 1 wide and 2 high (the image's shape), by the group's x and y scale.
        assert!((bb.size[0] - 2.0).abs() < 1e-5 && (bb.size[1] - 6.0).abs() < 1e-5, "{:?}", bb.size);
        assert_eq!(bb.pivot, [0.5, 1.0]);
        // Outside a 3D group nothing changes.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"group": [{"billboard": "tree", "pos": [1, 0, 0]}], "x": 50, "scale": 3})).unwrap();
        let bb = b.scene.draws[0].billboard.unwrap();
        assert_eq!((bb.pos, bb.size), ([1.0, 0.0, 0.0], [1.0, 2.0]));
    }

    #[test]
    fn group_2d_is_unchanged_and_3d_leaves_2d_alone() {
        let mut t = CubeAndImage;
        // 2D groups: rot a number and scale a number or two stay 2D; they
        // move 2D shapes and never meshes.
        for g in [json!({"x": 5, "y": 7}), json!({"rot": 1.0, "scale": 2}), json!({"scale": [2, 3], "origin": [1, 1]}), json!({"pos": [4, 4]})] {
            assert!(!group_is_3d(&g), "{g}");
            let mut cmd = g.clone();
            cmd["group"] = json!([{"mesh": "cube", "pos": [1, 2, 3]}]);
            let mut b = Builder::new(&mut t);
            b.command(&cmd).unwrap();
            assert_eq!(b.scene.draws[0].model, crate::mesh::compose([1.0, 2.0, 3.0], &crate::mesh::IDENTITY, [1.0; 3]));
        }
        let mut b = Builder::new(&mut t);
        b.command(&json!({"group": [{"rect": [0, 0, 1, 1]}], "x": 10})).unwrap();
        assert_eq!(b.batches[0].verts[0].pos, [10.0, 0.0]);
        // A 3D group moves its meshes but not its 2D children.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"group": [{"rect": [0, 0, 1, 1]}], "pos": [10, 20, 30], "scale": 4, "x": 10})).unwrap();
        assert_eq!(b.batches[0].verts[0].pos, [0.0, 0.0]);
        for g in [json!({"pos": [0, 0, 0]}), json!({"scale": [1, 1, 1]}), json!({"rot": [0, 1, 0]}), json!({"matrix": crate::mesh::IDENTITY})] {
            assert!(group_is_3d(&g), "{g}");
            assert_eq!(group_transform(&g), IDENTITY);
        }
    }

    #[test]
    fn pick_meshes_in_3d_groups() {
        let mut t = Cube;
        // The cube at the origin of a group moved 3 along x is picked where
        // a plain one at [3 0 0] is, and not in the middle.
        let view = json!([
            {"camera3d": [0, 0, 5], "target": [0, 0, 0], "fov": 60},
            {"group": [{"mesh": "cube", "id": "moved"}], "pos": [3, 0, 0]},
        ]);
        let right = [100.0 + 3.0 / 5.0 / (30f32.to_radians().tan()) * 50.0, 50.0];
        assert_eq!(picks_of(&mut t, view.clone(), right), ["moved"]);
        assert!(picks_of(&mut t, view, [100.0, 50.0]).is_empty());
    }

    fn hosted_one(view: Value) -> Hosted {
        let game = HostedView {
            view: view.as_array().unwrap().clone(),
            size: (400, 200),
            scale: "fit".into(),
            background: json!("#000000"),
            error: None,
            linear: false,
        };
        Hosted::from([("g".to_string(), std::sync::Arc::new(game))])
    }

    #[test]
    fn viewport_fit_and_camera() {
        // 400x200 into 200x200: half size, centred vertically.
        let m = viewport_transform::<&Value>([0.0, 0.0, 200.0, 200.0], (400, 200), "fit", None);
        assert_eq!(apply(m, [0.0, 0.0]), [0.0, 50.0]);
        assert_eq!(apply(m, [400.0, 200.0]), [200.0, 150.0]);
        // Zoom 2 around the rect's centre, panned 100 game pixels right.
        let cam = json!({"zoom": 2, "x": 100, "y": 0});
        let m = viewport_transform([0.0, 0.0, 200.0, 200.0], (400, 200), "fit", Some(&cam));
        assert_eq!(apply(m, [300.0, 100.0]), [100.0, 100.0]);
        assert_eq!(apply(m, [350.0, 100.0]), [150.0, 100.0]);
        // Integer only scales by whole steps (when it can); stretch fills.
        let m = viewport_transform::<&Value>([0.0, 0.0, 900.0, 500.0], (400, 200), "integer", None);
        assert_eq!((m[0], m[3]), (2.0, 2.0));
        let m = viewport_transform::<&Value>([0.0, 0.0, 100.0, 100.0], (400, 200), "integer", None);
        assert_eq!((m[0], m[3]), (0.25, 0.25));
        let m = viewport_transform::<&Value>([0.0, 0.0, 100.0, 100.0], (400, 200), "stretch", None);
        assert_eq!((m[0], m[3], m[4], m[5]), (0.25, 0.5, 0.0, 0.0));
        let inv = invert(m).unwrap();
        assert_eq!(apply(inv, [50.0, 50.0]), [200.0, 100.0]);
    }

    #[test]
    fn viewports_draw_hosted_views() {
        let hosted = hosted_one(json!([{"rect": [0, 0, 400, 200], "color": "white", "id": "inner"}, {"sprite": "hero", "x": 0, "y": 0}]));
        struct T(Vec<String>);
        impl Textures for T {
            fn sprite(&mut self, name: &str) -> Option<(u32, f32, f32)> {
                self.0.push(name.to_string());
                Some((5, 8.0, 8.0))
            }
        }
        let mut t = T(Vec::new());
        let mut b = Builder::new(&mut t);
        b.hosted = hosted.clone();
        let view = json!({"group": [{"viewport": "g", "rect": [0, 0, 200, 200]}], "x": 10});
        b.command(&view).unwrap();
        // The background, the rect and the sprite, all moved into the rect.
        let pts: Vec<[f32; 2]> = b.batches.iter().flat_map(|b| b.verts.iter().map(|v| v.pos)).collect();
        assert!(pts.contains(&[10.0, 50.0]) && pts.contains(&[210.0, 150.0]), "{pts:?}");
        assert!(pts.contains(&[14.0, 54.0]), "the 8x8 sprite at half size: {pts:?}");
        drop(b);
        // Its asset names come from the hosted game's folder.
        assert_eq!(t.0, [format!("{}hero", scope_prefix("g"))]);
        // The host's own commands name its assets as "g:name" (host-asset);
        // a game it doesn't host keeps the name as it is.
        t.0.clear();
        let mut b = Builder::new(&mut t);
        b.hosted = hosted.clone();
        b.command(&json!({"sprite": "g:hero", "x": 0, "y": 0})).unwrap();
        b.command(&json!({"sprite": "other:hero", "x": 0, "y": 0})).unwrap();
        drop(b);
        assert_eq!(t.0, [format!("{}hero", scope_prefix("g")), "other:hero".to_string()]);
        // An unknown game draws nothing; a bad rect is an error.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"viewport": "nope", "rect": [0, 0, 10, 10]})).unwrap();
        assert!(b.batches.is_empty());
        assert!(b.command(&json!({"viewport": "nope"})).is_err());

        let places = viewports(&[view], &hosted);
        assert_eq!(places.len(), 1);
        assert!(places[0].contains([15.0, 100.0]) && !places[0].contains([5.0, 100.0]));
        assert_eq!(places[0].to_game([110.0, 100.0]), [200.0, 100.0]);
    }

    #[test]
    fn a_hosted_3d_view_projects_into_the_fitted_canvas() {
        // A 400x200 game in a 200x200 rect fits at y 50..150: its 3D goes
        // there too (as in a window), not over the whole square rect.
        let hosted = hosted_one(json!([{"rect": [0, 0, 400, 200]}, {"camera3d": [0, 0, 9]}, {"mesh": "cube", "id": "m"}]));
        let mut t = Cube;
        let mut b = Builder::new(&mut t);
        b.hosted = hosted.clone();
        let cam = json!({"camera3d": [0, 0, 5], "target": [0, 0, 0]});
        b.command(&json!({"viewport": "g", "rect": [0, 0, 200, 200], "camera3d": cam})).unwrap();
        let s = &b.clipped[0];
        assert_eq!((s.clip, s.rect), (Some([0.0, 0.0, 200.0, 200.0]), Some([0.0, 50.0, 200.0, 150.0])));
        // The viewport's camera takes the game's place, so the game's sky
        // (2D before its camera) still draws behind its 3D.
        assert_eq!(s.camera.pos, [0.0, 0.0, 5.0]);
        assert_eq!((s.split, b.batches.len()), (Some(1), 1));
        drop(b);
        // A pick through it sees what it shows: the editor's camera, nearer
        // than the game's, makes the cube bigger.
        let view = vec![json!({"viewport": "g", "rect": [0, 0, 200, 200], "camera3d": [0, 0, 2]})];
        let at = |x: f32| json!({"pick": [x, 100], "tag": "t", "viewport": "g"});
        let a = pick_view_with(&mut t, &view, 1.0, (200, 200), &[at(125.0)], &hosted);
        assert_eq!(a["t"], json!(["m"]));
        let plain = vec![json!({"viewport": "g", "rect": [0, 0, 200, 200]})];
        let a = pick_view_with(&mut t, &plain, 1.0, (200, 200), &[at(125.0)], &hosted);
        assert_eq!(a["t"], json!([]));
    }

    /// A viewport's `cut-y` and `full-bright` (View3d) change only the
    /// hosted game's scenes in it, and picks skip what the cut leaves out.
    #[test]
    fn viewport_cut_y_and_full_bright() {
        let hosted = hosted_one(json!([
            {"camera3d": [0, 10, 0], "target": [0, 0, 0], "up": [0, 0, -1], "fog": {"color": "black", "near": 1, "far": 2}},
            {"light3d": [0, -1, 0], "color": "black"},
            {"light3d": true, "pos": [0, 1, 0]},
            {"mesh": "cube", "id": "floor", "color": [1, 0, 0, 0.5]},
            {"meshes": [0, 5, 0], "mesh": "cube", "id": "roof", "colors": [[0, 0, 1, 1]]},
        ]));
        let mut t = Cube;
        let mut b = Builder::new(&mut t);
        b.hosted = hosted.clone();
        b.command(&json!({"viewport": "g", "rect": [0, 0, 400, 200]})).unwrap();
        let s = &b.clipped[0];
        assert_eq!((s.cut_y, s.points.len(), s.camera.fog.is_some(), s.draws[0].tint), (None, 1, true, [1.0, 0.0, 0.0, 0.5]));
        b.command(&json!({"viewport": "g", "rect": [0, 0, 400, 200], "cut-y": 1.5, "full-bright": true})).unwrap();
        let s = &b.clipped[1];
        assert_eq!((s.cut_y, s.points.len(), s.camera.fog, s.face_shade), (Some(1.5), 0, None, true));
        assert_eq!(s.light, View3d::full_bright_light());
        assert_eq!(s.draws.iter().map(|d| d.tint).collect::<Vec<_>>(), [[1.0, 1.0, 1.0, 0.5], [1.0; 4]], "white, alpha kept");
        assert!(b.command(&json!({"viewport": "g", "rect": [0, 0, 400, 200], "cut-y": "high"})).is_err());
        assert!(b.command(&json!({"viewport": "g", "rect": [0, 0, 400, 200], "full-bright": 1})).is_err());
        drop(b);
        // From above, the roof covers the floor; cut, the floor is picked.
        let at = json!({"pick": [200, 100], "tag": "t", "viewport": "g"});
        let pick = |extra: Value| {
            let mut port = json!({"viewport": "g", "rect": [0, 0, 400, 200]});
            port.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            pick_view_with(&mut Cube, &[port], 1.0, (400, 200), std::slice::from_ref(&at), &hosted)["t"].clone()
        };
        assert_eq!(pick(json!({})), json!(["roof", "floor"]));
        assert_eq!(pick(json!({"cut-y": 2})), json!(["floor"]));
        assert_eq!(pick(json!({"cut-y": 6})), json!(["roof", "floor"]));
        let places = viewports(&[json!({"viewport": "g", "rect": [0, 0, 1, 1], "cut-y": 2})], &hosted);
        assert_eq!(places[0].view3d, View3d { cut_y: Some(2.0), full_bright: false });
    }

    #[test]
    fn picks_through_viewports() {
        let hosted = hosted_one(json!([
            {"rect": [0, 0, 400, 200], "id": "floor"},
            {"rect": [300, 0, 100, 100], "id": "box"},
        ]));
        let view = vec![
            json!({"rect": [0, 0, 300, 300], "id": "panel"}),
            json!({"viewport": "g", "rect": [100, 100, 200, 200], "id": "vp"}),
        ];
        let picks = [
            json!({"pick": [290, 160], "tag": "in", "viewport": "g"}),
            json!({"pick": [110, 160], "tag": "floor", "viewport": "g"}),
            json!({"pick": [50, 50], "tag": "outside", "viewport": "g"}),
            json!({"pick": [290, 160], "tag": "plain"}),
            json!({"pick": [290, 160], "tag": "other", "viewport": "nope"}),
        ];
        let a = pick_view_with(&mut NoTextures, &view, 1.0, (400, 400), &picks, &hosted);
        assert_eq!(a["in"], json!(["box", "floor"]));
        assert_eq!(a["floor"], json!(["floor"]));
        assert_eq!(a["outside"], json!([]));
        // A plain pick sees the viewport's own id, not the game's.
        assert_eq!(a["plain"], json!(["vp", "panel"]));
        assert_eq!(a["other"], json!([]));
        // The hosted game's own picks, in its own canvas.
        let own = pick_hosted(&mut NoTextures, &hosted["g"], "g", 1.0, &[json!({"pick": [350, 50]})]);
        assert_eq!(own["pick"], json!(["box", "floor"]));
    }

    #[test]
    fn particle_questions_are_answered_beside_picks() {
        // A hosted game's system under its scoped name, as Hosts::particles gives it.
        let mut lib = gay_particles::Library::new();
        let sys = json!({"spawn": [{"rate": 20}], "init": [{"life": 1}], "output": [{"shape": "circle"}]});
        let mut systems = serde_json::Map::new();
        systems.insert(format!("{}flame", scope_prefix("g")), sys);
        lib.set(&Value::Object(systems));
        let hosted = hosted_one(json!([]));
        let view = vec![json!({"rect": [0, 0, 10, 10], "id": "r"})];
        let picks = [
            json!({"pick": "particles", "tag": "n", "particles": "g:flame", "t": 0.5, "times": [0.25, 2]}),
            json!({"pick": "particles", "tag": "lost", "particles": "g:nope"}),
            json!({"pick": [5, 5], "tag": "plain"}),
        ];
        let a = pick_view_with(&mut ParticlesOnly(lib), &view, 1.0, (100, 100), &picks, &hosted);
        // 20 a second for a second's life: about 10 alive at 0.5, 5 at
        // 0.25, 20 once the first die.
        let n = |v: &Value| v.as_u64().unwrap();
        let (live, counts) = (n(&a["n"]["live"]), a["n"]["counts"].as_array().unwrap().clone());
        assert!((10..=11).contains(&live), "{live}");
        assert!((5..=6).contains(&n(&counts[0])) && (20..=21).contains(&n(&counts[1])), "{counts:?}");
        assert_eq!(a["n"]["peak"], counts[1]);
        assert!(a["n"]["ms"].as_f64().is_some());
        assert!(a["lost"]["error"].as_str().unwrap().contains("nope"));
        assert_eq!(a["plain"], json!(["r"]));
        // Without systems the question gets an error, not a panic.
        let none = pick_view_with(&mut NoTextures, &view, 1.0, (100, 100), &picks[..1], &hosted);
        assert!(none["n"]["error"].is_string());
    }

    #[test]
    fn clip_hulls() {
        let sq = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let mut h = clip_hull(sq.clone(), Some([5.0, -5.0, 20.0, 5.0]));
        h.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
        assert_eq!(h, [[5.0, 0.0], [5.0, 5.0], [10.0, 0.0], [10.0, 5.0]]);
        assert_eq!(clip_hull(sq.clone(), None), sq);
        assert!(clip_hull(sq.clone(), Some([20.0, 20.0, 30.0, 30.0])).is_empty());
        assert!(clip_hull(sq, Some([2.0, 2.0, 2.0, 8.0])).is_empty());
        // A segment and a dot go through too.
        assert_eq!(clip_hull(vec![[0.0, 5.0], [10.0, 5.0]], Some([2.0, 0.0, 4.0, 10.0])), [[2.0, 5.0], [4.0, 5.0]]);
        assert_eq!(clip_hull(vec![[3.0, 3.0]], Some([0.0, 0.0, 4.0, 4.0])), [[3.0, 3.0]]);
        assert!(clip_hull(vec![[5.0, 3.0]], Some([0.0, 0.0, 4.0, 4.0])).is_empty());
    }

    #[test]
    fn group_clips() {
        let mut t = NoTex;
        let mut b = Builder::new(&mut t);
        b.command(&json!({"rect": [0, 0, 10, 10]})).unwrap();
        // The clip is in the group's parent space; nested clips intersect,
        // and a rotated parent clips to the box around the turned rect.
        let inner = json!({"group": [{"rect": [0, 0, 5, 5]}], "clip": [8, 0, 100, 100], "x": 3});
        b.command(&json!({"group": [{"rect": [0, 0, 5, 5]}, inner], "clip": [10, 20, 30, 40], "scale": 2})).unwrap();
        b.command(&json!({"rect": [0, 0, 10, 10]})).unwrap();
        let clips: Vec<_> = b.batches.iter().map(|b| b.clip).collect();
        assert_eq!(clips, [None, Some([10.0, 20.0, 40.0, 60.0]), Some([16.0, 20.0, 40.0, 60.0]), None]);
        assert!(b.command(&json!({"group": [], "clip": [1, 2]})).is_err());
        let mut b = Builder::new(&mut t);
        let inner = json!({"group": [{"rect": [0, 0, 1, 1]}], "clip": [0, 0, 10, 10]});
        b.command(&json!({"group": [inner], "x": 50, "rot": std::f32::consts::FRAC_PI_4})).unwrap();
        let [x0, y0, x1, y1] = b.batches[0].clip.unwrap();
        let d = 10.0 * std::f32::consts::FRAC_1_SQRT_2;
        assert!((x0 - (50.0 - d)).abs() < 1e-4 && y0.abs() < 1e-4 && (x1 - (50.0 + d)).abs() < 1e-4 && (y1 - 2.0 * d).abs() < 1e-4);
    }

    #[test]
    fn pick_ignores_what_is_clipped_away() {
        let mut t = NoTex;
        let view = json!([
            {"rect": [0, 0, 100, 100], "id": "back"},
            {"group": [{"rect": [0, 10, 100, 10], "id": "row"}, {"rect": [0, 60, 100, 10], "id": "hidden"}],
             "clip": [10, 10, 50, 40], "x": 10, "id": "list"},
        ]);
        assert_eq!(picks_of(&mut t, view.clone(), [30.0, 15.0]), ["row", "list", "back"]);
        // Inside the row, but right of the clip; the hidden row is all outside.
        assert_eq!(picks_of(&mut t, view.clone(), [65.0, 15.0]), ["back"]);
        assert_eq!(picks_of(&mut t, view.clone(), [30.0, 65.0]), ["back"]);
        // The list's own id covers the hull of its children, cut to the clip.
        assert_eq!(picks_of(&mut t, view.clone(), [55.0, 40.0]), ["list", "back"]);
        assert_eq!(picks_of(&mut t, view, [65.0, 40.0]), ["back"]);
    }

    #[test]
    fn clipped_groups_get_their_own_3d_scene() {
        let mut t = Cube;
        let mut b = Builder::new(&mut t);
        b.record_ids();
        let thumb = |x: i32, z: i32, id: &str| {
            json!({"group": [
                {"rect": [0, 0, 40, 40], "id": format!("{id}-bg")},
                {"camera3d": [0, 0, z], "target": [0, 0, 0]},
                {"mesh": "cube", "id": id},
                {"text": "x", "x": 0, "y": 0},
            ], "clip": [x, 10, 40, 40], "x": x, "y": 10})
        };
        let view = json!([
            {"rect": [0, 0, 200, 100]},
            {"mesh": "cube", "id": "main"},
            thumb(10, 5, "a"),
            thumb(60, 3, "b"),
            {"rect": [0, 0, 5, 5]},
        ]);
        for c in view.as_array().unwrap() {
            b.command(c).unwrap();
        }
        // The view's scene has the canvas; each thumbnail its own camera and rect.
        assert_eq!(b.scene.draws.len(), 1);
        assert_eq!((b.scene.split, b.scene.clip), (Some(1), None));
        assert_eq!(b.clipped.len(), 2);
        assert_eq!(b.clipped[0].camera.pos, [0.0, 0.0, 5.0]);
        assert_eq!(b.clipped[1].camera.pos, [0.0, 0.0, 3.0]);
        assert_eq!(b.clipped[1].clip, Some([60.0, 10.0, 100.0, 50.0]));
        // 2D after each scene starts a batch, so it draws on top.
        let splits: Vec<_> = b.clipped.iter().map(|s| s.split.unwrap()).collect();
        assert_eq!(splits, [2, 4]);
        assert_eq!(b.batches.len(), 6);
        assert!(b.scene.order < b.clipped[0].order && b.clipped[0].order < b.clipped[1].order);
        // The thumbnail's square projection lands in its rect: the cube is in
        // the middle of it, with its own background below and nothing else.
        let shapes = b.take_ids((200, 100));
        assert_eq!(pick(&shapes, [80.0, 30.0]), ["b", "b-bg"]);
        assert_eq!(pick(&shapes, [30.0, 30.0]), ["a", "a-bg"]);
        assert_eq!(pick(&shapes, [100.0, 55.0]), ["main"]);
        assert_eq!(pick(&shapes, [99.0, 49.0]), ["b-bg", "main"]);
        // The near cube in b would reach past its rect; it is cut at the edge.
        let b_hull = &shapes.iter().find(|s| s.id == "b").unwrap().hull;
        assert!(b_hull.iter().all(|p| p[0] >= 60.0 && p[0] <= 100.0 && p[1] >= 10.0 && p[1] <= 50.0));
    }

    #[test]
    fn a_3d_view_scrolled_partly_out_is_cut_not_squeezed() {
        let mut t = Cube;
        let mut b = Builder::new(&mut t);
        b.record_ids();
        // A 100x100 thumbnail in a list clipped at y 50: only its top half shows.
        let thumb = json!({"group": [{"camera3d": [0, 0, 3]}, {"mesh": "cube", "id": "m"}], "clip": [0, 0, 100, 100]});
        b.command(&json!({"group": [thumb], "clip": [0, 0, 100, 50]})).unwrap();
        let s = &b.clipped[0];
        assert_eq!((s.clip, s.rect), (Some([0.0, 0.0, 100.0, 50.0]), Some([0.0, 0.0, 100.0, 100.0])));
        // The target lands in the middle of the whole thumbnail, on the cut.
        let p = crate::mesh::transform_point(&s.view_proj((100, 100)), [0.0, 0.0, 0.0]);
        assert!(p[0].abs() < 1e-5 && p[1].abs() < 1e-5, "{p:?}");
        let shapes = b.take_ids((100, 100));
        assert_eq!(pick(&shapes, [50.0, 45.0]), ["m"]);
        assert!(pick(&shapes, [50.0, 55.0]).is_empty());
    }

    #[test]
    fn clipped_scene_projection() {
        let s = Scene3d { clip: Some([100.0, 0.0, 200.0, 50.0]), ..Default::default() };
        let vp = s.view_proj((200, 100));
        // The camera's target (the origin) lands in the middle of the rect.
        let p = crate::mesh::transform_point(&vp, [0.0, 0.0, 0.0]);
        assert!((p[0] - 0.5).abs() < 1e-5 && (p[1] - 0.5).abs() < 1e-5, "{p:?}");
    }

    /// The 3D draws a view makes, with the batch number cleared so a batch's
    /// items compare with single commands.
    fn draws3d(t: &mut dyn Textures, view: Value) -> (Vec<Draw3d>, Result<(), String>) {
        let mut b = Builder::new(t);
        let mut r = Ok(());
        for c in view.as_array().unwrap() {
            if let Err(e) = b.command(c) {
                r = Err(e);
            }
        }
        (b.scene.draws.into_iter().map(|d| Draw3d { batch: 0, ..d }).collect(), r)
    }

    fn near_draws(a: &[Draw3d], b: &[Draw3d]) {
        assert_eq!(a.len(), b.len());
        for (x, y) in a.iter().zip(b) {
            assert!(x.model.iter().zip(&y.model).all(|(p, q)| (p - q).abs() < 1e-5), "{:?} vs {:?}", x.model, y.model);
            assert_eq!(Draw3d { model: y.model, ..x.clone() }, *y);
        }
    }

    #[test]
    fn meshes_batch_draws_like_single_meshes() {
        let mut t = SheetAndCube;
        // Per-item rots (yaws), scales (numbers) and colors, shared texture.
        let (batch, r) = draws3d(&mut t, json!([{"meshes": [0, 0, 0, 1, 2, 3], "mesh": "cube", "rots": [0.5, 1], "scales": [2, 3],
            "colors": ["red", "blue"], "texture": "hero", "region": "idle", "unlit": true}]));
        r.unwrap();
        let (singles, _) = draws3d(&mut t, json!([
            {"mesh": "cube", "pos": [0, 0, 0], "rot": 0.5, "scale": 2, "color": "red", "texture": "hero", "region": "idle", "unlit": true},
            {"mesh": "cube", "pos": [1, 2, 3], "rot": 1, "scale": 3, "color": "blue", "texture": "hero", "region": "idle", "unlit": true}]));
        near_draws(&batch, &singles);
        // [x y z] and quaternion rots, [x y z] scales; else the shared ones.
        let (batch, _) = draws3d(&mut t, json!([{"meshes": [1, 0, 0, 0, 1, 0], "mesh": "cube", "rots": [0.1, 0.2, 0.3, 0.4, 0.5, 0.6], "scales": [1, 2, 3, 4, 5, 6]},
            {"meshes": [2, 0, 0, 0, 2, 0], "mesh": "cube", "rots": [0, 0, 0, 1, 0, 0.7071, 0, 0.7071], "scale": [1, 2, 1], "color": "green"},
            {"meshes": [3, 0, 0], "mesh": "cube", "rot": [0.1, 0.2, 0.3], "scale": 4}]));
        let (singles, _) = draws3d(&mut t, json!([
            {"mesh": "cube", "pos": [1, 0, 0], "rot": [0.1, 0.2, 0.3], "scale": [1, 2, 3]},
            {"mesh": "cube", "pos": [0, 1, 0], "rot": [0.4, 0.5, 0.6], "scale": [4, 5, 6]},
            {"mesh": "cube", "pos": [2, 0, 0], "rot": [0, 0, 0, 1], "scale": [1, 2, 1], "color": "green"},
            {"mesh": "cube", "pos": [0, 2, 0], "rot": [0, 0.7071, 0, 0.7071], "scale": [1, 2, 1], "color": "green"},
            {"mesh": "cube", "pos": [3, 0, 0], "rot": [0.1, 0.2, 0.3], "scale": 4}]));
        near_draws(&batch, &singles);
        // A 3D group moves a batch as it moves single meshes.
        let g = |c: Value| json!([{"group": [c], "pos": [0, 1, 0], "rot": 0.5, "scale": 2}]);
        let (batch, _) = draws3d(&mut t, g(json!({"meshes": [1, 0, 0, 0, 0, 2], "mesh": "cube"})));
        let (singles, _) = draws3d(&mut t, json!([{"group": [{"mesh": "cube", "pos": [1, 0, 0]}, {"mesh": "cube", "pos": [0, 0, 2]}], "pos": [0, 1, 0], "rot": 0.5, "scale": 2}]));
        near_draws(&batch, &singles);
        // Each batch is numbered; single meshes are 0.
        let mut b = Builder::new(&mut t);
        for c in [json!({"meshes": [0, 0, 0, 1, 1, 1], "mesh": "cube"}), json!({"mesh": "cube"}), json!({"meshes": [0, 0, 0], "mesh": "cube"})] {
            b.command(&c).unwrap();
        }
        assert_eq!(b.scene.draws.iter().map(|d| d.batch).collect::<Vec<_>>(), [1, 1, 0, 2]);
        // An empty batch draws nothing; bad ones are errors.
        assert!(draws3d(&mut t, json!([{"meshes": [], "mesh": "cube"}])).0.is_empty());
        let err = |t: &mut SheetAndCube, c: Value| draws3d(t, json!([c])).1.unwrap_err();
        assert_eq!(err(&mut t, json!({"meshes": [0, 0, 0]})), "meshes needs mesh: name");
        assert!(err(&mut t, json!({"meshes": [0, 0, 0, 1], "mesh": "cube"})).contains("3 numbers per item"));
        assert!(err(&mut t, json!({"meshes": [0, "a", 0], "mesh": "cube"})).contains("is not a number"));
        assert_eq!(err(&mut t, json!({"meshes": [0, 0, 0, 1, 1, 1], "mesh": "cube", "rots": [1, 2, 3, 4, 5]})), "meshes: 2 items but 5 numbers in rots (1 or 3 or 4 each)");
        assert_eq!(err(&mut t, json!({"meshes": [0, 0, 0], "mesh": "cube", "scales": [1, 2]})), "meshes: 1 items but 2 numbers in scales (1 or 3 each)");
        assert_eq!(err(&mut t, json!({"meshes": [0, 0, 0], "mesh": "cube", "colors": ["red", "blue"]})), "meshes: 1 items but 2 colors");
        assert!(err(&mut t, json!({"meshes": [0, 0, 0], "mesh": "cube", "pos": [1, 1, 1]})).starts_with("meshes: no pos"));
        assert!(err(&mut t, json!({"meshes": [0, 0, 0], "mesh": "cube", "matrix": crate::mesh::IDENTITY})).starts_with("meshes: no matrix"));
        assert!(err(&mut t, json!({"meshes": [0, 0, 0], "mesh": "cube", "rot": [1, 2]})).contains("meshes rot needs"));
        assert!(err(&mut t, json!({"meshes": [0, 0, 0], "mesh": "cube", "texture": "nope"})).contains("assets/nope.png"));
        assert!(err(&mut t, json!({"meshes": [0, 0, 0], "mesh": "cube", "texture": "hero", "repeat": "z"})).contains("meshes repeat needs"));
    }

    #[test]
    fn meshes_batch_items_are_picked_by_its_id() {
        let mut t = CubeAndImage;
        let mut b = Builder::new(&mut t);
        b.record_ids();
        b.command(&json!({"camera3d": [0, 0, 10]})).unwrap();
        b.command(&json!({"meshes": [-3, 0, 0, 3, 0, 0], "mesh": "cube", "id": "rocks"})).unwrap();
        let shapes = b.take_ids((400, 400));
        assert_eq!(shapes.len(), 2);
        assert!(shapes.iter().all(|s| s.id == "rocks"));
        // One left of the middle, one right.
        let xs: Vec<f32> = shapes.iter().map(|s| s.hull.iter().map(|p| p[0]).sum::<f32>() / s.hull.len() as f32).collect();
        assert!(xs.iter().any(|&x| x < 200.0) && xs.iter().any(|&x| x > 200.0), "{xs:?}");
    }

    #[test]
    fn billboards_batch_draws_like_single_billboards() {
        let mut t = SheetAndCube;
        // Per-item ws, regions and colors; shared pivot, lock, flip-x, offset.
        let (batch, r) = draws3d(&mut t, json!([{"billboards": [0, 0, 0, 1, 2, 3], "billboard": "hero", "ws": [1, 2], "regions": ["idle", "run-1"],
            "colors": ["red", "blue"], "pivot": [0.5, 1], "lock": "y", "flip-x": true, "offset": [4, 0], "unlit": true, "filter": "linear"}]));
        r.unwrap();
        let one = |pos: [i32; 3], w: i32, region: &str, color: &str| {
            json!({"billboard": "hero", "pos": pos, "w": w, "region": region, "color": color,
                "pivot": [0.5, 1], "lock": "y", "flip-x": true, "offset": [4, 0], "unlit": true, "filter": "linear"})
        };
        let (singles, _) = draws3d(&mut t, json!([one([0, 0, 0], 1, "idle", "red"), one([1, 2, 3], 2, "run-1", "blue")]));
        assert_eq!(batch, singles);
        // Shared w, h, region and color; hs per item.
        let (batch, _) = draws3d(&mut t, json!([{"billboards": [0, 0, 0, 5, 0, 0], "billboard": "hero", "w": 3, "hs": [1, 2], "color": "green"},
            {"billboards": [0, 1, 0], "billboard": "hero", "region": "idle", "w": 2}]));
        let (singles, _) = draws3d(&mut t, json!([
            {"billboard": "hero", "pos": [0, 0, 0], "w": 3, "h": 1, "color": "green"},
            {"billboard": "hero", "pos": [5, 0, 0], "w": 3, "h": 2, "color": "green"},
            {"billboard": "hero", "pos": [0, 1, 0], "region": "idle", "w": 2}]));
        assert_eq!(batch, singles);
        // A 3D group moves and scales them as it does single billboards.
        let (batch, _) = draws3d(&mut t, json!([{"group": [{"billboards": [1, 0, 0, 0, 0, 1], "billboard": "hero"}], "pos": [0, 2, 0], "scale": [2, 3, 1]}]));
        let (singles, _) = draws3d(&mut t, json!([{"group": [{"billboard": "hero", "pos": [1, 0, 0]}, {"billboard": "hero", "pos": [0, 0, 1]}], "pos": [0, 2, 0], "scale": [2, 3, 1]}]));
        assert_eq!(batch, singles);
        // Bad ones are errors; per-item regions can't repeat (drawn, and said).
        let err = |t: &mut SheetAndCube, c: Value| draws3d(t, json!([c])).1.unwrap_err();
        assert_eq!(err(&mut t, json!({"billboards": [0, 0, 0]})), "billboards needs billboard: image");
        assert!(err(&mut t, json!({"billboards": [0, 0], "billboard": "hero"})).contains("3 numbers per item"));
        assert_eq!(err(&mut t, json!({"billboards": [0, 0, 0], "billboard": "hero", "ws": [1, 2]})), "billboards: 1 items but 2 ws");
        assert_eq!(err(&mut t, json!({"billboards": [0, 0, 0], "billboard": "hero", "regions": ["idle", "idle"]})), "billboards: 1 items but 2 regions");
        assert!(err(&mut t, json!({"billboards": [0, 0, 0], "billboard": "hero", "regions": ["jump"]})).contains("no region"));
        assert!(err(&mut t, json!({"billboards": [0, 0, 0], "billboard": "hero", "regions": [3]})).contains("is not a name"));
        assert!(err(&mut t, json!({"billboards": [0, 0, 0], "billboard": "hero", "lock": "x"})).contains("billboards lock needs"));
        assert!(err(&mut t, json!({"billboards": [0, 0, 0], "billboard": "hero", "pivot": [1]})).contains("billboards pivot needs"));
        assert!(err(&mut t, json!({"billboards": [0, 0, 0], "billboard": "nope"})).contains("assets/nope.png"));
        let (d, r) = draws3d(&mut t, json!([{"billboards": [0, 0, 0], "billboard": "hero", "regions": ["idle"], "repeat": true}]));
        assert_eq!(d[0].repeat, [false; 2]);
        assert!(r.unwrap_err().contains("an atlas region can't repeat"));
        assert!(draws3d(&mut t, json!([{"billboards": [], "billboard": "hero"}])).0.is_empty());
    }

    #[test]
    fn plan_culls_what_cannot_show_and_sorts_opaque_near_to_far() {
        let mut t = CubeAndImage;
        let mut b = Builder::new(&mut t);
        let view = json!([
            {"camera3d": [0, 0, 10], "far": 50},
            {"mesh": "cube", "pos": [0, 0, -5]},                         // 0: in view, far-ish
            {"mesh": "cube", "pos": [0, 0, 20]},                         // 1: behind the camera
            {"mesh": "cube", "pos": [0, 0, -45]},                        // 2: past far (60 away)
            {"mesh": "cube", "pos": [40, 0, 0]},                         // 3: off to the side
            {"mesh": "cube", "pos": [0, 0, -39.6]},                      // 4: straddles far: kept
            {"meshes": [1, 0, 5, 0, 0, 30, -1, 0, 0], "mesh": "cube"},   // 5 6 7: a batch, its middle item behind
            {"mesh": "cube", "pos": [0, 0, 0], "color": [1, 1, 1, 0.5]}, // 8: see-through
            // 9: a 3D group moves a mesh from behind the camera into view, 10: out of it.
            {"group": [{"mesh": "cube", "pos": [0, 0, 20]}], "pos": [0, 0, -20]},
            {"group": [{"mesh": "cube"}], "pos": [0, 0, 30]},
            {"billboard": "tree", "pos": [0, 0, 0]},                     // 11
            {"billboards": [0, 0, -3, 0, 0, 40], "billboard": "tree"},   // 12 13 (13 behind)
            {"billboard": "tree", "pos": [0, 0, 5]}                      // 14
        ]);
        for c in view.as_array().unwrap() {
            b.command(c).unwrap();
        }
        let cube = DrawInfo { bounds: Some(([-0.5; 3], [0.5; 3])), see_through: false };
        let plan = |s: &Scene3d| s.plan((400, 300), |_| cube).into_iter().map(|(i, _)| i).collect::<Vec<_>>();
        // Opaque near to far, the batch together (placed by its nearest item,
        // 5 away), then the see-through mesh, then billboards far to near.
        assert_eq!(plan(&b.scene), [5, 7, 9, 0, 4, 8, 12, 11, 14]);
        // A billboard's matrix turns it to the camera.
        let s = b.scene.plan((400, 300), |_| cube);
        assert_eq!(s.last().unwrap().1, crate::mesh::billboard_matrix(&b.scene.camera, [0.0, 0.0, 5.0], [1.0, 2.0], [0.5, 0.5], false));
        // Without bounds (unknown), nothing is culled; the renderer's word on
        // see-through moves a mesh after the opaque ones.
        let all = b.scene.plan((400, 300), |d| DrawInfo { bounds: None, see_through: d.model[12] == 40.0 });
        assert_eq!(all.len(), 15);
        assert_eq!(all.iter().position(|p| p.0 == 3), Some(9));
        // A clipped scene culls by its own rect's shape: a wide strip sees
        // farther to the side than the canvas would.
        let mut wide = b.scene.clone();
        wide.draws = vec![Draw3d { model: crate::mesh::compose([9.0, 0.0, 0.0], &crate::mesh::IDENTITY, [1.0; 3]), ..b.scene.draws[0].clone() }];
        assert!(plan(&wide).is_empty());
        (wide.rect, wide.clip) = (Some([0.0, 0.0, 400.0, 50.0]), Some([0.0, 0.0, 400.0, 50.0]));
        assert_eq!(plan(&wide), [0]);
        // Orthographic: past far along the view is culled, beside is kept.
        let mut ortho = b.scene.clone();
        ortho.camera.ortho = Some(4.0);
        assert!(!plan(&ortho).contains(&2) && !plan(&ortho).contains(&1));
    }

    /// `blend: add` on 3D draws (or their group) puts them after everything
    /// else, in command order; `blend: alpha` in an add group opts back out.
    #[test]
    fn plan_draws_additive_3d_last() {
        let mut t = CubeAndImage;
        let mut b = Builder::new(&mut t);
        let view = json!([
            {"camera3d": [0, 0, 10]},
            {"mesh": "cube", "pos": [0, 0, -5], "blend": "add"},         // 0
            {"mesh": "cube", "pos": [0, 0, 0]},                          // 1
            {"billboard": "tree", "pos": [0, 0, 0], "blend": "add"},     // 2
            {"billboard": "tree", "pos": [0, 0, 1]},                     // 3
            {"group": [{"meshes": [0, 0, 1, 0, 0, 2], "mesh": "cube"},   // 4 5
                       {"billboards": [0, 0, 3], "billboard": "tree", "blend": "alpha"}], // 6
             "blend": "add"}
        ]);
        for c in view.as_array().unwrap() {
            b.command(c).unwrap();
        }
        let blends: Vec<Blend> = b.scene.draws.iter().map(|d| d.blend).collect();
        assert_eq!(blends, [Blend::Add, Blend::Alpha, Blend::Add, Blend::Alpha, Blend::Add, Blend::Add, Blend::Alpha]);
        let cube = DrawInfo { bounds: Some(([-0.5; 3], [0.5; 3])), see_through: false };
        let plan: Vec<usize> = b.scene.plan((400, 300), |_| cube).into_iter().map(|(i, _)| i).collect();
        assert_eq!(plan, [1, 3, 6, 0, 2, 4, 5]);
        let mut t = CubeAndImage;
        let mut b = Builder::new(&mut t);
        assert!(b.command(&json!({"mesh": "cube", "blend": "glow"})).unwrap_err().contains("blend is alpha or add"));
    }

    /// `ribbon` parses its points, widths, colours and options; 3D groups
    /// move it; bad input is an error naming the key.
    #[test]
    fn ribbon_parses() {
        let mut t = CubeAndImage;
        let (d, r) = draws3d(&mut t, json!([{"ribbon": [0, 0, 0, 1, 0, 0], "widths": [0.5, 0.1], "colors": ["red", [0, 0, 1, 0.5]], "color": [1, 1, 1, 0.5], "blend": "add", "uv-length": 2}]));
        r.unwrap();
        let rb = d[0].ribbon.as_ref().unwrap();
        assert_eq!((rb.widths.clone(), rb.colors[1], rb.uv_length, d[0].blend, d[0].tint[3]), (vec![0.5, 0.1], [0.0, 0.0, 1.0, 0.5], Some(2.0), Blend::Add, 0.5));
        assert_eq!(d[0].mesh, RIBBON_MESH);
        let (d, _) = draws3d(&mut t, json!([{"group": [{"ribbon": [0, 0, 0, 1, 0, 0], "facing": [0, 1, 0]}], "pos": [0, 5, 0], "scale": [2, 2, 2]}]));
        let rb = d[0].ribbon.as_ref().unwrap();
        assert_eq!((rb.points[1], rb.widths[0], rb.facing), ([2.0, 5.0, 0.0], 0.4, Some([0.0, 1.0, 0.0])));
        let err = |t: &mut CubeAndImage, c: Value| draws3d(t, json!([c])).1.unwrap_err();
        assert!(err(&mut t, json!({"ribbon": [0, 0, 0]})).contains("two or more points"));
        assert!(err(&mut t, json!({"ribbon": [0, 0, 0, 1, 1]})).contains("3 numbers per item"));
        assert!(err(&mut t, json!({"ribbon": [0, 0, 0, 1, 0, 0], "widths": [1]})).contains("2 items but 1 widths"));
        assert!(err(&mut t, json!({"ribbon": [0, 0, 0, 1, 0, 0], "colors": ["red"]})).contains("2 points but 1 colors"));
        assert!(err(&mut t, json!({"ribbon": [0, 0, 0, 1, 0, 0], "facing": [0, 0, 0]})).contains("facing"));
        assert!(err(&mut t, json!({"ribbon": [0, 0, 0, 1, 0, 0], "uv-length": 0})).contains("uv-length"));
    }

    /// `light3d` with `pos` is a point light (moved by 3D groups, colour
    /// times energy); without it, the sun as before.
    #[test]
    fn light3d_point_lights_parse() {
        use crate::mesh::PointLight;
        let mut t = CubeAndImage;
        let mut b = Builder::new(&mut t);
        b.command(&json!({"light3d": true, "pos": [1, 2, 3], "color": [1, 0, 0, 1], "range": 4, "energy": 2})).unwrap();
        b.command(&json!({"light3d": "lamp", "pos": [0, 1, 0]})).unwrap();
        b.command(&json!({"group": [{"light3d": null, "pos": [1, 0, 0]}], "pos": [0, 0, -5]})).unwrap();
        assert_eq!(
            b.scene.points,
            [
                PointLight { pos: [1.0, 2.0, 3.0], color: [2.0, 0.0, 0.0], range: 4.0 },
                PointLight { pos: [0.0, 1.0, 0.0], color: [1.0; 3], range: 5.0 },
                PointLight { pos: [1.0, 0.0, -5.0], color: [1.0; 3], range: 5.0 },
            ]
        );
        assert_eq!(b.scene.light, crate::mesh::Light::default(), "the sun is left alone");
        b.command(&json!({"light3d": [0, -1, 0], "ambient": "black"})).unwrap();
        assert_eq!(b.scene.light.dir, [0.0, -1.0, 0.0]);
        assert_eq!(b.scene.points.len(), 3);
        // Bad values.
        let err = |c: Value| Builder::new(&mut CubeAndImage).command(&c).unwrap_err();
        assert!(err(json!({"light3d": [0, -1, 0], "pos": [0, 0, 0]})).contains("point light"));
        // The sun's shadows: off unless asked, true for the defaults, or a map of them.
        let sun = |c: Value| {
            let mut t = CubeAndImage;
            let mut b = Builder::new(&mut t);
            b.command(&c).unwrap();
            b.scene.light.shadows
        };
        assert_eq!(sun(json!({"light3d": [0, -1, 0]})), None);
        assert_eq!(sun(json!({"light3d": [0, -1, 0], "shadows": false})), None);
        assert_eq!(sun(json!({"light3d": [0, -1, 0], "shadows": true})), Some(crate::mesh::Shadows::default()));
        let some = sun(json!({"light3d": [0, -1, 0], "shadows": {"size": 1024, "distance": 15}})).unwrap();
        assert_eq!((some.size, some.distance, some.soft), (1024, 15.0, crate::mesh::Shadows::default().soft));
        assert!(err(json!({"light3d": [0, -1, 0], "shadows": {"size": 10}})).contains("size needs a number from 64"));
        assert!(err(json!({"light3d": [0, -1, 0], "shadows": "yes"})).contains("shadows is true or"));
        assert!(err(json!({"light3d": true, "pos": [0, 0]})).contains("pos needs [x y z]"));
        assert!(err(json!({"light3d": true, "pos": [0, 0, 0], "range": 0})).contains("range needs a number above 0"));
        assert!(err(json!({"light3d": true, "pos": [0, 0, 0], "range": "far"})).contains("range"));
        assert!(err(json!({"light3d": true, "pos": [0, 0, 0], "energy": -1})).contains("energy"));
        assert!(err(json!({"light3d": true, "pos": [0, 0, 0], "color": "nope"})).contains("bad color"));
        // In a clipped group, its own scene's.
        let mut b = Builder::new(&mut t);
        b.command(&json!({"group": [{"light3d": true, "pos": [0, 0, 0]}], "clip": [0, 0, 10, 10]})).unwrap();
        assert!(b.scene.points.is_empty());
        assert_eq!(b.clipped[0].points.len(), 1);
    }

    /// More than MAX_POINT_LIGHTS: the nearest to the camera, ties in command order.
    #[test]
    fn point_lights_nearest_eight() {
        use crate::mesh::{nearest_points, PointLight, MAX_POINT_LIGHTS};
        let at = |x: f32, range: f32| PointLight { pos: [x, 0.0, 0.0], color: [1.0; 3], range };
        // Twelve lights, farthest first; two pairs at the same distance.
        let mut lights: Vec<PointLight> = (0..10).rev().map(|i| at(i as f32 * 2.0 + 1.0, 1.0)).collect();
        lights.push(at(-3.0, 2.0)); // as far as x 3, and after it
        lights.push(at(-1.0, 3.0)); // as far as x 1, and after it
        let got = nearest_points(&lights, [0.0; 3]);
        assert_eq!(got.len(), MAX_POINT_LIGHTS);
        let xs: Vec<(f32, f32)> = got.iter().map(|l| (l.pos[0], l.range)).collect();
        assert_eq!(xs, [(1.0, 1.0), (-1.0, 3.0), (3.0, 1.0), (-3.0, 2.0), (5.0, 1.0), (7.0, 1.0), (9.0, 1.0), (11.0, 1.0)]);
        // Fewer: all of them. Through the scene, from its camera.
        assert_eq!(nearest_points(&lights[..3], [0.0; 3]).len(), 3);
        let mut t = CubeAndImage;
        let mut b = Builder::new(&mut t);
        b.command(&json!({"camera3d": [19, 0, 0]})).unwrap();
        for l in &lights {
            b.command(&json!({"light3d": true, "pos": l.pos, "range": l.range})).unwrap();
        }
        assert_eq!(b.scene.point_lights()[0].pos, [19.0, 0.0, 0.0]);
        assert_eq!(b.scene.point_lights().last().unwrap().pos, [5.0, 0.0, 0.0]);
    }

    /// camera3d's `fog: {color near far}`.
    #[test]
    fn camera3d_fog_parses() {
        use crate::mesh::Fog;
        let cam = |c: Value| {
            let mut t = CubeAndImage;
            let mut b = Builder::new(&mut t);
            b.command(&c).map(|_| b.scene.camera.fog)
        };
        assert_eq!(cam(json!({"camera3d": [0, 0, 5]})), Ok(None));
        assert_eq!(cam(json!({"camera3d": [0, 0, 5], "fog": null})), Ok(None));
        assert_eq!(cam(json!({"camera3d": [0, 0, 5], "fog": false})), Ok(None));
        assert_eq!(
            cam(json!({"camera3d": [0, 0, 5], "fog": {"color": "white", "near": 2, "far": 9}})),
            Ok(Some(Fog { color: [1.0; 3], near: 2.0, far: 9.0 }))
        );
        // Defaults: black, from the camera, to its far.
        assert_eq!(cam(json!({"camera3d": [0, 0, 5], "far": 40, "fog": {}})), Ok(Some(Fog { color: [0.0; 3], near: 0.0, far: 40.0 })));
        let err = |c: Value| cam(c).unwrap_err();
        assert!(err(json!({"camera3d": [0, 0, 5], "fog": [1, 2]})).contains("fog needs {color near far}"));
        assert!(err(json!({"camera3d": [0, 0, 5], "fog": {"near": 5, "far": 5}})).contains("0 <= near < far"));
        assert!(err(json!({"camera3d": [0, 0, 5], "fog": {"near": -1, "far": 5}})).contains("0 <= near < far"));
        assert!(err(json!({"camera3d": [0, 0, 5], "fog": {"far": "x"}})).contains("fog far needs a number"));
        assert!(err(json!({"camera3d": [0, 0, 5], "fog": {"color": "nope"}})).contains("fog: bad color"));
    }
}
