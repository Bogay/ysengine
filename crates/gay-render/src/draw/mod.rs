//! Turn view() draw commands into textured triangle batches. Commands are
//! read through `Node` (crates/gay-render/src/node.rs): JSON, or on the desktop ysc's own
//! values (crates/gay-core/src/view.rs), so a ysc view is drawn without becoming JSON.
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
//!     `alpha: 0..1` (default 1) draws the group as one layer at that opacity:
//!     into a frame of its own (`Layer`) shown with the alpha, so shapes inside
//!     don't show through each other. 0 draws nothing. Without layers (a hosted
//!     game's view, picking, a lit group, a group holding 3D of its scene, a
//!     group of one plain rect or circle) the alpha multiplies the colours
//!     inside: vertex colours and 3D tints, so a `defshader` shape whose shader
//!     ignores `color` doesn't fade, and GPU particles keep their own alpha.
//!     `into` ignores `alpha`.
//!   {post: "shader", params: {...}, into: {name: "glow", size: 0.5}}
//!     after the frame is drawn, runs a `defshader` shader over all of it
//!     (`sample(uv)` reads the frame). Several run in view order. A `post`
//!     among a group's own commands covers only that group: the group is
//!     drawn into a frame of its own (`Layer`), its posts run over that, and
//!     the result is drawn where the group stands. Inside a `canvas`, a post
//!     covers the canvas. With `into`, its result goes into that image, for the
//!     posts after it to read, and the frame stays as it is.
//!   {camera3d: [x y z], target: [x y z], up, fov: 60, near, far, ortho: h}
//!   {light3d: [dx dy dz], color, ambient, shadows}  (a sun shining along [dx dy dz])
//!   {light3d: true, pos: [x y z], color, range: 5, energy: 1}  (a point light)
//!   camera3d's `fog: {color, near, far}`: linear fog by distance
//!   camera3d's `sky: {top, horizon, bottom}` or `sky: {image, turn}`: drawn behind the meshes
//!   {mesh: "name", pos: [x y z], rot, scale, color, unlit: true, matrix}
//!     3D, see crates/gay-render/src/mesh.rs. 2D commands before the first 3D command draw
//!     behind the 3D scene; the ones after it draw on top (a HUD).
//!   {viewport: id, rect: [x y w h], camera: {x y zoom}, camera3d, input,
//!    between, hud, light3d, with}   (draw/shown.rs)
//!     a hosted game's last view (crates/gay/src/host.rs), fitted into the rect.
//!   {particles: "name", t, seed, x, y, rot, scale, with: {param: v}, path, burst, rate, until}
//!     the live particles of `particles/<name>.yaml`, `t` seconds after it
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
pub use crate::shaping::{GlyphKey, Shaped};
use bytemuck::{Pod, Zeroable};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

mod alpha;
mod batches;
mod builder;
pub mod mesh_geometry;
mod commands;
mod geom;
mod kept;
mod pick;
mod shapes;
mod shown;
mod sprites;
mod strokes;
mod textures;
mod three;

pub use kept::KeptLists;
use strokes::*;
pub use self::{alpha::*, commands::{has_feedback, may_feed}, geom::*, pick::*, shown::mix_views, sprites::*, textures::*};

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

/// The shader id `posts` holds for the built-in bloom step (crates/gay-render/src/gpu/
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
    /// Particles the GPU works out (crates/gay-render/src/particles_gpu.rs) instead of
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

/// A `post` pass, or a 3D draw's `defshader`: its shader, params and the
/// images it reads (see `Batch`).
pub type Post = (u32, [f32; MAX_PARAMS], [u32; IMAGE_SLOTS]);

/// A `post` command: its shader, params and images as in `Post`, and the image
/// it draws into instead of the frame, if it has an `into`.
pub type PostPass = (u32, [f32; MAX_PARAMS], [u32; IMAGE_SLOTS], Option<PostInto>);

/// A `post`'s `into`: the image is texture `LAYER_TEXTURE + slot`, `size` times
/// the frame's size (`into_target`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PostInto {
    pub slot: u32,
    pub size: f32,
}

/// Most `light2d` lights one frame can have: the size of the renderer's
/// light array (crates/gay-render/src/gpu/). Lights past it are left out, with a message.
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
/// crates/gay-render/src/gpu/). Edges past it are left out, with a message.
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

impl LightSet {
    /// Plain light, for a viewport's `full-bright` (`View3d`): what it draws
    /// shows as it was drawn.
    fn full_bright(&mut self) {
        *self = LightSet { ambient: [1.0; 3], ..Default::default() };
    }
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

/// Floats an item of a batch can have of its own (`param(float each)`): two
/// vec4 vertex attributes, all that WebGL2's 16 leave free.
pub const MAX_EACH: usize = 8;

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
    /// `param(float each)`: where its first float goes in an item's own
    /// values (`Draw3d::each`). None: shared by the whole draw.
    pub each: Option<usize>,
}

impl ShaderParam {
    /// Is `v`, given to a batch, a list with a value for each item, not one
    /// value for all? A vector's own list has its width in plain numbers.
    fn per_item<'v, N: Node<'v>>(&self, v: N) -> bool {
        let nested = || v.items().and_then(|mut i| i.next()).is_some_and(|x| x.len().is_some());
        self.each.is_some() && v.len().is_some_and(|n| self.width == 1 || n != self.width || nested())
    }

    /// Write each item's value from `v` (a flat list, or a list of vectors)
    /// into `out`, one entry an item.
    fn fill_each<'v, N: Node<'v>>(&self, v: N, out: &mut [[f32; MAX_EACH]], what: &str) -> Result<(), String> {
        let mut nums = Vec::with_capacity(out.len() * self.width);
        for x in v.items().into_iter().flatten() {
            let ok = match (x.as_f64(), x.len()) {
                (Some(f), _) => {
                    nums.push(f as f32);
                    true
                }
                (None, Some(w)) if w == self.width && w > 1 => {
                    let before = nums.len();
                    nums.extend(x.items().into_iter().flatten().filter_map(N::as_f64).map(|f| f as f32));
                    nums.len() == before + w
                }
                _ => false,
            };
            if !ok {
                return Err(format!("{what}: param {} needs {} for each item, not {}", self.name, self.wants(), x.to_json()));
            }
        }
        if nums.len() != out.len() * self.width {
            return Err(format!("{what}: {} items but {} numbers in param {} ({} each)", out.len(), nums.len(), self.name, self.width));
        }
        let at = self.each.unwrap_or(0);
        for (o, n) in out.iter_mut().zip(nums.chunks_exact(self.width)) {
            o[at..at + self.width].copy_from_slice(n);
        }
        Ok(())
    }

    /// The `each` values of a draw whose items all have the shared ones.
    pub fn shared_each(list: &[ShaderParam], params: &[f32; MAX_PARAMS]) -> [f32; MAX_EACH] {
        let mut out = [0.0; MAX_EACH];
        for p in list {
            if let Some(at) = p.each {
                out[at..at + p.width].copy_from_slice(&params[p.offset..p.offset + p.width]);
            }
        }
        out
    }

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

/// A `camera3d` command's `fog: {color near far}` (linear RGB; `near`
/// default 0, `far` default the camera's `far`, `color` default the
/// camera's sky when it has one (`color: sky` too), else black).
/// Absent, nil or false: no fog.
fn parse_fog<'a, N: Node<'a>>(cmd: N, cam_far: f32, has_sky: bool) -> Result<Option<crate::mesh::Fog>, String> {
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
    let (color, sky) = match f.get("color") {
        None => ([0.0; 3], has_sky),
        Some(v) if v.as_str() == Some("sky") => {
            if !has_sky {
                return Err("camera3d fog color sky needs a sky on the camera".into());
            }
            ([0.0; 3], true)
        }
        Some(v) => (parse_color(v).map(|c| [c[0], c[1], c[2]]).ok_or(format!("camera3d fog: bad color {}", v.to_json()))?, false),
    };
    Ok(Some(crate::mesh::Fog { color, near, far, sky }))
}

/// Parse a color (sRGB, as written by the game) into linear RGBA for the GPU.
pub fn parse_color<'a, N: Node<'a>>(v: N) -> Option<[f32; 4]> {
    let lin = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    parse_srgb(v).map(|[r, g, b, a]| [lin(r), lin(g), lin(b), a])
}

/// `parse_color` for a list of colours: the same text again costs no parsing.
#[derive(Default)]
struct LastColor<'a>(Option<(&'a str, [f32; 4])>);

impl<'a> LastColor<'a> {
    fn parse<N: Node<'a>>(&mut self, v: N) -> Option<[f32; 4]> {
        let Some(s) = v.as_str() else { return parse_color(v) };
        match self.0 {
            Some((last, c)) if last == s => Some(c),
            _ => {
                let c = parse_color(v)?;
                self.0 = Some((s, c));
                Some(c)
            }
        }
    }
}

fn parse_srgb<'a, N: Node<'a>>(v: N) -> Option<[f32; 4]> {
    if let Some(s) = v.as_str() {
        gay_particles::math::color_str(s).map(|c| c.map(|x| x as f32))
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
    if let Some(all) = v.numbers() {
        return Ok(all);
    }
    let mut nums = Vec::with_capacity(n);
    for x in a {
        nums.push(x.as_f64().ok_or_else(|| format!("{what}: {} is not a number", x.to_json()))? as f32);
    }
    Ok(nums)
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
    Ok((joint, cap_of(cmd, what)?, cmd.get("closed").and_then(N::as_bool).unwrap_or(false)))
}

fn cap_of<'a, N: Node<'a>>(cmd: N, what: &str) -> Result<Cap, String> {
    Ok(match cmd.get("cap").filter(|j| !j.is_null()).map(|j| j.as_str()) {
        None | Some(Some("butt")) => Cap::Butt,
        Some(Some("square")) => Cap::Square,
        Some(Some("round")) => Cap::Round,
        Some(_) => return Err(format!("{what} cap is butt, square or round, not {}", cmd.get("cap").unwrap().to_json())),
    })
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
    let (mut colors, mut last) = (Vec::with_capacity(n), LastColor::default());
    for c in cs {
        colors.push(last.parse(c).ok_or_else(|| format!("{what}: bad color {}", c.to_json()))?);
    }
    Ok(Some(colors))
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
    /// A `defshader` shader's id, its params and the images it reads by
    /// name (`image("ramp" uv)`, by slot), None for the built-in one.
    pub shader: Option<Box<Post>>,
    /// Its own values of the shader's `each` params, when its batch gives
    /// them per item. None: the shared ones in `shader`.
    pub each: Option<[f32; MAX_EACH]>,
    /// Draw only these of the mesh's indices (first, count): one part of
    /// a mesh whose `parts` are drawn differently. None: all of them.
    pub range: Option<[u32; 2]>,
    /// `cull`: which faces are left out (none: both sides drawn).
    pub cull: Cull,
    /// `fog: false` (its own, or its group's) leaves the camera's fog off
    /// this draw (true: fogged, the default).
    pub fog: bool,
    /// Its image's texels are opaque or clear, never between, by the glTF
    /// material's `alphaMode` (`MeshPart::blend`): drawn with the opaque
    /// meshes even when the mesh's atlas has other materials' blending
    /// texels.
    pub solid: bool,
    /// One band of a `lod` list: drawn only while the camera is that far
    /// from its item (None: at any distance).
    pub lod: Option<Lod>,
}

/// A `lod` band: the item's point (where its command puts it) and the
/// squared distances from the camera, near (in) to far (out), it is drawn at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lod {
    pub at: [f32; 3],
    pub near: f32,
    pub far: f32,
}

impl Lod {
    /// Is the camera at `cam` inside this band?
    pub fn shows(&self, cam: [f32; 3]) -> bool {
        let v = crate::mesh::sub(self.at, cam);
        let d = crate::mesh::dot(v, v);
        d >= self.near && d < self.far
    }
}

impl Draw3d {
    /// Is it drawn with the camera at `cam`: no `lod`, or in its band.
    pub fn in_band(&self, cam: [f32; 3]) -> bool {
        self.lod.is_none_or(|l| l.shows(cam))
    }

    /// Is this a plain opaque mesh, drawn in the first part of `Scene3d::plan`
    /// (before anything see-through, a billboard, a ribbon, a glow or a
    /// shader's)? `see_through`: its mesh or image blends (`DrawInfo::see_through`).
    pub fn is_opaque(&self, see_through: bool) -> bool {
        self.billboard.is_none() && self.blend != Blend::Add && !(see_through || self.tint[3] < 1.0 || self.ribbon.is_some() || self.shader.is_some())
    }
}

/// A mesh's `cull`: the faces not drawn. A face is a front one when its
/// corners go counter-clockwise as the camera sees them (glTF's way).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Cull {
    /// Both sides drawn (the default: open meshes and mirrored scales show).
    #[default]
    None,
    /// Faces turned away from the camera left out.
    Back,
    /// Faces turned to the camera left out: an inverted-hull outline.
    Front,
}

impl Cull {
    /// A command's `cull`: back, front or none (the default).
    pub fn of<'a, N: Node<'a>>(cmd: N) -> Result<Cull, String> {
        match cmd.get("cull") {
            None => Ok(Cull::None),
            Some(v) if v.is_null() || v.as_bool() == Some(false) => Ok(Cull::None),
            Some(v) => match v.as_str() {
                Some("none") => Ok(Cull::None),
                Some("back") => Ok(Cull::Back),
                Some("front") => Ok(Cull::Front),
                _ => Err(format!("cull is back, front or none, not {}", v.to_json())),
            },
        }
    }

    /// What it leaves out drawn with `model`: a mirroring matrix (one
    /// that turns the mesh inside out) swaps front and back.
    pub fn under(self, model: &crate::mesh::Mat4) -> Cull {
        let m = model;
        let det = m[0] * (m[5] * m[10] - m[6] * m[9]) - m[4] * (m[1] * m[10] - m[2] * m[9]) + m[8] * (m[1] * m[6] - m[2] * m[5]);
        match (self, det < 0.0) {
            (Cull::Back, true) => Cull::Front,
            (Cull::Front, true) => Cull::Back,
            (c, _) => c,
        }
    }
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
    /// lights with the nearest `MAX_POINT_LIGHTS` in the picture, `lamps::lit`).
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

/// How a host's `viewport` shows a hosted game, for an editor's view
/// of an indoor level (the editor's 3D tool): `cut-y: h` leaves out what is
/// above world height h, and `full-bright: true` draws the scene in plain
/// light: every `color` tint white (its alpha kept) except on `blend: add`
/// draws, each face a grey by
/// which way it turns and how high it is (`Scene3d::face_shade`, so a box's
/// top stands out from the floor), no point lights and no fog, and lit 2D
/// groups without their lights and darkness. The game itself never sees it.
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
            // A `blend: add` draw (a glow, a beam) keeps its colour: it is
            // light added over the scene, so a dark one adds little, and white
            // would cover what is behind it.
            for d in scene.draws.iter_mut().filter(|d| d.blend != Blend::Add) {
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
    /// volume, behind it or past `far` included, or wholly behind the camera's
    /// `clip` plane, are left out: they could not show. So are `lod` bands
    /// the camera is not in. Picking (`take_ids`)
    /// leaves out only those behind `cut-y` or the `clip` plane.
    pub fn plan(&self, logical: (u32, u32), info: impl Fn(&Draw3d) -> DrawInfo) -> Vec<(usize, crate::mesh::Mat4)> {
        use crate::mesh;
        let cam = &self.camera;
        // Distance (squared) for a perspective camera; depth along the view
        // for an orthographic one, where every ray is parallel.
        let ahead = mesh::sub(cam.target, cam.pos);
        let ortho = cam.ortho.is_some();
        let dist = |p: [f32; 3]| {
            let v = mesh::sub(p, cam.pos);
            mesh::dot(v, if ortho { ahead } else { v })
        };
        let Some(volume) = self.volume(logical) else { return Vec::new() };
        // (its batch, or a place after every batch's for a single mesh; how near; index).
        let mut opaque: Vec<(u32, f32, u32)> = Vec::new();
        // How near a batch's nearest item is, by the batch's number.
        let mut nearest: Vec<f32> = Vec::new();
        let mut clear = Vec::new();
        let mut boards: Vec<(f32, usize, mesh::Mat4)> = Vec::new();
        let mut glow = Vec::new();
        for (i, d) in self.draws.iter().enumerate() {
            let inf = info(d);
            let Some((model, centre)) = self.shown(&volume, d, inf.bounds) else { continue };
            match d.billboard {
                _ if d.blend == Blend::Add => glow.push((i, model)),
                Some(b) => boards.push((dist(b.pos), i, model)),
                // A shader may make any pixel see-through.
                None if !d.is_opaque(inf.see_through) => clear.push((i, model)),
                // A single mesh is a unit of its own; a batch's items share one.
                None => {
                    let near = dist(centre);
                    if d.batch > 0 {
                        let b = d.batch as usize;
                        if nearest.len() <= b {
                            nearest.resize(b + 1, f32::NAN);
                        }
                        nearest[b] = nearest[b].min(near);
                    }
                    opaque.push((if d.batch > 0 { d.batch } else { SINGLE + i as u32 }, near, i as u32));
                }
            }
        }
        // The unit's nearness, the unit, its own nearness and its index, in one number:
        // sorted as small keys, and the matrices stay where they are.
        let mut order: Vec<u128> = opaque
            .into_iter()
            .map(|(unit, near, i)| {
                let first = if unit < SINGLE { nearest[unit as usize] } else { near };
                [sort_bits(first), unit, sort_bits(near), i].into_iter().fold(0, |k, part| (k << 32) | part as u128)
            })
            .collect();
        order.sort_unstable();
        // Stable: billboards as far as each other keep their command order.
        boards.sort_by(|a, b| b.0.total_cmp(&a.0));
        let mut out: Vec<(usize, mesh::Mat4)> = Vec::with_capacity(order.len() + clear.len() + boards.len() + glow.len());
        out.extend(order.into_iter().map(|k| k as u32 as usize).map(|i| (i, self.draws[i].model)));
        out.extend(clear);
        out.extend(boards.into_iter().map(|b| (b.1, b.2)));
        out.extend(glow);
        out
    }

    /// What of the world shows, for `shown`: the view volume, or only its part
    /// inside the clip box (a `scissor` group's, or a clip scrolled partly
    /// out). None: an empty box, which shows nothing.
    pub fn volume(&self, logical: (u32, u32)) -> Option<crate::mesh::Volume> {
        let vp = self.camera_proj(logical);
        match self.clip {
            Some(c) if c[2] <= c[0] || c[3] <= c[1] => None,
            Some(c) => Some(crate::mesh::Volume::new(&crate::mesh::mul(&box_zoom(c, self.rect.unwrap_or(c)), &vp))),
            None => Some(crate::mesh::Volume::new(&vp)),
        }
    }

    /// A draw's model matrix (a billboard's turned to the camera) and its
    /// centre in the world, or None when `plan` leaves it out. `bounds`:
    /// `DrawInfo::bounds`.
    pub fn shown(&self, volume: &crate::mesh::Volume, d: &Draw3d, bounds: Option<([f32; 3], [f32; 3])>) -> Option<(crate::mesh::Mat4, [f32; 3])> {
        use crate::mesh;
        let cam = &self.camera;
        if !d.in_band(cam.pos) {
            return None;
        }
        let model = match d.billboard {
            Some(b) => mesh::billboard_matrix(cam, b.pos, b.size, b.pivot, b.lock_y),
            None => d.model,
        };
        let Some((lo, hi)) = bounds else { return Some((model, [model[12], model[13], model[14]])) };
        let placed = mesh::Placed::new(&model, lo, hi);
        if volume.misses(&placed) || cam.clip.is_some_and(|c| mesh::behind_clip(&model, lo, hi, c)) {
            return None;
        }
        let centre = placed.centre;
        Some((model, centre))
    }

    /// The camera's view-projection on a canvas of `logical` size: over the
    /// whole canvas, or with the aspect of the clip rect and squeezed into it
    /// (`rect`; a `scissor` group's is the canvas or its enclosing rect).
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

/// In `Scene3d::plan`, a single mesh's number is this plus its index, after every batch's.
const SINGLE: u32 = 1 << 31;

/// Whole numbers that sort as `f32::total_cmp` does.
fn sort_bits(f: f32) -> u32 {
    let b = f.to_bits();
    if b >> 31 == 1 { !b } else { b | 1 << 31 }
}

/// Clip space over `rect` (x0 y0 x1 y1) -> clip space over the box `clip`
/// inside it: what shows in the box fills -1..1, for culling to the box.
fn box_zoom(clip: [f32; 4], rect: [f32; 4]) -> crate::mesh::Mat4 {
    let (rw, rh) = ((rect[2] - rect[0]).max(1e-6), (rect[3] - rect[1]).max(1e-6));
    let (l, r) = ((clip[0] - rect[0]) / rw * 2.0 - 1.0, (clip[2] - rect[0]) / rw * 2.0 - 1.0);
    let (t, b) = (1.0 - (clip[1] - rect[1]) / rh * 2.0, 1.0 - (clip[3] - rect[1]) / rh * 2.0);
    #[rustfmt::skip]
    let zoom = [
        2.0 / (r - l), 0.0, 0.0, 0.0,
        0.0, 2.0 / (t - b), 0.0, 0.0,
        0.0, 0.0, 1.0, 0.0,
        -(r + l) / (r - l), -(t + b) / (t - b), 0.0, 1.0,
    ];
    zoom
}

pub struct Builder<'a> {
    pub batches: Vec<Batch>,
    /// Empty vertex lists for the next batches, first one last: a renderer
    /// that hands back the last frame's saves growing them again.
    pub spare: Vec<Vec<Vertex>>,
    /// What the last frame's long lists were read as (a renderer hands it
    /// back as well).
    pub kept: KeptLists,
    /// What a batch command's vertices are gathered in (`draw_copies`).
    scratch: Vec<Vertex>,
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
    /// `post` commands in view order: the full-screen passes run over the
    /// finished frame.
    pub posts: Vec<PostPass>,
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
    /// A viewport's `with` commands, until the hosted view's marked place is
    /// drawn (draw/shown.rs).
    with: Vec<Value>,
    /// Drawing a hosted game's view into a frame of its own
    /// (`Builder::hosted_frame`): its posts and its groups `into` images
    /// run there, over its own canvas.
    own_frame: bool,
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
    /// A group's `fog: false` (false) for the 3D draws inside it: they skip the camera's fog.
    fog: bool,
    /// A group's `sky: false`: the cameras in it, and the one an `into` group
    /// starts with, draw no sky.
    no_sky: bool,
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

/// Two triangles for a quad's corners, moved by `xf`.
fn push_quad(v: &mut Vec<Vertex>, xf: [f32; 6], p: [[f32; 2]; 4], uv: [[f32; 2]; 4], color: [f32; 4]) {
    let [a, b, c, d] = std::array::from_fn(|k| Vertex { pos: apply(xf, p[k]), uv: uv[k], color });
    v.extend_from_slice(&[a, b, c, a, c, d]);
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
    pub posts: Vec<PostPass>,
    /// Its frame's size as a share of the canvas's on screen (a group
    /// `into` a named image can ask for less, `into: {size: 0.5}`).
    pub size: f32,
    /// The canvas its commands are laid out on, when it is not the frame's
    /// own: a hosted game's (`Builder::hosted_frame`).
    pub logical: Option<(u32, u32)>,
    /// Only holds the place of the image a `post` draws (`PostInto::slot`):
    /// there is nothing to draw for it here.
    pub by_post: bool,
}

impl Layer {
    /// The place of a post's image.
    fn by_post() -> Layer {
        Layer { batches: Vec::new(), scenes3d: Vec::new(), lights: Vec::new(), posts: Vec::new(), size: 1.0, logical: None, by_post: true }
    }
}

/// A group's or a post's (`what`) `into`: `name`, or `{name: n, size: s}` (s from 1/16 to 1,
/// default 1: the image's size as a share of the canvas on screen).
fn into_target<'v, N: Node<'v>>(what: &str, v: N) -> Result<(String, f32), String> {
    let (name, size) = match v.as_str() {
        Some(n) => (Some(n.to_string()), None),
        None => (v.get("name").and_then(|n| n.as_str().map(str::to_string)), v.get("size")),
    };
    let Some(name) = name.filter(|n| !n.is_empty()) else { return Err(format!("{what} into needs an image name (into: glow, or into: {{name: glow, size: 0.5}})")) };
    let size = match size.filter(|s| !s.is_null()) {
        None => 1.0,
        Some(s) => match s.as_f64().filter(|x| x.is_finite()) {
            Some(x) => (x as f32).clamp(1.0 / 16.0, 1.0),
            None => return Err(format!("{what} into {name}: size should be a number from 1/16 to 1")),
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

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_3d;
#[cfg(test)]
mod tests_lines;
