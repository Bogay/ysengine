//! wgpu renderer: one pipeline drawing textured, colored triangles.

use crate::draw::{self, Batch, Glyph, GlyphImage, Textures, Vertex};
use crate::fonts;
use ab_glyph::FontArc;
use anyhow::{anyhow, Context, Result};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use wgpu::util::DeviceExt;

/// Where the renderer reads `assets/<file>` from: the game folder natively,
/// files the page fetched in the browser (web/engine).
pub trait Assets {
    /// The bytes of `assets/<file>`, `Err` when it does not exist, or
    /// `Ok(None)` while it is still loading (nothing is cached then, so the
    /// renderer asks again on a later frame).
    fn read(&mut self, file: &str) -> Result<Option<Vec<u8>>, String>;
}

impl Assets for PathBuf {
    fn read(&mut self, file: &str) -> Result<Option<Vec<u8>>, String> {
        let path = self.join(file);
        std::fs::read(&path).map(Some).map_err(|e| format!("{}: {e}", path.display()))
    }
}

/// The game's assets plus the folders of the games it hosts: a name made
/// with `draw::scope_prefix(id)` reads from game `id`'s assets (see
/// `Gpu::mount`), or, for a game not mounted, goes to the game's own reader
/// as it is.
struct Mounts {
    own: Box<dyn Assets>,
    hosted: HashMap<String, Box<dyn Assets>>,
}

impl Assets for Mounts {
    fn read(&mut self, file: &str) -> Result<Option<Vec<u8>>, String> {
        match draw::unscope(file) {
            Some((id, bare)) => match self.hosted.get_mut(id) {
                Some(a) => a.read(bare),
                // Not mounted: the game's own reader gets the scoped name
                // (the browser's page fetches it from the hosted game).
                None => self.own.read(file),
            },
            None => self.own.read(file),
        }
    }
}

#[path = "shader_glsl.rs"]
mod glsl;

/// Shared by every pipeline: uniforms, texture, and the vertex stage.
const COMMON: &str = r#"
// cam_*: the camera of the 3D a post pass covers (`Gpu::post_cam`): view-
// projection, its inverse, its position and forward (w: its far distance).
struct U { size: vec2<f32>, time: f32, _pad: f32, cam_vp: mat4x4<f32>, cam_inv: mat4x4<f32>, cam_pos: vec4<f32>, cam_fwd: vec4<f32> };
@group(0) @binding(0) var<uniform> u: U;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32>, @location(1) color: vec4<f32>, @location(2) xy: vec2<f32> };

// 2D lights (draw::Light2d): a: x y radius height, c: linear rgb, d: dir
// x y and the cone's two cosines, s: its group's first occluder edge, how
// many (0: no shadows), and the lamp's width (penumbra).
struct YsLight { a: vec4<f32>, c: vec4<f32>, d: vec4<f32>, s: vec4<f32> };
struct YsLights { l: array<YsLight, MAX_LIGHTS> };
@group(0) @binding(1) var<uniform> ys_lights: YsLights;
// The lights' shadow map (SHADOW_FS): row i is light i, column k the
// angle (k + 0.5) / SHADOW_W turns round from -pi, and each texel how far
// the light reaches that way before an occluder, over its radius (16 bits
// in red and green).
@group(0) @binding(2) var ys_shadow_map: texture_2d<f32>;

fn ys_reach(row: u32, col: i32) -> f32 {
    let w = i32(SHADOW_W);
    let t = textureLoad(ys_shadow_map, vec2<i32>(((col % w) + w) % w, i32(row)), 0);
    return (round(t.r * 255.0) * 256.0 + round(t.g * 255.0)) / 65535.0;
}

// How much of light `row` reaches the pixel `v` from it (`d` = |v|) past
// its group's occluders: 1 lit, 0 in shadow. A lamp with no width has hard
// edges, smoothed across one texel of angle; a wider one searches the
// angles its width covers for occluders nearer than the pixel, then blurs
// over the penumbra they leave at that distance.
fn ys_unshadowed(l: YsLight, row: u32, v: vec2<f32>, d: f32) -> f32 {
    if l.s.y < 0.5 {
        return 1.0;
    }
    let tau = 6.2831853;
    let per = f32(SHADOW_W) / tau;
    let r = d / l.a.z - 0.75 / l.a.z;
    let a = (atan2(v.y, v.x) + 3.14159265) * per - 0.5;
    let c0 = floor(a);
    if l.s.z <= 0.0 {
        let f = a - c0;
        let lit0 = select(0.0, 1.0, r <= ys_reach(row, i32(c0)));
        let lit1 = select(0.0, 1.0, r <= ys_reach(row, i32(c0) + 1));
        return mix(lit0, lit1, f);
    }
    let search = clamp(l.s.z / max(d, 1.0) * per, 1.0, 48.0);
    var near = 0.0;
    var hits = 0.0;
    for (var k = -4; k <= 4; k = k + 1) {
        let h = ys_reach(row, i32(round(a + f32(k) * search / 4.0)));
        if h < r {
            near = near + h;
            hits = hits + 1.0;
        }
    }
    if hits < 0.5 {
        return 1.0;
    }
    let hb = max(near / hits * l.a.z, 1.0);
    let spread = clamp(l.s.z * max(d - hb, 0.0) / (hb * max(d, 1.0)) * 0.5 * per, 1.0, 48.0);
    var lit = 0.0;
    for (var k = -4; k <= 4; k = k + 1) {
        lit = lit + select(0.0, 1.0, r <= ys_reach(row, i32(round(a + f32(k) * spread / 4.0))));
    }
    return lit / 9.0;
}
// A lit batch's normal map (draw::Batch::normal), laid out like `tex`.
// In a post pass, the 3D depth under each pixel instead (`Gpu::copy_depth`).
@group(3) @binding(0) var ys_ntex: texture_2d<f32>;
@group(3) @binding(1) var ys_nsamp: sampler;

// Post passes: the depth buffer's value at `uv` (0 near .. 1 far or
// nothing drawn), packed in r g b, and what it means through the camera.
fn ys_depth_raw(uv: vec2<f32>) -> f32 {
    let d = vec2<i32>(textureDimensions(ys_ntex));
    let p = clamp(vec2<i32>(floor(uv * vec2<f32>(d))), vec2<i32>(0, 0), d - vec2<i32>(1, 1));
    let t = textureLoad(ys_ntex, p, 0);
    return dot(round(t.rgb * 255.0), vec3<f32>(65536.0, 256.0, 1.0)) / 16777215.0;
}
fn ys_world_at(uv: vec2<f32>) -> vec3<f32> {
    let c = u.cam_inv * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, ys_depth_raw(uv), 1.0);
    return c.xyz / c.w;
}
fn ys_depth(uv: vec2<f32>) -> f32 {
    if ys_depth_raw(uv) >= 1.0 {
        return u.cam_fwd.w;
    }
    return dot(ys_world_at(uv) - u.cam_pos.xyz, u.cam_fwd.xyz);
}
fn ys_screen_pos(p: vec3<f32>) -> vec3<f32> {
    let c = u.cam_vp * vec4<f32>(p, 1.0);
    let n = c.xy / c.w;
    return vec3<f32>((n.x + 1.0) * 0.5, (1.0 - n.y) * 0.5, dot(p - u.cam_pos.xyz, u.cam_fwd.xyz));
}

// The normal map's direction at `uv`, turned into canvas space (x right,
// y down, z out of the screen). The image's axes on screen come from how
// uv changes across the pixel, so rotated, flipped and scaled sprites turn
// their normals with them. The map is OpenGL style: green points up.
fn ys_normal(uv: vec2<f32>, xy: vec2<f32>) -> vec3<f32> {
    // Sprites are sRGB textures: undo the decode to get the stored bytes.
    let s = textureSample(ys_ntex, ys_nsamp, uv).xyz;
    let e = select(1.055 * pow(s, vec3<f32>(1.0 / 2.4)) - 0.055, s * 12.92, s <= vec3<f32>(0.0031308));
    let t = e * 2.0 - 1.0;
    let ux = dpdx(uv);
    let uy = dpdy(uv);
    let px = dpdx(xy);
    let py = dpdy(xy);
    let det = ux.x * uy.y - uy.x * ux.y;
    if abs(det) < 1e-12 {
        return vec3<f32>(0.0, 0.0, 1.0);
    }
    // Canvas pixels per step along u and along v.
    let du = (px * uy.y - py * ux.y) / det;
    let dv = (py * ux.x - px * uy.x) / det;
    let side = t.x * normalize(du) - t.y * normalize(dv);
    return normalize(vec3<f32>(side, max(t.z, 0.0)));
}

// A lit batch's colour times its group's ambient plus each of its lights
// (ys_params.ys_lit: 1, first light, how many, normal-mapped). Unlit
// batches as they are. With a normal map each light is also scaled by how
// much the surface faces it, from `height` above the canvas.
fn ys_light(c: vec4<f32>, xy: vec2<f32>, uv: vec2<f32>) -> vec4<f32> {
    let info = ys_params.ys_lit;
    if info.x < 0.5 {
        return c;
    }
    var sum = ys_params.ys_ambient.rgb;
    let first = u32(info.y);
    let n = u32(info.z);
    if info.w > 0.5 {
        let nrm = ys_normal(uv, xy);
        for (var i = 0u; i < n; i = i + 1u) {
            let l = ys_lights.l[min(first + i, MAX_LIGHTS - 1u)];
            let v = xy - l.a.xy;
            let d = length(v);
            let t = clamp(d / l.a.z, 0.0, 1.0);
            let fall = (1.0 - t * t) * (1.0 - t * t);
            let along = select(1.0, dot(v / max(d, 1e-6), l.d.xy), d > 1e-4);
            let cone = smoothstep(l.d.z, l.d.w, along);
            let to = vec3<f32>(-v, l.a.w);
            let face = max(dot(nrm, to / max(length(to), 1e-6)), 0.0);
            let lit = fall * cone * face;
            if lit > 0.0 {
                sum = sum + l.c.rgb * (lit * ys_unshadowed(l, min(first + i, MAX_LIGHTS - 1u), v, d));
            }
        }
        return vec4<f32>(c.rgb * sum, c.a);
    }
    for (var i = 0u; i < n; i = i + 1u) {
        let l = ys_lights.l[min(first + i, MAX_LIGHTS - 1u)];
        let v = xy - l.a.xy;
        let d = length(v);
        let t = clamp(d / l.a.z, 0.0, 1.0);
        let fall = (1.0 - t * t) * (1.0 - t * t);
        let along = select(1.0, dot(v / max(d, 1e-6), l.d.xy), d > 1e-4);
        let cone = smoothstep(l.d.z, l.d.w, along);
        let lit = fall * cone;
        if lit > 0.0 {
            sum = sum + l.c.rgb * (lit * ys_unshadowed(l, min(first + i, MAX_LIGHTS - 1u), v, d));
        }
    }
    return vec4<f32>(c.rgb * sum, c.a);
}

@vertex fn vs(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) color: vec4<f32>) -> VOut {
    var o: VOut;
    o.pos = vec4<f32>(pos.x / u.size.x * 2.0 - 1.0, 1.0 - pos.y / u.size.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    o.color = color;
    o.xy = pos;
    return o;
}
"#;

// DEFAULT_FS's `p` is draw::MAX_PARAMS floats as vec4s.
const _: () = assert!(draw::MAX_PARAMS == 14 * 4);

const DEFAULT_FS: &str = r#"
struct YsParams { p: array<vec4<f32>, 14>, ys_ambient: vec4<f32>, ys_lit: vec4<f32> };
@group(2) @binding(0) var<uniform> ys_params: YsParams;
@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    return ys_light(textureSample(tex, samp, i.uv) * i.color, i.xy, i.uv);
}
"#;

/// The built-in `post: bloom` step's passes (`Gpu::bloom_pass`), each a
/// fragment stage for the 2D pipeline over a full-canvas quad. Params:
/// p[0] = threshold, strength, radius; p[1].xy = the source's texel size
/// in uv. Bright parts are cut out at half size, halved a few times
/// (dual filtering: a tent of 5 taps down, 8 up) and summed back up, then
/// added over the frame.
const BUILTIN_FS: [&str; 5] = [
    // Prefilter: the 2x2 source texels under the pixel, kept past a soft threshold.
    r#"
@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    let o = ys_params.p[1].xy * 0.5;
    let c = (textureSample(tex, samp, i.uv - o).rgb + textureSample(tex, samp, i.uv + o).rgb
        + textureSample(tex, samp, i.uv + vec2<f32>(o.x, -o.y)).rgb + textureSample(tex, samp, i.uv + vec2<f32>(-o.x, o.y)).rgb) * 0.25;
    let th = ys_params.p[0].x;
    let knee = max(th * 0.5, 0.0001);
    let br = max(c.r, max(c.g, c.b));
    let soft = clamp(br - th + knee, 0.0, 2.0 * knee);
    let w = max(soft * soft / (4.0 * knee), br - th) / max(br, 0.0001);
    return vec4<f32>(c * w, 1.0);
}
"#,
    // Down: half the size, a 5-tap tent.
    r#"
@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    let t = ys_params.p[1].xy;
    let c = textureSample(tex, samp, i.uv).rgb * 4.0 + textureSample(tex, samp, i.uv - t).rgb + textureSample(tex, samp, i.uv + t).rgb
        + textureSample(tex, samp, i.uv + vec2<f32>(t.x, -t.y)).rgb + textureSample(tex, samp, i.uv + vec2<f32>(-t.x, t.y)).rgb;
    return vec4<f32>(c / 8.0, 1.0);
}
"#,
    // Up: twice the size, an 8-tap tent as wide as radius says; added over the level below.
    r#"
@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    let h = ys_params.p[1].xy * (0.5 + ys_params.p[0].z);
    var c = textureSample(tex, samp, i.uv + vec2<f32>(-2.0 * h.x, 0.0)).rgb + textureSample(tex, samp, i.uv + vec2<f32>(2.0 * h.x, 0.0)).rgb
        + textureSample(tex, samp, i.uv + vec2<f32>(0.0, -2.0 * h.y)).rgb + textureSample(tex, samp, i.uv + vec2<f32>(0.0, 2.0 * h.y)).rgb;
    c = c + 2.0 * (textureSample(tex, samp, i.uv + h).rgb + textureSample(tex, samp, i.uv - h).rgb
        + textureSample(tex, samp, i.uv + vec2<f32>(h.x, -h.y)).rgb + textureSample(tex, samp, i.uv + vec2<f32>(-h.x, h.y)).rgb);
    return vec4<f32>(c / 12.0, 1.0);
}
"#,
    // Add: the summed glow times strength (p[0].y, already over the levels).
    r#"
@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    return vec4<f32>(textureSample(tex, samp, i.uv).rgb * ys_params.p[0].y, 1.0);
}
"#,
    // The built-in `post: tonemap` (TONEMAP_SHADER): colour times exposure
    // (p[0].x) through the ACES curve (Narkowicz's fit), so colours past
    // white roll off instead of clipping. In a layer the colour is
    // premultiplied, and glow added where nothing was drawn has alpha 0,
    // so the colour is mapped as it is and alpha kept.
    r#"
@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv);
    let x = max(c.rgb, vec3<f32>(0.0)) * ys_params.p[0].x;
    let t = clamp(x * (2.51 * x + 0.03) / (x * (2.43 * x + 0.59) + 0.14), vec3<f32>(0.0), vec3<f32>(1.0));
    return vec4<f32>(t, c.a);
}
"#,
];

/// Shader ids from here up name built-in passes (`Gpu::builtin`), not
/// `defshader` pipelines: BLOOM_SHADER + k runs BUILTIN_FS[k].
const BLOOM_SHADER: u32 = 0xFFFF_FF00;
/// The built-in tone map's pass (BUILTIN_FS[4]).
const TONEMAP_SHADER: u32 = BLOOM_SHADER + 4;

/// What an `hdr` frame is drawn in: colours past white are kept.
const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The most times bloom halves the frame.
const BLOOM_LEVELS: usize = 5;

/// The module for one built-in pass: the shared WGSL, the params as the
/// built-in shader lays them out, and its fragment stage.
fn builtin_module_source(fs: &str) -> String {
    format!(
        "{}struct YsParams {{ p: array<vec4<f32>, 14>, ys_ambient: vec4<f32>, ys_lit: vec4<f32> }};\n\
         @group(2) @binding(0) var<uniform> ys_params: YsParams;\n{fs}",
        common()
    )
}

/// The shared WGSL with the light array's size filled in.
fn common() -> String {
    COMMON.replace("MAX_LIGHTS", &format!("{}u", draw::MAX_LIGHTS)).replace("SHADOW_W", &format!("{SHADOW_W}u"))
}

/// Columns (angles) of the shadow map: one row per light.
const SHADOW_W: u32 = 1024;
/// The occluder edge texture's width (draw::MAX_EDGES texels in all).
const EDGES_W: u32 = 256;

/// The shadow map pass: one full-screen triangle over the rows of the
/// frame's lights, each texel walking its light's group's occluder edges
/// for the nearest one its ray crosses from behind (see draw::LightSet).
const SHADOW_FS: &str = r#"
struct YsLight { a: vec4<f32>, c: vec4<f32>, d: vec4<f32>, s: vec4<f32> };
struct YsLights { l: array<YsLight, MAX_LIGHTS> };
@group(0) @binding(0) var<uniform> ys_lights: YsLights;
@group(0) @binding(1) var ys_edges: texture_2d<f32>;

fn cross2(a: vec2<f32>, b: vec2<f32>) -> f32 { return a.x * b.y - a.y * b.x; }

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}

@fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let l = ys_lights.l[min(u32(p.y), MAX_LIGHTS - 1u)];
    let ang = p.x / f32(SHADOW_W) * 6.2831853 - 3.14159265;
    let dir = vec2<f32>(cos(ang), sin(ang));
    let o = l.a.xy;
    let first = u32(l.s.x);
    let n = u32(l.s.y);
    var best = l.a.z;
    for (var i = 0u; i < n; i = i + 1u) {
        let k = first + i;
        let e = textureLoad(ys_edges, vec2<i32>(i32(k % EDGES_W), i32(k / EDGES_W)), 0);
        let ab = e.zw - e.xy;
        let ao = e.xy - o;
        // Only edges the light is behind (on their left) block it.
        if cross2(ab, -ao) <= 0.0 {
            continue;
        }
        let den = cross2(dir, ab);
        if abs(den) < 1e-6 {
            continue;
        }
        let t = cross2(ao, ab) / den;
        let s = cross2(ao, dir) / den;
        if t >= 0.0 && s >= 0.0 && s <= 1.0 {
            best = min(best, t);
        }
    }
    let q = u32(round(clamp(best / l.a.z, 0.0, 1.0) * 65535.0));
    return vec4<f32>(f32(q >> 8u) / 255.0, f32(q & 255u) / 255.0, 0.0, 1.0);
}
"#;

/// Wrap a `defshader` body (WGSL statements made by the prelude) into a
/// module. The body reads inputs as `in.*`/`u.*` and parameters as
/// `ys_params.<field>`; user names are prefixed, so they cannot clash.
/// `fields` is the parameter struct's members, laid out by `layout_params`.
fn shader_module_source(body: &str, fields: &str) -> String {
    // Then the lit batches' light (see `ys_light`); the game's shader runs
    // first and its colour is lit after.
    format!(
        "{}{}struct YsParams {{ {fields}ys_ambient: vec4<f32>, ys_lit: vec4<f32>, }};\n\
         @group(2) @binding(0) var<uniform> ys_params: YsParams;\n\
         fn ys_shader(in: VOut) -> vec4<f32> {{\n{body}}}\n\
         @fragment fn fs(in: VOut) -> @location(0) vec4<f32> {{\n    return ys_light(ys_shader(in), in.xy, in.uv);\n}}\n",
        common(),
        if body.contains("ys_img") { IMAGES } else { "" }
    )
}

/// A shader that reads images by name (`image("glow" uv)`) gets them in
/// group 3 after the normal map (`Gpu::image_layout`), sampled smoothly.
const IMAGES: &str = "@group(3) @binding(2) var ys_img0: texture_2d<f32>;\n\
@group(3) @binding(3) var ys_img1: texture_2d<f32>;\n\
@group(3) @binding(4) var ys_img2: texture_2d<f32>;\n\
@group(3) @binding(5) var ys_img3: texture_2d<f32>;\n\
@group(3) @binding(6) var ys_isamp: sampler;\n";

/// Add the vertex part's parameters to the fragment part's: a name in
/// both must have the same type and length.
fn merge_params(list: &mut Vec<serde_json::Value>, more: &[serde_json::Value]) -> Result<(), String> {
    let key = |p: &serde_json::Value| (p.get("type").and_then(|v| v.as_str()).unwrap_or("float").to_string(), p.get("len").and_then(|v| v.as_u64()).unwrap_or(0));
    for p in more {
        let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("");
        match list.iter().find(|q| q.get("name").and_then(|v| v.as_str()) == Some(name)) {
            Some(q) if key(q) != key(p) => return Err(format!("param {name} is declared differently in the vertex part")),
            Some(_) => {}
            None => list.push(p.clone()),
        }
    }
    Ok(())
}

/// Lay out a shader's parameters (the prelude's list of {name field type
/// len}) as WGSL lays out a uniform struct: each member at the next multiple
/// of its alignment, a vec3 or anything in an array taking a whole vec4. The
/// biggest alignments go first, so little is lost to padding. Returns the
/// parameters with their offsets and the struct's members, padded to
/// `draw::MAX_PARAMS` floats (always that big: the binding is, and WebGL2
/// needs uniform structs padded to a multiple of 16 bytes).
fn layout_params(list: &[serde_json::Value]) -> Result<(Vec<draw::ShaderParam>, String), String> {
    struct P<'a> {
        name: &'a str,
        field: &'a str,
        width: usize,
        len: usize,
    }
    let mut ps = Vec::new();
    for p in list {
        let s = |k: &str| p.get(k).and_then(|v| v.as_str()).unwrap_or("");
        let width = match s("type") {
            "float" | "" => 1,
            "vec2" => 2,
            "vec3" => 3,
            "vec4" => 4,
            t => return Err(format!("param {} has an unknown type {t}", s("name"))),
        };
        let len = p.get("len").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        ps.push(P { name: s("name"), field: s("field"), width, len });
    }
    // (alignment, size) in floats.
    let shape = |p: &P| match (p.len, p.width) {
        (0, 3) => (4, 3),
        (0, w) => (w, w),
        (n, 1) => (4, n.div_ceil(4) * 4),
        (n, _) => (4, n * 4),
    };
    ps.sort_by(|a, b| shape(b).0.cmp(&shape(a).0).then(a.name.cmp(b.name)));
    let (mut at, mut out, mut decl) = (0usize, Vec::new(), String::new());
    for p in &ps {
        let (align, size) = shape(p);
        at = at.next_multiple_of(align);
        out.push(draw::ShaderParam { name: p.name.to_string(), width: p.width, len: p.len, offset: at });
        let ty = match (p.len, p.width) {
            (0, 1) => "f32".to_string(),
            (0, w) => format!("vec{w}<f32>"),
            _ => format!("array<vec4<f32>, {}>", size / 4),
        };
        decl.push_str(&format!("{}: {ty}, ", p.field));
        at += size;
    }
    if at > draw::MAX_PARAMS {
        let names: Vec<&str> = ps.iter().map(|p| p.name).collect();
        return Err(format!(
            "parameters take {at} floats, more than {} ({}; an array element takes 4, a float array 4 per 4 floats)",
            draw::MAX_PARAMS,
            names.join(", ")
        ));
    }
    for i in at..draw::MAX_PARAMS {
        decl.push_str(&format!("ys_pad{i}: f32, "));
    }
    Ok((out, decl))
}

/// A shader from the game's `defshader` table, checked and ready to build.
pub struct ShaderSource {
    pub name: String,
    /// The 2D module, or why it doesn't validate (a shader that reads
    /// `world-pos` works on meshes only).
    pub wgsl: Result<String, String>,
    /// The module for meshes and billboards, or why it doesn't validate.
    pub wgsl3d: Result<String, String>,
    /// Its parameters, as the game names them in `params: {...}`.
    pub params: Arc<[draw::ShaderParam]>,
    /// It reads the 3D depth (`depth` or `world-at`), so a post pass with it
    /// needs the depth kept (`Gpu::begin_posts`).
    pub reads_depth: bool,
    /// The images it reads by name, by slot (`image("glow" uv)`).
    pub images: Vec<String>,
    /// It has a vertex part (`defshader-vertex`), which moves the vertices
    /// of the meshes it draws, so their bounds say nothing about where
    /// they show: its draws are never culled.
    pub warps: bool,
}

/// Turn the `defshader` table into WGSL modules. Shaders that failed to
/// convert or validate are left out and reported as messages.
pub fn compile_shaders(shaders: &serde_json::Value) -> (Vec<ShaderSource>, Vec<String>) {
    let (mut ok, mut problems) = (Vec::new(), Vec::new());
    let Some(map) = shaders.as_object() else { return (ok, problems) };
    for (name, info) in map {
        if let Some(e) = info.get("error").and_then(|v| v.as_str()) {
            problems.push(format!("shader {name}: {}", e.trim_end()));
            continue;
        }
        // `defshader-glsl`: a whole module from GLSL, for 2D only.
        if let Some(src) = info.get("glsl").and_then(|v| v.as_str()) {
            let channels: Vec<String> = info.get("channels").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
            match glsl::compile(src, &channels).and_then(|g| validate_wgsl(&g.wgsl).map(|()| g)) {
                Ok(g) => ok.push(ShaderSource {
                    name: name.clone(),
                    wgsl: Ok(g.wgsl),
                    wgsl3d: Err("it is a GLSL shader (defshader-glsl), which draws 2D shapes, posts and images, not meshes".to_string()),
                    params: g.params.into(),
                    reads_depth: false,
                    images: g.images,
                    warps: false,
                }),
                Err(e) => problems.push(format!("shader {name}:\n{}", e.trim_end())),
            }
            continue;
        }
        let mut list = info.get("params").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        let vertex = info.get("vertex");
        if let Some(e) = vertex.and_then(|v| v.get("error")).and_then(|v| v.as_str()) {
            problems.push(format!("shader {name}: vertex part: {}", e.trim_end()));
            continue;
        }
        // The vertex part shares the shader's parameters: one list, by name.
        if let Some(vlist) = vertex.and_then(|v| v.get("params")).and_then(|v| v.as_array())
            && let Err(e) = merge_params(&mut list, vlist) {
            problems.push(format!("shader {name}: {e}"));
            continue;
        }
        let (params, fields) = match layout_params(&list) {
            Ok(l) => l,
            Err(e) => {
                problems.push(format!("shader {name}: {e}"));
                continue;
            }
        };
        // A vertex part alone draws the mesh's own colours and texture.
        let body = info.get("wgsl").and_then(|v| v.as_str()).unwrap_or("  return in.color * textureSample(tex, samp, in.uv);\n");
        let vbody = vertex.and_then(|v| v.get("wgsl")).and_then(|v| v.as_str());
        let wgsl = shader_module_source(body, &fields);
        let wgsl3d = shader_module_source_3d(body, vbody, &fields);
        let two = match vbody {
            // Only meshes have vertices to move.
            Some(_) => Err("it has a vertex part (defshader-vertex), which moves a mesh's vertices".to_string()),
            None => validate_wgsl(&wgsl).map(|()| wgsl),
        };
        let three = validate_wgsl(&wgsl3d).map(|()| wgsl3d);
        match (two, three) {
            // Broken for both: the 2D message, as before meshes took shaders.
            (Err(e), Err(e3)) => problems.push(format!("shader {name}:\n{}", if vbody.is_some() { e3 } else { e })),
            (wgsl, wgsl3d) => {
                let reads_depth = body.contains("ys_depth(") || body.contains("ys_world_at(");
                let images = info.get("images").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
                ok.push(ShaderSource { name: name.clone(), wgsl, wgsl3d, params: params.into(), reads_depth, images, warps: vbody.is_some() })
            }
        }
    }
    (ok, problems)
}

/// Check WGSL with naga before handing it to wgpu (which panics on bad shaders).
fn validate_wgsl(src: &str) -> Result<(), String> {
    use wgpu::naga;
    let module = naga::front::wgsl::parse_str(src).map_err(|e| e.emit_to_string(src))?;
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .map(|_| ())
        .map_err(|e| e.emit_to_string(src))
}

struct Tex {
    bind: wgpu::BindGroup,
    w: f32,
    h: f32,
    /// Kept only for render targets (post-processing frames).
    texture: Option<wgpu::Texture>,
    /// A sprite's name, so its smooth copy can be made when first drawn
    /// with `filter: linear`.
    name: Option<String>,
    /// The smooth copy (mipmapped, linear sampler), made on first use;
    /// None inside when the file could not be read again. With its view,
    /// for `wrap`.
    smooth: Option<Option<(wgpu::BindGroup, wgpu::TextureView)>>,
    /// The image's own view (None for render targets), for `wrap`.
    view: Option<wgpu::TextureView>,
    /// Bind groups with a repeating sampler for meshes and billboards with
    /// `repeat`, made on first use: `wrap_index(linear, repeat)`.
    wrap: [Option<wgpu::BindGroup>; 6],
    /// What its alpha holds, for sorting 3D draws (`Gpu::see_through`).
    alpha: Alpha,
}

/// The alpha of an image: all opaque; only opaque and clear texels (the
/// clear ones are cut out, so a nearest-filtered draw is still opaque); or
/// texels in between, which blend.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Alpha {
    Opaque,
    Cutout,
    Soft,
}

impl Alpha {
    fn of(rgba: &[u8]) -> Alpha {
        let mut a = Alpha::Opaque;
        for px in rgba.chunks_exact(4) {
            match px[3] {
                255 => {}
                // The 3D shader discards alpha under 1% (2.55 of 255).
                0..=2 => a = Alpha::Cutout,
                _ => return Alpha::Soft,
            }
        }
        a
    }
}

/// Which of the six repeating samplers (and `Tex::wrap` slots): smooth or
/// not, times repeat x only, y only or both. None without repeat.
fn wrap_index(linear: bool, repeat: [bool; 2]) -> Option<usize> {
    let axes = repeat[0] as usize | (repeat[1] as usize) << 1;
    (axes > 0).then(|| linear as usize * 3 + axes - 1)
}

/// Rasterizes a CJK character that a font lacks, at an em size in pixels,
/// placed in its cell (`fonts::cell_advance`): an installed font on the
/// desktop, the browser's own fonts on the web (`set_font_fallback`).
pub type FontFallback = Box<dyn FnMut(char, f32) -> Option<fonts::Raster>>;

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// The format of the targets `render` draws into (the window's).
    pub format: wgpu::TextureFormat,
    /// The format every pipeline draws in, and so of every frame of its own
    /// (posts, layers, canvases, bloom): `format`, or HDR_FORMAT for a game
    /// with `hdr` (`set_hdr`).
    draw_format: wgpu::TextureFormat,
    /// Whether this device can draw and blend in HDR_FORMAT, and whether
    /// the game asked for it (`set_hdr`).
    hdr_ok: bool,
    hdr_wanted: bool,
    /// An `hdr` game's frame, drawn in HDR_FORMAT and then copied into the
    /// target clamped (`present`), with the pass that copies it.
    hdr_frame: Option<(Tex, wgpu::BindGroup)>,
    present_pipe: Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    /// The pass that stretches a canvas over another window (`show_canvas`).
    blit_pipe: Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    /// Index 0 is the built-in shader; the rest come from `defshader`.
    /// Each has one pipeline per blend mode (`draw::Blend::index`).
    pipelines: Vec<[wgpu::RenderPipeline; draw::Blend::ALL.len()]>,
    /// By shader id: the WGSL each of `pipelines` came from, so a pipeline
    /// for one of the renderer's own blends (`extra_pipelines`) can be made.
    pipeline_wgsl: Vec<String>,
    /// Pipelines for the blends commands can't name (`draw::Blend::Copy`,
    /// `Over`, `Plus`), by (shader id, blend), made when first drawn.
    extra_pipelines: HashMap<(u32, draw::Blend), wgpu::RenderPipeline>,
    pipeline_layout: wgpu::PipelineLayout,
    /// For shaders that read images by name: group 3 holds the normal map
    /// (or depth) and IMAGE_SLOTS images (`IMAGES`), and the pipelines'
    /// layout with it; with `clear_view`, what a slot with no image reads.
    image_layout: wgpu::BindGroupLayout,
    image_pipeline_layout: wgpu::PipelineLayout,
    clear_view: wgpu::TextureView,
    /// By shader id: the images a `defshader` reads (only those that read any).
    shader_images: HashMap<u32, Vec<String>>,
    params_layout: wgpu::BindGroupLayout,
    shader_names: HashMap<String, (u32, Arc<[draw::ShaderParam]>)>,
    /// By shader id: why it can't draw 2D (None: it can), and its module
    /// for meshes or why it has none (see `ShaderSource`).
    shaders3d: HashMap<u32, (Option<String>, Result<String, String>)>,
    /// Shader ids with a vertex part (`ShaderSource::warps`): their draws
    /// are never culled.
    warping: std::collections::HashSet<u32>,
    /// The game's shader table that `pipelines` was built from.
    shader_source: serde_json::Value,
    /// The game's particle systems (and its hosted games', scoped), for
    /// `{particles ...}` commands.
    particles: gay_particles::Library,
    /// The share of cosmetic particles drawn, 0..1 (`vfx-quality`).
    pub vfx_quality: f64,
    /// Work `{particles ...}` out on the GPU (src/particles_gpu.rs) where
    /// the shader can take the system, instead of on the CPU.
    pub gpu_particles: bool,
    /// The particle pipelines, made the first time a frame draws GPU particles.
    particle_gpu: Option<ParticleGpu>,
    uniform_layout: wgpu::BindGroupLayout,
    /// Seconds of game time, passed to shaders as `time`.
    pub time: f32,
    uniform: wgpu::Buffer,
    /// The frame's `light2d` lights (draw::MAX_LIGHTS slots), group 0 binding 1.
    lights: wgpu::Buffer,
    /// The lights' shadow map (SHADOW_FS), group 0 binding 2: SHADOW_W
    /// angles by draw::MAX_LIGHTS lights.
    shadow_map: wgpu::Texture,
    /// The shadow map's pass, made the first time a frame has occluders.
    shadow_gpu: Option<ShadowGpu>,
    uniform_bind: wgpu::BindGroup,
    tex_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    textures: Vec<Tex>,
    by_name: HashMap<String, Option<u32>>,
    /// Parsed `assets/<sheet>.atlas.json` files, or why one could not be read.
    atlases: HashMap<String, Result<HashMap<String, draw::Region>, String>>,
    assets: Mounts,
    fonts: HashMap<String, Option<FontArc>>,
    glyphs: GlyphAtlas,
    /// Draws the CJK characters a font lacks (`set_font_fallback`).
    fallback: Option<FontFallback>,
    /// Each font's fallback fonts, from the game's config (`fonts` entries
    /// like `{name: mono, fallback: [huninn]}`; `set_font_fallbacks`).
    font_fallbacks: fonts::Fallbacks,
    /// What the last `font-fallback` effect asked for (src/sysfont.rs), so
    /// the same one again doesn't look for the font again.
    pub font_fallback_key: String,
    /// Engine draw commands drawn over the game's view (the F1/F2 dev tools).
    pub hud: Vec<serde_json::Value>,
    /// The hosted games that `viewport` commands show (see src/host.rs).
    pub hosted: draw::Hosted,
    /// How the logical canvas is placed in the render target.
    pub scaling: Scaling,
    /// The game's `config: filter` is `linear`: sprites and tilemaps without
    /// a `filter:` of their own draw smoothly.
    pub linear: bool,
    /// Bilinear and trilinear (between mip levels), for `filter: linear`.
    linear_sampler: wgpu::Sampler,
    /// The samplers that repeat, for a 3D draw's `repeat` (`wrap_index`).
    wrap_samplers: Vec<wgpu::Sampler>,
    /// Offscreen frames for `post` passes (ping-pong), with their size.
    post_targets: Vec<Tex>,
    post_size: (u32, u32),
    /// The built-in passes' pipelines (BLOOM_SHADER + k), made the first
    /// time a view asks for bloom.
    builtin: Vec<[wgpu::RenderPipeline; draw::Blend::ALL.len()]>,
    /// Bloom's frames, made for a post size: down k then up k for each
    /// level (half, quarter, ... the size), with their sizes.
    bloom_targets: Vec<Tex>,
    bloom_sizes: Vec<(u32, u32)>,
    /// Frames for layers (`draw::Layer`) and the post passes inside them
    /// and inside canvases, taken in turn through a frame (`layer_next`,
    /// back to 0 at each `render`); one is made again when it is wanted at
    /// another size, and those a frame didn't take are let go after it.
    layer_pool: Vec<Tex>,
    layer_next: usize,
    /// `U`'s camera part for post passes (`post_cam`); set while a frame's
    /// or layer's posts run, the default camera otherwise.
    post_cam: [f32; POST_CAM_FLOATS],
    /// While a frame or layer whose posts read depth is drawn: which of its
    /// 3D scenes (by index) `copy_depth` keeps.
    keep_depth: Option<usize>,
    /// The kept depth, packed into an RGBA8 frame (DEPTH_TEXTURE), and the
    /// pass that packs it (made the first time a post reads depth).
    depth_copy: Option<Tex>,
    depth_copy_pipe: Option<(wgpu::RenderPipeline, wgpu::BindGroupLayout)>,
    /// The `defshader` shaders that read depth (`depth` or `world-at`).
    depth_shaders: std::collections::HashSet<u32>,
    /// The 3D pipeline, made the first time a view draws a mesh.
    three: Option<Three>,
    /// Uploaded meshes, and the id (or why not) for each name asked for.
    meshes: Vec<GpuMesh>,
    mesh_names: HashMap<String, Result<u32, String>>,
    /// Slots of meshes and sprites whose file was rewritten (`invalidate_assets`):
    /// the next load of the same name takes the slot over instead of growing.
    stale_meshes: HashMap<String, u32>,
    /// Names of meshes a game made (`mesh-make`): a file change keeps them.
    made_meshes: std::collections::HashSet<String>,
    /// The rig of each animated mesh (src/rig.rs), by mesh id.
    rigs: HashMap<u32, Arc<crate::mesh::rig::Rig>>,
    /// The image a mesh file colours itself with (`mesh_texture`), by mesh
    /// id: its image name and whether it may repeat.
    mesh_textures: HashMap<u32, (String, bool)>,
    /// Meshes posed by `anim` draws (`posed_mesh`), kept a frame so a pose
    /// drawn again is not skinned again, and their slots reused.
    posed: Vec<Posed>,
    stale_sprites: HashMap<String, u32>,
    /// Physical pixels per logical pixel in the last frame drawn, so picking
    /// lays out TTF text at the size already cached.
    last_scale: f32,
    /// GPU time per frame from timestamp queries; None when the device has
    /// none (WebGL2, some drivers).
    timer: Option<GpuTimer>,
    /// The view's `canvas` images by (scoped) name. One not drawn in a
    /// frame is dropped at its end, and its slot in `textures` goes to
    /// `spare_slots`.
    canvases: HashMap<String, Canvas>,
    /// Slots in `textures` that a dropped canvas or http image left (a 1x1
    /// stand-in in each), for the next ones.
    spare_slots: Vec<u32>,
    /// Images the game fetched over http (`"as" "image"`), by name: drawn
    /// like `assets/<name>.png` (uploaded on first use), kept over a code
    /// reload since no file brings them back, until `drop_image`. With a
    /// version, so a canvas drawn from one is drawn again when it changes.
    net_images: HashMap<String, (Arc<image::RgbaImage>, u64)>,
    /// The version the next http image gets.
    image_version: u64,
    /// The canvases being drawn now (outermost first), each with the
    /// canvases it has drawn from so far: one can't draw itself.
    drawing_canvases: Vec<(String, Vec<(String, u64)>)>,
    /// While a canvas is drawn: its background, which `draw_batches` clears
    /// the target to (no letterbox, clear stays clear).
    canvas_clear: Option<[f32; 4]>,
    /// The frame shows what is behind the window where it is clear
    /// (`transparent` in the config): the letterbox is cleared to nothing
    /// instead of black, and the frame keeps premultiplied alpha.
    pub transparent: bool,
    /// A frame is being drawn (`render`).
    in_frame: bool,
    /// How many times a canvas was drawn (not found fresh), all told.
    pub canvas_draws: u64,
}

/// A `canvas` image (`draw::Builder::canvas`): its slot in `Gpu::textures`,
/// its size, the hash of what it holds, whether this frame drew it, which
/// drawing it holds (`version`), and the canvases (name, version) it drew
/// from: it is drawn again when one of those changes, too.
struct Canvas {
    id: u32,
    size: (u32, u32),
    key: u64,
    seen: bool,
    version: u64,
    deps: Vec<(String, u64)>,
}

/// Frame timing on the GPU with timestamp queries. Each render pass of a
/// frame writes a pair of timestamps (start, end); a frame's GPU time is the
/// sum of its passes, so time the GPU sat idle between submits isn't
/// counted. The pairs are resolved into a buffer at the end of the frame and
/// read back without waiting: a frame's numbers arrive a frame or two later.
struct GpuTimer {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    /// Readback buffers in turn, so a frame never waits on the GPU.
    reads: Vec<Readback>,
    /// Nanoseconds per timestamp tick.
    period: f64,
    /// Queries this frame has used so far.
    used: std::cell::Cell<u32>,
    /// The latest frame's GPU ms, and the sum and count since the last take.
    last: Option<f64>,
    total_ms: f64,
    frames: u64,
}

struct Readback {
    buf: wgpu::Buffer,
    /// Queries copied into it.
    count: u32,
    /// FREE, PENDING (map asked for) or MAPPED, set by the map callback.
    state: std::sync::Arc<std::sync::atomic::AtomicU8>,
}

/// Timestamp pairs a frame can have: one per render pass (the 2D passes,
/// a pass per 3D scene, one per `post` shader). Passes past this go untimed.
const TIMER_PASSES: u32 = 64;
const TIMER_READS: usize = 3;
const FREE: u8 = 0;
const PENDING: u8 = 1;
const MAPPED: u8 = 2;

impl GpuTimer {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<GpuTimer> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let n = TIMER_PASSES * 2;
        let bytes = n as u64 * 8;
        let set = device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("gpu timer"), ty: wgpu::QueryType::Timestamp, count: n });
        let resolve = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu timer resolve"),
            size: bytes,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let reads = (0..TIMER_READS)
            .map(|_| Readback {
                buf: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("gpu timer read"),
                    size: bytes,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                }),
                count: 0,
                state: Default::default(),
            })
            .collect();
        Some(GpuTimer {
            set,
            resolve,
            reads,
            period: queue.get_timestamp_period() as f64,
            used: Default::default(),
            last: None,
            total_ms: 0.0,
            frames: 0,
        })
    }

    /// A new frame: take in the timings that came back since the last one.
    fn begin(&mut self, device: &wgpu::Device) {
        self.used.set(0);
        self.collect(device);
    }

    fn pass(&self) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        let i = self.used.get();
        if i + 2 > TIMER_PASSES * 2 {
            return None;
        }
        self.used.set(i + 2);
        Some(wgpu::RenderPassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: Some(i),
            end_of_pass_write_index: Some(i + 1),
        })
    }

    /// Read the frames whose timings are back. Never waits (on the web the
    /// browser runs the callbacks; natively a poll does).
    fn collect(&mut self, device: &wgpu::Device) {
        use std::sync::atomic::Ordering;
        let _ = device.poll(wgpu::PollType::Poll);
        for r in &mut self.reads {
            if r.state.load(Ordering::Acquire) != MAPPED {
                continue;
            }
            let ticks = {
                let slice = r.buf.slice(..r.count as u64 * 8);
                match slice.get_mapped_range() {
                    Ok(data) => {
                        let stamps: &[u64] = bytemuck::cast_slice(&data);
                        Some(stamps.chunks_exact(2).map(|p| p[1].saturating_sub(p[0])).sum::<u64>())
                    }
                    Err(_) => None,
                }
            };
            r.buf.unmap();
            r.state.store(FREE, Ordering::Release);
            if let Some(ticks) = ticks {
                let ms = ticks as f64 * self.period / 1e6;
                self.last = Some(ms);
                self.total_ms += ms;
                self.frames += 1;
            }
        }
    }

    /// The frame's passes are submitted: resolve their timestamps and ask
    /// for them back. When every readback is still in flight (the GPU is
    /// frames behind), this frame goes untimed.
    fn end(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        use std::sync::atomic::Ordering;
        let used = self.used.get();
        if used == 0 {
            return;
        }
        let Some(r) = self.reads.iter_mut().find(|r| r.state.load(Ordering::Acquire) == FREE) else {
            return;
        };
        let bytes = used as u64 * 8;
        let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("gpu timer") });
        enc.resolve_query_set(&self.set, 0..used, &self.resolve, 0);
        enc.copy_buffer_to_buffer(&self.resolve, 0, &r.buf, 0, bytes);
        queue.submit([enc.finish()]);
        r.count = used;
        r.state.store(PENDING, Ordering::Release);
        let state = r.state.clone();
        r.buf.slice(..bytes).map_async(wgpu::MapMode::Read, move |res| {
            state.store(if res.is_ok() { MAPPED } else { FREE }, Ordering::Release);
        });
    }
}

/// Whether the adapter rasterises on the CPU (lavapipe, llvmpipe,
/// SwiftShader). Browsers don't always say so in the device type (WebGPU
/// reports only "fallback adapter"), so the name counts too.
pub fn software_adapter(info: &wgpu::AdapterInfo) -> bool {
    let name = info.name.to_lowercase();
    info.device_type == wgpu::DeviceType::Cpu || ["swiftshader", "llvmpipe", "lavapipe"].iter().any(|s| name.contains(s))
}

/// Whether `{particles ...}` is worked out on the GPU: yes on a real GPU. A
/// software adapter runs the vertex shader on the CPU, where the CPU
/// evaluator is faster. `GAY_PARTICLES=cpu|gpu` decides instead.
fn gpu_particles_default(adapter: &wgpu::Adapter) -> bool {
    match std::env::var("GAY_PARTICLES").as_deref() {
        Ok("cpu") => false,
        Ok("gpu") => true,
        _ => !software_adapter(&adapter.get_info()),
    }
}

/// The shadow map's pass (SHADOW_FS): its pipeline, its bind group (the
/// lights and the edges) and the occluder edge texture it reads.
struct ShadowGpu {
    pipeline: wgpu::RenderPipeline,
    bind: wgpu::BindGroup,
    edges: wgpu::Texture,
}

/// What drawing GPU particles needs (src/particles_gpu.rs).
struct ParticleGpu {
    pipelines: [wgpu::RenderPipeline; draw::Blend::ALL.len()],
    layout: wgpu::BindGroupLayout,
    indices: wgpu::Buffer,
    /// The programs' uniform buffer, kept between frames and grown when a
    /// frame needs more slots, with its bind group and size in bytes.
    programs: Option<(wgpu::Buffer, wgpu::BindGroup, u64)>,
}

struct Three {
    /// One per blend mode (`draw::Blend::index`).
    pipelines: [wgpu::RenderPipeline; 2],
    /// For `defshader` shaders on meshes: the 3D groups plus the shader's
    /// params (group 2, as in 2D), and each shader's pipelines (by its id),
    /// made the first time a frame draws with it.
    shader_layout: wgpu::PipelineLayout,
    shaders: HashMap<u32, [wgpu::RenderPipeline; 2]>,
    /// Each scene gets its own uniforms (camera and light), since a frame
    /// may draw several.
    layout: wgpu::BindGroupLayout,
    depth: Option<(wgpu::TextureView, (u32, u32))>,
    /// The sun's shadow map and its size (made when a scene first asks for
    /// one), a one-texel map bound when it doesn't, the sampler that
    /// compares against them, and the depth-only pipeline and its layout.
    shadow: Option<(wgpu::TextureView, u32)>,
    no_shadow: wgpu::TextureView,
    shadow_samp: wgpu::Sampler,
    shadow_pipe: wgpu::RenderPipeline,
    shadow_layout: wgpu::BindGroupLayout,
}

/// A mesh slot holding a rig's pose (`Gpu::posed_mesh`).
struct Posed {
    /// The animated mesh it poses (None: free) and the pose: per layer the
    /// clip, and the bits of its time and weight.
    base: Option<u32>,
    key: Vec<(usize, u32, u32)>,
    /// Its slot in `meshes`.
    id: u32,
    /// Drawn this frame: not to be posed again until the next.
    used: bool,
}

struct GpuMesh {
    /// None for a mesh without triangles.
    buffers: Option<(wgpu::Buffer, wgpu::Buffer)>,
    count: u32,
    /// Model-space (min, max), for picking and culling.
    bounds: ([f32; 3], [f32; 3]),
    /// A vertex colour has alpha under 1: it blends with what is behind.
    see_through: bool,
}

impl GpuMesh {
    fn empty() -> GpuMesh {
        GpuMesh { buffers: None, count: 0, bounds: ([0.0; 3], [0.0; 3]), see_through: false }
    }
}

/// Per-mesh-draw data, read as instance attributes: the model matrix, the
/// normal matrix (w of its first column: unlit; of the second and third:
/// the uv offset, so no attribute is added for it: WebGL2 allows 16), and
/// the tint.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Instance {
    model: [f32; 16],
    normal: [[f32; 4]; 3],
    tint: [f32; 4],
    /// u offset, v offset, u scale, v scale: the part of the texture the uvs span.
    uv_rect: [f32; 4],
}

const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24Plus;

/// Floats in the 3D shader's uniforms (`U3`): a mat4, six vec4s,
/// `MAX_POINT_LIGHTS` lights of two vec4s each, the size and time, then the
/// sun's shadow map: its matrix and two vec4s (528 bytes).
const U3_FLOATS: usize = 16 + 6 * 4 + crate::mesh::MAX_POINT_LIGHTS * 8 + 4 + U3_SHADOW;
const U3_SHADOW: usize = 16 + 8;

/// The sun's shadow map: depth only, drawn from the sun.
const SHADOW_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// The shadow pass: meshes into the sun's depth map, through its matrix.
const SHADOW_3D: &str = r#"
struct S { vp: mat4x4<f32> };
@group(0) @binding(0) var<uniform> s: S;
@vertex fn vs(
    @location(0) pos: vec3<f32>,
    @location(3) m0: vec4<f32>, @location(4) m1: vec4<f32>, @location(5) m2: vec4<f32>, @location(6) m3: vec4<f32>,
) -> @builtin(position) vec4<f32> {
    return s.vp * mat4x4<f32>(m0, m1, m2, m3) * vec4<f32>(pos, 1.0);
}
@fragment fn fs() {}
"#;

/// The 3D pass's uniforms, vertex shader and lighting, shared by the
/// built-in fragment shader (`SHADER_3D`) and `defshader` ones on meshes
/// (`shader_module_source_3d`).
const COMMON_3D: &str = r#"
// Point lights (mesh::PointLight): pos_range: x y z range, color: linear rgb.
struct PointLight { pos_range: vec4<f32>, color: vec4<f32> };
// sun_dir: xyz and (w) 1 for an editor's full-bright face shading;
// eye: the camera's position and (w) how many point lights there are;
// fog_color: rgb and (w) 1 with fog; fog_range: near, far, and the
// viewport's cut-y (z) with (w) 1 when it cuts (draw::View3d, editors only).
struct U3 {
    view_proj: mat4x4<f32>, sun_dir: vec4<f32>, sun_color: vec4<f32>, ambient: vec4<f32>,
    eye: vec4<f32>, fog_color: vec4<f32>, fog_range: vec4<f32>, points: array<PointLight, 8>,
    // The canvas size and game time, as `defshader` shaders read them.
    size: vec2<f32>, time: f32, _pad3: f32,
    // The sun's shadow map (mesh::sun_shadow_view): world -> its clip space;
    // shadow: (x) 1 when on, (y) a texel in uv, (z) the blur in texels, (w) the
    // depth bias; shadow2: (x) how far a point moves along its normal before
    // the lookup, in world units.
    light_vp: mat4x4<f32>, shadow: vec4<f32>, shadow2: vec4<f32>,
};
@group(0) @binding(0) var<uniform> u: U3;
@group(0) @binding(1) var shadow_map: texture_depth_2d;
@group(0) @binding(2) var shadow_samp: sampler_comparison;
@group(1) @binding(0) var tex: texture_2d<f32>;
@group(1) @binding(1) var samp: sampler;

struct VOut { @builtin(position) pos: vec4<f32>, @location(0) normal: vec3<f32>, @location(1) color: vec4<f32>, @location(2) unlit: f32, @location(3) uv: vec2<f32>, @location(4) world: vec3<f32>, @location(5) xy: vec2<f32>, @location(6) clip: vec4<f32> };

// Where a clip position is on the canvas, in logical pixels (a shader's
// `xy`).
fn ys_xy(clip: vec4<f32>) -> vec2<f32> {
    let ndc = clip.xy / clip.w;
    return vec2<f32>((ndc.x * 0.5 + 0.5) * u.size.x, (0.5 - ndc.y * 0.5) * u.size.y);
}
"#;

/// The 3D pass's vertex shader.
const VS_3D: &str = r#"
@vertex fn vs(
    @location(0) pos: vec3<f32>, @location(1) normal: vec3<f32>, @location(2) color: vec4<f32>, @location(11) uv: vec2<f32>,
    @location(3) m0: vec4<f32>, @location(4) m1: vec4<f32>, @location(5) m2: vec4<f32>, @location(6) m3: vec4<f32>,
    @location(7) n0: vec4<f32>, @location(8) n1: vec4<f32>, @location(9) n2: vec4<f32>, @location(10) tint: vec4<f32>, @location(12) uv_rect: vec4<f32>,
) -> VOut {
    var o: VOut;
    // (view_proj * model) * pos, as before point lights and fog: the same
    // pixels for scenes without them.
    o.pos = u.view_proj * mat4x4<f32>(m0, m1, m2, m3) * vec4<f32>(pos, 1.0);
    let world = mat4x4<f32>(m0, m1, m2, m3) * vec4<f32>(pos, 1.0);
    o.world = world.xyz / world.w;
    o.normal = mat3x3<f32>(n0.xyz, n1.xyz, n2.xyz) * normal;
    o.color = color * tint;
    o.unlit = n0.w;
    // `offset` moves the uvs before the region places them; `repeat` is
    // the sampler's address mode.
    o.uv = uv_rect.xy + (uv + vec2<f32>(n1.w, n2.w)) * uv_rect.zw;
    // Where on the canvas, in logical pixels (a shader's `xy`): ys_xy
    // divides the clip position per pixel, since dividing it here and
    // interpolating the result bends across a surface seen at an angle.
    o.clip = o.pos;
    o.xy = ys_xy(o.pos);
    return o;
}
"#;

/// The vertex shader of a `defshader` with a vertex part: as `VS_3D`, but
/// the world position goes through the game's `ys_vertex` first.
const VS_3D_WARP: &str = r#"
@vertex fn vs(
    @location(0) pos: vec3<f32>, @location(1) normal: vec3<f32>, @location(2) color: vec4<f32>, @location(11) uv: vec2<f32>,
    @location(3) m0: vec4<f32>, @location(4) m1: vec4<f32>, @location(5) m2: vec4<f32>, @location(6) m3: vec4<f32>,
    @location(7) n0: vec4<f32>, @location(8) n1: vec4<f32>, @location(9) n2: vec4<f32>, @location(10) tint: vec4<f32>, @location(12) uv_rect: vec4<f32>,
) -> VOut {
    var o: VOut;
    let w0 = mat4x4<f32>(m0, m1, m2, m3) * vec4<f32>(pos, 1.0);
    o.world = ys_vertex(w0.xyz / w0.w);
    o.pos = u.view_proj * vec4<f32>(o.world, 1.0);
    o.normal = mat3x3<f32>(n0.xyz, n1.xyz, n2.xyz) * normal;
    o.color = color * tint;
    o.unlit = n0.w;
    o.uv = uv_rect.xy + (uv + vec2<f32>(n1.w, n2.w)) * uv_rect.zw;
    o.clip = o.pos;
    o.xy = ys_xy(o.pos);
    return o;
}

"#;

/// Lighting, cut-out and fog, shared by the 3D fragment shaders.
const FINISH_3D: &str = r#"
// How much sun reaches a point (1: all, 0: in shadow): 3 x 3 looks into the
// shadow map, each filtered by the sampler, `shadow.z` texels apart; fading
// to none at the map's edge.
fn ys_sunlit(world: vec3<f32>, n: vec3<f32>) -> f32 {
    if (u.shadow.x < 0.5) { return 1.0; }
    let p = u.light_vp * vec4<f32>(world + n * u.shadow2.x, 1.0);
    let ndc = p.xyz / p.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    let edge = max(abs(ndc.x), abs(ndc.y));
    if (edge >= 1.0 || ndc.z <= 0.0 || ndc.z >= 1.0) { return 1.0; }
    let d = ndc.z - u.shadow.w;
    let step = u.shadow.y * max(u.shadow.z, 0.0) * 0.5;
    var sum = 0.0;
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            sum = sum + textureSampleCompareLevel(shadow_map, shadow_samp, uv + vec2<f32>(f32(x), f32(y)) * step, d);
        }
    }
    return mix(sum / 9.0, 1.0, smoothstep(0.85, 1.0, edge));
}

// Light, cut out and fog the surface colour `c` (vertex colour times tint
// times texture, or what a shader made of them).
fn ys_finish3(i: VOut, c: vec4<f32>) -> vec4<f32> {
    // An editor's cut-y: nothing above it. Off, no pixel changes.
    if (u.fog_range.w > 0.5 && i.world.y > u.fog_range.z) { discard; }
    let n = normalize(i.normal);
    let facing = max(dot(n, -u.sun_dir.xyz), 0.0);
    var lit = u.ambient.rgb + u.sun_color.rgb * facing * select(1.0, ys_sunlit(i.world, n), facing > 0.0);
    if (u.sun_dir.w > 0.5) {
        // An editor's full bright (draw::View3d): a grey for each way a face
        // turns (up lightest, then x, z, down), so a box's sides differ, and
        // lighter higher up, so a box's top stands out from the floor.
        let s = n * n;
        let face = s.x * 0.55 + s.z * 0.38 + s.y * select(0.3, 0.88, n.y > 0.0);
        lit = vec3<f32>(face * clamp(0.75 + 0.15 * i.world.y, 0.5, 1.0));
    }
    // Point lights: (1 - d / range)^2, times how much the surface faces it.
    let count = u32(u.eye.w);
    for (var k = 0u; k < count; k = k + 1u) {
        let p = u.points[k];
        let to = p.pos_range.xyz - i.world;
        let d = length(to);
        let fall = max(1.0 - d / p.pos_range.w, 0.0);
        lit = lit + p.color.rgb * (fall * fall * max(dot(n, to / max(d, 1e-6)), 0.0));
    }
    let light = mix(lit, vec3<f32>(1.0), i.unlit);
    // Cut out clear texels so they leave the depth buffer alone.
    if (c.a < 0.01) { discard; }
    var rgb = c.rgb * light;
    // Fog by distance from the camera, over lit and unlit alike.
    if (u.fog_color.w > 0.5) {
        let f = clamp((distance(i.world, u.eye.xyz) - u.fog_range.x) / (u.fog_range.y - u.fog_range.x), 0.0, 1.0);
        rgb = mix(rgb, u.fog_color.rgb, f);
    }
    return vec4<f32>(rgb, c.a);
}
"#;

const DEFAULT_FS_3D: &str = r#"
@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    return ys_finish3(i, i.color * textureSample(tex, samp, i.uv));
}
"#;

/// A `defshader` shader on meshes: its colour, then the scene's light and
/// fog, as the built-in shader does with the texture's. With a vertex part
/// (`vertex`, the body of `ys_vertex`), its vertex shader moves vertices.
fn shader_module_source_3d(body: &str, vertex: Option<&str>, fields: &str) -> String {
    // `cam-pos` compiles to `u.cam_pos`, which only posts' `U` has; a mesh's
    // camera is `u.eye`.
    let body = body.replace("u.cam_pos", "u.eye");
    let vs = match vertex {
        Some(v) => format!("fn ys_vertex(ys_wpos: vec3<f32>) -> vec3<f32> {{\n{v}}}\n{VS_3D_WARP}"),
        None => VS_3D.to_string(),
    };
    format!(
        "{COMMON_3D}struct YsParams {{ {fields}ys_ambient: vec4<f32>, ys_lit: vec4<f32>, }};\n\
         @group(2) @binding(0) var<uniform> ys_params: YsParams;\n\
         {vs}{FINISH_3D}\
         fn ys_shader(in: VOut) -> vec4<f32> {{\n{body}}}\n\
         @fragment fn fs(i: VOut) -> @location(0) vec4<f32> {{\n    var j = i;\n    j.xy = ys_xy(i.clip);\n    return ys_finish3(i, ys_shader(j));\n}}\n"
    )
}

/// Texture ids from here on name `post_targets`, not `textures`.
const POST_TEXTURE: u32 = 0xFFFF_0000;
/// Past POST_TEXTURE, ids from here on name `bloom_targets`.
const BLOOM_TEXTURE: u32 = 16;
/// Past POST_TEXTURE, ids from here on name `layer_pool` (and from
/// draw::LAYER_TEXTURE on, layers not yet drawn).
const LAYER_POOL: u32 = 0x1000;
/// Past POST_TEXTURE, this id names `depth_copy`.
const DEPTH_TEXTURE: u32 = 0x0F00;
const _: () = assert!(draw::LAYER_TEXTURE > POST_TEXTURE + LAYER_POOL && draw::LAYER_TEXTURE < BLOOM_SHADER);

/// Floats in COMMON's `U`: size, time, pad, then the post camera
/// (`post_cam`: two mat4s and two vec4s).
const U_FLOATS: usize = 4 + POST_CAM_FLOATS;
const POST_CAM_FLOATS: usize = 16 + 16 + 4 + 4;

/// `U`'s camera part for a post pass over 3D drawn by `camera` through
/// `vp` (its view-projection on the canvas, `Scene3d::view_proj`).
fn post_cam(camera: &crate::mesh::Camera, vp: &crate::mesh::Mat4) -> [f32; POST_CAM_FLOATS] {
    let mut out = [0.0; POST_CAM_FLOATS];
    out[..16].copy_from_slice(vp);
    out[16..32].copy_from_slice(&invert4(vp).unwrap_or(crate::mesh::IDENTITY));
    out[32..35].copy_from_slice(&camera.pos);
    out[35] = 1.0;
    let d = [camera.target[0] - camera.pos[0], camera.target[1] - camera.pos[1], camera.target[2] - camera.pos[2]];
    let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt().max(1e-6);
    out[36..39].copy_from_slice(&[d[0] / len, d[1] / len, d[2] / len]);
    out[39] = camera.far;
    out
}

/// `post_cam` of the default camera over a square canvas, for passes
/// with no 3D under them.
fn default_post_cam() -> [f32; POST_CAM_FLOATS] {
    let c = crate::mesh::Camera::default();
    post_cam(&c, &c.view_proj(1.0))
}

/// The inverse of a column-major 4x4 matrix, None when it has none.
fn invert4(m: &crate::mesh::Mat4) -> Option<crate::mesh::Mat4> {
    let a = |r: usize, c: usize| m[c * 4 + r] as f64;
    let mut inv = [0.0f64; 16];
    // Cofactors, transposed (the adjugate), in column-major order.
    for c in 0..4 {
        for r in 0..4 {
            let rows: Vec<usize> = (0..4).filter(|&k| k != c).collect();
            let cols: Vec<usize> = (0..4).filter(|&k| k != r).collect();
            let e = |i: usize, j: usize| a(rows[i], cols[j]);
            let det3 = e(0, 0) * (e(1, 1) * e(2, 2) - e(1, 2) * e(2, 1)) - e(0, 1) * (e(1, 0) * e(2, 2) - e(1, 2) * e(2, 0))
                + e(0, 2) * (e(1, 0) * e(2, 1) - e(1, 1) * e(2, 0));
            inv[c * 4 + r] = if (r + c) % 2 == 0 { det3 } else { -det3 };
        }
    }
    let det: f64 = (0..4).map(|k| a(0, k) * inv[k]).sum();
    if det.abs() < 1e-30 {
        return None;
    }
    Some(inv.map(|x| (x / det) as f32))
}

/// Texture 2 holds TTF glyphs, packed in shelves as they are first drawn.
const GLYPH_TEXTURE: u32 = 2;
const GLYPH_ATLAS: u32 = 1024;

#[derive(Default)]
struct GlyphAtlas {
    texture: Option<wgpu::Texture>,
    /// (font, em size in quarter pixels, char, outline in quarter pixels)
    /// -> advance per em and image.
    cache: HashMap<(String, u32, char, u32), (f32, Option<GlyphImage>)>,
    /// Shelf packer: next free x, top of the current shelf, its height.
    x: u32,
    y: u32,
    row: u32,
}

impl GlyphAtlas {
    fn clear(&mut self) {
        self.cache.clear();
        (self.x, self.y, self.row) = (0, 0, 0);
    }

    /// Room for a w x h glyph (1px apart). When the atlas is full it starts
    /// over, so glyphs already drawn this frame may show the wrong image
    /// for one frame.
    fn place(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if w + 1 > GLYPH_ATLAS || h + 1 > GLYPH_ATLAS {
            return None;
        }
        if self.x + w + 1 > GLYPH_ATLAS {
            (self.x, self.y, self.row) = (0, self.y + self.row, 0);
        }
        if self.y + h + 1 > GLYPH_ATLAS {
            eprintln!("glyph atlas full; starting over");
            self.clear();
        }
        let at = (self.x, self.y);
        self.x += w + 1;
        self.row = self.row.max(h + 1);
        Some(at)
    }
}

pub use crate::draw::Scaling;

/// Where in the target the logical canvas is drawn: [x y w h] in target pixels.
pub fn viewport(target: (u32, u32), logical: (u32, u32), mode: Scaling) -> [f32; 4] {
    let (tw, th) = (target.0 as f32, target.1 as f32);
    let (lw, lh) = (logical.0.max(1) as f32, logical.1.max(1) as f32);
    let fit = (tw / lw).min(th / lh);
    let s = match mode {
        Scaling::Stretch => return [0.0, 0.0, tw, th],
        Scaling::Integer if fit >= 1.0 => fit.floor(),
        _ => fit,
    };
    let (w, h) = (lw * s, lh * s);
    let (x, y) = ((tw - w) / 2.0, (th - h) / 2.0);
    if mode == Scaling::Integer {
        // Whole-pixel offsets keep every canvas pixel the same size on screen.
        return [x.floor(), y.floor(), w, h];
    }
    [x, y, w, h]
}

/// The logical canvas for a resizable game: the window divided by a whole
/// zoom in integer mode (the configured size is then the least it shows),
/// else by the display's scale factor.
pub fn resized_logical(window: (u32, u32), config: (u32, u32), mode: Scaling, scale_factor: f64) -> (u32, u32) {
    let k = match mode {
        Scaling::Integer => {
            let fit = (window.0 as f64 / config.0.max(1) as f64).min(window.1 as f64 / config.1.max(1) as f64);
            fit.floor().max(1.0)
        }
        _ => scale_factor.max(0.01),
    };
    (((window.0 as f64 / k).floor() as u32).max(1), ((window.1 as f64 / k).floor() as u32).max(1))
}

impl Gpu {
    pub async fn new(
        instance: &wgpu::Instance,
        surface: Option<&wgpu::Surface<'static>>,
        format: Option<wgpu::TextureFormat>,
        assets: impl Assets + 'static,
    ) -> Result<(Gpu, wgpu::Adapter)> {
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::default(),
                force_fallback_adapter: false,
                compatible_surface: surface,
                ..Default::default()
            })
            .await
            .context("no GPU adapter found")?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("gay-engine"),
                required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
                // GPU timing, where the adapter can (desktop and WebGPU, not WebGL2).
                required_features: adapter.features() & wgpu::Features::TIMESTAMP_QUERY,
                ..Default::default()
            })
            .await?;
        let format = match (format, surface) {
            (Some(f), _) => f,
            (None, Some(s)) => {
                let caps = s.get_capabilities(&adapter);
                caps.formats.iter().copied().find(|f| f.is_srgb()).unwrap_or(caps.formats[0])
            }
            (None, None) => wgpu::TextureFormat::Rgba8UnormSrgb,
        };

        let uniform_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // The frame's 2D lights.
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(LIGHTS_SIZE),
                    },
                    count: None,
                },
                // Their shadow map.
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        // Vertex too: a mesh shader's vertex part reads its parameters.
        let params_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: wgpu::BufferSize::new(PARAMS_SIZE),
                },
                count: None,
            }],
        });
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            // Group 3: a lit batch's normal map, bound like a texture.
            bind_group_layouts: &[Some(&uniform_layout), Some(&tex_layout), Some(&params_layout), Some(&tex_layout)],
            ..Default::default()
        });
        let image_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("images"),
            entries: &[0u32, 1, 2, 3, 4, 5, 6].map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: if binding == 1 || binding == 6 {
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)
                } else {
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    }
                },
                count: None,
            }),
        });
        let image_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("images"),
            bind_group_layouts: &[Some(&uniform_layout), Some(&tex_layout), Some(&params_layout), Some(&image_layout)],
            ..Default::default()
        });
        let clear_view = device
            .create_texture_with_data(
                &queue,
                &wgpu::TextureDescriptor {
                    label: Some("clear"),
                    size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &[0; 4],
            )
            .create_view(&Default::default());
        let default_wgsl = format!("{}{DEFAULT_FS}", common());
        let pipeline = make_pipelines(&device, &layout, format, &default_wgsl);
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (U_FLOATS * 4) as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let lights = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("lights"),
            size: LIGHTS_SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadow_map = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow map"),
            size: wgpu::Extent3d { width: SHADOW_W, height: draw::MAX_LIGHTS as u32, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let shadow_view = shadow_map.create_view(&Default::default());
        let uniform_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &uniform_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: lights.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&shadow_view) },
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let linear_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let wrap_samplers = (0..6)
            .map(|i| {
                let filter = if i >= 3 { wgpu::FilterMode::Linear } else { wgpu::FilterMode::Nearest };
                let axes = i % 3 + 1;
                let mode = |bit: usize| if axes & bit != 0 { wgpu::AddressMode::Repeat } else { wgpu::AddressMode::ClampToEdge };
                device.create_sampler(&wgpu::SamplerDescriptor {
                    label: Some("repeat"),
                    address_mode_u: mode(1),
                    address_mode_v: mode(2),
                    mag_filter: filter,
                    min_filter: filter,
                    mipmap_filter: if i >= 3 { wgpu::MipmapFilterMode::Linear } else { wgpu::MipmapFilterMode::Nearest },
                    ..Default::default()
                })
            })
            .collect();
        let hdr = adapter.get_texture_format_features(HDR_FORMAT);
        let hdr_ok = hdr.allowed_usages.contains(wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING)
            && hdr.flags.contains(wgpu::TextureFormatFeatureFlags::BLENDABLE | wgpu::TextureFormatFeatureFlags::FILTERABLE);
        let mut gpu = Gpu {
            device,
            queue,
            format,
            draw_format: format,
            hdr_ok,
            hdr_wanted: false,
            hdr_frame: None,
            present_pipe: None,
            blit_pipe: None,
            pipelines: vec![pipeline],
            pipeline_wgsl: vec![default_wgsl],
            extra_pipelines: HashMap::new(),
            pipeline_layout: layout,
            image_layout,
            image_pipeline_layout,
            clear_view,
            shader_images: HashMap::new(),
            params_layout,
            shader_names: HashMap::new(),
            shaders3d: HashMap::new(),
            warping: Default::default(),
            shader_source: serde_json::Value::Null,
            particles: gay_particles::Library::new(),
            vfx_quality: 1.0,
            gpu_particles: gpu_particles_default(&adapter),
            particle_gpu: None,
            uniform_layout,
            time: 0.0,
            uniform,
            lights,
            shadow_map,
            shadow_gpu: None,
            uniform_bind,
            tex_layout,
            sampler,
            textures: Vec::new(),
            by_name: HashMap::new(),
            atlases: HashMap::new(),
            assets: Mounts { own: Box::new(assets), hosted: HashMap::new() },
            fonts: HashMap::new(),
            glyphs: GlyphAtlas::default(),
            fallback: None,
            font_fallbacks: fonts::Fallbacks::new(),
            font_fallback_key: String::new(),
            hud: Vec::new(),
            hosted: HashMap::new(),
            scaling: Scaling::Fit,
            linear: false,
            linear_sampler,
            wrap_samplers,
            post_targets: Vec::new(),
            post_size: (0, 0),
            layer_pool: Vec::new(),
            layer_next: 0,
            post_cam: default_post_cam(),
            keep_depth: None,
            depth_copy: None,
            depth_copy_pipe: None,
            depth_shaders: Default::default(),
            builtin: Vec::new(),
            bloom_targets: Vec::new(),
            bloom_sizes: Vec::new(),
            three: None,
            meshes: Vec::new(),
            mesh_names: HashMap::new(),
            stale_meshes: HashMap::new(),
            made_meshes: Default::default(),
            rigs: HashMap::new(),
            mesh_textures: HashMap::new(),
            posed: Vec::new(),
            stale_sprites: HashMap::new(),
            last_scale: 1.0,
            timer: None,
            canvases: HashMap::new(),
            spare_slots: Vec::new(),
            net_images: HashMap::new(),
            image_version: 0,
            drawing_canvases: Vec::new(),
            canvas_clear: None,
            transparent: false,
            canvas_draws: 0,
            in_frame: false,
        };
        gpu.timer = GpuTimer::new(&gpu.device, &gpu.queue);
        gpu.add_texture(draw::ATLAS_W, draw::ATLAS_H, &draw::font_atlas());
        // Texture 1: plain white, what `sample` sees on untextured shapes.
        gpu.add_texture(1, 1, &[255; 4]);
        // Texture 2: TTF glyphs, filled in as text is drawn.
        let n = GLYPH_ATLAS;
        let (id, tex) = gpu.make_texture(n, n, &vec![0; (n * n * 4) as usize], wgpu::TextureUsages::COPY_DST);
        debug_assert_eq!(id, GLYPH_TEXTURE);
        gpu.glyphs.texture = Some(tex);
        Ok((gpu, adapter))
    }

    fn add_texture(&mut self, w: u32, h: u32, rgba: &[u8]) -> u32 {
        self.make_texture(w, h, rgba, wgpu::TextureUsages::empty()).0
    }

    fn make_texture(&mut self, w: u32, h: u32, rgba: &[u8], usage: wgpu::TextureUsages) -> (u32, wgpu::Texture) {
        let size = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
        let texture = self.device.create_texture_with_data(
            &self.queue,
            &wgpu::TextureDescriptor {
                label: None,
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | usage,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            rgba,
        );
        let view = texture.create_view(&Default::default());
        let bind = self.bind_texture(&view);
        let alpha = Alpha::of(rgba);
        self.textures.push(Tex { bind, w: w as f32, h: h as f32, texture: None, name: None, smooth: None, view: Some(view), wrap: Default::default(), alpha });
        ((self.textures.len() - 1) as u32, texture)
    }

    /// (Re)build pipelines when the game's `defshader` table changed.
    /// Returns one message per shader that failed to compile; those draw
    /// with the built-in shader instead.
    pub fn set_shaders(&mut self, shaders: &serde_json::Value) -> Vec<String> {
        if *shaders == self.shader_source {
            return Vec::new();
        }
        self.shader_source = shaders.clone();
        self.pipelines.truncate(1);
        self.pipeline_wgsl.truncate(1);
        self.depth_shaders.clear();
        self.extra_pipelines.retain(|k, _| k.0 == 0 || k.0 >= BLOOM_SHADER);
        self.shader_names.clear();
        self.shader_images.clear();
        let (ok, problems) = compile_shaders(shaders);
        self.shaders3d.clear();
        self.warping.clear();
        if let Some(t) = &mut self.three {
            t.shaders.clear();
        }
        for sh in ok {
            let layout = if sh.images.is_empty() { &self.pipeline_layout } else { &self.image_pipeline_layout };
            // A mesh-only shader keeps a slot: 2D draws with it are refused (`shader_works`).
            let (pipeline, wgsl) = match &sh.wgsl {
                Ok(src) => (make_pipelines(&self.device, layout, self.draw_format, src), src.clone()),
                Err(_) => (self.pipelines[0].clone(), self.pipeline_wgsl[0].clone()),
            };
            self.pipelines.push(pipeline);
            self.pipeline_wgsl.push(wgsl);
            let id = (self.pipelines.len() - 1) as u32;
            if sh.reads_depth {
                self.depth_shaders.insert(id);
            }
            if !sh.images.is_empty() && sh.wgsl.is_ok() {
                self.shader_images.insert(id, sh.images);
            }
            if sh.warps {
                self.warping.insert(id);
            }
            self.shaders3d.insert(id, (sh.wgsl.err(), sh.wgsl3d));
            self.shader_names.insert(sh.name, (id, sh.params));
        }
        problems
    }

    /// Take the game's particle systems (src/prelude/56-particle-file.ys
    /// `particle-registry`: `{name system-or-{"error" why}}`).
    pub fn set_particles(&mut self, systems: &serde_json::Value) {
        self.particles.set(systems);
    }

    /// Read hosted game `id`'s assets (sprites, fonts, atlases, meshes) from
    /// `assets`, for its `viewport`. Mounting again (a game reopened from
    /// another folder) forgets what was loaded.
    pub fn mount(&mut self, id: &str, assets: impl Assets + 'static) {
        let again = self.assets.hosted.insert(id.to_string(), Box::new(assets)).is_some();
        if again {
            self.reload_assets();
        }
    }

    /// Forget loaded sprites and fonts so changed asset files are picked up
    /// (a code reload, a hosted game mounted again). Meshes the game made
    /// (`mesh-make`) stay: no file can bring them back, and the game's state
    /// outlives a reload, so it would not make them again.
    pub fn reload_assets(&mut self) {
        let made: Vec<(String, GpuMesh)> = self
            .made_meshes
            .iter()
            .filter_map(|n| match self.mesh_names.get(n) {
                Some(Ok(id)) => {
                    Some((n.clone(), std::mem::replace(&mut self.meshes[*id as usize], GpuMesh::empty())))
                }
                _ => None,
            })
            .collect();
        self.textures.truncate(GLYPH_TEXTURE as usize + 1);
        self.by_name.clear();
        self.canvases.clear();
        self.spare_slots.clear();
        self.atlases.clear();
        self.fonts.clear();
        self.glyphs.clear();
        self.meshes.clear();
        self.mesh_names.clear();
        self.rigs.clear();
        self.mesh_textures.clear();
        self.posed.clear();
        self.stale_meshes.clear();
        self.made_meshes.clear();
        self.stale_sprites.clear();
        for (name, gm) in made {
            self.meshes.push(gm);
            self.mesh_names.insert(name.clone(), Ok((self.meshes.len() - 1) as u32));
            self.made_meshes.insert(name);
        }
    }

    /// Forget every asset and every made mesh: another game takes over.
    pub fn clear_assets(&mut self) {
        self.made_meshes.clear();
        self.net_images.clear();
        self.reload_assets();
    }

    /// A `mesh-make` or `mesh-free` effect (src/load.rs `MeshVerts`): upload
    /// the mesh under its name, replacing any mesh of that name, or drop it.
    /// Draw commands find it by name like an asset mesh. Bad data is
    /// reported and changes nothing.
    pub fn mesh_effect(&mut self, e: &serde_json::Value) {
        if let Some(name) = e.get("mesh-free") {
            match name.as_str() {
                Some(n) => self.free_mesh(n),
                None => eprintln!("mesh-free wants a name, not {name}"),
            }
            return;
        }
        match crate::load::load::<crate::load::MeshVerts>(e) {
            Ok(v) => self.make_mesh(&v.name, crate::mesh::MeshData::from_verts(&v)),
            Err(err) => eprintln!("{err}"),
        }
    }

    fn upload_mesh(&self, m: &crate::mesh::MeshData) -> GpuMesh {
        let buffers = (!m.indices.is_empty()).then(|| {
            (
                self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("mesh"),
                    contents: bytemuck::cast_slice(&m.verts),
                    // COPY_DST: a posed mesh's slot is written in place.
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                }),
                self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("mesh"),
                    contents: bytemuck::cast_slice(&m.indices),
                    usage: wgpu::BufferUsages::INDEX,
                }),
            )
        });
        let see_through = m.verts.iter().any(|v| v.color[3] < 1.0);
        GpuMesh { buffers, count: m.indices.len() as u32, bounds: m.bounds(), see_through }
    }

    /// Put `m` under `name`: in the slot the name already has (its draws
    /// keep their id), else in a freed one or a new one.
    pub fn make_mesh(&mut self, name: &str, m: crate::mesh::MeshData) {
        let gm = self.upload_mesh(&m);
        let slot = match self.mesh_names.get(name) {
            Some(Ok(id)) => Some(*id),
            _ => self.stale_meshes.remove(name),
        };
        let id = match slot {
            Some(id) => {
                self.meshes[id as usize] = gm;
                self.rigs.remove(&id);
                self.mesh_textures.remove(&id);
                self.forget_poses(id);
                id
            }
            None => {
                self.meshes.push(gm);
                (self.meshes.len() - 1) as u32
            }
        };
        self.mesh_names.insert(name.to_string(), Ok(id));
        self.made_meshes.insert(name.to_string());
    }

    /// Forget the mesh `name` (any mesh): its buffers go, and a draw of the
    /// name looks for an asset again.
    pub fn free_mesh(&mut self, name: &str) {
        self.made_meshes.remove(name);
        if let Some(Ok(id)) = self.mesh_names.remove(name) {
            self.meshes[id as usize] = GpuMesh::empty();
            self.rigs.remove(&id);
            self.mesh_textures.remove(&id);
            self.forget_poses(id);
            self.stale_meshes.insert(name.to_string(), id);
        }
    }

    /// Free the posed copies of mesh `id`: its file or rig changed (a reload
    /// keeps the id), so a pose with the same clip and time is stale.
    fn forget_poses(&mut self, id: u32) {
        for p in &mut self.posed {
            if p.base == Some(id) {
                p.base = None;
                p.key.clear();
                self.meshes[p.id as usize] = GpuMesh::empty();
            }
        }
    }

    /// Forget only what these files (`assets/...`, as a game wrote them) could
    /// have loaded: a sprite, a sheet's atlas, a font (and every glyph drawn
    /// with one), a mesh. Any other path (a mesh's .bin or .mtl, a renamed
    /// folder) drops every mesh and whatever was loaded from inside it as a
    /// folder. Everything else stays loaded.
    pub fn invalidate_assets(&mut self, paths: &[String]) {
        for p in paths {
            let Some(file) = p.strip_prefix("assets/") else { continue };
            let lower = file.to_ascii_lowercase();
            let stem = |ext: &str| file.get(..file.len() - ext.len()).map(str::to_string);
            if lower.ends_with(".png") {
                if let Some(name) = stem(".png")
                    && let Some(Some(id)) = self.by_name.remove(&name)
                {
                    self.stale_sprites.insert(name, id);
                }
            } else if lower.ends_with(".atlas.json") {
                if let Some(name) = stem(".atlas.json") {
                    self.atlases.remove(&name);
                }
            } else if lower.ends_with(".ttf") || lower.ends_with(".otf") {
                if let Some(name) = stem(".ttf") {
                    self.fonts.remove(&name);
                }
                self.glyphs.clear();
            } else if [".obj", ".glb", ".gltf"].iter().any(|e| lower.ends_with(e)) {
                let ext = file.rfind('.').map_or("", |i| &file[i..]);
                let bare = &file[..file.len() - ext.len()];
                let hit: Vec<String> = self
                    .mesh_names
                    .keys()
                    .filter(|k| !self.made_meshes.contains(*k))
                    .filter(|k| {
                        let k = draw::unscope(k).map_or(k.as_str(), |(_, b)| b);
                        k == file || k == bare
                    })
                    .cloned()
                    .collect();
                for k in hit {
                    if let Some(Ok(id)) = self.mesh_names.remove(&k) {
                        self.stale_meshes.insert(k, id);
                    }
                }
            } else {
                // A folder (renamed or deleted): what was loaded from inside it.
                let inside = format!("{file}/");
                let sprites: Vec<String> = self.by_name.keys().filter(|k| k.starts_with(&inside)).cloned().collect();
                for name in sprites {
                    if let Some(Some(id)) = self.by_name.remove(&name) {
                        self.stale_sprites.insert(name, id);
                    }
                }
                self.atlases.retain(|k, _| !k.starts_with(&inside));
                if self.fonts.keys().any(|k| k.starts_with(&inside)) {
                    self.fonts.retain(|k, _| !k.starts_with(&inside));
                    self.glyphs.clear();
                }
                let made = &self.made_meshes;
                let (keep, drop): (Vec<_>, Vec<_>) = self.mesh_names.drain().partition(|(k, _)| made.contains(k));
                self.mesh_names.extend(keep);
                for (k, r) in drop {
                    if let Ok(id) = r {
                        self.stale_meshes.insert(k, id);
                    }
                }
            }
        }
    }

    /// Draw the CJK characters a font lacks with `f` (the `font-fallback`
    /// effect), or as the font's missing glyph (None). Either way they take
    /// their cell's width (`fonts::cell_advance`), as text-width measures them.
    pub fn set_font_fallback(&mut self, f: Option<FontFallback>) {
        self.fallback = f;
        self.glyphs.clear();
    }

    /// Draw what a font lacks with the first of its fallback fonts that has
    /// it (the config's `fonts`, src/fonts.rs fallbacks), as text-width
    /// measures it. The same lists again change nothing.
    pub fn set_font_fallbacks(&mut self, f: &fonts::Fallbacks) {
        if *f != self.font_fallbacks {
            self.font_fallbacks = f.clone();
            self.glyphs.clear();
        }
    }

    fn load_font(&mut self, name: &str) -> Option<FontArc> {
        if let Some(f) = self.fonts.get(name) {
            return f.clone();
        }
        // assets/<name>.ttf, else .otf; neither is no font (and no message).
        let mut found = None;
        for file in [format!("{name}.ttf"), format!("{name}.otf")] {
            match self.assets.read(&file) {
                Ok(None) => return None,
                Ok(Some(bytes)) => {
                    found = Some(crate::load::load::<crate::load_media::Font>(bytes).map(|f| f.0).map_err(|e| format!("{file}: {e}")));
                    break;
                }
                Err(_) => {}
            }
        }
        let f = match found {
            Some(Ok(f)) => Some(f),
            Some(Err(e)) => {
                eprintln!("font {e}");
                None
            }
            None => None,
        };
        self.fonts.insert(name.to_string(), f.clone());
        f
    }

    /// Build geometry for a view and draw it into `target`.
    /// Returns messages for draw commands that could not be drawn.
    pub fn render<'v, N: crate::node::Node<'v>>(
        &mut self,
        target: &wgpu::TextureView,
        target_size: (u32, u32),
        logical: (u32, u32),
        background: [f32; 4],
        view: impl IntoIterator<Item = N>,
        overlay: Option<&str>,
    ) -> Vec<String> {
        if let Some(t) = &mut self.timer {
            t.begin(&self.device);
        }
        self.in_frame = true;
        self.layer_next = 0;
        let mut problems = if self.draw_format != self.format {
            // An hdr frame: drawn in HDR_FORMAT, then copied into the target.
            let frame = self.hdr_frame_view(target_size);
            let problems = self.render_frame(&frame, target_size, logical, background, view, overlay);
            self.present(target);
            problems
        } else {
            self.render_frame(target, target_size, logical, background, view, overlay)
        };
        self.in_frame = false;
        self.layer_pool.truncate(self.layer_next);
        if let Some(t) = &mut self.timer {
            t.end(&self.device, &self.queue);
        }
        self.drop_unseen_canvases();
        self.end_posed_frame();
        // Each problem once a frame: a broken shader fails every draw that
        // uses it, often a hundred a frame.
        let mut seen = std::collections::HashSet::new();
        problems.retain(|p| seen.insert(p.clone()));
        problems
    }

    /// Draw the game's frames in HDR_FORMAT (`hdr` in its config), so
    /// colours past white are kept until a post pass (`post: tonemap`, or
    /// the frame's copy into the target, which clamps) brings them back; or
    /// in the target's format again. Everything drawn in the other format
    /// is made again. Returns a problem when the device can't draw HDR
    /// (the game then draws in 8 bits).
    pub fn set_hdr(&mut self, on: bool) -> Option<String> {
        if on == self.hdr_wanted {
            return None;
        }
        self.hdr_wanted = on;
        let want = if on && self.hdr_ok { HDR_FORMAT } else { self.format };
        if want != self.draw_format {
            self.draw_format = want;
            self.pipelines[0] = make_pipelines(&self.device, &self.pipeline_layout, want, &self.pipeline_wgsl[0]);
            let shaders = std::mem::take(&mut self.shader_source);
            let _ = self.set_shaders(&shaders);
            self.shader_source = shaders;
            self.extra_pipelines.clear();
            self.builtin.clear();
            (self.bloom_targets, self.bloom_sizes) = (Vec::new(), Vec::new());
            (self.post_targets, self.post_size) = (Vec::new(), (0, 0));
            self.layer_pool.clear();
            (self.three, self.particle_gpu, self.hdr_frame) = (None, None, None);
            let canvases: Vec<u32> = self.canvases.drain().map(|(_, c)| c.id).collect();
            for id in canvases {
                self.free_slot(id);
            }
        }
        (on && !self.hdr_ok).then(|| "hdr: this GPU can't draw in 16-bit float colour, so the game draws in 8 bits".to_string())
    }

    /// The hdr frame, made (again) at `size`: a view to draw it.
    fn hdr_frame_view(&mut self, size: (u32, u32)) -> wgpu::TextureView {
        if self.hdr_frame.as_ref().is_none_or(|f| (f.0.w as u32, f.0.h as u32) != size) {
            self.present_pipeline();
            let layout = &self.present_pipe.as_ref().unwrap().1;
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("hdr frame"),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: HDR_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("present"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&view) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                ],
            });
            let tex = Tex {
                bind: self.bind_texture(&view),
                w: size.0 as f32,
                h: size.1 as f32,
                texture: Some(texture),
                name: None,
                smooth: None,
                view: Some(view),
                wrap: Default::default(),
                alpha: Alpha::Soft,
            };
            self.hdr_frame = Some((tex, bind));
        }
        self.hdr_frame.as_ref().unwrap().0.view.clone().unwrap()
    }

    /// The pass that copies the hdr frame into the target (PRESENT), made
    /// the first time.
    fn present_pipeline(&mut self) -> &(wgpu::RenderPipeline, wgpu::BindGroupLayout) {
        if self.present_pipe.is_none() {
            let layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("present"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                        count: None,
                    },
                ],
            });
            let pl = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("present"),
                bind_group_layouts: &[Some(&layout)],
                ..Default::default()
            });
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("present"), source: wgpu::ShaderSource::Wgsl(PRESENT.into()) });
            let pipe = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("present"),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: self.format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            });
            self.present_pipe = Some((pipe, layout));
        }
        self.present_pipe.as_ref().unwrap()
    }

    /// Stretch the canvas `name` over all of `target` (another window's
    /// frame, in this GPU's format), or clear it when this frame drew no
    /// canvas of that name. A see-through target is cleared to nothing,
    /// any other to black.
    pub fn show_canvas(&mut self, name: &str, target: &wgpu::TextureView, transparent: bool) -> bool {
        if self.blit_pipe.is_none() {
            let layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("blit"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                        count: None,
                    },
                ],
            });
            let pl = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("blit"),
                bind_group_layouts: &[Some(&layout)],
                ..Default::default()
            });
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("blit"), source: wgpu::ShaderSource::Wgsl(BLIT.into()) });
            let pipe = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("blit"),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: self.format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            });
            self.blit_pipe = Some((pipe, layout));
        }
        let view = self.canvases.get(name).and_then(|c| self.textures.get(c.id as usize)).and_then(|t| t.view.clone());
        let (pipe, layout) = self.blit_pipe.as_ref().unwrap();
        let bind = view.as_ref().map(|v| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("blit"),
                layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(v) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                ],
            })
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let clear = if transparent { wgpu::Color::TRANSPARENT } else { wgpu::Color::BLACK };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("blit"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(clear), store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            if let Some(bind) = &bind {
                pass.set_pipeline(pipe);
                pass.set_bind_group(0, bind, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        self.queue.submit([enc.finish()]);
        bind.is_some()
    }

    /// Copy the hdr frame just drawn into `target`, clamped to 0..1.
    fn present(&mut self, target: &wgpu::TextureView) {
        let (Some((pipe, _)), Some((_, bind))) = (&self.present_pipe, &self.hdr_frame) else { return };
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("present"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(if self.transparent { wgpu::Color::TRANSPARENT } else { wgpu::Color::BLACK }), store: wgpu::StoreOp::Store },
                })],
                timestamp_writes: self.pass_timing(),
                ..Default::default()
            });
            pass.set_pipeline(pipe);
            pass.set_bind_group(0, bind, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);
    }

    /// Free the posed meshes this frame did not draw (their slots stay for
    /// the next poses); the rest may be posed afresh next frame.
    fn end_posed_frame(&mut self) {
        for p in &mut self.posed {
            if !p.used && p.base.is_some() {
                p.base = None;
                p.key.clear();
                self.meshes[p.id as usize] = GpuMesh::empty();
            }
            p.used = false;
        }
    }

    /// Let the image in texture slot `id` go (a 1x1 stand-in takes its
    /// place) and keep the slot for the next canvas or http image.
    fn free_slot(&mut self, id: u32) {
        let (stand_in, _) = self.make_texture(1, 1, &[0; 4], wgpu::TextureUsages::empty());
        self.textures.swap(id as usize, stand_in as usize);
        self.textures.pop();
        self.spare_slots.push(id);
    }

    /// An image fetched over http (`"as" "image"`, src/http.rs), drawn by
    /// `name` from now on in place of `assets/<name>.png`; one of the same
    /// name is replaced.
    pub fn add_image(&mut self, name: &str, img: image::RgbaImage) {
        self.drop_image(name);
        if let Some(Some(id)) = self.by_name.remove(name) {
            self.free_slot(id);
        }
        self.image_version += 1;
        self.net_images.insert(name.to_string(), (Arc::new(img), self.image_version));
    }

    /// Draw every canvas again the next time it is drawn: a file it may
    /// have been drawn without (still loading in a browser) has arrived.
    /// Only the browser loads files late (web/engine/src/render.rs).
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub fn redraw_canvases(&mut self) {
        for c in self.canvases.values_mut() {
            c.key = 0;
        }
    }

    /// The size of the canvas `name` as this frame drew it, if it did.
    pub fn canvas_size(&self, name: &str) -> Option<(u32, u32)> {
        self.canvases.get(name).map(|c| c.size)
    }

    /// Start copying canvas `name` (as last drawn) out of the GPU, for an
    /// fs `write` or `save-as` of it (#688). The desktop waits for it
    /// (`canvas_png`); the browser's renderer maps it on its own.
    pub fn canvas_copy(&mut self, name: &str) -> Result<CanvasCopy, String> {
        let c = self.canvases.get(name).ok_or_else(|| format!("canvas {name:?} isn't drawn (a canvas lives while the view draws it)"))?;
        let size = c.size;
        let texture = self.textures[c.id as usize].texture.as_ref().ok_or_else(|| format!("canvas {name:?} has no texture"))?;
        // An hdr game's canvas has 8 bytes a pixel (four half floats).
        let half = self.draw_format == HDR_FORMAT;
        let row = (size.0 * if half { 8 } else { 4 }).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("canvas copy"),
            size: row as u64 * size.1 as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &buf, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None } },
            wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);
        let bgra = matches!(self.draw_format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
        Ok(CanvasCopy { buf, size, row, bgra, half })
    }

    /// Canvas `name`'s pixels as a PNG, waiting for the GPU.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn canvas_png(&mut self, name: &str) -> Result<Vec<u8>, String> {
        let copy = self.canvas_copy(name)?;
        copy.buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| format!("canvas {name:?}: {e:?}"))?;
        copy.png()
    }

    /// An `image-drop` effect: forget an image fetched over http.
    pub fn drop_image(&mut self, name: &str) {
        if self.net_images.remove(name).is_some()
            && let Some(Some(id)) = self.by_name.remove(name)
        {
            self.free_slot(id);
        }
    }

    /// For the http answers of an input (`input.http`) that name an image
    /// this renderer doesn't have (a replay, `shot` or `movie`, which fetch
    /// nothing): a grey checkerboard of the answer's size in its place, so
    /// the layout matches.
    pub fn image_placeholders(&mut self, answers: Option<&serde_json::Value>) {
        let Some(m) = answers.and_then(serde_json::Value::as_object) else { return };
        for a in m.values() {
            let (Some(name), Some(size)) = (a.get("image").and_then(serde_json::Value::as_str), a.get("size")) else { continue };
            if a.get("ok") != Some(&serde_json::Value::Bool(true)) || self.net_images.contains_key(name) {
                continue;
            }
            let side = |i: usize| size.get(i).and_then(serde_json::Value::as_u64).filter(|&n| (1..=4096).contains(&n));
            let (Some(w), Some(h)) = (side(0), side(1)) else { continue };
            let img = image::RgbaImage::from_fn(w as u32, h as u32, |x, y| {
                let v = if (x / 8 + y / 8) % 2 == 0 { 96 } else { 128 };
                image::Rgba([v, v, v, 255])
            });
            self.add_image(name, img);
        }
    }

    /// Free the canvases this frame's view no longer draws (their images
    /// are a cache of the view), keeping their slots for the next ones.
    fn drop_unseen_canvases(&mut self) {
        let gone: Vec<String> = self.canvases.iter().filter(|(_, c)| !c.seen).map(|(n, _)| n.clone()).collect();
        for name in gone {
            let c = self.canvases.remove(&name).unwrap();
            self.free_slot(c.id);
        }
        for c in self.canvases.values_mut() {
            c.seen = false;
        }
    }

    /// Whether this device can time frames on the GPU (timestamp queries:
    /// desktop and WebGPU, not WebGL2).
    pub fn gpu_timing(&self) -> bool {
        self.timer.is_some()
    }

    /// GPU milliseconds of the latest frame whose timings came back (they
    /// arrive a frame or two late), or None without timestamp queries.
    pub fn gpu_ms(&self) -> Option<f64> {
        self.timer.as_ref()?.last
    }

    /// GPU milliseconds of every frame timed since the last take, and how
    /// many frames that was; None without timestamp queries. `wait` first
    /// waits for the frames already drawn (headless runs, at the end).
    pub fn gpu_time_take(&mut self, wait: bool) -> Option<(f64, u64)> {
        let t = self.timer.as_mut()?;
        if wait {
            let _ = self.device.poll(wgpu::PollType::wait_indefinitely());
        }
        t.collect(&self.device);
        Some((std::mem::take(&mut t.total_ms), std::mem::take(&mut t.frames)))
    }

    /// Timestamp writes for the next render pass of this frame (None when
    /// not timing, or the frame has used every query).
    fn pass_timing(&self) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        self.timer.as_ref()?.pass()
    }

    fn render_frame<'v, N: crate::node::Node<'v>>(
        &mut self,
        target: &wgpu::TextureView,
        target_size: (u32, u32),
        logical: (u32, u32),
        background: [f32; 4],
        view: impl IntoIterator<Item = N>,
        overlay: Option<&str>,
    ) -> Vec<String> {
        let mut problems = Vec::new();
        let [_, _, vw, vh] = viewport(target_size, logical, self.scaling);
        let scale = vw / logical.0.max(1) as f32;
        self.last_scale = scale;
        let hosted = self.hosted.clone();
        let linear = self.linear;
        let (mut scene, mut posts, mut scenes3d, mut lights, layers) = {
            let mut b = draw::Builder::new(self);
            b.scale = scale;
            b.hosted = hosted;
            b.linear = linear;
            b.logical = Some(logical);
            for cmd in view {
                if let Err(e) = b.command(cmd) {
                    problems.push(e);
                }
            }
            let mut scenes3d = vec![b.scene];
            scenes3d.append(&mut b.clipped);
            (b.batches, b.posts, scenes3d, b.lights, b.layers)
        };
        // Layers are drawn at the size the canvas has on screen.
        let px = (vw.round().max(1.0) as u32, vh.round().max(1.0) as u32);
        if !layers.is_empty() {
            let ids = self.draw_layers(layers, px, logical);
            place_layers(&mut scene, &mut scenes3d, &ids);
            place_post_images(&mut posts, &ids);
        }
        // The dev HUD and the error overlay are drawn after post-processing.
        let hud = std::mem::take(&mut self.hud);
        let over = {
            let mut b = draw::Builder::new(self);
            b.scale = scale;
            for cmd in &hud {
                let _ = b.command(cmd);
            }
            if let Some(msg) = overlay {
                error_overlay(&mut b, msg, logical);
            }
            // Lit groups in the HUD come after the view's.
            let first = lights.len() as u32;
            for batch in &mut b.batches {
                batch.lit = batch.lit.map(|k| k + first);
            }
            lights.append(&mut b.lights);
            b.batches
        };
        self.hud = hud;
        if posts.is_empty() {
            let mut all = scene;
            all.extend(over);
            self.draw_batches(target, target_size, logical, background, &all, &lights, &scenes3d);
            return problems;
        }
        // Render to texture: draw the scene offscreen at the size the canvas
        // has on screen, then run each post shader over the previous frame.
        self.ensure_post_targets(px);
        let quad = full_quad(logical);
        let views: Vec<wgpu::TextureView> =
            self.post_targets.iter().map(|t| t.texture.as_ref().unwrap().create_view(&Default::default())).collect();
        let saved = self.scaling;
        self.scaling = Scaling::Stretch;
        let depth = self.begin_posts(&posts, &scenes3d, logical);
        self.draw_batches(&views[0], px, logical, background, &scene, &lights, &scenes3d);
        self.keep_depth = None;
        for (i, &(shader, params, images)) in posts.iter().enumerate() {
            let src = POST_TEXTURE + (i % 2) as u32;
            let batches = if shader == draw::BLOOM_POST {
                self.bloom_pass(src, px, logical, &quad, params, false)
            } else {
                vec![Batch { normal: Some(depth), images, ..quad_batch(src, self.post_shader(shader), params, &quad, draw::Blend::Alpha) }]
            };
            if i + 1 == posts.len() {
                self.scaling = saved;
                let mut all = batches;
                all.extend(over);
                self.draw_batches(target, target_size, logical, [0.0, 0.0, 0.0, 1.0], &all, &lights, &[]);
                break;
            }
            self.draw_batches(&views[(i + 1) % 2], px, logical, [0.0, 0.0, 0.0, 1.0], &batches, &[], &[]);
        }
        self.end_posts();
        self.scaling = saved;
        problems
    }

    /// Answer `pick` effects against `view` drawn at `logical` size: which
    /// ids are under each point (see draw::pick_view). Needs no GPU work.
    pub fn pick<'v, N: crate::node::Node<'v>>(
        &mut self,
        view: impl IntoIterator<Item = N> + Clone,
        logical: (u32, u32),
        picks: &[serde_json::Value],
    ) -> serde_json::Value {
        let scale = self.last_scale;
        let hosted = self.hosted.clone();
        draw::pick_view_with(self, view, scale, logical, picks, &hosted)
    }

    /// Answer a hosted game's own `pick` effects against its view.
    pub fn pick_hosted(&mut self, id: &str, picks: &[serde_json::Value]) -> serde_json::Value {
        let Some(game) = self.hosted.get(id).cloned() else { return serde_json::json!({}) };
        let scale = self.last_scale;
        draw::pick_hosted(self, &game, id, scale, picks)
    }

    /// The built-in `post: bloom` step over frame `src` (a post target of
    /// `px` pixels): cut out what is brighter than the threshold at half
    /// size, halve it a few times and sum the levels back up (each pass
    /// its own render pass, at Stretch scaling, as post passes run). Returns
    /// what draws the result: the frame, then the glow added over it. In a
    /// layer (`layered`) the frame is copied as it is and the glow added
    /// without making the layer less see-through.
    fn bloom_pass(&mut self, src: u32, px: (u32, u32), logical: (u32, u32), quad: &[Vertex], params: [f32; draw::MAX_PARAMS], layered: bool) -> Vec<Batch> {
        self.ensure_bloom(px);
        let views: Vec<wgpu::TextureView> =
            self.bloom_targets.iter().map(|t| t.texture.as_ref().unwrap().create_view(&Default::default())).collect();
        let sizes = self.bloom_sizes.clone();
        let n = sizes.len();
        let down = |k: usize| POST_TEXTURE + BLOOM_TEXTURE + 2 * k as u32;
        let up = |k: usize| down(k) + 1;
        let texel = |p: &mut [f32; draw::MAX_PARAMS], (w, h): (u32, u32)| {
            p[4] = 1.0 / w as f32;
            p[5] = 1.0 / h as f32;
        };
        let clear = [0.0, 0.0, 0.0, 0.0];
        let mut p = params;
        texel(&mut p, px);
        self.draw_batches(&views[0], sizes[0], logical, clear, &[quad_batch(src, BLOOM_SHADER, p, quad, draw::Blend::Alpha)], &[], &[]);
        for k in 1..n {
            texel(&mut p, sizes[k - 1]);
            let b = quad_batch(down(k - 1), BLOOM_SHADER + 1, p, quad, draw::Blend::Alpha);
            self.draw_batches(&views[2 * k], sizes[k], logical, clear, &[b], &[], &[]);
        }
        // up k = down k plus up k+1 (the smallest level's down) made twice as big.
        let mut glow = down(n - 1);
        for k in (0..n - 1).rev() {
            texel(&mut p, sizes[k + 1]);
            let copy = quad_batch(down(k), 0, [0.0; draw::MAX_PARAMS], quad, draw::Blend::Alpha);
            let wide = quad_batch(glow, BLOOM_SHADER + 2, p, quad, draw::Blend::Add);
            self.draw_batches(&views[2 * k + 1], sizes[k], logical, clear, &[copy, wide], &[], &[]);
            glow = up(k);
        }
        let mut add = params;
        add[1] = params[1] / n as f32;
        let (over, plus) = if layered { (draw::Blend::Copy, draw::Blend::Plus) } else { (draw::Blend::Alpha, draw::Blend::Add) };
        let frame = quad_batch(src, 0, [0.0; draw::MAX_PARAMS], quad, over);
        let glow = quad_batch(glow, BLOOM_SHADER + 3, add, quad, plus);
        vec![frame, glow]
    }

    /// The depth pack pass and its frame at `size` (`copy_depth`).
    fn prepare_depth_copy(&mut self, size: (u32, u32)) {
        if self.depth_copy_pipe.is_none() {
            let layout = self.device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("depth copy"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            // A plain float texture: WebGL2 can't read a depth one in a shader.
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                        count: None,
                    },
                ],
            });
            let pl = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("depth copy"),
                bind_group_layouts: &[Some(&layout)],
                ..Default::default()
            });
            let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("depth copy"), source: wgpu::ShaderSource::Wgsl(DEPTH_COPY.into()) });
            let pipe = self.device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("depth copy"),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState { format: wgpu::TextureFormat::Rgba8Unorm, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview_mask: None,
                cache: None,
            });
            self.depth_copy_pipe = Some((pipe, layout));
        }
        if self.depth_copy.as_ref().is_some_and(|t| (t.w as u32, t.h as u32) == size) {
            return;
        }
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth copy"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        self.depth_copy = Some(Tex {
            bind: self.bind_texture(&view),
            w: size.0 as f32,
            h: size.1 as f32,
            texture: Some(texture),
            name: None,
            smooth: None,
            view: Some(view),
            wrap: Default::default(),
            alpha: Alpha::Opaque,
        });
    }

    /// Pack the 3D depth buffer just drawn into `depth_copy`, 24 bits a
    /// pixel in r g b, where a post pass reads it (COMMON's `ys_depth_raw`).
    fn copy_depth(&self, enc: &mut wgpu::CommandEncoder) {
        let (Some((pipe, layout)), Some(out), Some(three)) = (&self.depth_copy_pipe, &self.depth_copy, &self.three) else { return };
        let Some((depth, size)) = &three.depth else { return };
        if (out.w as u32, out.h as u32) != *size {
            return;
        }
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("depth copy"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(depth) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            ],
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("depth copy"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: out.view.as_ref().unwrap(),
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::WHITE), store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        pass.set_pipeline(pipe);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Before drawing a frame or layer whose `posts` run over it: the camera
    /// they see (`post_cam`), from the first of its `scenes3d` that draws
    /// anything, and whether that scene's depth is kept for them (only when
    /// one reads it). Returns the texture post passes bind as their depth.
    fn begin_posts(&mut self, posts: &[draw::Post], scenes3d: &[draw::Scene3d], logical: (u32, u32)) -> u32 {
        let first = scenes3d.iter().position(|s| !s.draws.is_empty());
        self.post_cam = match first {
            Some(k) => post_cam(&scenes3d[k].camera, &scenes3d[k].view_proj(logical)),
            None => default_post_cam(),
        };
        self.keep_depth = first.filter(|_| posts.iter().any(|p| self.depth_shaders.contains(&p.0)));
        if self.keep_depth.is_some() { POST_TEXTURE + DEPTH_TEXTURE } else { draw::WHITE_TEXTURE }
    }

    /// After the posts `begin_posts` set up ran.
    fn end_posts(&mut self) {
        self.post_cam = default_post_cam();
        self.keep_depth = None;
    }

    /// Draw `layers` (a builder's, inner ones first) each into a frame of
    /// `px` pixels from `layer_pool`, and return those frames' texture ids
    /// in the same order (see `place_layers`).
    fn draw_layers(&mut self, layers: Vec<draw::Layer>, px: (u32, u32), logical: (u32, u32)) -> Vec<u32> {
        let mut ids = Vec::new();
        for mut l in layers {
            place_layers(&mut l.batches, &mut l.scenes3d, &ids);
            place_post_images(&mut l.posts, &ids);
            // A group drawn `into` a smaller image (`into: {size: 0.5}`).
            let px = if l.size < 1.0 { (((px.0 as f32 * l.size).round() as u32).max(1), ((px.1 as f32 * l.size).round() as u32).max(1)) } else { px };
            let out = self.take_layer_target(px);
            let view = self.layer_view(out);
            self.draw_offscreen(&view, px, logical, [0.0; 4], &l.batches, &l.lights, &l.scenes3d, &l.posts);
            ids.push(out);
        }
        ids
    }

    /// Draw a frame of its own (a layer or a canvas) into `out`, `px`
    /// pixels over a `logical` canvas cleared to `clear`, then run its post
    /// passes over it in turn, each one's result written as it comes out
    /// (`Blend::Copy`), the last into `out`.
    #[allow(clippy::too_many_arguments)]
    fn draw_offscreen(
        &mut self,
        out: &wgpu::TextureView,
        px: (u32, u32),
        logical: (u32, u32),
        clear: [f32; 4],
        batches: &[Batch],
        lights: &[draw::LightSet],
        scenes3d: &[draw::Scene3d],
        posts: &[draw::Post],
    ) {
        let saved = (self.scaling, self.canvas_clear);
        (self.scaling, self.canvas_clear) = (Scaling::Stretch, Some(clear));
        if posts.is_empty() {
            self.draw_batches(out, px, logical, clear, batches, lights, scenes3d);
        } else {
            let quad = full_quad(logical);
            let a = self.take_layer_target(px);
            let b = if posts.len() > 1 { self.take_layer_target(px) } else { a };
            let view = self.layer_view(a);
            let depth = self.begin_posts(posts, scenes3d, logical);
            self.draw_batches(&view, px, logical, clear, batches, lights, scenes3d);
            self.keep_depth = None;
            let mut src = a;
            for (i, &(shader, params, images)) in posts.iter().enumerate() {
                let passes = if shader == draw::BLOOM_POST {
                    self.bloom_pass(src, px, logical, &quad, params, true)
                } else {
                    vec![Batch { normal: Some(depth), images, ..quad_batch(src, self.post_shader(shader), params, &quad, draw::Blend::Copy) }]
                };
                if i + 1 == posts.len() {
                    self.draw_batches(out, px, logical, clear, &passes, &[], &[]);
                    break;
                }
                let dst = if src == a { b } else { a };
                let view = self.layer_view(dst);
                self.draw_batches(&view, px, logical, clear, &passes, &[], &[]);
                src = dst;
            }
            self.end_posts();
        }
        (self.scaling, self.canvas_clear) = saved;
    }

    /// The next frame of `layer_pool`, made (again) at `size` if it isn't
    /// that size: its texture id.
    fn take_layer_target(&mut self, size: (u32, u32)) -> u32 {
        let k = self.layer_next;
        self.layer_next += 1;
        if self.layer_pool.get(k).is_none_or(|t| (t.w as u32, t.h as u32) != size) {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("layer"),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.draw_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            // Smooth: drawn by name with `filter: linear` (a group's `into`).
            let smooth = (self.bind_texture_with(&view, &self.linear_sampler), view.clone());
            let tex = Tex {
                bind: self.bind_texture(&view),
                w: size.0 as f32,
                h: size.1 as f32,
                texture: Some(texture),
                name: None,
                smooth: Some(Some(smooth)),
                view: None,
                wrap: Default::default(),
                alpha: Alpha::Soft,
            };
            if k < self.layer_pool.len() {
                self.layer_pool[k] = tex;
            } else {
                self.layer_pool.push(tex);
            }
        }
        POST_TEXTURE + LAYER_POOL + k as u32
    }

    /// A view to draw into frame `id` of `layer_pool`.
    fn layer_view(&self, id: u32) -> wgpu::TextureView {
        self.layer_pool[(id - POST_TEXTURE - LAYER_POOL) as usize].texture.as_ref().unwrap().create_view(&Default::default())
    }

    /// The pipeline for shader `shader` drawing with `blend`, one of the
    /// renderer's own blends: made from the shader's WGSL the first time.
    fn ensure_extra_pipeline(&mut self, shader: u32, blend: draw::Blend) {
        if self.extra_pipelines.contains_key(&(shader, blend)) {
            return;
        }
        let src = match shader.checked_sub(BLOOM_SHADER) {
            Some(k) => builtin_module_source(BUILTIN_FS[k as usize]),
            None => self.pipeline_wgsl[shader as usize].clone(),
        };
        let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("2d"), source: wgpu::ShaderSource::Wgsl(src.into()) });
        let layout = if self.shader_images.contains_key(&shader) { &self.image_pipeline_layout } else { &self.pipeline_layout };
        let pipe = make_pipeline(&self.device, layout, self.draw_format, &module, blend_state(blend));
        self.extra_pipelines.insert((shader, blend), pipe);
    }

    /// The built-in passes' pipelines (BUILTIN_FS).
    fn ensure_builtin(&mut self) {
        if self.builtin.is_empty() {
            for fs in BUILTIN_FS {
                let src = builtin_module_source(fs);
                self.builtin.push(make_pipelines(&self.device, &self.pipeline_layout, self.draw_format, &src));
            }
        }
    }

    /// The shader a post pass runs: a `defshader`'s own id, or for a
    /// built-in step other than bloom (`draw::TONEMAP_POST`) its pass.
    fn post_shader(&mut self, shader: u32) -> u32 {
        if shader == draw::TONEMAP_POST {
            self.ensure_builtin();
            return TONEMAP_SHADER;
        }
        shader
    }

    /// Bloom's pipelines, and its frames for a `px` post size: each level
    /// half the last, down to BLOOM_LEVELS or 2 pixels, bound to the
    /// linear sampler so the passes read between texels.
    fn ensure_bloom(&mut self, px: (u32, u32)) {
        self.ensure_builtin();
        let mut sizes = Vec::new();
        let (mut w, mut h) = px;
        while sizes.len() < BLOOM_LEVELS && (sizes.is_empty() || w.min(h) >= 4) {
            (w, h) = ((w / 2).max(1), (h / 2).max(1));
            sizes.push((w, h));
        }
        if sizes == self.bloom_sizes {
            return;
        }
        self.bloom_targets.clear();
        for &(w, h) in sizes.iter().flat_map(|s| [s, s]) {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("bloom"),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.draw_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let bind = self.bind_texture_with(&texture.create_view(&Default::default()), &self.linear_sampler);
            self.bloom_targets.push(Tex {
                bind,
                w: w as f32,
                h: h as f32,
                texture: Some(texture),
                name: None,
                smooth: None,
                view: None,
                wrap: Default::default(),
                alpha: Alpha::Soft,
            });
        }
        self.bloom_sizes = sizes;
    }

    /// Two offscreen frames of `size` pixels for post passes.
    fn ensure_post_targets(&mut self, size: (u32, u32)) {
        if self.post_size == size && !self.post_targets.is_empty() {
            return;
        }
        self.post_targets.clear();
        for _ in 0..2 {
            let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("post"),
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.draw_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let bind = self.bind_texture(&texture.create_view(&Default::default()));
            self.post_targets.push(Tex {
                bind,
                w: size.0 as f32,
                h: size.1 as f32,
                texture: Some(texture),
                name: None,
                smooth: None,
                view: None,
                wrap: Default::default(),
                alpha: Alpha::Soft,
            });
        }
        self.post_size = size;
    }

    fn bind_texture(&self, view: &wgpu::TextureView) -> wgpu::BindGroup {
        self.bind_texture_with(view, &self.sampler)
    }

    fn bind_texture_with(&self, view: &wgpu::TextureView, sampler: &wgpu::Sampler) -> wgpu::BindGroup {
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.tex_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
            ],
        })
    }

    fn tex_bind(&self, id: u32, linear: bool) -> &wgpu::BindGroup {
        match id.checked_sub(POST_TEXTURE) {
            // A layer that was never drawn (a renderer without layers): nothing.
            Some(_) if id >= draw::LAYER_TEXTURE => &self.textures[0].bind,
            Some(i) if i >= LAYER_POOL => {
                let t = &self.layer_pool[(i - LAYER_POOL) as usize];
                match (linear, &t.smooth) {
                    (true, Some(Some((smooth, _)))) => smooth,
                    _ => &t.bind,
                }
            }
            Some(DEPTH_TEXTURE) => self.depth_copy.as_ref().map_or(&self.textures[draw::WHITE_TEXTURE as usize].bind, |t| &t.bind),
            Some(i) if i >= BLOOM_TEXTURE => &self.bloom_targets[(i - BLOOM_TEXTURE) as usize].bind,
            Some(i) => &self.post_targets[i as usize].bind,
            None => {
                let t = &self.textures[id as usize];
                match (linear, &t.smooth) {
                    (true, Some(Some((smooth, _)))) => smooth,
                    _ => &t.bind,
                }
            }
        }
    }

    /// Make the smooth copy of sprite `id` (see `Tex::smooth`): the image
    /// read again, its colour spread into transparent pixels so edges
    /// don't darken, with a mip chain, bound to the linear sampler.
    fn ensure_smooth(&mut self, id: u32) {
        let Some(t) = self.textures.get(id as usize) else { return };
        if t.smooth.is_some() {
            return;
        }
        let Some(name) = t.name.clone() else {
            self.textures[id as usize].smooth = Some(None);
            return;
        };
        let file = format!("{name}.png");
        let img = match self.net_images.get(&name) {
            Some((img, _)) => Some((**img).clone()),
            None => match self.assets.read(&file) {
                Ok(Some(bytes)) => crate::load::load::<crate::load_media::Png>(&bytes).ok().map(|p| p.0),
                _ => None,
            },
        };
        let smooth = img.map(|img| {
            let levels = mip_chain(img.width(), img.height(), img.into_raw());
            let mut data = Vec::with_capacity(levels.iter().map(|l| l.2.len()).sum());
            for l in &levels {
                data.extend_from_slice(&l.2);
            }
            let texture = self.device.create_texture_with_data(
                &self.queue,
                &wgpu::TextureDescriptor {
                    label: Some("smooth sprite"),
                    size: wgpu::Extent3d { width: levels[0].0, height: levels[0].1, depth_or_array_layers: 1 },
                    mip_level_count: levels.len() as u32,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &data,
            );
            let view = texture.create_view(&Default::default());
            (self.bind_texture_with(&view, &self.linear_sampler), view)
        });
        self.textures[id as usize].smooth = Some(smooth);
    }

    /// The bind group a 3D draw samples its texture with: the sprite's own,
    /// or with `repeat`, the same image (its smooth copy when `linear`)
    /// with a sampler that repeats (made on first use, kept in `Tex::wrap`;
    /// `ensure_wrap` makes it before the frame is drawn).
    /// Group 3 for a batch whose shader reads images by name: its normal
    /// map (or a post's depth) and its images (`Batch::images`).
    fn image_bind(&self, b: &Batch) -> wgpu::BindGroup {
        let view = |id: u32| self.tex_view(id).unwrap_or_else(|| self.clear_view.clone());
        let normal = view(b.normal.unwrap_or(0));
        let images = b.images.map(|id| if id == 0 { self.clear_view.clone() } else { view(id) });
        let mut entries = vec![
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(&normal) },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::Sampler(&self.linear_sampler) },
        ];
        for (k, v) in images.iter().enumerate() {
            entries.push(wgpu::BindGroupEntry { binding: 2 + k as u32, resource: wgpu::BindingResource::TextureView(v) });
        }
        self.device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("images"), layout: &self.image_layout, entries: &entries })
    }

    /// A view of texture `id` (any of `tex_bind`'s), if it has one.
    fn tex_view(&self, id: u32) -> Option<wgpu::TextureView> {
        let t = match id.checked_sub(POST_TEXTURE) {
            Some(_) if id >= draw::LAYER_TEXTURE => None,
            Some(i) if i >= LAYER_POOL => self.layer_pool.get((i - LAYER_POOL) as usize),
            Some(DEPTH_TEXTURE) => self.depth_copy.as_ref(),
            Some(i) if i >= BLOOM_TEXTURE => self.bloom_targets.get((i - BLOOM_TEXTURE) as usize),
            Some(i) => self.post_targets.get(i as usize),
            None => self.textures.get(id as usize),
        }?;
        t.view.clone().or_else(|| Some(t.texture.as_ref()?.create_view(&Default::default())))
    }

    fn tex_bind3d(&self, d: &draw::Draw3d) -> &wgpu::BindGroup {
        let wrapped = wrap_index(d.linear, d.repeat).and_then(|i| self.textures.get(d.texture as usize)?.wrap[i].as_ref());
        wrapped.unwrap_or_else(|| self.tex_bind(d.texture, d.linear))
    }

    /// Does a 3D draw of `d`'s mesh and image blend with what is behind it?
    /// An image with texels between clear and opaque does, and so does one
    /// with clear texels drawn smoothly (its edges blend).
    fn see_through(&self, d: &draw::Draw3d) -> bool {
        let mesh = self.meshes.get(d.mesh as usize).is_some_and(|m| m.see_through);
        let image = self.textures.get(d.texture as usize).map_or(Alpha::Soft, |t| t.alpha);
        mesh || image == Alpha::Soft || (image == Alpha::Cutout && d.linear)
    }

    fn ensure_wrap(&mut self, d: &draw::Draw3d) {
        let Some(i) = wrap_index(d.linear, d.repeat) else { return };
        let Some(t) = self.textures.get(d.texture as usize) else { return };
        if t.wrap[i].is_some() {
            return;
        }
        let view = match (&t.smooth, &t.view) {
            (Some(Some((_, smooth))), _) if d.linear => smooth,
            (_, Some(own)) => own,
            _ => return,
        };
        let bind = self.bind_texture_with(view, &self.wrap_samplers[i]);
        self.textures[d.texture as usize].wrap[i] = Some(bind);
    }

    fn draw_batches(
        &mut self,
        target: &wgpu::TextureView,
        target_size: (u32, u32),
        logical: (u32, u32),
        bg: [f32; 4],
        batches: &[Batch],
        lights: &[draw::LightSet],
        scenes3d: &[draw::Scene3d],
    ) {
        for b in batches.iter().filter(|b| b.blend.index() >= draw::Blend::ALL.len()) {
            self.ensure_extra_pipeline(b.shader, b.blend);
        }
        for b in batches.iter().filter(|b| b.linear && b.texture < POST_TEXTURE) {
            self.ensure_smooth(b.texture);
            if let Some(n) = b.normal {
                self.ensure_smooth(n);
            }
        }
        for d in scenes3d.iter().flat_map(|s| &s.draws) {
            if d.linear {
                self.ensure_smooth(d.texture);
            }
            self.ensure_wrap(d);
        }
        let mut u = [0.0f32; U_FLOATS];
        u[..4].copy_from_slice(&[logical.0 as f32, logical.1 as f32, self.time, 0.0]);
        u[4..].copy_from_slice(&self.post_cam);
        self.queue.write_buffer(&self.uniform, 0, bytemuck::cast_slice(&u));
        if self.keep_depth.is_some() {
            self.prepare_depth_copy(target_size);
        }
        let all: Vec<Vertex> = batches.iter().flat_map(|b| b.verts.iter().copied()).collect();
        let vbuf = (!all.is_empty()).then(|| {
            self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::cast_slice(&all),
                usage: wgpu::BufferUsages::VERTEX,
            })
        });
        // One aligned slot of shader parameters per batch (slot 0: background).
        let stride = (self.device.limits().min_uniform_buffer_offset_alignment as u64).max(PARAMS_SIZE);
        // The lit groups' lights, one after another; each group's first.
        let mut firsts = Vec::with_capacity(lights.len());
        let mut packed: Vec<f32> = Vec::new();
        // The groups' occluder edges, one after another (draw::MAX_EDGES).
        let mut edges: Vec<f32> = Vec::new();
        for set in lights {
            firsts.push(packed.len() / 16);
            let first = (edges.len() / 4).min(draw::MAX_EDGES);
            let n = set.edges.len().min(draw::MAX_EDGES - first);
            edges.extend(set.edges[..n].iter().flatten());
            for l in &set.lights {
                let count = if l.shadows { n as f32 } else { 0.0 };
                packed.extend([l.pos[0], l.pos[1], l.radius, l.height, l.color[0], l.color[1], l.color[2], 0.0]);
                packed.extend([l.dir[0], l.dir[1], l.cone[0], l.cone[1], first as f32, count, l.penumbra, 0.0]);
            }
        }
        packed.truncate(draw::MAX_LIGHTS * 16);
        if !packed.is_empty() {
            self.queue.write_buffer(&self.lights, 0, bytemuck::cast_slice(&packed));
        }
        // Lit batches whose lights have occluders: draw the shadow map.
        let shadowed = (0..packed.len() / 16).any(|i| packed[i * 16 + 13] > 0.0);
        if shadowed && batches.iter().any(|b| b.lit.is_some()) {
            self.draw_shadow_map(&edges, packed.len() / 16);
        }
        let mut params = vec![0u8; (stride * (batches.len() as u64 + 1)) as usize];
        for (i, b) in batches.iter().enumerate() {
            let at = stride as usize * (i + 1);
            let mut slot = [0.0f32; draw::MAX_PARAMS + 8];
            slot[..draw::MAX_PARAMS].copy_from_slice(&b.params);
            if let Some(set) = b.lit.and_then(|k| lights.get(k as usize)) {
                let first = firsts[b.lit.unwrap() as usize].min(draw::MAX_LIGHTS);
                let n = set.lights.len().min(draw::MAX_LIGHTS - first);
                let [r, g, bl] = set.ambient;
                let bump = if b.normal.is_some() { 1.0 } else { 0.0 };
                slot[draw::MAX_PARAMS..].copy_from_slice(&[r, g, bl, 1.0, 1.0, first as f32, n as f32, bump]);
            }
            params[at..at + PARAMS_SIZE as usize].copy_from_slice(bytemuck::cast_slice(&slot));
        }
        let pbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: &params,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let pbind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.params_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &pbuf,
                    offset: 0,
                    size: wgpu::BufferSize::new(PARAMS_SIZE),
                }),
            }],
        });
        // One aligned program slot per GPU particle batch.
        let progs = self.particle_programs(batches);
        // Each 3D scene draws between the 2D batches before and after its
        // split: 2D behind it, the scene, 2D on top (up to the next scene).
        let mut scenes: Vec<(usize, &draw::Scene3d)> = scenes3d
            .iter()
            .filter(|s| !s.draws.is_empty())
            .filter_map(|s| s.split.map(|k| (k.min(batches.len()), s)))
            .collect();
        scenes.sort_by_key(|&(k, s)| (k, s.order));
        if !scenes.is_empty() {
            let shadow = scenes.iter().filter_map(|(_, s)| s.light.shadows.map(|sh| sh.size)).max();
            self.prepare_3d(target_size, shadow);
        }
        let [vx, vy, vw, vh] = viewport(target_size, logical, self.scaling);
        let scissor = clip_scissor(target_size, logical, [vx, vy, vw, vh]);
        let mut starts = Vec::with_capacity(batches.len() + 1);
        starts.push(0u32);
        for b in batches {
            starts.push(starts.last().unwrap() + b.verts.len() as u32);
        }
        let draw_range = |pass: &mut wgpu::RenderPass, range: std::ops::Range<usize>| {
            if range.is_empty() {
                return;
            }
            pass.set_bind_group(0, &self.uniform_bind, &[]);
            if let Some(vbuf) = &vbuf {
                pass.set_vertex_buffer(0, vbuf.slice(..));
            }
            let mut clip = None;
            for i in range {
                let b = &batches[i];
                let Some([sx, sy, sw, sh]) = scissor(b.clip) else { continue };
                if clip != Some(b.clip) {
                    pass.set_scissor_rect(sx, sy, sw, sh);
                    clip = Some(b.clip);
                }
                if let Some(p) = &b.particles {
                    let (Some(pg), Some((bind, offsets))) = (&self.particle_gpu, &progs) else { continue };
                    pass.set_pipeline(&pg.pipelines[b.blend.index()]);
                    pass.set_bind_group(1, self.tex_bind(b.texture, b.linear), &[]);
                    pass.set_bind_group(2, bind, &[offsets[i]]);
                    pass.set_index_buffer(pg.indices.slice(..), wgpu::IndexFormat::Uint16);
                    pass.draw_indexed(0..6, 0, 0..p.count);
                    continue;
                }
                if vbuf.is_none() || starts[i] == starts[i + 1] {
                    continue;
                }
                let pipes = match b.shader.checked_sub(BLOOM_SHADER) {
                    Some(k) => &self.builtin[k as usize],
                    None => &self.pipelines[b.shader as usize],
                };
                match pipes.get(b.blend.index()) {
                    Some(p) => pass.set_pipeline(p),
                    None => pass.set_pipeline(&self.extra_pipelines[&(b.shader, b.blend)]),
                }
                pass.set_bind_group(2, &pbind, &[(stride * (i as u64 + 1)) as u32]);
                pass.set_bind_group(1, self.tex_bind(b.texture, b.linear), &[]);
                // Batches without a normal map never read it: any texture.
                // (A post pass's is the 3D depth: lit is None there.)
                if self.shader_images.contains_key(&b.shader) {
                    pass.set_bind_group(3, &self.image_bind(b), &[]);
                } else {
                    pass.set_bind_group(3, self.tex_bind(b.normal.unwrap_or(0), b.linear), &[]);
                }
                pass.draw(starts[i]..starts[i + 1], 0..1);
            }
        };
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            // Clear the whole target to black (letterbox), then the canvas to
            // bg; a `canvas` image is cleared to its background as it is.
            let clear = match self.canvas_clear {
                Some([r, g, b, a]) => wgpu::Color { r: r as f64, g: g as f64, b: b as f64, a: a as f64 },
                None if self.transparent => wgpu::Color::TRANSPARENT,
                None => wgpu::Color::BLACK,
            };
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(clear), store: wgpu::StoreOp::Store },
                })],
                timestamp_writes: self.pass_timing(),
                ..Default::default()
            });
            pass.set_viewport(vx, vy, vw, vh, 0.0, 1.0);
            pass.set_pipeline(&self.pipelines[0][0]);
            pass.set_bind_group(0, &self.uniform_bind, &[]);
            pass.set_bind_group(2, &pbind, &[0]);
            // Background: a full-canvas quad (keeps the letterbox black).
            let (lw, lh) = (logical.0 as f32, logical.1 as f32);
            let bgq: Vec<Vertex> = [[0.0, 0.0], [lw, 0.0], [lw, lh], [0.0, 0.0], [lw, lh], [0.0, lh]]
                .map(|pos| Vertex { pos, uv: [4.0 / 128.0, 68.0 / 72.0], color: bg })
                .to_vec();
            let bgbuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytemuck::cast_slice(&bgq),
                usage: wgpu::BufferUsages::VERTEX,
            });
            pass.set_bind_group(1, &self.textures[0].bind, &[]);
            pass.set_bind_group(3, &self.textures[0].bind, &[]);
            pass.set_vertex_buffer(0, bgbuf.slice(..));
            if self.canvas_clear.is_none() {
                pass.draw(0..6, 0..1);
            }
            draw_range(&mut pass, 0..scenes.first().map_or(batches.len(), |s| s.0));
        }
        let kept = self.keep_depth.and_then(|k| scenes3d.get(k));
        for (n, &(split, scene)) in scenes.iter().enumerate() {
            let keep = kept.is_some_and(|k| std::ptr::eq(k, scene));
            if let Some(rect) = scissor(scene.clip) {
                self.draw_3d(&mut enc, target, [vx, vy, vw, vh], rect, logical, scene, keep);
                if keep {
                    self.copy_depth(&mut enc);
                }
            }
            let end = scenes.get(n + 1).map_or(batches.len(), |s| s.0);
            if end == split {
                continue;
            }
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                timestamp_writes: self.pass_timing(),
                ..Default::default()
            });
            pass.set_viewport(vx, vy, vw, vh, 0.0, 1.0);
            draw_range(&mut pass, split..end);
        }
        self.queue.submit([enc.finish()]);
    }

    /// Draw the shadow map's first `rows` rows (one per light) from the
    /// frame's occluder `edges` (4 floats each); the lights are already in
    /// `self.lights`. Makes the pass the first time.
    fn draw_shadow_map(&mut self, edges: &[f32], rows: usize) {
        if self.shadow_gpu.is_none() {
            let device = &self.device;
            let edge_rows = (draw::MAX_EDGES as u32).div_ceil(EDGES_W);
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("occluder edges"),
                size: wgpu::Extent3d { width: EDGES_W, height: edge_rows, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("shadow map"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(LIGHTS_SIZE),
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: false },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                ],
            });
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("shadow map"),
                layout: &layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: self.lights.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&texture.create_view(&Default::default())) },
                ],
            });
            let source = SHADOW_FS
                .replace("MAX_LIGHTS", &format!("{}u", draw::MAX_LIGHTS))
                .replace("SHADOW_W", &format!("{SHADOW_W}u"))
                .replace("EDGES_W", &format!("{EDGES_W}u"));
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("shadow map"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("shadow map"),
                bind_group_layouts: &[Some(&layout)],
                ..Default::default()
            });
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("shadow map"),
                layout: Some(&pl),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs"), buffers: &[], compilation_options: Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba8Unorm,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            });
            self.shadow_gpu = Some(ShadowGpu { pipeline, bind, edges: texture });
        }
        let sg = self.shadow_gpu.as_ref().unwrap();
        let n = (edges.len() / 4).min(draw::MAX_EDGES);
        if n > 0 {
            // Whole rows of EDGES_W texels, the last one padded.
            let rows_of = (n as u32).div_ceil(EDGES_W);
            let mut data = edges[..n * 4].to_vec();
            data.resize((rows_of * EDGES_W * 4) as usize, 0.0);
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &sg.edges, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                bytemuck::cast_slice(&data),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(EDGES_W * 16), rows_per_image: None },
                wgpu::Extent3d { width: EDGES_W, height: rows_of, depth_or_array_layers: 1 },
            );
        }
        let view = self.shadow_map.create_view(&Default::default());
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow map"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                ..Default::default()
            });
            let rows = rows.clamp(1, draw::MAX_LIGHTS) as u32;
            pass.set_scissor_rect(0, 0, SHADOW_W, rows);
            pass.set_pipeline(&sg.pipeline);
            pass.set_bind_group(0, &sg.bind, &[]);
            pass.draw(0..3, 0..1);
        }
        self.queue.submit([enc.finish()]);
    }

    /// The GPU particle batches' programs in one uniform buffer, one aligned
    /// slot each, and each batch's offset into it (by batch index); None
    /// when the frame has none. Makes the particle pipelines the first time.
    fn particle_programs(&mut self, batches: &[Batch]) -> Option<(wgpu::BindGroup, Vec<u32>)> {
        if batches.iter().all(|b| b.particles.is_none()) {
            return None;
        }
        if self.particle_gpu.is_none() {
            let layout = crate::particles_gpu::program_layout(&self.device);
            let pl = self.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("particles"),
                bind_group_layouts: &[Some(&self.uniform_layout), Some(&self.tex_layout), Some(&layout)],
                ..Default::default()
            });
            let pipelines = crate::particles_gpu::pipelines(&self.device, &pl, self.draw_format);
            let indices = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("particle quad"),
                contents: bytemuck::cast_slice(&crate::particles_gpu::INDICES),
                usage: wgpu::BufferUsages::INDEX,
            });
            self.particle_gpu = Some(ParticleGpu { pipelines, layout, indices, programs: None });
        }
        let size = crate::particles_gpu::PROGRAM_SIZE;
        let stride = (self.device.limits().min_uniform_buffer_offset_alignment as u64).max(size);
        let n = batches.iter().filter(|b| b.particles.is_some()).count() as u64;
        let mut data = vec![0u8; (stride * n) as usize];
        let mut offsets = vec![0u32; batches.len()];
        let mut k = 0u64;
        for (i, b) in batches.iter().enumerate() {
            if let Some(p) = &b.particles {
                let at = (stride * k) as usize;
                let bytes: &[u8] = bytemuck::cast_slice(&p.words);
                data[at..at + bytes.len()].copy_from_slice(bytes);
                offsets[i] = (stride * k) as u32;
                k += 1;
            }
        }
        let pg = self.particle_gpu.as_mut().unwrap();
        let need = data.len() as u64;
        if pg.programs.as_ref().is_none_or(|p| p.2 < need) {
            // Room for twice as many, so a growing effect doesn't remake it every frame.
            let cap = need.next_power_of_two().max(stride * 4);
            let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("particle programs"),
                size: cap,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("particle programs"),
                layout: &pg.layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &buf, offset: 0, size: wgpu::BufferSize::new(size) }),
                }],
            });
            pg.programs = Some((buf, bind, cap));
        }
        let (buf, bind, _) = pg.programs.as_ref().unwrap();
        self.queue.write_buffer(buf, 0, &data);
        Some((bind.clone(), offsets))
    }

    /// The 3D pipeline, made on first use so 2D games never build it.
    fn three(&mut self) -> &mut Three {
        if self.three.is_none() {
            let device = &self.device;
            let uniform = wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            };
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("3d"),
                entries: &[
                    uniform,
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Depth,
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                        count: None,
                    },
                ],
            });
            let shadow_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("shadow"), entries: &[uniform] });
            let shadow_pipe = shadow_pipeline(device, &shadow_layout);
            let no_shadow = shadow_texture(device, 1);
            let shadow_samp = device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("shadow"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                compare: Some(wgpu::CompareFunction::LessEqual),
                ..Default::default()
            });
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("3d"),
                bind_group_layouts: &[Some(&layout), Some(&self.tex_layout)],
                ..Default::default()
            });
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("3d"),
                source: wgpu::ShaderSource::Wgsl(format!("{COMMON_3D}{VS_3D}{FINISH_3D}{DEFAULT_FS_3D}").into()),
            });
            let pipelines = pipelines_3d(device, &pl, &module, self.draw_format);
            let shader_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("3d shaders"),
                bind_group_layouts: &[Some(&layout), Some(&self.tex_layout), Some(&self.params_layout)],
                ..Default::default()
            });
            self.three = Some(Three {
                pipelines,
                layout,
                depth: None,
                shader_layout,
                shaders: HashMap::new(),
                shadow: None,
                no_shadow,
                shadow_samp,
                shadow_pipe,
                shadow_layout,
            });
        }
        self.three.as_mut().unwrap()
    }

    /// The 3D pipeline, a depth buffer the size of the target, and the
    /// pipelines of every `defshader` shader that can draw meshes. They are
    /// all built the first time a frame draws in 3D (and again after the
    /// shaders change), not when a draw first uses one, so a shader's first
    /// draw later on doesn't stall the frame it appears in.
    fn prepare_3d(&mut self, target_size: (u32, u32), shadow_size: Option<u32>) {
        let device = self.device.clone();
        let format = self.draw_format;
        let mut sources: Vec<(u32, String)> = self
            .shaders3d
            .iter()
            .filter(|(id, _)| self.three.as_ref().is_none_or(|t| !t.shaders.contains_key(*id)))
            .filter_map(|(id, (_, src))| Some((*id, src.as_ref().ok()?.clone())))
            .collect();
        sources.sort_unstable_by_key(|(id, _)| *id);
        let three = self.three();
        for (id, src) in sources {
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("3d shader"), source: wgpu::ShaderSource::Wgsl(src.into()) });
            let pipes = pipelines_3d(&device, &three.shader_layout, &module, format);
            three.shaders.insert(id, pipes);
        }
        if three.depth.as_ref().map(|d| d.1) != Some(target_size) {
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("depth"),
                size: wgpu::Extent3d { width: target_size.0, height: target_size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                // TEXTURE_BINDING: `copy_depth` reads it.
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            three.depth = Some((tex.create_view(&Default::default()), target_size));
        }
        // The shadow map, as big as the biggest a scene asks for (kept, so a
        // game that turns shadows off and on doesn't remake it).
        if let Some(n) = shadow_size
            && three.shadow.as_ref().is_none_or(|s| s.1 < n)
        {
            three.shadow = Some((shadow_texture(&device, n), n));
        }
    }

    /// Draw a scene's meshes over `target` with a fresh depth buffer (after
    /// `prepare_3d`), inside the `scissor` box (physical pixels).
    fn draw_3d(
        &self,
        enc: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        [vx, vy, vw, vh]: [f32; 4],
        [sx, sy, sw, sh]: [u32; 4],
        logical: (u32, u32),
        scene: &draw::Scene3d,
        keep_depth: bool,
    ) {
        let vp = scene.view_proj(logical);
        let l = &scene.light;
        // U3 in COMMON_3D: every member a vec4 (or a mat4), so std140 packs
        // them with no gaps.
        let mut u = [0.0f32; U3_FLOATS];
        u[..16].copy_from_slice(&vp);
        u[16..19].copy_from_slice(&l.dir);
        u[20..23].copy_from_slice(&l.color);
        u[24..27].copy_from_slice(&l.ambient);
        let points = scene.point_lights();
        u[28..31].copy_from_slice(&scene.camera.pos);
        u[31] = points.len() as f32;
        if let Some(f) = scene.camera.fog {
            u[32..35].copy_from_slice(&f.color);
            u[35] = 1.0;
            (u[36], u[37]) = (f.near, f.far);
        }
        if let Some(cut) = scene.cut_y {
            (u[38], u[39]) = (cut, 1.0);
        }
        if scene.face_shade {
            u[19] = 1.0;
        }
        for (k, p) in points.iter().enumerate() {
            let at = 40 + k * 8;
            u[at..at + 3].copy_from_slice(&p.pos);
            u[at + 3] = p.range;
            u[at + 4..at + 7].copy_from_slice(&p.color);
        }
        let at = U3_FLOATS - U3_SHADOW - 4;
        u[at] = logical.0 as f32;
        u[at + 1] = logical.1 as f32;
        u[at + 2] = self.time;
        // Opaque meshes near to far, then see-through ones, then billboards
        // far to near; what can't show is left out (`Scene3d::plan`).
        // A shader with a vertex part moves the vertices anywhere: no bounds,
        // so its draws are never culled.
        let warps = |d: &draw::Draw3d| d.shader.as_ref().is_some_and(|s| self.warping.contains(&s.0));
        let plan = scene.plan(logical, |d| draw::DrawInfo {
            bounds: self.meshes.get(d.mesh as usize).filter(|m| m.buffers.is_some() && !warps(d)).map(|m| m.bounds),
            see_through: self.see_through(d),
        });
        if plan.is_empty() {
            return;
        }
        let instances: Vec<Instance> = plan
            .iter()
            .map(|&(i, model)| {
                let d = &scene.draws[i];
                let n = crate::mesh::normal_matrix(&model);
                let col = |i: usize, w: f32| [n[i][0], n[i][1], n[i][2], w];
                Instance {
                    model,
                    normal: [col(0, if d.unlit { 1.0 } else { 0.0 }), col(1, d.uv_offset[0]), col(2, d.uv_offset[1])],
                    tint: d.tint,
                    uv_rect: d.uv_rect,
                }
            })
            .collect();
        // Ribbons' strips for this camera, in one vertex and index buffer:
        // each one's (first index, index count) by its place in the plan.
        let mut strips: Vec<Option<(u32, u32)>> = vec![None; plan.len()];
        let (mut rverts, mut ridx) = (Vec::new(), Vec::new());
        for (k, &(i, _)) in plan.iter().enumerate() {
            if let Some(r) = &scene.draws[i].ribbon {
                let (v, ix) = crate::mesh::ribbon_strip(&scene.camera, r);
                let base = rverts.len() as u32;
                strips[k] = Some((ridx.len() as u32, ix.len() as u32));
                ridx.extend(ix.into_iter().map(|x| x + base));
                rverts.extend(v);
            }
        }
        let ribbon_bufs = (!ridx.is_empty()).then(|| {
            let vb = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("ribbons"),
                contents: bytemuck::cast_slice(&rverts),
                usage: wgpu::BufferUsages::VERTEX,
            });
            let ib = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("ribbon indices"),
                contents: bytemuck::cast_slice(&ridx),
                usage: wgpu::BufferUsages::INDEX,
            });
            (vb, ib)
        });
        let ibuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("3d instances"),
            contents: bytemuck::cast_slice(&instances),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let three = self.three.as_ref().unwrap();
        let mut sun_map = &three.no_shadow;
        if let (Some(sh), Some((map, size)), false) = (l.shadows, &three.shadow, scene.face_shade) {
            let sh = crate::mesh::Shadows { size: *size, ..sh };
            let (lvp, texel, range) = crate::mesh::sun_shadow_view(&scene.camera, scene.aspect(logical), l.dir, &sh);
            let at = U3_FLOATS - U3_SHADOW;
            u[at..at + 16].copy_from_slice(&lvp);
            // Depth bias and normal offset of a texel and a half: no acne on lit faces,
            // and shadows that still meet what casts them.
            u[at + 16..at + 20].copy_from_slice(&[1.0, 1.0 / *size as f32, sh.soft, 1.5 * texel / range]);
            u[at + 20] = 1.5 * texel;
            self.draw_shadow(enc, three, map, &lvp, scene, &warps);
            sun_map = map;
        }
        let uniform = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("3d"),
            contents: bytemuck::cast_slice(&u),
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("3d"),
            layout: &three.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(sun_map) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&three.shadow_samp) },
            ],
        });
        // A run of draws of one mesh with one image, sampler, blend and
        // shader is one instanced call: a batch's items, or single commands
        // that sort next to each other. A ribbon is a call of its own.
        let state = |k: usize| {
            let d = &scene.draws[plan[k].0];
            let one = if d.ribbon.is_some() { k } else { usize::MAX };
            (d.mesh, d.texture, d.linear, wrap_index(d.linear, d.repeat), d.blend, one, d.shader.as_deref())
        };
        let mut runs = Vec::new();
        let mut start = 0;
        while start < plan.len() {
            let mut end = start + 1;
            while end < plan.len() && state(end) == state(start) {
                end += 1;
            }
            runs.push((start, end));
            start = end;
        }
        // Each shader run's params in an aligned slot of one buffer.
        let stride = (self.device.limits().min_uniform_buffer_offset_alignment as u64).max(PARAMS_SIZE);
        let shaded: Vec<usize> = runs.iter().enumerate().filter(|(_, r)| scene.draws[plan[r.0].0].shader.is_some()).map(|(i, _)| i).collect();
        let mut slot_of = vec![0u32; runs.len()];
        let pbind = (!shaded.is_empty()).then(|| {
            let mut data = vec![0u8; (stride * shaded.len() as u64) as usize];
            for (k, &i) in shaded.iter().enumerate() {
                let sh = scene.draws[plan[runs[i].0].0].shader.as_deref().unwrap();
                let at = (stride * k as u64) as usize;
                let bytes: &[u8] = bytemuck::cast_slice(&sh.1);
                data[at..at + bytes.len()].copy_from_slice(bytes);
                slot_of[i] = (stride * k as u64) as u32;
            }
            let buf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("3d shader params"), contents: &data, usage: wgpu::BufferUsages::UNIFORM });
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("3d shader params"),
                layout: &self.params_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer: &buf, offset: 0, size: wgpu::BufferSize::new(PARAMS_SIZE) }),
                }],
            })
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("3d"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &three.depth.as_ref().unwrap().0,
                // Kept for `copy_depth` when a post reads it.
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: if keep_depth { wgpu::StoreOp::Store } else { wgpu::StoreOp::Discard } }),
                stencil_ops: None,
            }),
            timestamp_writes: self.pass_timing(),
            ..Default::default()
        });
        pass.set_viewport(vx, vy, vw, vh, 0.0, 1.0);
        pass.set_scissor_rect(sx, sy, sw, sh);
        pass.set_bind_group(0, &bind, &[]);
        pass.set_vertex_buffer(1, ibuf.slice(..));
        let mut pipeline = None;
        for (i, &(start, end)) in runs.iter().enumerate() {
            let d = &scene.draws[plan[start].0];
            let key = (d.shader.as_ref().map(|b| b.0), d.blend);
            if pipeline != Some(key) {
                let pipe = match key.0 {
                    None => Some(&three.pipelines[d.blend.index()]),
                    Some(id) => three.shaders.get(&id).map(|p| &p[d.blend.index()]),
                };
                // A shader without a mesh module was refused when parsed.
                let Some(pipe) = pipe else { continue };
                pass.set_pipeline(pipe);
                pipeline = Some(key);
            }
            if let (Some(_), Some(pb)) = (key.0, &pbind) {
                pass.set_bind_group(2, pb, &[slot_of[i]]);
            }
            pass.set_bind_group(1, self.tex_bind3d(d), &[]);
            if let (Some((first, count)), Some((vb, ib))) = (strips[start], &ribbon_bufs) {
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(first..first + count, 0, start as u32..end as u32);
                continue;
            }
            let Some(m) = self.meshes.get(d.mesh as usize) else { continue };
            if let Some((vb, ib)) = &m.buffers {
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..m.count, 0, start as u32..end as u32);
            }
        }
    }

    /// Draw what casts the sun's shadow into its map: the opaque, lit meshes (not
    /// billboards, ribbons, glows, see-through or vertex-moving ones) that reach the
    /// map's view, all of them, not only those the camera sees.
    fn draw_shadow(&self, enc: &mut wgpu::CommandEncoder, three: &Three, map: &wgpu::TextureView, lvp: &crate::mesh::Mat4, scene: &draw::Scene3d, warps: &dyn Fn(&draw::Draw3d) -> bool) {
        let mut casters: Vec<(u32, Instance)> = Vec::new();
        for d in &scene.draws {
            if d.billboard.is_some() || d.ribbon.is_some() || d.blend != draw::Blend::Alpha || d.unlit || warps(d) || self.see_through(d) {
                continue;
            }
            let Some(m) = self.meshes.get(d.mesh as usize).filter(|m| m.buffers.is_some()) else { continue };
            if crate::mesh::outside_view(&crate::mesh::mul(lvp, &d.model), m.bounds.0, m.bounds.1) {
                continue;
            }
            casters.push((d.mesh, Instance { model: d.model, normal: [[0.0; 4]; 3], tint: [0.0; 4], uv_rect: [0.0; 4] }));
        }
        // Same meshes next to each other, so each mesh is one instanced call.
        casters.sort_by_key(|c| c.0);
        let instances: Vec<Instance> = casters.iter().map(|c| c.1).collect();
        let uniform = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("shadow"), contents: bytemuck::cast_slice(lvp), usage: wgpu::BufferUsages::UNIFORM });
        let bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow"),
            layout: &three.shadow_layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() }],
        });
        let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shadow"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: map,
                depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        if instances.is_empty() {
            return;
        }
        let ibuf = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("shadow instances"), contents: bytemuck::cast_slice(&instances), usage: wgpu::BufferUsages::VERTEX });
        pass.set_pipeline(&three.shadow_pipe);
        pass.set_bind_group(0, &bind, &[]);
        pass.set_vertex_buffer(1, ibuf.slice(..));
        let mut start = 0;
        while start < casters.len() {
            let mesh = casters[start].0;
            let mut end = start + 1;
            while end < casters.len() && casters[end].0 == mesh {
                end += 1;
            }
            if let Some((vb, ib)) = &self.meshes[mesh as usize].buffers {
                pass.set_vertex_buffer(0, vb.slice(..));
                pass.set_index_buffer(ib.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..self.meshes[mesh as usize].count, 0, start as u32..end as u32);
            }
            start = end;
        }
    }

    /// Render offscreen and return RGBA8 pixels (for screenshots / tests).
    pub fn render_to_image<'v, N: crate::node::Node<'v>>(
        &mut self,
        size: (u32, u32),
        background: [f32; 4],
        view: impl IntoIterator<Item = N>,
        overlay: Option<&str>,
    ) -> Result<image::RgbaImage> {
        self.render_to_image_at(size, size, background, view, overlay)
    }

    /// Render the `logical` canvas offscreen into an image of `size` pixels,
    /// as a window of that size would show it: shapes, text and 3D are drawn
    /// at `size`, sprites are sampled up with the game's filter (`shot --scale`).
    pub fn render_to_image_at<'v, N: crate::node::Node<'v>>(
        &mut self,
        logical: (u32, u32),
        size: (u32, u32),
        background: [f32; 4],
        view: impl IntoIterator<Item = N>,
        overlay: Option<&str>,
    ) -> Result<image::RgbaImage> {
        let limits = self.device.limits();
        let max = limits.max_texture_dimension_2d;
        anyhow::ensure!(
            size.0 <= max && size.1 <= max,
            "an image of {} x {} is larger than this GPU allows ({max} x {max})",
            size.0,
            size.1
        );
        // The pixels come back through one buffer, which has its own limit.
        let row = (size.0 * 4).div_ceil(256) * 256;
        anyhow::ensure!(
            row as u64 * size.1 as u64 <= limits.max_buffer_size,
            "an image of {} x {} is larger than this GPU can read back ({} MiB at most)",
            size.0,
            size.1,
            limits.max_buffer_size >> 20
        );
        let tex = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view_tex = tex.create_view(&Default::default());
        // The image's aspect is the canvas's (up to rounding): fill it exactly.
        let saved = self.scaling;
        if size != logical {
            self.scaling = Scaling::Stretch;
        }
        let problems = self.render(&view_tex, size, logical, background, view, overlay);
        self.scaling = saved;
        for p in problems {
            eprintln!("draw: {p}");
        }
        let buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: row as u64 * size.1 as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buf,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row), rows_per_image: None },
            },
            wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
        );
        self.queue.submit([enc.finish()]);
        let slice = buf.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        self.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| anyhow!("{e:?}"))?;
        let data = slice.get_mapped_range().map_err(|e| anyhow!("{e:?}"))?;
        let mut img = image::RgbaImage::new(size.0, size.1);
        let bgra = matches!(self.format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
        for y in 0..size.1 {
            for x in 0..size.0 {
                let i = (y * row + x * 4) as usize;
                let p = &data[i..i + 4];
                let px = if bgra { [p[2], p[1], p[0], p[3]] } else { [p[0], p[1], p[2], p[3]] };
                img.put_pixel(x, y, image::Rgba(px));
            }
        }
        Ok(img)
    }
}

/// The image a mesh file colours itself with: its one image as it is, or
/// its images shrunk or grown into the slots of an atlas, with the slot
/// after them white (`mesh::MeshImages`). An image that can't be decoded is
/// said and left white. None when none decodes.
fn mesh_image(mesh: &str, t: &crate::mesh::MeshImages) -> Option<image::RgbaImage> {
    let decoded: Vec<Option<image::RgbaImage>> = t
        .images
        .iter()
        .enumerate()
        .map(|(k, b)| match crate::load::load::<crate::load_media::NetImage>(b.as_slice()) {
            Ok(i) => Some(i.0),
            Err(e) => {
                eprintln!("mesh {mesh}: image {k}: {e}");
                None
            }
        })
        .collect();
    if t.grid == 0 {
        return decoded.into_iter().next().flatten();
    }
    if decoded.iter().all(Option::is_none) {
        return None;
    }
    let side = t.grid * t.slot;
    let mut atlas = image::RgbaImage::from_pixel(side, side, image::Rgba([255; 4]));
    for (k, img) in decoded.iter().enumerate() {
        let Some(img) = img else { continue };
        let fit = image::imageops::resize(img, t.slot, t.slot, image::imageops::FilterType::Triangle);
        let (x, y) = ((k as u32 % t.grid) * t.slot, (k as u32 / t.grid) * t.slot);
        image::imageops::replace(&mut atlas, &fit, x as i64, y as i64);
    }
    Some(atlas)
}

/// The 3D pass's pipelines for one shader module, one per blend
/// (`draw::Blend::index`).
fn pipelines_3d(device: &wgpu::Device, pl: &wgpu::PipelineLayout, module: &wgpu::ShaderModule, format: wgpu::TextureFormat) -> [wgpu::RenderPipeline; 2] {
    // One pipeline per blend (`draw::Blend::index`): `add` tests
    // depth but doesn't write it, so glows never hide each other.
    draw::Blend::ALL.map(|blend| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("3d"),
        layout: Some(pl),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<crate::mesh::Vertex3>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x4, 11 => Float32x2],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![
                        3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4,
                        7 => Float32x4, 8 => Float32x4, 9 => Float32x4, 10 => Float32x4, 12 => Float32x4
                    ],
                }),
            ],
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(match blend {
                    draw::Blend::Alpha => wgpu::BlendState::ALPHA_BLENDING,
                    other => blend_state(other),
                }),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        // No culling: open meshes and mirrored scales still show.
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(blend == draw::Blend::Alpha),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    }))
}

/// A square depth texture for the sun's shadow map, `size` texels a side.
fn shadow_texture(device: &wgpu::Device, size: u32) -> wgpu::TextureView {
    let size = size.clamp(1, device.limits().max_texture_dimension_2d);
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("shadow map"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SHADOW_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

/// The shadow pass's pipeline: mesh vertices and instances (as `pipelines_3d`
/// lays them out) into depth only, pushed back along their slope a little so
/// a lit face doesn't shadow itself.
fn shadow_pipeline(device: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("shadow"), source: wgpu::ShaderSource::Wgsl(SHADOW_3D.into()) });
    let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("shadow"), bind_group_layouts: &[Some(layout)], ..Default::default() });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("shadow"),
        layout: Some(&pl),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[
                Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<crate::mesh::Vertex3>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                }),
                Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<Instance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![3 => Float32x4, 4 => Float32x4, 5 => Float32x4, 6 => Float32x4],
                }),
            ],
        },
        fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs"), compilation_options: Default::default(), targets: &[] }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: SHADOW_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::LessEqual),
            stencil: Default::default(),
            bias: wgpu::DepthBiasState { constant: 0, slope_scale: 1.5, clamp: 0.0 },
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// A canvas on its way out of the GPU (`Gpu::canvas_copy`).
pub struct CanvasCopy {
    pub buf: wgpu::Buffer,
    pub size: (u32, u32),
    /// Bytes per row in `buf` (padded to wgpu's copy alignment).
    pub row: u32,
    /// The texture is BGRA: swap red and blue.
    pub bgra: bool,
    /// The texture is HDR_FORMAT (linear half floats), not 8-bit sRGB.
    pub half: bool,
}

impl CanvasCopy {
    /// The pixels as a PNG (RGBA, sRGB, as `shot` writes them), once `buf`
    /// is mapped.
    pub fn png(&self) -> Result<Vec<u8>, String> {
        let (w, h) = self.size;
        let rgba = self.rgba()?;
        let mut png = Vec::new();
        image::ImageEncoder::write_image(image::codecs::png::PngEncoder::new(&mut png), &rgba, w, h, image::ExtendedColorType::Rgba8).map_err(|e| format!("PNG: {e}"))?;
        Ok(png)
    }

    /// The pixels as RGBA bytes (sRGB, rows packed), once `buf` is mapped;
    /// unmaps it.
    pub fn rgba(&self) -> Result<Vec<u8>, String> {
        let (w, h) = self.size;
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        {
            let data = self.buf.slice(..).get_mapped_range().map_err(|e| format!("{e:?}"))?;
            for y in 0..h {
                let to = &mut rgba[(y * w * 4) as usize..][..(w * 4) as usize];
                if self.half {
                    let from = &data[(y * self.row) as usize..][..(w * 8) as usize];
                    for (o, c) in to.iter_mut().zip(from.chunks_exact(2)) {
                        *o = half_to_u8(u16::from_le_bytes([c[0], c[1]]));
                    }
                    // Alpha is stored as it is, not sRGB-encoded.
                    for (k, a) in from.chunks_exact(8).enumerate() {
                        to[k * 4 + 3] = (half_to_f32(u16::from_le_bytes([a[6], a[7]])).clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                    continue;
                }
                to.copy_from_slice(&data[(y * self.row) as usize..][..(w * 4) as usize]);
                if self.bgra {
                    to.chunks_exact_mut(4).for_each(|p| p.swap(0, 2));
                }
            }
        }
        self.buf.unmap();
        Ok(rgba)
    }
}

/// A half float (IEEE binary16) as an f32.
fn half_to_f32(h: u16) -> f32 {
    let (sign, exp, frac) = ((h >> 15) as u32, ((h >> 10) & 0x1f) as u32, (h & 0x3ff) as u32);
    let mag = match exp {
        0 => frac as f32 / 1024.0 / 16384.0,
        31 => if frac == 0 { f32::INFINITY } else { f32::NAN },
        _ => f32::from_bits(((exp + 112) << 23) | (frac << 13)),
    };
    if sign == 1 { -mag } else { mag }
}

/// A linear half-float colour channel as an 8-bit sRGB one, clamped.
fn half_to_u8(h: u16) -> u8 {
    let c = half_to_f32(h);
    let c = if c.is_nan() { 0.0 } else { c.clamp(0.0, 1.0) };
    let s = if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round() as u8
}

/// A batch's uniform slot: its shader's parameters, then its lit group's
/// ambient and which lights it gets (`YsParams` in the shaders).
const PARAMS_SIZE: u64 = (draw::MAX_PARAMS * 4 + 32) as u64;

/// One `YsLight` is four vec4s.
const LIGHT_SIZE: u64 = 64;
const LIGHTS_SIZE: u64 = LIGHT_SIZE * draw::MAX_LIGHTS as u64;

/// Turns a batch's or scene's clip (x0 y0 x1 y1, logical pixels) into a
/// scissor box x y w h in the target's pixels, edges rounded so that clips
/// sharing an edge neither overlap nor leave a gap. None: nothing is left.
fn clip_scissor(target: (u32, u32), logical: (u32, u32), [vx, vy, vw, vh]: [f32; 4]) -> impl Fn(Option<[f32; 4]>) -> Option<[u32; 4]> {
    let (kx, ky) = (vw / logical.0.max(1) as f32, vh / logical.1.max(1) as f32);
    move |clip| {
        let Some([x0, y0, x1, y1]) = clip else { return Some([0, 0, target.0, target.1]) };
        let px = |v: f32, k: f32, o: f32, max: u32| ((o + v * k).round().max(0.0) as u32).min(max);
        let (a, b) = (px(x0, kx, vx, target.0), px(y0, ky, vy, target.1));
        let (c, d) = (px(x1, kx, vx, target.0), px(y1, ky, vy, target.1));
        (c > a && d > b).then_some([a, b, c - a, d - b])
    }
}

/// How each `draw::Blend` mixes a fragment into the target. Colours are
/// straight (not premultiplied) alpha. `Add` adds the colour scaled by its
/// alpha.
pub fn blend_state(blend: draw::Blend) -> wgpu::BlendState {
    match blend {
        // Alpha builds up as "over" does (a + dst (1 - a)), so an opaque
        // target stays opaque and a clear `canvas` keeps the alpha drawn.
        draw::Blend::Alpha => wgpu::BlendState {
            color: wgpu::BlendState::ALPHA_BLENDING.color,
            alpha: wgpu::BlendComponent::OVER,
        },
        draw::Blend::Add => wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        },
        draw::Blend::Copy => wgpu::BlendState::REPLACE,
        // A layer's colours are already multiplied by its alpha (it was
        // drawn over clear with `Alpha`).
        draw::Blend::Over => wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING,
        draw::Blend::Plus => wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::One, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        },
    }
}

/// Packs the depth buffer into `Gpu::depth_copy`: one triangle over the
/// target, each pixel's depth (0..1) as 24 bits in r g b.
const DEPTH_COPY: &str = r#"
@group(0) @binding(0) var depth: texture_2d<f32>;
// Sampled through a nearest sampler, not loaded: on WebGL2 a depth texture
// with no sampler bound is incomplete and reads 0.
@group(0) @binding(1) var near: sampler;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = p.xy / vec2<f32>(textureDimensions(depth));
    let z = clamp(textureSampleLevel(depth, near, uv, 0.0).r, 0.0, 1.0);
    let v = u32(round(z * 16777215.0));
    return vec4<f32>(f32((v >> 16u) & 255u), f32((v >> 8u) & 255u), f32(v & 255u), 255.0) / 255.0;
}
"#;

/// Copies an hdr frame into the target (`Gpu::present`): every pixel as
/// it is, clamped to 0..1 (the target's own sRGB encoding follows).
const PRESENT: &str = r#"
@group(0) @binding(0) var frame: texture_2d<f32>;
@group(0) @binding(1) var near: sampler;
@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
}
@fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = p.xy / vec2<f32>(textureDimensions(frame));
    return clamp(textureSampleLevel(frame, near, uv, 0.0), vec4<f32>(0.0), vec4<f32>(1.0));
}
"#;

/// Stretches an image over the whole target (`Gpu::show_canvas`): one
/// triangle covering it, uv 0..1 across the target.
const BLIT: &str = r#"
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var near: sampler;
struct Out { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32> };
@vertex fn vs(@builtin(vertex_index) i: u32) -> Out {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    return Out(vec4<f32>(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0), vec2<f32>(x, y));
}
@fragment fn fs(o: Out) -> @location(0) vec4<f32> {
    return clamp(textureSampleLevel(image, near, o.uv, 0.0), vec4<f32>(0.0), vec4<f32>(1.0));
}
"#;

/// Two triangles over a whole `logical` canvas, uv 0..1 across it.
fn full_quad(logical: (u32, u32)) -> Vec<Vertex> {
    let (w, h) = (logical.0 as f32, logical.1 as f32);
    [([0.0, 0.0], [0.0, 0.0]), ([w, 0.0], [1.0, 0.0]), ([w, h], [1.0, 1.0]), ([0.0, 0.0], [0.0, 0.0]), ([w, h], [1.0, 1.0]), ([0.0, h], [0.0, 1.0])]
        .map(|(pos, uv)| Vertex { pos, uv, color: [1.0; 4] })
        .to_vec()
}

/// Put the frames layers were drawn into (`ids`, by index in the builder's
/// `layers`) in place of their `draw::LAYER_TEXTURE` ids.
/// 3D draws can name them too (a mesh's `texture` drawn `into` by a group).
fn place_layers(batches: &mut [Batch], scenes3d: &mut [draw::Scene3d], ids: &[u32]) {
    let place = |t: &mut u32| {
        if *t >= draw::LAYER_TEXTURE
            && let Some(&id) = ids.get((*t - draw::LAYER_TEXTURE) as usize)
        {
            *t = id;
            return true;
        }
        false
    };
    for b in batches.iter_mut() {
        // Images its shader reads by name (`image("glow" uv)`).
        for t in &mut b.images {
            place(t);
        }
        // A layer's colour is premultiplied: a sprite of it blends as such,
        // its tint premultiplied too (a half see-through sprite halves it all).
        if place(&mut b.texture) {
            b.blend = match b.blend {
                draw::Blend::Alpha => draw::Blend::Over,
                draw::Blend::Add => draw::Blend::Plus,
                other => other,
            };
            for v in &mut b.verts {
                let a = v.color[3];
                v.color = [v.color[0] * a, v.color[1] * a, v.color[2] * a, a];
            }
        }
    }
    for d in scenes3d.iter_mut().flat_map(|s| s.draws.iter_mut()) {
        place(&mut d.texture);
    }
}

/// The same for the images post passes read by name.
fn place_post_images(posts: &mut [draw::Post], ids: &[u32]) {
    for t in posts.iter_mut().flat_map(|p| p.2.iter_mut()) {
        if *t >= draw::LAYER_TEXTURE
            && let Some(&id) = ids.get((*t - draw::LAYER_TEXTURE) as usize)
        {
            *t = id;
        }
    }
}

/// A batch that draws texture `texture` over the whole canvas with
/// `shader` (a post pass or one of bloom's).
fn quad_batch(texture: u32, shader: u32, params: [f32; draw::MAX_PARAMS], quad: &[Vertex], blend: draw::Blend) -> Batch {
    Batch { texture, shader, params, verts: quad.to_vec(), clip: None, linear: false, blend, particles: None, lit: None, normal: None, images: [0; draw::IMAGE_SLOTS] }
}

/// A shader's pipelines, one per blend mode, from one compiled module.
fn make_pipelines(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    src: &str,
) -> [wgpu::RenderPipeline; draw::Blend::ALL.len()] {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("2d"),
        source: wgpu::ShaderSource::Wgsl(src.into()),
    });
    draw::Blend::ALL.map(|blend| make_pipeline(device, layout, format, &module, blend_state(blend)))
}

fn make_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    format: wgpu::TextureFormat,
    module: &wgpu::ShaderModule,
    blend: wgpu::BlendState,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("2d"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4],
            })],
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some("fs"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(blend),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

impl Textures for Gpu {
    fn region(&mut self, sheet: &str, region: &str) -> Result<draw::Region, String> {
        if !self.atlases.contains_key(sheet) {
            let file = format!("{sheet}.atlas.json");
            let parsed = match self.assets.read(&file) {
                Ok(None) => return Err(format!("{file} is still loading")),
                Ok(Some(bytes)) => crate::load::load::<crate::load::Json>(&bytes)
                    .map_err(|e| e.to_string())
                    .and_then(|v| draw::parse_atlas(&v.0))
                    .map_err(|e| format!("assets/{file}: {e}")),
                Err(e) => Err(e),
            };
            self.atlases.insert(sheet.to_string(), parsed);
        }
        match &self.atlases[sheet] {
            Ok(a) => a.get(region).copied().ok_or_else(|| format!("no region {region:?} in {sheet}.atlas.json")),
            Err(e) => Err(e.clone()),
        }
    }

    fn font(&mut self, name: &str) -> Option<(f32, f32)> {
        self.load_font(name).map(|f| fonts::vmetrics(&f))
    }

    fn glyph(&mut self, font: &str, c: char, em_px: f32, outline_px: f32) -> Option<Glyph> {
        let f = self.load_font(font)?;
        let outline_px = outline_px.clamp(0.0, fonts::MAX_OUTLINE_PX);
        let key = (font.to_string(), (em_px * 4.0).round() as u32, c, (outline_px * 4.0).round() as u32);
        if let Some((advance, im)) = self.glyphs.cache.get(&key) {
            let image = *im;
            return Some(Glyph { advance: *advance, image });
        }
        // A character the font lacks comes from the first of its fallback
        // fonts that has it, with that font's advance, on the same baseline.
        let backup = if fonts::has(&f, c) {
            None
        } else {
            let mut found = None;
            for n in self.font_fallbacks.get(font).cloned().unwrap_or_default() {
                match self.load_font(&n) {
                    Some(g) if fonts::has(&g, c) => {
                        found = Some(g);
                        break;
                    }
                    Some(_) => {}
                    // Still loading (the browser fetches it): nothing yet,
                    // and nothing kept, as for the font itself.
                    None if !self.fonts.contains_key(&n) => return None,
                    None => {}
                }
            }
            found
        };
        // Else a CJK one takes its cell's width, drawn by the `font-fallback`
        // effect's font when there is one.
        let cell = if fonts::has(&f, c) || backup.is_some() { None } else { fonts::cell_advance(c) };
        let advance = cell.unwrap_or_else(|| fonts::advance(backup.as_ref().unwrap_or(&f), c));
        let raster = match (cell, self.fallback.as_mut()) {
            (Some(_), Some(fallback)) => fallback(c, em_px),
            _ => fonts::rasterize(backup.as_ref().unwrap_or(&f), c, em_px),
        };
        let raster = raster.map(|r| if key.3 > 0 { fonts::dilate(&r, key.3 as f32 / 4.0) } else { r });
        let image = raster.and_then(|r| {
            let (x, y) = self.glyphs.place(r.w, r.h)?;
            self.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: self.glyphs.texture.as_ref()?,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x, y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &r.rgba,
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(r.w * 4), rows_per_image: None },
                wgpu::Extent3d { width: r.w, height: r.h, depth_or_array_layers: 1 },
            );
            let n = GLYPH_ATLAS as f32;
            Some(GlyphImage {
                texture: GLYPH_TEXTURE,
                uv: [x as f32 / n, y as f32 / n, (x + r.w) as f32 / n, (y + r.h) as f32 / n],
                offset: r.offset,
                size: [r.w as f32, r.h as f32],
            })
        });
        let copy = image;
        self.glyphs.cache.insert(key, (advance, copy));
        Some(Glyph { advance, image })
    }

    fn shader(&mut self, name: &str) -> Option<(u32, Arc<[draw::ShaderParam]>)> {
        self.shader_names.get(name).cloned()
    }

    fn shader_images(&mut self, id: u32) -> Vec<String> {
        self.shader_images.get(&id).cloned().unwrap_or_default()
    }

    fn shader_works(&mut self, id: u32, three: bool) -> Result<(), String> {
        match (self.shaders3d.get(&id), three) {
            (Some((Some(e), _)), false) if self.warping.contains(&id) => Err(format!("{e}, so it can't draw 2D")),
            (Some((Some(e), _)), false) => Err(format!("it reads inputs only meshes have (world-pos, world-normal or view-dir), so it can't draw 2D:\n{e}")),
            (Some((_, Err(e))), true) => Err(format!("it can't draw meshes:\n{e}")),
            _ => Ok(()),
        }
    }

    fn particles(&mut self, cmd: &serde_json::Value) -> Result<Vec<serde_json::Value>, String> {
        self.particles.expand(cmd, self.vfx_quality)
    }

    fn particle_info(&mut self, cmd: &serde_json::Value, times: &[f64]) -> Result<serde_json::Value, String> {
        let mut v = draw::particle_info_with(&self.particles, cmd, times)?;
        // Whether this renderer draws GPU particles at all (not on a software adapter).
        v["gpu-used"] = serde_json::json!(self.gpu_particles);
        Ok(v)
    }

    fn particle_plan(&mut self, cmd: &serde_json::Value) -> Option<Result<draw::ParticlePlan, String>> {
        if !self.gpu_particles {
            return None;
        }
        let sys = match self.particles.system_for(cmd) {
            Ok(s) => s,
            Err(e) => return Some(Err(e)),
        };
        let inst = match gay_particles::instance(cmd) {
            Ok(i) => i,
            Err(e) => return Some(Err(e)),
        };
        // A system the shader can't take is drawn on the CPU.
        let runs = gay_particles::gpu::plan(&sys, &inst).ok()?;
        Some(Ok(draw::ParticlePlan { sys, inst, runs, quality: self.vfx_quality }))
    }

    fn mesh_bounds(&mut self, mesh: u32) -> Option<([f32; 3], [f32; 3])> {
        self.meshes.get(mesh as usize).map(|m| m.bounds)
    }

    fn mesh_texture(&mut self, mesh: u32) -> Option<(String, bool)> {
        self.mesh_textures.get(&mesh).cloned()
    }

    fn posed_mesh(&mut self, mesh: u32, layers: &[draw::AnimLayer], looping: bool, morph: &[(&str, f32)]) -> Result<u32, String> {
        let Some(rig) = self.rigs.get(&mesh).cloned() else {
            return Err(draw::no_rig(layers, morph));
        };
        let resolved = draw::rig_layers(&rig, layers, looping)?;
        let weights = rig.morph_weights(&resolved, morph)?;
        let mut key: Vec<(usize, u32, u32)> = resolved.iter().map(|l| (l.clip, l.time.to_bits(), l.weight.to_bits())).collect();
        // The morph weights it comes to (not the names asked), after the layers.
        key.extend(weights.iter().enumerate().flat_map(|(m, ws)| ws.iter().enumerate().map(move |(k, w)| (usize::MAX - m, k as u32, w.to_bits()))));
        // The same pose drawn again (this frame or the last): nothing to do.
        if let Some(p) = self.posed.iter_mut().find(|p| p.base == Some(mesh) && p.key == key) {
            p.used = true;
            return Ok(p.id);
        }
        let m = rig.pose_morphed(&resolved, &weights);
        let bytes: &[u8] = bytemuck::cast_slice(&m.verts);
        // A slot of this mesh not drawn yet this frame: write it in place.
        let reuse = self.posed.iter().position(|p| {
            !p.used && p.base == Some(mesh) && self.meshes[p.id as usize].buffers.as_ref().is_some_and(|b| b.0.size() == bytes.len() as u64)
        });
        let at = match reuse {
            Some(i) => {
                let gm = &mut self.meshes[self.posed[i].id as usize];
                self.queue.write_buffer(&gm.buffers.as_ref().unwrap().0, 0, bytes);
                gm.bounds = m.bounds();
                i
            }
            None => {
                let gm = self.upload_mesh(&m);
                match self.posed.iter().position(|p| !p.used && p.base.is_none()) {
                    Some(i) => {
                        self.meshes[self.posed[i].id as usize] = gm;
                        i
                    }
                    None => {
                        self.meshes.push(gm);
                        self.posed.push(Posed { base: None, key: Vec::new(), id: (self.meshes.len() - 1) as u32, used: false });
                        self.posed.len() - 1
                    }
                }
            }
        };
        let p = &mut self.posed[at];
        (p.base, p.key, p.used) = (Some(mesh), key, true);
        Ok(p.id)
    }

    fn mesh_nodes(&mut self, mesh: u32, layers: Option<&[draw::AnimLayer]>, looping: bool, names: &[&str]) -> Result<Vec<crate::mesh::Mat4>, String> {
        let Some(rig) = self.rigs.get(&mesh).cloned() else {
            return Err("attach: this mesh has no nodes to attach to (a glTF file with animations or skins)".into());
        };
        draw::mesh_node_matrices(&rig, layers, looping, names)
    }

    fn mesh_info(&mut self, ask: &serde_json::Value) -> Result<serde_json::Value, String> {
        let name = ask.get("mesh").and_then(serde_json::Value::as_str).ok_or("pick mesh needs mesh: name")?;
        let id = self.mesh(name)?;
        let (lo, hi) = self.meshes[id as usize].bounds;
        let rig = self.rigs.get(&id).cloned();
        draw::mesh_info_of(rig.as_deref(), (lo, hi), ask)
    }

    fn mesh(&mut self, name: &str) -> Result<u32, String> {
        use crate::mesh;
        if let Some(r) = self.mesh_names.get(name) {
            return r.clone();
        }
        let full = name;
        // A hosted game's mesh: built-in by its own name, else its files.
        let (prefix, name) = match draw::unscope(full) {
            Some((id, bare)) => (draw::scope_prefix(id), bare),
            None => (String::new(), full),
        };
        let loaded = match mesh::builtin(name) {
            Some(m) => Ok((m, None)),
            None => {
                // A name with an extension is that file; else try .glb, .gltf, .obj.
                let has_ext = ["glb", "gltf", "obj"].iter().any(|e| name.to_ascii_lowercase().ends_with(&format!(".{e}")));
                let files: Vec<String> =
                    if has_ext { vec![name.to_string()] } else { ["glb", "gltf", "obj"].map(|e| format!("{name}.{e}")).to_vec() };
                let assets = &mut self.assets;
                let mut read = |f: &str| assets.read(&format!("{prefix}{f}"));
                let mut result = Err(format!("no mesh {name:?}: not built in, and no assets/{}", files.join(" or assets/")));
                for f in &files {
                    match read(f) {
                        // Not cached: the page is fetching it, so ask again next frame.
                        Ok(None) => return Err(format!("assets/{f} is still loading")),
                        Err(e) if has_ext => {
                            result = Err(e);
                            break;
                        }
                        Err(_) => continue,
                        Ok(Some(_)) => {}
                    }
                    result = match mesh::load_rigged(f, &mut read) {
                        Ok(m) => Ok(m),
                        Err(mesh::LoadError::Pending(p)) => return Err(format!("assets/{p} is still loading")),
                        Err(mesh::LoadError::Bad(e)) => Err(e),
                    };
                    break;
                }
                result
            }
        };
        let r = loaded.map(|(m, rig)| {
            let gm = self.upload_mesh(&m);
            self.meshes.push(gm);
            let mut id = (self.meshes.len() - 1) as u32;
            if let Some(old) = self.stale_meshes.remove(full) {
                self.meshes.swap(old as usize, id as usize);
                self.meshes.pop();
                id = old;
            }
            match rig {
                Some(rig) => self.rigs.insert(id, Arc::new(rig)),
                None => self.rigs.remove(&id),
            };
            match m.texture.as_ref().and_then(|t| mesh_image(full, t)) {
                Some(img) => {
                    let name = format!("{full}#texture");
                    self.add_image(&name, img);
                    let repeat = m.texture.as_ref().is_some_and(|t| t.grid == 0);
                    self.mesh_textures.insert(id, (name, repeat));
                }
                None => {
                    self.mesh_textures.remove(&id);
                }
            }
            self.forget_poses(id);
            id
        });
        if let Err(e) = &r {
            eprintln!("mesh {e}");
        }
        self.mesh_names.insert(full.to_string(), r.clone());
        r
    }

    fn canvas_fresh(&mut self, name: &str, size: (u32, u32), key: u64) -> bool {
        match self.canvases.get_mut(name) {
            Some(c) => {
                c.seen = true;
                if c.size != size || c.key != key {
                    return false;
                }
            }
            None => return false,
        }
        // The canvases it drew from must be drawn this frame, as they were then.
        let c = &self.canvases[name];
        // So must the http images it drew (`add_image` replaces one).
        c.deps.iter().all(|(d, v)| match self.canvases.get(d) {
            Some(d) => d.seen && d.version == *v,
            None => self.net_images.get(d).is_some_and(|i| i.1 == *v),
        })
    }

    fn canvas_draw(&mut self, name: &str, size: (u32, u32), background: [f32; 4], cmds: &serde_json::Value, scope: &str, linear: bool, key: u64) -> Vec<String> {
        if self.drawing_canvases.iter().any(|d| d.0 == name) {
            return vec!["a canvas can't draw itself".into()];
        }
        let max = self.device.limits().max_texture_dimension_2d;
        if size.0 > max || size.1 > max {
            return vec![format!("{} x {} is larger than this GPU allows ({max} x {max})", size.0, size.1)];
        }
        let old = self.canvases.get(name).map(|c| (c.id, c.size));
        let id = match old {
            Some((id, s)) if s == size => id,
            _ => {
                let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("canvas"),
                    // COPY_SRC: an fs write of the canvas reads it back (canvas_copy).
                    size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: self.draw_format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                });
                let view = texture.create_view(&Default::default());
                // Drawn smoothly it is sampled bilinearly (no mip levels:
                // they would have to be made again at every change).
                let smooth = (self.bind_texture_with(&view, &self.linear_sampler), view.clone());
                let tex = Tex {
                    bind: self.bind_texture(&view),
                    w: size.0 as f32,
                    h: size.1 as f32,
                    texture: Some(texture),
                    name: None,
                    smooth: Some(Some(smooth)),
                    view: Some(view),
                    wrap: Default::default(),
                    // An opaque background stays opaque under what is drawn over it.
                    alpha: if background[3] >= 1.0 { Alpha::Opaque } else { Alpha::Soft },
                };
                match old.map(|o| o.0).or_else(|| self.spare_slots.pop()) {
                    Some(id) => {
                        self.textures[id as usize] = tex;
                        id
                    }
                    None => {
                        self.textures.push(tex);
                        (self.textures.len() - 1) as u32
                    }
                }
            }
        };
        // Known (at its new size) before it is drawn, so what it draws sees it.
        self.canvas_draws += 1;
        self.canvases.insert(name.to_string(), Canvas { id, size, key: 0, seen: true, version: self.canvas_draws, deps: Vec::new() });
        self.drawing_canvases.push((name.to_string(), Vec::new()));
        let mut problems = Vec::new();
        let (mut batches, mut scenes3d, lights, mut posts, layers) = {
            let mut b = draw::Builder::new(self);
            b.linear = linear;
            b.scope = scope.to_string();
            b.logical = Some(size);
            for cmd in cmds.as_array().into_iter().flatten() {
                if let Err(e) = b.command(cmd) {
                    problems.push(e);
                }
            }
            let mut scenes3d = vec![b.scene];
            scenes3d.append(&mut b.clipped);
            (b.batches, scenes3d, b.lights, b.posts, b.layers)
        };
        if !self.in_frame && self.drawing_canvases.len() == 1 {
            // Drawn outside a frame (`render` takes the pool back otherwise).
            self.layer_next = 0;
        }
        let ids = self.draw_layers(layers, size, size);
        place_layers(&mut batches, &mut scenes3d, &ids);
        place_post_images(&mut posts, &ids);
        let view = self.textures[id as usize].view.clone().unwrap();
        // Its posts cover the canvas.
        self.draw_offscreen(&view, size, size, background, &batches, &lights, &scenes3d, &posts);
        let deps = self.drawing_canvases.pop().map(|d| d.1).unwrap_or_default();
        if let Some(c) = self.canvases.get_mut(name) {
            c.key = key;
            c.deps = deps;
        }
        problems
    }

    fn sprite(&mut self, name: &str) -> Option<(u32, f32, f32)> {
        // While a frame is drawn, only a canvas it has drawn already counts
        // (one from the last frame that this one leaves out is going away).
        if let Some(c) = self.canvases.get(name).filter(|c| c.seen || !self.in_frame) {
            // A canvas can't draw itself (a texture can't be read and drawn
            // into in one pass).
            if self.drawing_canvases.iter().any(|d| d.0 == name) {
                return None;
            }
            let found = (c.id, c.size.0 as f32, c.size.1 as f32);
            // The canvas being drawn now depends on this one.
            if let Some((_, deps)) = self.drawing_canvases.last_mut() {
                deps.push((name.to_string(), c.version));
            }
            return Some(found);
        }
        if let (Some((_, version)), Some((_, deps))) = (self.net_images.get(name), self.drawing_canvases.last_mut()) {
            deps.push((name.to_string(), *version));
        }
        if let Some(id) = self.by_name.get(name) {
            return id.map(|i| (i, self.textures[i as usize].w, self.textures[i as usize].h));
        }
        if let Some((img, _)) = self.net_images.get(name).cloned() {
            // http.rs keeps them to MAX_IMAGE_SIDE; a GPU allowing less refuses them here.
            let max = self.device.limits().max_texture_dimension_2d;
            if img.width() > max || img.height() > max {
                eprintln!("http image {name}: {} x {} is larger than this GPU allows ({max} x {max})", img.width(), img.height());
                self.by_name.insert(name.to_string(), None);
                return None;
            }
            let mut id = self.add_texture(img.width(), img.height(), &img);
            if let Some(slot) = self.spare_slots.pop() {
                self.textures.swap(slot as usize, id as usize);
                self.textures.pop();
                id = slot;
            }
            self.textures[id as usize].name = Some(name.to_string());
            self.by_name.insert(name.to_string(), Some(id));
            return Some((id, img.width() as f32, img.height() as f32));
        }
        let file = format!("{name}.png");
        let id = match self.assets.read(&file) {
            Ok(None) => return None,
            Ok(Some(bytes)) => match crate::load::load::<crate::load_media::Png>(&bytes) {
                Ok(crate::load_media::Png(img)) => {
                    let mut id = self.add_texture(img.width(), img.height(), &img);
                    if let Some(old) = self.stale_sprites.remove(name) {
                        self.textures.swap(old as usize, id as usize);
                        self.textures.pop();
                        id = old;
                    }
                    self.textures[id as usize].name = Some(name.to_string());
                    Some(id)
                }
                Err(e) => {
                    eprintln!("sprite assets/{file}: {e}");
                    None
                }
            },
            Err(e) => {
                eprintln!("sprite {e}");
                None
            }
        };
        self.by_name.insert(name.to_string(), id);
        id.map(|i| (i, self.textures[i as usize].w, self.textures[i as usize].h))
    }
}

/// The mip levels of an sRGB RGBA image for smooth sampling, largest first,
/// as (width, height, pixels). Fully transparent pixels take the colour of
/// their visible neighbours first, so filtering at a sprite's edge blends
/// toward its own colour and not toward black. Each smaller level averages
/// 2x2 blocks in linear light, weighted by alpha.
pub fn mip_chain(w: u32, h: u32, mut rgba: Vec<u8>) -> Vec<(u32, u32, Vec<u8>)> {
    bleed(w, h, &mut rgba);
    let to_lin: Vec<f32> = (0..256).map(|i| srgb_to_linear(i as f32 / 255.0)).collect();
    let mut levels = vec![(w, h, rgba)];
    loop {
        let (pw, ph, prev) = levels.last().unwrap();
        let (pw, ph) = (*pw, *ph);
        if pw <= 1 && ph <= 1 {
            break;
        }
        let (nw, nh) = ((pw / 2).max(1), (ph / 2).max(1));
        let mut next = vec![0u8; (nw * nh * 4) as usize];
        for y in 0..nh {
            for x in 0..nw {
                let (mut sum, mut a_sum, mut n) = ([0.0f32; 3], 0.0f32, 0.0f32);
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let (sx, sy) = ((x * 2 + dx).min(pw - 1), (y * 2 + dy).min(ph - 1));
                    let i = ((sy * pw + sx) * 4) as usize;
                    let a = prev[i + 3] as f32 / 255.0;
                    for c in 0..3 {
                        sum[c] += to_lin[prev[i + c] as usize] * a;
                    }
                    a_sum += a;
                    n += 1.0;
                }
                let o = ((y * nw + x) * 4) as usize;
                for c in 0..3 {
                    let lin = if a_sum > 0.0 { sum[c] / a_sum } else { 0.0 };
                    next[o + c] = (linear_to_srgb(lin) * 255.0).round() as u8;
                }
                next[o + 3] = (a_sum / n * 255.0).round() as u8;
            }
        }
        bleed(nw, nh, &mut next);
        levels.push((nw, nh, next));
    }
    levels
}

/// Give fully transparent pixels the average colour of their visible
/// neighbours (alpha stays 0), spreading a few pixels out.
fn bleed(w: u32, h: u32, rgba: &mut [u8]) {
    let (w, h) = (w as i64, h as i64);
    let mut known: Vec<bool> = rgba.chunks_exact(4).map(|p| p[3] != 0).collect();
    if known.iter().all(|&k| k) || !known.iter().any(|&k| k) {
        return;
    }
    for _ in 0..4 {
        let (src, was) = (rgba.to_vec(), known.clone());
        for y in 0..h {
            for x in 0..w {
                let k = (y * w + x) as usize;
                if was[k] {
                    continue;
                }
                let (mut sum, mut n) = ([0u32; 3], 0u32);
                for (dx, dy) in [(-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w || ny >= h || !was[(ny * w + nx) as usize] {
                        continue;
                    }
                    let j = ((ny * w + nx) * 4) as usize;
                    for c in 0..3 {
                        sum[c] += src[j + c] as u32;
                    }
                    n += 1;
                }
                if n > 0 {
                    for c in 0..3 {
                        rgba[k * 4 + c] = ((sum[c] + n / 2) / n) as u8;
                    }
                    known[k] = true;
                }
            }
        }
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

fn error_overlay(b: &mut draw::Builder, msg: &str, logical: (u32, u32)) {
    let (w, h) = (logical.0 as f32, logical.1 as f32);
    let size = if w >= 640.0 { 2.0 } else { 1.0 };
    let cols = ((w - 32.0) / (8.0 * size)) as usize;
    // Online play's problems (a player left, waiting for input) are not the
    // game's fault: they come as "[net] ..." and get their own heading.
    // A bad scene or prefab file comes as "[scene] ..." (src/scenes.rs).
    // "[crash] " and "[stopped] " are the crash screens (src/crash.rs).
    let (head, msg) = if let Some(m) = msg.strip_prefix("[net] ") {
        ("ONLINE GAME", m)
    } else if let Some(m) = msg.strip_prefix("[scene] ") {
        ("SCENE ERROR - fix the file and save", m)
    } else if let Some(m) = msg.strip_prefix("[crash] ") {
        // A panic the window survived (src/crash.rs).
        ("THE ENGINE CRASHED", m)
    } else if let Some(m) = msg.strip_prefix("[stopped] ") {
        // A bundled game's YS error, told to a player (src/crash.rs).
        ("THE GAME STOPPED", m)
    } else {
        ("YS ERROR - fix the code and save", msg)
    };
    let mut lines = vec![head.to_string(), String::new()];
    for l in msg.lines() {
        lines.extend(wrap(l, cols.max(10)));
    }
    let lh = 10.0 * size;
    let box_h = (lines.len() as f32 * lh + 24.0).min(h);
    let bg = serde_json::json!({"rect": [0, 0, w, box_h], "color": "#200a0ef0"});
    let _ = b.command(&bg);
    for (i, l) in lines.iter().enumerate() {
        let color = if i == 0 { [1.0, 0.45, 0.45, 1.0] } else { [1.0, 0.85, 0.85, 1.0] };
        b.text(l, 16.0, 12.0 + i as f32 * lh, size, color);
    }
}

/// Break a line into lines of at most `cols` characters, at spaces where it
/// can, keeping its indent. An empty line stays one empty line.
fn wrap(line: &str, cols: usize) -> Vec<String> {
    let rest = line.trim_start_matches(' ');
    let mut cur = " ".repeat((line.len() - rest.len()).min(cols / 2));
    let indent = cur.chars().count();
    let mut out = vec![];
    for word in rest.split(' ') {
        let n = cur.chars().count();
        if n > indent && n + 1 + word.chars().count() > cols {
            out.push(std::mem::take(&mut cur));
        } else if n > indent {
            cur.push(' ');
        }
        cur.push_str(word);
        // A word longer than a line is cut.
        while cur.chars().count() > cols {
            out.push(cur.chars().take(cols).collect());
            cur = cur.chars().skip(cols).collect();
        }
    }
    out.push(cur);
    out
}

pub fn instance() -> wgpu::Instance {
    instance_for(false)
}

/// The surface alpha mode for a transparent window: one that blends the
/// frame (premultiplied, as the renderer leaves it) over what is behind,
/// or None when the surface can only be opaque.
pub fn see_through_mode(modes: &[wgpu::CompositeAlphaMode]) -> Option<wgpu::CompositeAlphaMode> {
    use wgpu::CompositeAlphaMode as M;
    [M::PreMultiplied, M::Inherit].into_iter().find(|m| modes.contains(m))
}

/// Turn a see-through frame's premultiplied pixels into straight alpha,
/// as a PNG holds them.
pub fn unpremultiply(img: &mut image::RgbaImage) {
    unpremultiply_rgba(img.as_mut());
}

/// [`unpremultiply`] on RGBA bytes. The colour is sRGB-encoded, and it was
/// premultiplied in linear light (the blend runs there), so it is divided
/// there too: dividing the encoded bytes would brighten faint colours to
/// white.
pub fn unpremultiply_rgba(px: &mut [u8]) {
    for p in px.chunks_exact_mut(4) {
        let a = p[3];
        if a == 0 || a == 255 {
            continue;
        }
        let k = 255.0 / a as f32;
        for c in &mut p[..3] {
            let lin = (srgb_to_linear(*c as f32 / 255.0) * k).min(1.0);
            *c = (linear_to_srgb(lin) * 255.0).round() as u8;
        }
    }
}

/// The instance for a window that is see-through (`transparent`) or not.
/// On Windows a see-through window needs DX12 to present through
/// DirectComposition, which a window's plain swapchain can't do.
pub fn instance_for(transparent: bool) -> wgpu::Instance {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    if transparent {
        desc.backend_options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
    }
    wgpu::Instance::new(desc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_wraps_at_spaces() {
        assert_eq!(wrap("", 10), vec![""]);
        assert_eq!(wrap("one two three four", 10), vec!["one two", "three four"]);
        assert_eq!(wrap("  ab cd", 10), vec!["  ab cd"]);
        assert_eq!(wrap("abcdefghijklmnop", 10), vec!["abcdefghij", "klmnop"]);
    }

    /// Every shader in src/testdata/shaders.ys converts to valid WGSL, and the
    /// bad-* ones are reported without stopping the game from loading.
    #[test]
    fn defshader_cases() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("gay-engine-shaders-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.ys"), include_str!("testdata/shaders.ys")).unwrap();
        let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
        assert_eq!(game.error, None);
        let (ok, problems) = compile_shaders(&game.shaders);
        let mut good: Vec<&str> = ok.iter().map(|s| s.name.as_str()).collect();
        good.sort();
        assert_eq!(
            good,
            [
                "array-params",
                "booleans",
                "branch-let",
                "equality",
                "helper-fn",
                "hyphen-param",
                "loop-early",
                "loop-sum",
                "misc",
                "name-clash",
                "negate",
                "rebind",
                "vector-params"
            ],
            "problems: {problems:#?}"
        );
        assert_eq!(problems.len(), 14, "{problems:#?}");
        for (bad, msg) in [
            ("bad-two-arg-if", "needs a then and an else"),
            ("bad-string", "strings are not allowed"),
            ("bad-unknown-fn", "sinn"),
            ("bad-namespaced", "unknown function str/join"),
            ("bad-recursive", "shader fn loops-itself calls itself"),
            ("bad-helper-free-name", "unknown name strength in shader fn free-name"),
            ("bad-helper-arity", "shader fn sq takes 1 argument(s), not 2"),
            ("bad-loop-count", "loops over range(n) or range(a b), with whole numbers"),
            ("bad-loop-long", "at most 1024 times"),
            ("bad-reduced-outside", "reduced is allowed only"),
            ("bad-param-type", "param takes a type"),
            ("bad-whole-array", "pts is an array param"),
            ("bad-index-range", "index 4 is outside an array param of 4"),
            ("bad-too-many-floats", "parameters take 57 floats, more than 56"),
        ] {
            let p = problems.iter().find(|p| p.starts_with(&format!("shader {bad}:"))).expect(bad);
            assert!(p.contains(msg), "{p}");
        }
        let hp = ok.iter().find(|s| s.name == "hyphen-param").unwrap();
        assert_eq!(hp.params.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["glow-amt"]);
        // Biggest alignment first: the arrays' vec4s, then vectors, then floats.
        let ap = ok.iter().find(|s| s.name == "array-params").unwrap();
        let lay: Vec<_> = ap.params.iter().map(|p| (p.name.as_str(), p.width, p.len, p.offset)).collect();
        assert_eq!(lay, [("pts", 2, 4, 0), ("ws", 1, 6, 16), ("n", 1, 0, 24)]);
        let vp = ok.iter().find(|s| s.name == "vector-params").unwrap();
        let lay: Vec<_> = vp.params.iter().map(|p| (p.name.as_str(), p.offset)).collect();
        assert_eq!(lay, [("tint", 0), ("at", 4), ("k", 6)]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn viewport_modes() {
        // 1100x650 holding 160x90: fit scales by 6.875, integer by 6.
        let [x, y, w, h] = viewport((1100, 650), (160, 90), Scaling::Fit);
        assert_eq!((x, w, h), (0.0, 1100.0, 618.75));
        assert!((y - 15.625).abs() < 1e-3);
        assert_eq!(viewport((1100, 650), (160, 90), Scaling::Integer), [70.0, 55.0, 960.0, 540.0]);
        assert_eq!(viewport((1100, 650), (160, 90), Scaling::Stretch), [0.0, 0.0, 1100.0, 650.0]);
        // Odd leftovers round down to whole pixels.
        assert_eq!(viewport((161, 91), (160, 90), Scaling::Integer), [0.0, 0.0, 160.0, 90.0]);
        // Smaller than the canvas: integer falls back to fit.
        assert_eq!(viewport((80, 45), (160, 90), Scaling::Integer), [0.0, 0.0, 80.0, 45.0]);
        assert_eq!(Scaling::parse("pixel-perfect"), Some(Scaling::Integer));
        assert_eq!(Scaling::parse("zoom"), None);
    }

    #[test]
    fn resizable_sizes() {
        // Integer: the biggest whole zoom that still shows 160x90, the rest is extra world.
        assert_eq!(resized_logical((1100, 650), (160, 90), Scaling::Integer, 1.0), (183, 108));
        assert_eq!(resized_logical((1280, 720), (160, 90), Scaling::Integer, 2.0), (160, 90));
        assert_eq!(resized_logical((100, 50), (160, 90), Scaling::Integer, 1.0), (100, 50));
        // Otherwise one logical pixel per display point.
        assert_eq!(resized_logical((1600, 900), (800, 600), Scaling::Fit, 2.0), (800, 450));
        assert_eq!(resized_logical((0, 0), (800, 600), Scaling::Fit, 1.0), (1, 1));
        // content-scale multiplies the display's factor: 1.5 on a 1x display.
        assert_eq!(resized_logical((1200, 720), (800, 600), Scaling::Fit, 1.5), (800, 480));
    }

    /// A shader with a helper, a loop and vector and array params draws
    /// what the CPU works out from the same values.
    #[test]
    fn shader_loops_and_array_params() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("gay-engine-shader-arrays-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = "!ys-0\ndefshader-fn half(x): x * 0.5\n\
                   defshader sum(uv color):\n  vs =: param(float 6)\n  c =: param(vec3)\n  s =:\n    reduce _ 0 range(6):\n      \
                   fn(acc i):\n        if (i > 3):\n          reduced: acc\n          else: acc + vs.$i\n  =>: vec4((c * half(s)) 1)\n\
                   defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
        std::fs::write(dir.join("main.ys"), src).unwrap();
        let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
        assert_eq!(game.error, None);
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        assert_eq!(gpu.set_shaders(&game.shaders), Vec::<String>::new());
        // 0.4 + 0.2 + 0.2 + 0.2, stopping before the fifth: 1.0, halved
        // (0.5 and 0.25, which the sRGB target stores as 187 and 137).
        let view = serde_json::json!([{"rect": [0, 0, 4, 4], "shader": "sum",
            "params": {"vs": [0.4, 0.2, 0.2, 0.2, 5, 5], "c": [1, 0.5, 0]}}]);
        let img = gpu.render_to_image((4, 4), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        let [r, g, b, _] = img.get_pixel(1, 1).0;
        assert!(r.abs_diff(187) <= 2 && g.abs_diff(137) <= 2 && b == 0, "{:?}", img.get_pixel(1, 1).0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The sdf package draws a shape where its CPU distance says it is:
    /// every pixel 2 pixels inside is filled, every one 2 outside is not.
    /// Between them the shapes use every op, and each is drawn a second time
    /// with other numbers through the same shader.
    #[test]
    fn sdf_package_gpu_matches_cpu() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("gay-engine-sdf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // (shader name, shape, the same structure with other numbers)
        let shapes = [
            (
                "blob",
                r#"+["smooth-union" 6 ["move" 20 30 ["rotate" 0.5 ["box" 24 12]]] ["subtract" ["move" 44 24 ["circle" 14]] ["move" 50 20 ["circle" 6]]] ["move" 30 50 ["ring" 3 ["triangle" -10 0 10 0 0 -12]]]]"#,
                r#"+["smooth-union" 10 ["move" 24 26 ["rotate" -1.2 ["box" 30 10]]] ["subtract" ["move" 40 30 ["circle" 16]] ["move" 36 34 ["circle" 5]]] ["move" 26 48 ["ring" 5 ["triangle" 12 0 -10 4 2 -14]]]]"#,
            ),
            (
                "rest",
                r#"+["move" 32 32 ["union" ["smooth-subtract" 4 ["scale" 1.5 ["round" 2 ["box" 16 12]]] ["circle" 5]] ["smooth-intersect" 3 ["move" -14 -14 ["circle" 11]] ["move" -10 -10 ["box" 16 16]]] ["intersect" ["move" 14 14 ["circle" 10]] ["move" 18 14 ["circle" 10]]] ["round" 4 ["segment" -22 20 -8 8]]]]"#,
                r#"+["move" 30 34 ["union" ["smooth-subtract" 2 ["scale" 0.8 ["round" 4 ["box" 20 24]]] ["circle" 7]] ["smooth-intersect" 6 ["move" -12 -16 ["circle" 12]] ["move" -16 -12 ["box" 14 18]]] ["intersect" ["move" 16 12 ["circle" 12]] ["move" 12 16 ["circle" 9]]] ["round" 3 ["segment" -24 24 -10 6]]]]"#,
            ),
        ];
        let mut src = String::from("!ys-0\ndefn config()::\n  requires: [sdf]\n");
        for (i, (name, shape, other)) in shapes.iter().enumerate() {
            src += &format!("shape-{i} =: {shape}\nother-{i} =: {other}\nname-{i} =: sdf-define(\"{name}\" shape-{i})\n");
        }
        src += "defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
        std::fs::write(dir.join("main.ys"), src).unwrap();
        let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
        assert_eq!(game.error, None);
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        assert_eq!(gpu.set_shaders(&game.shaders), Vec::<String>::new());
        for (i, (name, _, _)) in shapes.iter().enumerate() {
            for var in ["shape", "other"] {
                let cmd = game.eval(&format!("!ys-0\n=>: sdf-draw(\"{name}\" {var}-{i} {{\"color\" \"#fff\"}})\n")).unwrap();
                let dist = game
                    .eval(&format!(
                        "!ys-0\n=>: mapv(fn([y] mapv(fn([x] sdf-distance({var}-{i} [(x + 0.5) (y + 0.5)])) range(64))) range(64))\n"
                    ))
                    .unwrap();
                let img = gpu.render_to_image((64, 64), [0.0, 0.0, 0.0, 1.0], &[cmd], None).unwrap();
                let (mut inside, mut wrong) = (0, Vec::new());
                for y in 0..64u32 {
                    for x in 0..64u32 {
                        let d = dist[y as usize][x as usize].as_f64().unwrap();
                        let r = img.get_pixel(x, y).0[0];
                        // The antialiased edge is about a pixel wide each way.
                        inside += (d < -2.0) as u32;
                        if (d < -2.0 && r < 250) || (d > 2.0 && r > 5) {
                            wrong.push((x, y, d, r));
                        }
                    }
                }
                assert!(inside > 300, "{var}-{i} covers {inside} pixels");
                assert_eq!(wrong, [], "pixels the GPU and CPU disagree on in {var}-{i}");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `post` runs a shader over the finished frame; two chain in order.
    #[test]
    fn post_passes() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("gay-engine-post-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = "!ys-0\ndefshader invert(uv color):\n  c =: sample(uv)\n  =>: vec4((1 - c.rgb) 1)\n\
                   defshader left(uv color):\n  c =: sample(uv)\n  =>: if((uv.x < 0.5) c vec4(0 0 1 1))\n\
                   defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
        std::fs::write(dir.join("main.ys"), src).unwrap();
        let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
        assert_eq!(game.error, None);
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        assert!(gpu.set_shaders(&game.shaders).is_empty());
        let red = serde_json::json!({"rect": [0, 0, 8, 4], "color": [1, 0, 0, 1]});
        let px = |gpu: &mut Gpu, view: serde_json::Value| {
            let img = gpu.render_to_image((8, 4), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
            (img.get_pixel(1, 1).0, img.get_pixel(6, 1).0)
        };
        assert_eq!(px(&mut gpu, serde_json::json!([red])), ([255, 0, 0, 255], [255, 0, 0, 255]));
        let inv = serde_json::json!({"post": "invert"});
        assert_eq!(px(&mut gpu, serde_json::json!([red, inv])), ([0, 255, 255, 255], [0, 255, 255, 255]));
        // invert, then keep the left half: order matters, and passes ping-pong.
        let left = serde_json::json!({"post": "left"});
        assert_eq!(px(&mut gpu, serde_json::json!([red, inv, left])), ([0, 255, 255, 255], [0, 0, 255, 255]));
        assert_eq!(px(&mut gpu, serde_json::json!([red, left, inv, inv])), ([255, 0, 0, 255], [0, 0, 255, 255]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A `post` among a group's own commands covers that group alone (drawn
    /// into a layer, then over what is below); inside a canvas, the canvas.
    /// `hdr`: frames keep colours past white (a tone map then shows them
    /// apart), look the same otherwise, and canvases still copy out.
    #[test]
    fn hdr_frame_keeps_colours_past_white() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        if !gpu.hdr_ok {
            eprintln!("no 16-bit float drawing; skipping");
            return;
        }
        use serde_json::json;
        let shot = |gpu: &mut Gpu, view: serde_json::Value| gpu.render_to_image((16, 8), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        // Left: a plain grey and a half-see-through red; right: a red past white.
        let view = |post: serde_json::Value| {
            let mut v = vec![
                json!({"rect": [0, 0, 4, 8], "color": [0.5, 0.5, 0.5, 1]}),
                json!({"rect": [4, 0, 4, 8], "color": [1, 0, 0, 0.5]}),
                json!({"rect": [8, 0, 8, 8], "color": [1.5, 0, 0, 1]}),
                json!({"canvas": "c", "size": [2, 2], "draw": [{"rect": [0, 0, 2, 2], "color": [0.5, 0.25, 1, 1]}]}),
            ];
            v.extend(post.as_array().unwrap().iter().cloned());
            json!(v)
        };
        let ldr = shot(&mut gpu, view(json!([])));
        let ldr_canvas = { let c = gpu.canvas_copy("c").unwrap(); c.buf.slice(..).map_async(wgpu::MapMode::Read, |_| {}); gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap(); c.png().unwrap() };
        let ldr_tone = shot(&mut gpu, view(json!([{"post": "tonemap"}])));
        assert!(gpu.set_hdr(true).is_none());
        assert!(gpu.set_hdr(true).is_none(), "asking again changes nothing");
        let hdr = shot(&mut gpu, view(json!([])));
        let hdr_canvas = { let c = gpu.canvas_copy("c").unwrap(); assert!(c.half); c.buf.slice(..).map_async(wgpu::MapMode::Read, |_| {}); gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap(); c.png().unwrap() };
        let hdr_tone = shot(&mut gpu, view(json!([{"post": "tonemap"}])));
        let close = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1);
        for (x, y) in [(1, 1), (5, 1), (12, 4)] {
            assert!(close(hdr.get_pixel(x, y).0, ldr.get_pixel(x, y).0), "({x}, {y}): {:?} vs {:?}", hdr.get_pixel(x, y), ldr.get_pixel(x, y));
        }
        let px = |png: &[u8]| image::load_from_memory(png).unwrap().to_rgba8().get_pixel(0, 0).0;
        assert!(close(px(&hdr_canvas), px(&ldr_canvas)), "{:?} vs {:?}", px(&hdr_canvas), px(&ldr_canvas));
        // Through the tone map: in 8 bits the bright red was clipped to 1
        // first, so it comes out dimmer than the HDR one.
        let (l, h) = (ldr_tone.get_pixel(12, 4).0[0], hdr_tone.get_pixel(12, 4).0[0]);
        assert!(h > l + 10, "hdr {h} vs 8-bit {l}");
        assert!(h < 255, "the tone map rolls off below white");
        assert!(close(hdr_tone.get_pixel(1, 1).0, ldr_tone.get_pixel(1, 1).0), "grey maps the same either way");
        // And back to 8 bits.
        gpu.set_hdr(false);
        assert_eq!(shot(&mut gpu, view(json!([]))), ldr);
    }

    /// A group `into` a named image draws nothing where it stands; later
    /// commands draw the image by name (sprites, meshes), with the group's
    /// own posts run over it, at a share of the size if asked.
    #[test]
    fn group_into_draws_a_named_image() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("gay-engine-into-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = "!ys-0\ndefshader invert(uv color):\n  c =: sample(uv)\n  =>: vec4((vec3(c.a c.a c.a) - c.rgb) c.a)\n\
                   defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
        std::fs::write(dir.join("main.ys"), src).unwrap();
        let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
        assert_eq!(game.error, None);
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        assert!(gpu.set_shaders(&game.shaders).is_empty());
        use serde_json::json;
        let shot = |gpu: &mut Gpu, view: serde_json::Value| {
            let img = gpu.render_to_image((16, 8), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
            (0..16).map(|x| img.get_pixel(x, 2).0).collect::<Vec<_>>()
        };
        let red = json!({"rect": [0, 0, 4, 8], "color": [1, 0, 0, 1]});
        // Not drawn where it stands; the sprite shows it moved 8 px right.
        let row = shot(&mut gpu, json!([{"group": [red], "into": "glow"}, {"sprite": "glow", "x": 8, "y": 0}]));
        assert_eq!(row[1], [0, 0, 0, 255], "the group itself draws nothing");
        assert_eq!(row[9], [255, 0, 0, 255], "the image, drawn by name");
        assert_eq!(row[13], [0, 0, 0, 255], "clear past what the group drew");
        // See-through colour comes out as it would drawn in place.
        let half = json!({"rect": [0, 0, 4, 8], "color": [1, 0, 0, 0.5]});
        let direct = shot(&mut gpu, json!([half]));
        let row = shot(&mut gpu, json!([{"group": [half], "into": "glow"}, {"sprite": "glow"}]));
        assert_eq!(row[1], direct[1]);
        // So does a half see-through sprite of an opaque image.
        let row = shot(&mut gpu, json!([{"group": [red], "into": "glow"}, {"sprite": "glow", "color": [1, 1, 1, 0.5]}]));
        assert_eq!(row[1], direct[1]);
        // Its posts run over the image.
        let row = shot(&mut gpu, json!([{"group": [red, {"post": "invert"}], "into": "glow"}, {"sprite": "glow"}]));
        assert_eq!(row[1], [0, 255, 255, 255]);
        // At half size it still covers the canvas when drawn.
        let row = shot(&mut gpu, json!([{"group": [red], "into": {"name": "glow", "size": 0.5}}, {"sprite": "glow"}]));
        assert_eq!((row[1], row[12]), ([255, 0, 0, 255], [0, 0, 0, 255]));
        // A mesh can wear it.
        let img = gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], json!([
            {"group": [{"rect": [0, 0, 16, 16], "color": [0, 1, 0, 1]}], "into": "skin"},
            {"camera3d": [0, 0, 3]}, {"mesh": "cube", "texture": "skin", "unlit": true}
        ]).as_array().unwrap(), None).unwrap();
        assert_eq!(img.get_pixel(8, 8).0, [0, 255, 0, 255]);
        // Without a group drawn into it this frame, the name is an asset again.
        let mut b = crate::draw::Builder::new(&mut gpu);
        b.logical = Some((16, 8));
        assert!(b.command(&json!({"sprite": "glow"})).is_err(), "no such image");
        assert!(b.command(&json!({"group": [], "into": {"size": 0.5}})).is_err(), "into needs a name");
        assert!(b.command(&json!({"group": [], "into": {"name": "x", "size": "big"}})).is_err());
    }

    /// Shaders read images by name: a post composing a group drawn `into`
    /// an image over the frame, a shape reading a canvas; a name with no
    /// image reads clear and says so.
    #[test]
    fn shaders_read_images_by_name() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("gay-engine-images-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = "!ys-0\ndefshader compose(uv color):\n  base =: sample(uv)\n  g =: image(\"glow\" uv)\n  =>: vec4((base.rgb + (g.rgb * k)) 1)\n\
                   defshader pic(uv color):\n  =>: image(\"pic\" uv) * color\n\
                   defshader two(uv color):\n  =>: image(\"a\" uv) + image(\"b\" uv) + image(\"a\" uv)\n\
                   defshader five(uv color):\n  =>: image(\"a\" uv) + image(\"b\" uv) + image(\"c\" uv) + image(\"d\" uv) + image(\"e\" uv)\n\
                   defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
        std::fs::write(dir.join("main.ys"), src).unwrap();
        let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
        assert_eq!(game.error, None);
        let (ok, problems) = compile_shaders(&game.shaders);
        assert_eq!(ok.iter().find(|s| s.name == "two").unwrap().images, ["a", "b"], "one slot a name");
        assert!(problems.iter().any(|p| p.contains("five") && p.contains("at most 4 images")), "{problems:?}");
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        gpu.set_shaders(&game.shaders);
        use serde_json::json;
        let shot = |gpu: &mut Gpu, view: serde_json::Value| {
            let img = gpu.render_to_image((16, 8), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
            (0..16).map(|x| img.get_pixel(x, 2).0).collect::<Vec<_>>()
        };
        // Red on the left in the frame; blue on the right only in "glow",
        // added over the frame by the post.
        let row = shot(&mut gpu, json!([
            {"rect": [0, 0, 8, 8], "color": [1, 0, 0, 1]},
            {"group": [{"rect": [8, 0, 8, 8], "color": [0, 0, 1, 1]}], "into": "glow"},
            {"post": "compose", "params": {"k": 1}}
        ]));
        assert_eq!((row[2], row[12]), ([255, 0, 0, 255], [0, 0, 255, 255]));
        let row = shot(&mut gpu, json!([
            {"group": [{"rect": [8, 0, 8, 8], "color": [0, 0, 1, 1]}], "into": "glow"},
            {"post": "compose", "params": {"k": 0}}
        ]));
        assert_eq!(row[12], [0, 0, 0, 255], "params still work");
        // A shape reading a canvas, tinted.
        let row = shot(&mut gpu, json!([
            {"canvas": "pic", "size": [2, 2], "draw": [{"rect": [0, 0, 2, 2], "color": [0, 1, 0, 1]}]},
            {"rect": [0, 0, 16, 8], "shader": "pic", "params": {}, "color": [1, 1, 1, 1]}
        ]));
        assert_eq!(row[5], [0, 255, 0, 255]);
        // No such image: clear, and a message.
        let mut b = crate::draw::Builder::new(&mut gpu);
        b.logical = Some((16, 8));
        let e = b.command(&json!({"post": "compose", "params": {"k": 1}})).unwrap_err();
        assert!(e.contains("no image glow"), "{e}");
        assert_eq!(b.posts.len(), 1, "it still runs");
        let row = shot(&mut gpu, json!([{"rect": [0, 0, 8, 8], "color": [1, 0, 0, 1]}, {"post": "compose", "params": {"k": 1}}]));
        assert_eq!((row[2], row[12]), ([255, 0, 0, 255], [0, 0, 0, 255]));
        // Meshes can't read images by name.
        assert!(gpu.shader_works(gpu.shader_names["pic"].0, true).is_err());
    }

    /// `defshader-glsl`: GLSL in a Shadertoy-style wrapper becomes a 2D
    /// shader with parameters and images; broken ones are reported with the
    /// game's own line numbers.
    #[test]
    fn glsl_shaders() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("gay-engine-glsl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.ys"), include_str!("testdata/glsl.ys")).unwrap();
        let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
        assert_eq!(game.error, None);
        let (ok, problems) = compile_shaders(&game.shaders);
        let mut good: Vec<&str> = ok.iter().map(|s| s.name.as_str()).collect();
        good.sort();
        assert_eq!(good, ["chan", "chan1", "comments", "comments2", "coords", "named", "nochan", "solid", "swap", "tinted"], "problems: {problems:#?}");
        for (bad, msg) in [
            ("bad-syntax", "line 2, column 22: Unknown variable: nope"),
            ("bad-no-main", "defines void mainImage"),
            ("bad-float-array", "line 1: uniform float ws[4]: a float array isn't supported"),
            ("bad-int", "line 1: uniform int mode: parameters are floats"),
            ("bad-five", "at most 4 images, not 5"),
            ("bad-type", "defshader-glsl takes a GLSL source string"),
            ("bad-vec2-array", "line 1: uniform vec2 pts[3]: a vec2 array isn't supported"),
            ("bad-init", "line 1: uniform float k = 1.0;: a parameter takes no starting value"),
            ("bad-channel", "line 1: iChannel0 reads an image given in channels:"),
            ("bad-mixed", "line 1: uniform float a;: put a uniform on a line of its own"),
            ("bad-block", "line 1: uniform Things: a uniform block isn't supported"),
            // Columns count characters: the caret sits under `nope`.
            ("bad-wide", "line 2, column 31: Unknown variable: nope\n 2 |     /* 中文 */ fragColor = vec4(nope, 1.0);\n   |                               ^^^^"),
        ] {
            let p = problems.iter().find(|p| p.starts_with(&format!("shader {bad}:"))).expect(bad);
            assert!(p.contains(msg), "{p}");
        }
        assert_eq!(problems.len(), 12, "{problems:#?}");
        // The game's uniforms are laid out as a defshader's params are.
        let t = ok.iter().find(|s| s.name == "tinted").unwrap();
        let lay: Vec<_> = t.params.iter().map(|p| (p.name.as_str(), p.width, p.len, p.offset)).collect();
        assert_eq!(lay, [("pts", 4, 3, 0), ("tint", 3, 0, 12), ("at", 2, 0, 16), ("k", 1, 0, 18), ("unused", 1, 0, 19)]);
        assert_eq!(ok.iter().find(|s| s.name == "chan").unwrap().images, ["pic"]);
        assert_eq!(ok.iter().find(|s| s.name == "named").unwrap().images, ["pic"]);
        assert_eq!(ok.iter().find(|s| s.name == "chan1").unwrap().images, ["pic"], "channels: one name");
        // Comments don't hide or make parameters; two uniforms share a line.
        let c = ok.iter().find(|s| s.name == "comments").unwrap();
        let mut names: Vec<_> = c.params.iter().map(|p| p.name.as_str()).collect();
        names.sort();
        assert_eq!(names, ["a", "b", "speed"]);
        // A uniform line blanked inside a comment keeps the comment open or closed.
        let c = ok.iter().find(|s| s.name == "comments2").unwrap();
        let mut names: Vec<_> = c.params.iter().map(|p| p.name.as_str()).collect();
        names.sort();
        assert_eq!(names, ["a", "b", "c"]);
        assert!(ok.iter().find(|s| s.name == "nochan").unwrap().images.is_empty(), "channels: with nothing is none");
        assert!(ok.iter().all(|s| s.wgsl3d.is_err()), "GLSL shaders draw 2D only");

        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        assert_eq!(gpu.set_shaders(&game.shaders).len(), 12);
        use serde_json::json;
        let shot = |gpu: &mut Gpu, view: serde_json::Value| gpu.render_to_image((16, 8), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        // The vertex colour comes through as iColor.
        let img = shot(&mut gpu, json!([{"rect": [0, 0, 16, 8], "shader": "solid", "params": {}, "color": [1, 1, 1, 1]}]));
        assert_eq!(img.get_pixel(3, 3).0, [255, 0, 0, 255]);
        // Params land where the shader reads them.
        for (unused, want) in [(0, [255, 0, 255, 255]), (1, [255, 255, 255, 255])] {
            let img = shot(&mut gpu, json!([{"rect": [0, 0, 16, 8], "shader": "tinted", "color": [1, 1, 1, 1],
                "params": {"tint": [2, 0, 0], "k": 0.5, "pts": [[0, 0, 0, 0], [0, 0, 1, 0]], "at": [0, 1], "unused": unused}}]));
            assert_eq!(img.get_pixel(3, 3).0, want, "tint * k + pts[1] + at * unused");
        }
        // fragCoord starts at the bottom left, as on Shadertoy.
        let img = shot(&mut gpu, json!([{"rect": [0, 0, 16, 8], "shader": "coords", "params": {}, "color": [1, 1, 1, 1]}]));
        assert_eq!((img.get_pixel(2, 1).0, img.get_pixel(13, 6).0), ([0, 255, 0, 255], [255, 0, 0, 255]));
        // A post reads the frame through iTexture.
        let img = shot(&mut gpu, json!([{"rect": [0, 0, 16, 8], "color": [1, 0, 0, 1]}, {"post": "swap", "params": {}}]));
        assert_eq!(img.get_pixel(5, 5).0, [0, 0, 255, 255]);
        // Images by uniform sampler2D name and by channel: a canvas.
        let pic = json!({"canvas": "pic", "size": [2, 2], "draw": [{"rect": [0, 0, 2, 2], "color": [0, 1, 0, 1]}]});
        let img = shot(&mut gpu, json!([pic, {"rect": [0, 0, 16, 8], "shader": "named", "params": {}, "color": [1, 1, 1, 1]}]));
        assert_eq!(img.get_pixel(5, 5).0, [0, 255, 0, 255]);
        let img = shot(&mut gpu, json!([pic, {"rect": [0, 0, 16, 8], "shader": "chan", "params": {}, "color": [1, 1, 1, 1]}]));
        assert_eq!(img.get_pixel(5, 5).0, [0, 255, 0, 255], "textureSize reads 2: times 1");
        // Meshes refuse a GLSL shader, saying why.
        let e = gpu.shader_works(gpu.shader_names["solid"].0, true).unwrap_err();
        assert!(e.contains("GLSL"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn post_in_group_covers_the_group() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("gay-engine-layer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = "!ys-0\ndefshader shift(uv color):\n  =>: sample(uv - vec2((4 / size.x) 0))\n\
                   defshader same(uv color):\n  =>: sample(uv)\n\
                   defshader invert(uv color):\n  c =: sample(uv)\n  =>: vec4((vec3(c.a c.a c.a) - c.rgb) c.a)\n\
                   defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
        std::fs::write(dir.join("main.ys"), src).unwrap();
        let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
        assert_eq!(game.error, None);
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        assert!(gpu.set_shaders(&game.shaders).is_empty());
        use serde_json::json;
        let shot = |gpu: &mut Gpu, view: serde_json::Value| gpu.render_to_image((16, 8), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        let red = json!({"rect": [0, 0, 16, 8], "color": [1, 0, 0, 1]});
        // Clear of the left edge: a shifted read clamps to the edge texel.
        let blue = json!({"rect": [2, 0, 2, 4], "color": [0, 0, 1, 1]});
        let hud = json!({"rect": [12, 6, 4, 2], "color": [0, 1, 0, 1]});
        // The group's square moves 4 px right; the red below and the HUD after it stay.
        let img = shot(&mut gpu, json!([red, {"group": [blue, {"post": "shift"}]}, hud, {"rect": [0, 4, 4, 4], "color": [1, 1, 1, 1]}]));
        assert_eq!(img.get_pixel(1, 1).0, [255, 0, 0, 255], "red shows where the square was");
        assert_eq!(img.get_pixel(3, 1).0, [255, 0, 0, 255]);
        assert_eq!(img.get_pixel(6, 1).0, [0, 0, 255, 255], "the square, moved");
        assert_eq!(img.get_pixel(13, 7).0, [0, 255, 0, 255]);
        assert_eq!(img.get_pixel(1, 5).0, [255, 255, 255, 255], "after the group: not moved");
        // A clipped group's post stays inside the clip.
        let img = shot(&mut gpu, json!([red, {"group": [blue, {"post": "shift"}], "clip": [0, 0, 7, 4]}]));
        assert_eq!(img.get_pixel(6, 1).0, [0, 0, 255, 255]);
        assert_eq!(img.get_pixel(7, 1).0, [255, 0, 0, 255], "cut at the clip");
        // A see-through draw in a layer ends up as it would without one.
        let half = json!({"rect": [0, 0, 8, 8], "color": [0, 0, 1, 0.5]});
        let plain = shot(&mut gpu, json!([red, half]));
        let layered = shot(&mut gpu, json!([red, {"group": [half, {"post": "same"}]}]));
        let (a, b) = (plain.get_pixel(2, 2).0, layered.get_pixel(2, 2).0);
        assert!(a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2), "{a:?} {b:?}");
        // So does a group that adds (`blend: add`).
        let plain = shot(&mut gpu, json!([red, {"group": [half], "blend": "add"}]));
        let layered = shot(&mut gpu, json!([red, {"group": [half, {"post": "same"}], "blend": "add"}]));
        let (a, b) = (plain.get_pixel(2, 2).0, layered.get_pixel(2, 2).0);
        assert!(a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2), "{a:?} {b:?}");
        assert_eq!(layered.get_pixel(12, 2).0, [255, 0, 0, 255]);
        // Layers nest: the inner group's post runs, then the outer's over both.
        let inner = json!({"group": [blue, {"post": "shift"}]});
        let img = shot(&mut gpu, json!([red, {"group": [inner, {"rect": [2, 4, 2, 4], "color": [1, 1, 1, 1]}, {"post": "shift"}]}]));
        assert_eq!(img.get_pixel(10, 1).0, [0, 0, 255, 255], "moved twice");
        assert_eq!(img.get_pixel(6, 5).0, [255, 255, 255, 255], "moved once");
        assert_eq!(img.get_pixel(1, 5).0, [255, 0, 0, 255]);
        // Two passes in a layer chain; posts after the view cover it all, layers included.
        let img = shot(&mut gpu, json!([red, {"group": [blue, {"post": "shift"}, {"post": "shift"}]}, {"post": "invert"}]));
        assert_eq!(img.get_pixel(10, 1).0, [255, 255, 0, 255]);
        assert_eq!(img.get_pixel(1, 1).0, [0, 255, 255, 255]);
        // Bloom in a group glows round that group's bright parts only, and
        // the layer stays see-through.
        let white = |x: i32| json!({"rect": [x, 2, 2, 2], "color": [1, 1, 1, 1]});
        let dark = json!({"rect": [0, 0, 16, 8], "color": [0, 0, 0.2, 1]});
        let glowing = json!({"group": [white(2), {"post": "bloom"}]});
        let alone = shot(&mut gpu, json!([dark, glowing]));
        let img = shot(&mut gpu, json!([dark, white(12), glowing]));
        assert!(img.get_pixel(1, 3).0[0] > 20, "{:?}", img.get_pixel(1, 3).0);
        assert_eq!(img.get_pixel(11, 3).0, alone.get_pixel(11, 3).0, "no glow from the square outside the group");
        assert!(img.get_pixel(15, 7).0[2] >= 51, "{:?}", img.get_pixel(15, 7).0);
        // 3D in a group uses the camera given before it.
        let cam = json!({"camera3d": [0, 0, 5], "target": [0, 0, 0]});
        let cube = json!({"mesh": "cube", "color": [0, 1, 0, 1], "unlit": true});
        let img = shot(&mut gpu, json!([cam, {"group": [cube, {"post": "same"}]}]));
        assert_eq!(img.get_pixel(8, 4).0, [0, 255, 0, 255]);
        // Inside a canvas a post covers the canvas.
        let canvas = json!({"canvas": "c", "size": [16, 8], "background": [1, 0, 0, 1], "draw": [blue, {"post": "invert"}]});
        let img = shot(&mut gpu, json!([canvas, {"sprite": "c", "x": 0, "y": 0, "w": 16, "h": 8}]));
        assert_eq!(img.get_pixel(3, 1).0, [255, 255, 0, 255]);
        assert_eq!(img.get_pixel(9, 1).0, [0, 255, 255, 255]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Post shaders read the 3D depth (`depth`, `world-at`) and the camera
    /// (`screen-pos`, `cam-pos`) of the 3D they cover: the frame's, or a
    /// group's own.
    #[test]
    fn post_reads_depth_and_camera() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("gay-engine-post-depth-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = "!ys-0\ndefshader deep(uv color):\n  =>: vec4(clamp((depth(uv) / 10) 0 1) 0 0 1)\n\
                   defshader where(uv color):\n  p =: screen-pos([0 0 0])\n  =>: vec4(p.x p.y (p.z / 10) 1)\n\
                   defshader surface(uv color):\n  w =: world-at(uv)\n  =>: vec4(w.z (cam-pos.z / 10) 0 1)\n\
                   defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
        std::fs::write(dir.join("main.ys"), src).unwrap();
        let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
        assert_eq!(game.error, None);
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        assert!(gpu.set_shaders(&game.shaders).is_empty());
        assert_eq!(gpu.depth_shaders.len(), 2, "deep and surface read depth, where doesn't");
        use serde_json::json;
        let shot = |gpu: &mut Gpu, view: serde_json::Value| gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        // A unit cube at the origin seen from 5 along z: its front face is 4.5 away.
        let cam = json!({"camera3d": [0, 0, 5], "target": [0, 0, 0]});
        let cube = json!({"mesh": "cube", "unlit": true});
        // The frame is sRGB: a shader's 0.5 is stored as about 188.
        let srgb = |x: f32| if x <= 0.0031308 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
        let near = |got: u8, want: f32| (got as f32 - srgb(want) * 255.0).abs() <= 3.0;
        let img = shot(&mut gpu, json!([cam, cube, {"post": "deep"}]));
        assert!(near(img.get_pixel(16, 16).0[0], 0.45), "{:?}", img.get_pixel(16, 16).0);
        assert_eq!(img.get_pixel(1, 1).0[0], 255, "nothing drawn: as far as the camera sees");
        let img = shot(&mut gpu, json!([cam, cube, {"post": "where"}]));
        let c = img.get_pixel(0, 0).0;
        assert!(near(c[0], 0.5) && near(c[1], 0.5) && near(c[2], 0.5), "{c:?}");
        let img = shot(&mut gpu, json!([cam, cube, {"post": "surface"}]));
        let c = img.get_pixel(16, 16).0;
        assert!(near(c[0], 0.5) && near(c[1], 0.5), "{c:?}");
        // In a group: its own 3D; the camera given before it, moved back.
        let far_cam = json!({"camera3d": [0, 0, 8], "target": [0, 0, 0]});
        let img = shot(&mut gpu, json!([cam, {"group": [far_cam, cube, {"post": "deep"}]}]));
        assert!(near(img.get_pixel(16, 16).0[0], 0.75), "{:?}", img.get_pixel(16, 16).0);
        // A frame post with the 3D only in a group sees no depth there.
        let img = shot(&mut gpu, json!([{"group": [cam, cube, {"post": "where"}]}, {"post": "deep"}]));
        assert_eq!(img.get_pixel(16, 16).0[0], 255);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invert4_inverts() {
        let c = crate::mesh::Camera { pos: [1.0, 2.0, 7.0], ..Default::default() };
        let m = c.view_proj(1.5);
        let i = invert4(&m).unwrap();
        let p = crate::mesh::mul(&i, &m);
        for (k, v) in p.iter().enumerate() {
            let want = if k % 5 == 0 { 1.0 } else { 0.0 };
            assert!((v - want).abs() < 1e-4, "{p:?}");
        }
        assert!(invert4(&[0.0; 16]).is_none());
    }

    /// The built-in `post: bloom` spreads light past what is brighter than
    /// its threshold, leaves dim parts and far pixels alone, chains with
    /// other passes and gives way to a game's own defshader of that name.
    #[test]
    fn bloom_post() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let instance = instance();
        let dir = std::env::temp_dir().join(format!("gay-engine-bloom-{}", std::process::id()));
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        let white = serde_json::json!({"rect": [24, 24, 16, 16], "color": "#ffffff"});
        let grey = serde_json::json!({"rect": [0, 60, 64, 4], "color": "#606060"});
        let bloom = serde_json::json!({"post": "bloom"});
        let shot = |gpu: &mut Gpu, view: serde_json::Value| {
            gpu.render_to_image((64, 64), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
        };
        let plain = shot(&mut gpu, serde_json::json!([white, grey]));
        let glow = shot(&mut gpu, serde_json::json!([white, grey, bloom]));
        // Just outside the square: black without bloom, lit with it.
        assert_eq!(plain.get_pixel(21, 32).0, [0, 0, 0, 255]);
        let near = glow.get_pixel(21, 32).0;
        assert!(near[0] > 30 && near[0] == near[1] && near[1] == near[2], "{near:?}");
        // Farther out it fades; the far corner and the dim bar get little of it.
        assert!(glow.get_pixel(12, 32).0[0] < near[0]);
        assert!(glow.get_pixel(1, 1).0[0] < near[0] / 2, "{:?} {near:?} {:?}", glow.get_pixel(1, 1).0, glow.get_pixel(12, 32).0);
        assert!(glow.get_pixel(2, 62).0[0] <= plain.get_pixel(2, 62).0[0] + 4);
        assert_eq!(glow.get_pixel(32, 32).0, [255, 255, 255, 255]);
        // strength 0 is no glow; a higher threshold glows less (its soft knee
        // starts half the threshold below it).
        let none = serde_json::json!({"post": "bloom", "params": {"strength": 0}});
        assert_eq!(shot(&mut gpu, serde_json::json!([white, grey, none])).get_pixel(21, 32).0, [0, 0, 0, 255]);
        let high = serde_json::json!({"post": "bloom", "params": {"threshold": 1}});
        assert!(shot(&mut gpu, serde_json::json!([white, high])).get_pixel(21, 32).0[0] < near[0]);
        // Stronger glows more.
        let strong = serde_json::json!({"post": "bloom", "params": {"strength": 2}});
        assert!(shot(&mut gpu, serde_json::json!([white, strong])).get_pixel(21, 32).0[0] > near[0]);
        // Bad params are reported and the step still runs with defaults.
        let mut b = draw::Builder::new(&mut gpu);
        let e = b.command(&serde_json::json!({"post": "bloom", "params": {"glow": 1, "strength": "x"}})).unwrap_err();
        assert!(e.contains("unknown param glow") && e.contains("strength should be a number"), "{e}");
        assert_eq!(b.posts.iter().map(|p| (p.0, p.1[1])).collect::<Vec<_>>(), [(draw::BLOOM_POST, 0.8)]);
        drop(b);
        // A game's own bloom shader wins.
        std::fs::create_dir_all(&dir).unwrap();
        let src = "!ys-0\ndefshader bloom(uv color):\n  =>: vec4(0 1 0 1)\n\
                   defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
        std::fs::write(dir.join("main.ys"), src).unwrap();
        let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
        assert!(gpu.set_shaders(&game.shaders).is_empty());
        assert_eq!(shot(&mut gpu, serde_json::json!([white, bloom])).get_pixel(1, 1).0, [0, 255, 0, 255]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn additive_blend_with_built_in_and_defshader() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("gay-engine-blend-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = "!ys-0\ndefshader blue(uv color):\n  =>: vec4(0 0 1 1)\n\
                   defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
        std::fs::write(dir.join("main.ys"), src).unwrap();
        let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
        assert_eq!(game.error, None);
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        assert!(gpu.set_shaders(&game.shaders).is_empty());
        let px = |gpu: &mut Gpu, view: serde_json::Value| {
            let img = gpu.render_to_image((8, 4), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
            img.get_pixel(2, 2).0
        };
        let red = serde_json::json!({"rect": [0, 0, 8, 4], "color": [1, 0, 0, 1]});
        // Alpha (the default) covers; add adds.
        assert_eq!(px(&mut gpu, serde_json::json!([red, {"rect": [0, 0, 8, 4], "color": [0, 1, 0, 1]}])), [0, 255, 0, 255]);
        assert_eq!(px(&mut gpu, serde_json::json!([red, {"rect": [0, 0, 8, 4], "color": [0, 1, 0, 1], "blend": "add"}])), [255, 255, 0, 255]);
        // Added colour is scaled by its alpha (in linear light, like the
        // rest of the GPU blending: half of full green is 188 in sRGB).
        let half = px(&mut gpu, serde_json::json!([red, {"rect": [0, 0, 8, 4], "color": [0, 1, 0, 0.5], "blend": "add"}]));
        assert_eq!((half[0], half[2]), (255, 0));
        assert!((186..=189).contains(&half[1]), "{half:?}");
        // Adding stacks up: two adds of a dim grey are brighter than one.
        let grey = serde_json::json!({"rect": [0, 0, 8, 4], "color": [0.5, 0.5, 0.5, 1], "blend": "add"});
        let one = px(&mut gpu, serde_json::json!([grey]));
        let two = px(&mut gpu, serde_json::json!([grey, grey]));
        assert!(two[0] > one[0], "{one:?} {two:?}");
        // A defshader shader draws additively too.
        assert_eq!(px(&mut gpu, serde_json::json!([red, {"rect": [0, 0, 8, 4], "shader": "blue"}])), [0, 0, 255, 255]);
        assert_eq!(px(&mut gpu, serde_json::json!([red, {"rect": [0, 0, 8, 4], "shader": "blue", "blend": "add"}])), [255, 0, 255, 255]);
        // In a clipped group, outside the clip nothing is added.
        let clipped = serde_json::json!({"group": [{"rect": [0, 0, 8, 4], "color": [0, 1, 0, 1]}], "clip": [4, 0, 4, 4], "blend": "add"});
        let img = gpu.render_to_image((8, 4), [0.0, 0.0, 0.0, 1.0], &[red, clipped], None).unwrap();
        assert_eq!((img.get_pixel(1, 1).0, img.get_pixel(6, 1).0), ([255, 0, 0, 255], [255, 255, 0, 255]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn render_to_image_at_draws_bigger() {
        let dir = std::env::temp_dir().join(format!("gay-engine-scaled-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        // A 4 x 2 canvas at 3x: a 1 px wide bar covers 3 image pixels, in any scaling mode.
        let view = serde_json::json!([{"rect": [1, 0, 1, 2], "color": [1, 0, 0, 1]}]);
        for scaling in [Scaling::Fit, Scaling::Integer] {
            gpu.scaling = scaling;
            let img = gpu.render_to_image_at((4, 2), (12, 6), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
            assert_eq!(img.dimensions(), (12, 6));
            let row: Vec<u8> = (0..12).map(|x| img.get_pixel(x, 3).0[0]).collect();
            assert_eq!(row, [0, 0, 0, 255, 255, 255, 0, 0, 0, 0, 0, 0], "{scaling:?}");
            assert_eq!(gpu.scaling, scaling, "the scaling mode is put back");
        }
        // A size the canvas doesn't fit by a whole number fills the image all the same.
        gpu.scaling = Scaling::Integer;
        let full = serde_json::json!([{"rect": [0, 0, 4, 2], "color": [0, 1, 0, 1]}]);
        let img = gpu.render_to_image_at((4, 2), (6, 3), [0.0, 0.0, 0.0, 1.0], full.as_array().unwrap(), None).unwrap();
        assert!(img.pixels().all(|p| p.0 == [0, 255, 0, 255]));
        // Too big for the GPU's texture or read-back limit: an error, not a panic.
        let side = gpu.device.limits().max_texture_dimension_2d;
        assert!(gpu.render_to_image_at((4, 2), (side, side), [0.0; 4], full.as_array().unwrap(), None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn meshes_depth_and_layers() {
        let dir = std::env::temp_dir().join(format!("gay-engine-3d-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("quad.obj"), "v -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\nf 1 2 3 4\n").unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        let view = serde_json::json!([
            {"rect": [0, 0, 32, 32], "color": [1, 0, 0, 1]},
            {"camera3d": [0, 0, 5], "target": [0, 0, 0]},
            // Near and small first, far and big second: depth, not order, decides.
            {"mesh": "cube", "color": [0, 1, 0, 1], "unlit": true},
            {"mesh": "cube", "pos": [0, 0, -3], "scale": 3, "color": [0, 0, 1, 1], "unlit": true},
            {"mesh": "quad", "pos": [0, 0, -20], "scale": 100, "color": [1, 1, 0, 1], "unlit": true},
            {"mesh": "nope"},
            {"rect": [0, 0, 4, 4], "color": [1, 1, 1, 1]}
        ]);
        let img = gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        assert_eq!(img.get_pixel(16, 16).0, [0, 255, 0, 255], "near cube in front");
        assert_eq!(img.get_pixel(21, 16).0, [0, 0, 255, 255], "far cube around it");
        assert_eq!(img.get_pixel(28, 28).0, [255, 255, 0, 255], "OBJ quad behind both");
        assert_eq!(img.get_pixel(1, 1).0, [255, 255, 255, 255], "2D after 3D is a HUD");
        let mut b = draw::Builder::new(&mut gpu);
        let e = b.command(&serde_json::json!({"mesh": "nope"})).unwrap_err();
        assert!(e.contains("nope.glb"), "{e}");
        // Without the quad, the 2D drawn before the scene shows behind it.
        let view = serde_json::json!([
            {"rect": [0, 0, 32, 32], "color": [1, 0, 0, 1]},
            {"camera3d": [0, 0, 5]},
            {"mesh": "cube", "pos": [0, 0, 0], "unlit": true, "color": [0, 1, 0, 1]},
            {"light3d": [0, 0, -1], "ambient": "black"},
            {"mesh": "plane", "pos": [0, 0, 1], "scale": 2, "rot": [1.5707964, 0, 0], "color": [1, 1, 1, 1]}
        ]);
        let img = gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        assert_eq!(img.get_pixel(1, 1).0, [255, 0, 0, 255]);
        // A plane turned to face the camera, lit head on by the sun: full white.
        assert_eq!(img.get_pixel(16, 16).0, [255, 255, 255, 255]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn made_meshes_draw_by_name_and_replace() {
        let dir = std::env::temp_dir().join(format!("gay-engine-made-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        // A triangle in the XY plane facing the camera, left of the middle, no normals.
        let tri = |x: f32| {
            serde_json::json!({"mesh-make": "tri", "positions": [x, -1, 0, x + 3.0, -1, 0, x, 2, 0], "indices": [0, 1, 2]})
        };
        let draw = |gpu: &mut Gpu| {
            let view = serde_json::json!([
                {"camera3d": [0, 0, 5], "target": [0, 0, 0]},
                {"mesh": "tri", "color": [0, 1, 0, 1], "unlit": true}
            ]);
            gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
        };
        // Before it is made, the name is no mesh (and that is remembered).
        let _ = draw(&mut gpu);
        gpu.mesh_effect(&tri(-3.0));
        let id = gpu.mesh("tri").unwrap();
        assert_eq!(gpu.mesh_bounds(id), Some(([-3.0, -1.0, 0.0], [0.0, 2.0, 0.0])));
        let img = draw(&mut gpu);
        assert_eq!(img.get_pixel(10, 16).0, [0, 255, 0, 255], "the made mesh shows");
        assert_eq!(img.get_pixel(28, 16).0, [0, 0, 0, 255], "and only where it is");
        // The same name again replaces it, in the same slot.
        gpu.mesh_effect(&tri(0.0));
        assert_eq!(gpu.mesh("tri").unwrap(), id);
        assert_eq!(gpu.meshes.len(), 1, "no new slot");
        let img = draw(&mut gpu);
        assert_eq!(img.get_pixel(10, 16).0, [0, 0, 0, 255], "the old triangle is gone");
        assert_eq!(img.get_pixel(22, 16).0, [0, 255, 0, 255], "the new one shows");
        // A file change elsewhere (or a reload of another asset) keeps it.
        gpu.invalidate_assets(&["assets/other".to_string()]);
        assert_eq!(gpu.mesh("tri").unwrap(), id);
        // So does a code reload (which forgets every asset), and it still draws.
        gpu.reload_assets();
        let id = gpu.mesh("tri").unwrap();
        assert_eq!(draw(&mut gpu).get_pixel(22, 16).0, [0, 255, 0, 255], "kept over a reload");
        // Bad data changes nothing; free removes it.
        gpu.mesh_effect(&serde_json::json!({"mesh-make": "tri", "positions": [0, 0, 0], "indices": [0, 0, 5]}));
        assert_eq!(gpu.mesh("tri").unwrap(), id);
        gpu.mesh_effect(&serde_json::json!({"mesh-free": "tri"}));
        assert!(gpu.mesh("tri").is_err());
        gpu.mesh_effect(&tri(0.0));
        assert_eq!(gpu.mesh("tri").unwrap(), id, "a freed slot is reused");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn animated_meshes_pose_per_frame_and_reuse_slots() {
        use draw::{AnimLayer, Textures};
        let dir = std::env::temp_dir().join(format!("gay-engine-rig-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("arm.glb"), crate::mesh::rig::rigged()).unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        // The triangle (0 0) (1 0) (0 2) bends at y 1 to (0 0) (1 0) (-1 1):
        // only then is any of it left of x 0, the middle of the image.
        let draw = |gpu: &mut Gpu, arm: serde_json::Value| {
            let view = serde_json::json!([{"camera3d": [0, 0.5, 6], "target": [0, 0.5, 0]}, arm]);
            let img = gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
            (0..16).flat_map(|x| (0..32).map(move |y| (x, y))).filter(|&(x, y)| img.get_pixel(x, y).0[1] > 0).count()
        };
        let arm = |time: f32, looping: bool| serde_json::json!({"mesh": "arm", "color": [0, 1, 0, 1], "unlit": true, "anim": "bend", "time": time, "loop": looping});
        assert_eq!(draw(&mut gpu, serde_json::json!({"mesh": "arm", "color": [0, 1, 0, 1], "unlit": true})), 0, "at rest");
        assert!(draw(&mut gpu, arm(0.9, true)) > 0, "bent");
        // Times wrap: 3 s into the 1 s clip is its start, the rest pose,
        // unless it doesn't loop: then it stays at the end.
        assert_eq!(draw(&mut gpu, arm(3.0, true)), 0, "wrapped");
        assert!(draw(&mut gpu, arm(3.0, false)) > 0, "held at the end");
        let id = gpu.mesh("arm").unwrap();
        let bent = [AnimLayer { clip: "bend", time: 1.0, weight: 1.0, looping: None }];
        let a = gpu.posed_mesh(id, &bent, false, &[]).unwrap();
        assert_eq!(gpu.mesh_bounds(a).map(|(lo, hi)| (lo.map(f32::round), hi.map(f32::round))), Some(([-1.0, 0.0, 0.0], [1.0, 1.0, 0.0])));
        // The same pose in the same frame is the same mesh; another is a new slot.
        assert_eq!(gpu.posed_mesh(id, &bent, false, &[]).unwrap(), a);
        let half = [AnimLayer { clip: "bend", time: 0.5, weight: 1.0, looping: None }];
        let b = gpu.posed_mesh(id, &half, true, &[]).unwrap();
        assert_ne!(a, b);
        let slots = gpu.meshes.len();
        // Next frame a new pose takes a slot in place; nothing grows.
        gpu.end_posed_frame();
        let c = gpu.posed_mesh(id, &[AnimLayer { clip: "bend", time: 0.25, weight: 1.0, looping: None }], true, &[]).unwrap();
        assert!(c == a || c == b);
        assert_eq!(gpu.meshes.len(), slots);
        // Blends and clamped (not looping) times.
        assert!(gpu.posed_mesh(id, &[AnimLayer { clip: "bend", time: 9.0, weight: 1.0, looping: None }, AnimLayer { clip: "lift", time: 2.0, weight: 1.0, looping: None }], false, &[]).is_ok());
        // A clip's own loop wins over the command's: held at the end it is
        // the pose of `bend` at 1 s; wrapped, 9 s is 0 s, the rest pose.
        let held = gpu.posed_mesh(id, &[AnimLayer { clip: "bend", time: 9.0, weight: 1.0, looping: Some(false) }], true, &[]).unwrap();
        let end = gpu.posed_mesh(id, &[AnimLayer { clip: "bend", time: 1.0, weight: 1.0, looping: None }], false, &[]).unwrap();
        assert_eq!(gpu.meshes[held as usize].bounds, gpu.meshes[end as usize].bounds);
        let e = gpu.posed_mesh(id, &[AnimLayer { clip: "wave", time: 0.0, weight: 1.0, looping: None }], true, &[]).unwrap_err();
        assert_eq!(e, "anim: no clip \"wave\" (the mesh has bend, lift)");
        // A changed file keeps its id; its old poses are not served again.
        gpu.posed_mesh(id, &bent, false, &[]).unwrap();
        gpu.invalidate_assets(&["assets/arm.glb".into()]);
        assert_eq!(gpu.mesh("arm").unwrap(), id);
        assert!(gpu.posed.iter().all(|p| p.base.is_none()), "poses of the old file forgotten");
        let again = gpu.posed_mesh(id, &bent, false, &[]).unwrap();
        assert!(gpu.meshes[again as usize].count > 0);
        let cube = gpu.mesh("cube").unwrap();
        assert!(gpu.posed_mesh(cube, &bent, true, &[]).unwrap_err().contains("no animations"));
        let ask = |extra: serde_json::Value| {
            let mut a = serde_json::json!({"pick": "mesh", "mesh": "arm"});
            a.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            a
        };
        let nodes = ["node-0", "node-1", "node-2"];
        assert_eq!(gpu.mesh_info(&ask(serde_json::json!({}))).unwrap(), serde_json::json!({"anims": {"bend": 1.0, "lift": 2.0}, "bounds": [[0.0, 0.0, 0.0], [1.0, 2.0, 0.0]], "nodes": nodes, "morphs": []}));
        // Joints at a pose: lifted at 2 s, joint 1 is 3 up.
        let j = gpu.mesh_info(&ask(serde_json::json!({"joints": ["node-1"], "anim": "lift", "time": 2.0, "loop": false}))).unwrap();
        assert_eq!(j["joints"]["node-1"].as_array().unwrap()[12..15], [serde_json::json!(0.0), serde_json::json!(3.0), serde_json::json!(0.0)]);
        let e = gpu.mesh_info(&ask(serde_json::json!({"joints": ["hand"]}))).unwrap_err();
        assert!(e.contains("no node \"hand\" (nodes: node-0, node-1, node-2)"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn morph_targets_pose_by_name_and_clip() {
        use draw::{AnimLayer, Textures};
        let dir = std::env::temp_dir().join(format!("gay-engine-morph-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("face.glb"), crate::mesh::rig::morphed()).unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        let id = gpu.mesh("face").unwrap();
        // Corner 0 moves along z with the weight: the bounds' far z is it.
        let far = |gpu: &mut Gpu, m: u32| gpu.mesh_bounds(m).unwrap().1[2];
        assert_eq!(far(&mut gpu, id), 0.5, "the file's default weight");
        let full = gpu.posed_mesh(id, &[], true, &[("Up", 1.0)]).unwrap();
        assert_eq!(far(&mut gpu, full), 1.0);
        assert_eq!(gpu.posed_mesh(id, &[], true, &[("Up", 1.0)]).unwrap(), full, "the same weights, the same posed copy");
        let rise = [AnimLayer { clip: "rise", time: 0.25, weight: 1.0, looping: None }];
        let r = gpu.posed_mesh(id, &rise, true, &[]).unwrap();
        assert_eq!(far(&mut gpu, r), 0.25, "the clip's weights");
        assert!(gpu.posed_mesh(id, &[], true, &[("Smile", 1.0)]).unwrap_err().contains("no target \"Smile\" (the mesh has Up)"));
        let cube = gpu.mesh("cube").unwrap();
        assert_eq!(gpu.posed_mesh(cube, &[], true, &[("Up", 1.0)]).unwrap_err(), "morph: this mesh has no morph targets");
        let info = gpu.mesh_info(&serde_json::json!({"pick": "mesh", "mesh": "face"})).unwrap();
        assert_eq!(info["morphs"], serde_json::json!(["Up"]));
        assert_eq!(info["anims"], serde_json::json!({"rise": 1.0}));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `transparent`: the frame starts clear, a clear background stays so, and
    /// what is drawn keeps its alpha, so the window shows what is behind it.
    #[test]
    fn transparent_frames_keep_alpha() {
        let instance = instance_for(true);
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        // A 4x2 canvas at 2x: a half-red square on the left, nothing on the
        // right. (Offscreen images have no letterbox; its bars are cleared
        // as the frame is.)
        let view = serde_json::json!([{"rect": [0, 0, 2, 2], "color": [1, 0, 0, 0.5]}]);
        let mut shot = |gpu: &mut Gpu, bg: [f32; 4]| gpu.render_to_image_at((4, 2), (8, 4), bg, view.as_array().unwrap(), None).unwrap();
        let opaque = shot(&mut gpu, [0.0, 0.0, 0.0, 0.0]);
        assert_eq!(opaque.get_pixel(6, 2).0, [0, 0, 0, 255], "an opaque window's frame starts black");
        gpu.transparent = true;
        let img = shot(&mut gpu, [0.0, 0.0, 0.0, 0.0]);
        assert_eq!(img.get_pixel(6, 2).0, [0, 0, 0, 0], "a see-through one starts clear");
        let [r, g, b, a] = img.get_pixel(1, 2).0;
        assert!((120..=135).contains(&a) && r > 0 && g == 0 && b == 0, "half red: {:?}", [r, g, b, a]);
        let img = shot(&mut gpu, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(img.get_pixel(6, 2).0[3], 255, "an opaque background is opaque");
        // Unpremultiplied, the half red is full red again (in linear light:
        // dividing the sRGB bytes would make faint colours white).
        let mut img = shot(&mut gpu, [0.0, 0.0, 0.0, 0.0]);
        unpremultiply(&mut img);
        let [r, g, b, _] = img.get_pixel(1, 2).0;
        assert!(r >= 250 && g == 0 && b == 0, "straight half red: {:?}", [r, g, b]);
        let mut faint = image::RgbaImage::from_pixel(1, 1, image::Rgba([41, 0, 0, 28]));
        unpremultiply(&mut faint);
        assert!((120..=135).contains(&faint.get_pixel(0, 0).0[0]), "faint: {:?}", faint.get_pixel(0, 0).0);
    }

    #[test]
    fn canvases_draw_once_and_show_as_sprites() {
        let dir = std::env::temp_dir().join(format!("gay-engine-canvas-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        // A 4x4 canvas: blue left half over red; drawn as a 32x32 sprite.
        let paint = |left: serde_json::Value, bg: serde_json::Value| {
            serde_json::json!([
                {"canvas": "c", "size": [4, 4], "background": bg, "draw": [{"rect": [0, 0, 2, 4], "color": left}]},
                {"sprite": "c", "x": 0, "y": 0, "w": 32, "h": 32}
            ])
        };
        let draw = |gpu: &mut Gpu, view: &serde_json::Value| {
            gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
        };
        let red = serde_json::json!([1, 0, 0, 1]);
        let img = draw(&mut gpu, &paint(serde_json::json!([0, 0, 1, 1]), red.clone()));
        assert_eq!(img.get_pixel(4, 16).0, [0, 0, 255, 255], "what the canvas drew");
        assert_eq!(img.get_pixel(28, 16).0, [255, 0, 0, 255], "its background");
        assert_eq!(gpu.canvas_draws, 1);
        let id = gpu.canvases["c"].id;
        // The same view again: the image is kept, not drawn again.
        draw(&mut gpu, &paint(serde_json::json!([0, 0, 1, 1]), red.clone()));
        assert_eq!(gpu.canvas_draws, 1, "nothing changed, nothing drawn");
        // A change draws it again, in the same slot.
        let img = draw(&mut gpu, &paint(serde_json::json!([0, 1, 0, 1]), red.clone()));
        assert_eq!(gpu.canvas_draws, 2);
        assert_eq!(gpu.canvases["c"].id, id);
        assert_eq!(img.get_pixel(4, 16).0, [0, 255, 0, 255], "the new picture shows");
        // A clear background stays clear: the frame shows through.
        let img = draw(&mut gpu, &paint(serde_json::json!([0, 1, 0, 1]), serde_json::Value::Null));
        assert_eq!(img.get_pixel(28, 16).0, [0, 0, 0, 255], "clear canvas, black frame behind");
        assert_eq!(img.get_pixel(4, 16).0, [0, 255, 0, 255]);
        // A frame without the canvas drops it; the next one takes its slot.
        let img = draw(&mut gpu, &serde_json::json!([{"sprite": "c", "x": 0, "y": 0, "w": 32, "h": 32}]));
        assert!(gpu.canvases.is_empty(), "dropped with the view");
        assert_eq!(img.get_pixel(4, 16).0, [0, 0, 0, 255], "and no longer drawn");
        let view = serde_json::json!([{"canvas": "d", "size": [2, 2], "background": [1, 1, 1, 1]}]);
        draw(&mut gpu, &view);
        assert_eq!(gpu.canvases["d"].id, id, "a dropped canvas's slot is reused");
        // A canvas that draws itself, or is too big, is refused without a GPU error.
        let own = serde_json::json!([{"canvas": "d", "size": [2, 2], "draw": [{"sprite": "d", "x": 0, "y": 0}]}]);
        draw(&mut gpu, &own);
        let size = draw::MAX_CANVAS as u32 + 1;
        let big = serde_json::json!([{"canvas": "e", "size": [size, 2]}]);
        draw(&mut gpu, &big);
        assert!(!gpu.canvases.contains_key("e"));
        // A canvas drawn from another is drawn again when that one changes,
        // though its own commands are the same.
        let nested = |color: serde_json::Value| {
            serde_json::json!([
                {"canvas": "inner", "size": [2, 2], "background": color},
                {"canvas": "outer", "size": [4, 4], "draw": [{"sprite": "inner", "x": 0, "y": 0, "w": 4, "h": 4}]},
                {"sprite": "outer", "x": 0, "y": 0, "w": 32, "h": 32}
            ])
        };
        let img = draw(&mut gpu, &nested(red.clone()));
        assert_eq!(img.get_pixel(16, 16).0, [255, 0, 0, 255]);
        let draws = gpu.canvas_draws;
        draw(&mut gpu, &nested(red.clone()));
        assert_eq!(gpu.canvas_draws, draws, "nothing changed, nothing drawn");
        let img = draw(&mut gpu, &nested(serde_json::json!([0, 0, 1, 1])));
        assert_eq!(gpu.canvas_draws, draws + 2, "inner changed, so both are drawn");
        assert_eq!(img.get_pixel(16, 16).0, [0, 0, 255, 255], "outer shows the new inner");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn http_images_draw_by_name_until_dropped() {
        let dir = std::env::temp_dir().join(format!("gay-engine-netimg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        let view = serde_json::json!([{"sprite": "tile", "x": 0, "y": 0, "w": 32, "h": 32}]);
        let draw = |gpu: &mut Gpu| gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        let solid = |c: [u8; 4]| image::RgbaImage::from_pixel(2, 2, image::Rgba(c));
        assert_eq!(draw(&mut gpu).get_pixel(16, 16).0, [0, 0, 0, 255], "nothing yet");
        gpu.add_image("tile", solid([255, 0, 0, 255]));
        assert_eq!(draw(&mut gpu).get_pixel(16, 16).0, [255, 0, 0, 255], "drawn by its name");
        let id = gpu.by_name["tile"].unwrap();
        // The same name again replaces it; a code reload keeps it.
        gpu.add_image("tile", solid([0, 0, 255, 255]));
        assert_eq!(draw(&mut gpu).get_pixel(16, 16).0, [0, 0, 255, 255], "replaced");
        assert_eq!(gpu.by_name["tile"], Some(id), "in the slot the old one left");
        gpu.reload_assets();
        assert_eq!(draw(&mut gpu).get_pixel(16, 16).0, [0, 0, 255, 255], "kept over a reload");
        // Dropped, it is gone, and its slot waits for the next one.
        gpu.drop_image("tile");
        assert_eq!(draw(&mut gpu).get_pixel(16, 16).0, [0, 0, 0, 255], "dropped");
        assert_eq!(gpu.spare_slots.len(), 1);
        // A replay's answer naming an image it lacks: a checkerboard of its size.
        let answers = serde_json::json!({"t": {"ok": true, "status": 200, "image": "tile", "size": [16, 16]}, "x": {"ok": false, "status": 0}});
        gpu.image_placeholders(Some(&answers));
        assert_eq!(gpu.net_images["tile"].0.dimensions(), (16, 16));
        let img = draw(&mut gpu);
        assert_ne!(img.get_pixel(4, 4).0, img.get_pixel(20, 4).0, "a checkerboard");
        assert!(gpu.spare_slots.is_empty(), "the spare slot was used");
        // One it has is left alone.
        gpu.add_image("tile", solid([0, 255, 0, 255]));
        gpu.image_placeholders(Some(&answers));
        assert_eq!(draw(&mut gpu).get_pixel(16, 16).0, [0, 255, 0, 255]);
        // A canvas drawn from one is drawn again when it is replaced.
        let framed = serde_json::json!([
            {"canvas": "c", "size": [2, 2], "draw": [{"sprite": "tile", "x": 0, "y": 0}]},
            {"sprite": "c", "x": 0, "y": 0, "w": 32, "h": 32}
        ]);
        let draw_c = |gpu: &mut Gpu| gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], framed.as_array().unwrap(), None).unwrap();
        assert_eq!(draw_c(&mut gpu).get_pixel(16, 16).0, [0, 255, 0, 255]);
        let n = gpu.canvas_draws;
        draw_c(&mut gpu);
        assert_eq!(gpu.canvas_draws, n, "unchanged, not drawn again");
        gpu.add_image("tile", solid([255, 255, 0, 255]));
        assert_eq!(draw_c(&mut gpu).get_pixel(16, 16).0, [255, 255, 0, 255], "the canvas follows the new image");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mip_chain_levels_and_bleed() {
        // 4x2: an opaque red pixel top left and a half-transparent white
        // one bottom right; the rest fully transparent black.
        let mut px = vec![0u8; 4 * 2 * 4];
        px[..4].copy_from_slice(&[255, 0, 0, 255]);
        px[4 * 7..4 * 8].copy_from_slice(&[255, 255, 255, 128]);
        let levels = mip_chain(4, 2, px);
        assert_eq!(levels.iter().map(|l| (l.0, l.1)).collect::<Vec<_>>(), [(4, 2), (2, 1), (1, 1)]);
        // Transparent pixels took their visible neighbour's colour, alpha still 0.
        assert_eq!(levels[0].2[4..8], [255, 0, 0, 0]);
        assert_eq!(levels[0].2[8..12], [255, 255, 255, 0]);
        // Level 1, left: red (the bled red doesn't count: weighted by alpha), a quarter opaque.
        assert_eq!(levels[1].2[..4], [255, 0, 0, 64]);
        // Level 1, right: white at an eighth.
        assert_eq!(levels[1].2[4..8], [255, 255, 255, 32]);
        // The last level mixes them in linear light, by alpha.
        let last = &levels[2].2;
        assert_eq!((last[0], last[3]), (255, 48));
        assert!(last[1] > 150 && last[1] < 200, "{last:?}");
        // An opaque image is left as it is at the top level.
        let solid = mip_chain(3, 3, vec![10; 36]);
        assert_eq!(solid[0].2, vec![10; 36]);
        assert_eq!(solid.len(), 2);
    }

    #[test]
    fn linear_filter_smooths_sprites() {
        let dir = std::env::temp_dir().join(format!("gay-engine-filter-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 2x1: black then white.
        let mut img = image::RgbaImage::new(2, 1);
        img.put_pixel(0, 0, image::Rgba([0, 0, 0, 255]));
        img.put_pixel(1, 0, image::Rgba([255, 255, 255, 255]));
        img.save(dir.join("bw.png")).unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        let row = |gpu: &mut Gpu, filter: serde_json::Value| {
            let view = serde_json::json!([{"sprite": "bw", "x": 0, "y": 0, "w": 32, "h": 4, "filter": filter}]);
            let img = gpu.render_to_image((32, 4), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
            (0..32).map(|x| img.get_pixel(x, 2).0[0]).collect::<Vec<u8>>()
        };
        let sharp = row(&mut gpu, serde_json::Value::Null);
        assert!(sharp.iter().all(|&v| v == 0 || v == 255), "nearest: two flat halves {sharp:?}");
        let smooth = row(&mut gpu, serde_json::json!("linear"));
        assert!(smooth.windows(2).all(|w| w[0] <= w[1]), "linear: a ramp {smooth:?}");
        assert!(smooth.iter().any(|&v| v > 20 && v < 235), "linear: greys between {smooth:?}");
        // The game's default, and a command that keeps nearest.
        gpu.linear = true;
        assert_eq!(row(&mut gpu, serde_json::Value::Null), smooth);
        assert_eq!(row(&mut gpu, serde_json::json!("nearest")), sharp);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A character a font lacks comes from its first fallback font that has
    /// it (#507), drawn as that font draws it, on the same baseline.
    #[test]
    fn fallback_fonts_draw_what_a_font_lacks() {
        let dir = std::env::temp_dir().join(format!("gay-engine-font-fallback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        std::fs::copy(root.join("games/typeset/assets/outfit.ttf"), dir.join("outfit.ttf")).unwrap();
        std::fs::copy(root.join("tests/fonts/cjk-test.ttf"), dir.join("cjk.ttf")).unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        let shoot = |gpu: &mut Gpu, font: &str| {
            let view = serde_json::json!([{"text": "\u{4E01}a", "font": font, "size": 24, "x": 4, "y": 4}]);
            gpu.render_to_image((64, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
        };
        let none = shoot(&mut gpu, "outfit");
        let fallbacks: fonts::Fallbacks = [("outfit".to_string(), vec!["nope".to_string(), "cjk".to_string()])].into();
        gpu.set_font_fallbacks(&fallbacks);
        let with = shoot(&mut gpu, "outfit");
        assert_ne!(with, none, "the fallback changes the picture");
        // The first glyph is the cjk font's (0.8 em wide here), on outfit's
        // baseline: the same pixels as the cjk font draws, moved down or up.
        let cjk = shoot(&mut gpu, "cjk");
        // Up to just before the next glyph, whose edge may reach back a pixel.
        let cut = 4 + (0.8f32 * 24.0) as u32 - 2;
        let lit = |img: &image::RgbaImage| {
            let px: Vec<(u32, u32, u8)> = (0..cut).flat_map(|x| (0..32).map(move |y| (x, y))).map(|(x, y)| (x, y, img.get_pixel(x, y).0[0])).filter(|p| p.2 > 0).collect();
            let top = px.iter().map(|p| p.1).min().unwrap_or(0);
            px.into_iter().map(|(x, y, v)| (x, y - top, v)).collect::<Vec<_>>()
        };
        assert!(!lit(&cjk).is_empty());
        assert_eq!(lit(&with), lit(&cjk));
        assert!((cut..64).any(|x| (0..32).any(|y| with.get_pixel(x, y).0[0] > 0)), "the 'a' is drawn");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn textured_meshes_and_billboards() {
        let dir = std::env::temp_dir().join(format!("gay-engine-tex3d-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 2x2: red and blue on top, clear below.
        let mut img = image::RgbaImage::new(2, 2);
        img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        img.put_pixel(1, 0, image::Rgba([0, 0, 255, 255]));
        img.save(dir.join("rb.png")).unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        let (red, blue, black) = ([255, 0, 0, 255], [0, 0, 255, 255], [0, 0, 0, 255]);
        let shoot = |gpu: &mut Gpu, view: serde_json::Value| gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        // A made quad with uvs over the whole image: the top half shows it.
        gpu.mesh_effect(&serde_json::json!({
            "mesh-make": "q", "positions": [-1, -1, 0, 1, -1, 0, 1, 1, 0, -1, 1, 0],
            "uvs": [0, 1, 1, 1, 1, 0, 0, 0], "indices": [0, 1, 2, 0, 2, 3]
        }));
        let img = {
            let view = serde_json::json!([{"camera3d": [0, 0, 5]}, {"mesh": "q", "texture": "rb", "unlit": true}]);
            gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
        };
        assert_eq!(img.get_pixel(12, 12).0, red, "top left");
        assert_eq!(img.get_pixel(19, 12).0, blue, "top right");
        assert_eq!(img.get_pixel(12, 20).0, black, "clear texels show the background");
        // Without a texture the mesh keeps its colour.
        let view = serde_json::json!([{"camera3d": [0, 0, 5]}, {"mesh": "q", "color": [0, 1, 0, 1], "unlit": true}]);
        let img = gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        assert_eq!(img.get_pixel(12, 20).0, [0, 255, 0, 255]);
        // A billboard 2 x 2 at the origin, seen head on and from the side.
        for cam in [[0, 0, 5], [5, 0, 5]] {
            let view = serde_json::json!([{"camera3d": cam, "target": [0, 0, 0]}, {"billboard": "rb", "pos": [0, 0, 0], "w": 2, "unlit": true}]);
            let img = gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
            let count = |c: [u8; 4]| img.pixels().filter(|p| p.0 == c).count();
            let dist = if cam[0] == 0 { 5.0 } else { 50f32.sqrt() };
            let side = (2.0 / (dist * 30f32.to_radians().tan() * 2.0) * 32.0) / 2.0;
            let want = (side * side) as usize;
            assert!(count(red) + 12 >= want && count(blue) + 12 >= want, "camera {cam:?}: {} red {} blue, want about {want}", count(red), count(blue));
            assert!(count(red) < want * 2, "camera {cam:?}: not stretched");
        }
        // Behind a cube it is hidden; in front of it, it is not. A locked one stays upright.
        let wall = |z: f32| serde_json::json!([
            {"camera3d": [0, 0, 8]},
            {"billboard": "rb", "pos": [0, 0, z], "w": 2, "unlit": true},
            {"mesh": "cube", "scale": 3, "color": [0, 1, 0, 1], "unlit": true}
        ]);
        assert_eq!(shoot(&mut gpu, wall(-3.0)).get_pixel(13, 13).0, [0, 255, 0, 255], "behind the cube");
        assert_eq!(shoot(&mut gpu, wall(3.0)).get_pixel(13, 13).0, red, "in front of the cube");
        let tilted = serde_json::json!([
            {"camera3d": [0, 8, 8], "target": [0, 0, 0]},
            {"billboard": "rb", "pos": [0, 0, 0], "w": 2, "lock": "y", "pivot": [0.5, 1], "unlit": true}
        ]);
        let img = shoot(&mut gpu, tilted);
        // Standing on the origin, so it rises above the middle, not below.
        assert!(img.get_pixel(16, 17).0 == black || img.get_pixel(16, 22).0 == black);
        let mut b = draw::Builder::new(&mut gpu);
        assert!(b.command(&serde_json::json!({"billboard": "rb", "lock": "x"})).unwrap_err().contains("lock"));
        assert!(b.command(&serde_json::json!({"mesh": "cube", "texture": "nope"})).unwrap_err().contains("nope.png"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `repeat` wraps a mesh's uvs outside 0..1 around the image (without
    /// it they take the edge pixels), along the axes named; `offset` (image
    /// pixels) moves the image across the mesh, for billboards too.
    #[test]
    fn mesh_texture_repeat_and_offset() {
        let dir = std::env::temp_dir().join(format!("gay-engine-repeat3d-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 2x1: red then blue.
        let mut img = image::RgbaImage::new(2, 1);
        img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        img.put_pixel(1, 0, image::Rgba([0, 0, 255, 255]));
        img.save(dir.join("rb.png")).unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        let (r, b) = ([255, 0, 0, 255], [0, 0, 255, 255]);
        // A quad whose u runs 0..2 left to right (v 0..1).
        gpu.mesh_effect(&serde_json::json!({
            "mesh-make": "q", "positions": [-1, -1, 0, 1, -1, 0, 1, 1, 0, -1, 1, 0],
            "uvs": [0, 1, 2, 1, 2, 0, 0, 0], "indices": [0, 1, 2, 0, 2, 3]
        }));
        // Its four quarters across the middle row (the quad is about 22 px wide).
        let row = |gpu: &mut Gpu, extra: serde_json::Value| {
            let mut mesh = serde_json::json!({"mesh": "q", "texture": "rb", "unlit": true});
            mesh.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let view = serde_json::json!([{"camera3d": [0, 0, 2.5]}, mesh]);
            let img = gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
            [7, 13, 18, 24].map(|x| img.get_pixel(x, 16).0)
        };
        assert_eq!(row(&mut gpu, serde_json::json!({})), [r, b, b, b], "clamped: the edge pixel");
        assert_eq!(row(&mut gpu, serde_json::json!({"repeat": true})), [r, b, r, b], "tiled twice");
        assert_eq!(row(&mut gpu, serde_json::json!({"repeat": "x"})), [r, b, r, b]);
        assert_eq!(row(&mut gpu, serde_json::json!({"repeat": "y"})), [r, b, b, b], "only v repeats");
        assert_eq!(row(&mut gpu, serde_json::json!({"repeat": true, "offset": [1, 0]})), [b, r, b, r], "scrolled one pixel");
        assert_eq!(row(&mut gpu, serde_json::json!({"repeat": true, "offset": [-3, 0]})), [b, r, b, r], "wrapping either way");
        assert_eq!(row(&mut gpu, serde_json::json!({"repeat": true, "filter": "linear"}))[0][0] > 128, true, "smooth and tiled");
        // A billboard (uvs 0..1) scrolled half its width: blue then red when
        // it repeats, blue then the edge (blue) when it doesn't.
        let board = |gpu: &mut Gpu, repeat: bool| {
            let view = serde_json::json!([{"camera3d": [0, 0, 5]}, {"billboard": "rb", "w": 2, "h": 2, "offset": [1, 0], "repeat": repeat, "unlit": true}]);
            let img = gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
            [12, 19].map(|x| img.get_pixel(x, 16).0)
        };
        assert_eq!(board(&mut gpu, true), [b, r]);
        assert_eq!(board(&mut gpu, false), [b, b]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A glTF file's base colour texture draws on its mesh with no `texture` named:
    /// alone with its own uvs, or in an atlas beside an untextured part, which keeps
    /// its base colour. `texture: false` leaves the colours only.
    #[test]
    fn gltf_textures_draw_on_their_mesh() {
        let dir = std::env::temp_dir().join(format!("gay-engine-gltf-tex-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut img = image::RgbaImage::new(2, 1);
        img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        img.put_pixel(1, 0, image::Rgba([0, 255, 0, 255]));
        img.save(dir.join("rg.png")).unwrap();
        // Two quads facing +z: A over x -2..0 (u 0..1 left to right), B over x 0..2.
        let mut bin = Vec::new();
        for x0 in [-2.0f32, 0.0] {
            for [x, y] in [[0.0, -1.0], [2.0, -1.0], [2.0, 1.0], [0.0, 1.0]] {
                bin.extend([x0 + x, y, 0.0].iter().flat_map(|f| f.to_le_bytes()));
            }
        }
        for uv in [[0.0f32, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]] {
            bin.extend(uv.iter().flat_map(|f| f.to_le_bytes()));
        }
        for i in [0u16, 1, 2, 0, 2, 3] {
            bin.extend(i.to_le_bytes());
        }
        std::fs::write(dir.join("quads.bin"), &bin).unwrap();
        let prim = |pos: u32, mat: u32| serde_json::json!({"attributes": {"POSITION": pos, "TEXCOORD_0": 2}, "indices": 3, "material": mat});
        let gltf = |prims: Vec<serde_json::Value>| {
            serde_json::json!({
                "asset": {"version": "2.0"},
                "meshes": [{"primitives": prims}],
                "materials": [
                    {"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}},
                    {"pbrMetallicRoughness": {"baseColorFactor": [0, 0, 1, 1]}}
                ],
                "textures": [{"source": 0}],
                "images": [{"uri": "rg.png"}],
                "buffers": [{"uri": "quads.bin", "byteLength": bin.len()}],
                "bufferViews": [
                    {"buffer": 0, "byteLength": 48},
                    {"buffer": 0, "byteOffset": 48, "byteLength": 48},
                    {"buffer": 0, "byteOffset": 96, "byteLength": 32},
                    {"buffer": 0, "byteOffset": 128, "byteLength": 12}
                ],
                "accessors": [
                    {"bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3"},
                    {"bufferView": 1, "componentType": 5126, "count": 4, "type": "VEC3"},
                    {"bufferView": 2, "componentType": 5126, "count": 4, "type": "VEC2"},
                    {"bufferView": 3, "componentType": 5123, "count": 6, "type": "SCALAR"}
                ]
            })
        };
        std::fs::write(dir.join("one.gltf"), gltf(vec![prim(0, 0)]).to_string()).unwrap();
        std::fs::write(dir.join("two.gltf"), gltf(vec![prim(0, 0), prim(1, 1)]).to_string()).unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        // From z 5 (fov 60, 64 x 32): x -1.5 is about pixel 24, -0.5 pixel 29, 1 pixel 37.
        let shoot = |gpu: &mut Gpu, mesh: &str, extra: serde_json::Value| {
            // Nearest: a 2-pixel image drawn smooth blends its two halves (and wraps).
            let mut m = serde_json::json!({"mesh": mesh, "unlit": true, "filter": "nearest"});
            m.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let view = serde_json::json!([{"camera3d": [0, 0, 5], "target": [0, 0, 0]}, m]);
            gpu.render_to_image((64, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
        };
        let near = |p: image::Rgba<u8>, c: [u8; 3]| (0..3).all(|k| p.0[k].abs_diff(c[k]) < 40);
        let one = shoot(&mut gpu, "one", serde_json::json!({}));
        assert!(near(*one.get_pixel(24, 16), [255, 0, 0]), "left of the image: {:?}", one.get_pixel(24, 16));
        assert!(near(*one.get_pixel(29, 16), [0, 255, 0]), "right of it: {:?}", one.get_pixel(29, 16));
        let two = shoot(&mut gpu, "two", serde_json::json!({}));
        assert!(near(*two.get_pixel(24, 16), [255, 0, 0]), "atlas, left: {:?}", two.get_pixel(24, 16));
        assert!(near(*two.get_pixel(29, 16), [0, 255, 0]), "atlas, right: {:?}", two.get_pixel(29, 16));
        assert!(near(*two.get_pixel(37, 16), [0, 0, 255]), "the untextured part keeps its colour: {:?}", two.get_pixel(37, 16));
        let bare = shoot(&mut gpu, "two", serde_json::json!({"texture": false}));
        assert!(near(*bare.get_pixel(24, 16), [255, 255, 255]), "texture false: {:?}", bare.get_pixel(24, 16));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `shadows: true` on the sun: a box over a floor darkens the floor where the sun
    /// can't reach it, and nowhere else; an unlit box casts nothing; off, the floor is
    /// lit all over, as before.
    #[test]
    fn sun_shadows_fall_on_what_is_behind() {
        let dir = std::env::temp_dir().join(format!("gay-engine-shadows-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        // From straight above (about 5.8 units either side of the middle), the sun slanting
        // down toward +x, so the box at height 2 shadows the floor 2 units to its right
        // (about pixel 22).
        let shoot = |gpu: &mut Gpu, shadows: bool, unlit: bool| {
            let view = serde_json::json!([
                {"camera3d": [0, 10, 0], "target": [0, 0, 0], "up": [0, 0, -1]},
                {"light3d": [1, -1, 0], "color": "white", "ambient": "black", "shadows": shadows},
                {"mesh": "plane", "scale": 20, "color": "white"},
                {"mesh": "cube", "pos": [0, 2, 0], "scale": 1.2, "color": "red", "unlit": unlit},
            ]);
            gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
        };
        let lit = shoot(&mut gpu, false, false);
        let shade = shoot(&mut gpu, true, false);
        let (under, off) = (shade.get_pixel(22, 16).0, shade.get_pixel(8, 16).0);
        assert!(lit.get_pixel(22, 16).0[0] > 150, "no shadows: lit all over");
        assert!(under[0] < 20, "in the box's shadow: {under:?}");
        assert_eq!(off, lit.get_pixel(8, 16).0, "out of it, as without shadows");
        assert!(shade.get_pixel(22, 4).0[0] > 150, "beside the shadow, lit");
        assert!(shoot(&mut gpu, true, true).get_pixel(22, 16).0[0] > 150, "an unlit box casts none");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A `light3d` with `pos` lights a floor near it and nothing past its
    /// `range`; `unlit` ignores it; camera3d's `fog` blends far pixels into
    /// its colour. Lights out of reach and fog past everything change nothing.
    #[test]
    fn point_lights_and_fog() {
        let dir = std::env::temp_dir().join(format!("gay-engine-lights3d-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut img = image::RgbaImage::new(1, 1);
        img.put_pixel(0, 0, image::Rgba([255, 255, 255, 255]));
        img.save(dir.join("white.png")).unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        let shoot = |gpu: &mut Gpu, view: serde_json::Value| gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        let black = [0, 0, 0, 255];
        // A white floor seen from straight above (about 5.8 units either side
        // of the middle), in the dark: no sun, no ambient.
        let floor = |extra: Vec<serde_json::Value>, unlit: bool| {
            let mut v = vec![
                serde_json::json!({"camera3d": [0, 10, 0], "target": [0, 0, 0], "up": [0, 0, -1]}),
                serde_json::json!({"light3d": [0, -1, 0], "color": "black", "ambient": "black"}),
                serde_json::json!({"mesh": "plane", "scale": 20, "unlit": unlit, "color": if unlit { "gray" } else { "white" }}),
            ];
            v.extend(extra);
            serde_json::Value::Array(v)
        };
        let lamp = serde_json::json!({"light3d": true, "pos": [-3, 0.5, 0], "range": 2});
        let dark = shoot(&mut gpu, floor(vec![], false));
        assert!(dark.pixels().all(|p| p.0 == black), "no light at all");
        let lit = shoot(&mut gpu, floor(vec![lamp.clone()], false));
        // Under the lamp (x -3 is about pixel 8): (1 - 0.5 / 2)^2 = 0.56 of white.
        let under = lit.get_pixel(8, 16).0;
        assert!(under[0] > 150 && under[0] == under[1] && under[1] == under[2], "under the lamp: {under:?}");
        // Brighter under it than a little way off, and dark past its range.
        assert!(lit.get_pixel(8, 16).0[0] > lit.get_pixel(11, 16).0[0]);
        for x in 14..32 {
            assert_eq!(lit.get_pixel(x, 16).0, black, "x {x} is past the range");
        }
        // Its colour and energy; a group moves it (here to x +3, about pixel 24).
        let red = serde_json::json!({"group": [{"light3d": true, "pos": [-3, 0.5, 0], "range": 2, "color": [1, 0, 0, 1], "energy": 0.5}], "pos": [6, 0, 0]});
        let img = shoot(&mut gpu, floor(vec![red], false));
        let p = img.get_pixel(24, 16).0;
        assert!(p[0] > 80 && p[0] < under[0] && p[1] == 0 && p[2] == 0, "a dimmer red lamp on the right: {p:?}");
        assert_eq!(img.get_pixel(8, 16).0, black);
        // Unlit meshes ignore it.
        assert_eq!(shoot(&mut gpu, floor(vec![lamp.clone()], true)), shoot(&mut gpu, floor(vec![], true)));
        // A lamp out of reach of the floor, or fog past everything: the very same pixels.
        let sun = |extra: Vec<serde_json::Value>| {
            let fog = if extra.is_empty() { serde_json::Value::Null } else { serde_json::json!({"near": 500, "far": 900, "color": "red"}) };
            let mut v = vec![
                serde_json::json!({"camera3d": [2, 3, 5], "target": [0, 0, 0], "fog": fog}),
                serde_json::json!({"light3d": [-1, -2, -1], "ambient": "#404050"}),
                serde_json::json!({"mesh": "cube", "color": "yellow"}),
                serde_json::json!({"mesh": "sphere", "pos": [1, 0, 1], "color": [0.3, 0.6, 0.9, 1]}),
                serde_json::json!({"billboard": "white", "pos": [-1, 1, 0]}),
            ];
            v.extend(extra);
            serde_json::Value::Array(v)
        };
        let plain = shoot(&mut gpu, sun(vec![]));
        assert!(plain.pixels().any(|p| p.0 != black));
        let far_lamp = serde_json::json!({"light3d": true, "pos": [0, 50, 0], "range": 3, "energy": 4});
        assert!(shoot(&mut gpu, sun(vec![far_lamp])) == plain, "out of reach and fog past everything");
        // Fog: a near cube keeps its colour, a far billboard is all fog and a
        // cube between is part fog, lit or not.
        let foggy = serde_json::json!([
            {"camera3d": [0, 0, 5], "target": [0, 0, 0], "fog": {"color": [0, 0, 1, 1], "near": 5, "far": 20}},
            {"mesh": "cube", "pos": [0, 0, 2], "color": [0, 1, 0, 1], "unlit": true},
            {"billboard": "white", "pos": [-10, 0, -25], "w": 6, "unlit": true},
            {"mesh": "cube", "pos": [3, 0, -7.5], "unlit": true}
        ]);
        let img = shoot(&mut gpu, foggy);
        assert_eq!(img.get_pixel(16, 16).0, [0, 255, 0, 255], "near: no fog");
        assert_eq!(img.get_pixel(7, 16).0, [0, 0, 255, 255], "far: all fog");
        let mid = img.get_pixel(23, 16).0;
        assert!(mid[0] > 120 && mid[0] < 235 && mid[0] == mid[1] && mid[2] == 255, "between: half fog {mid:?}");
        assert_eq!(img.get_pixel(2, 2).0, black, "the background is not fogged");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A viewport's `cut-y` leaves out pixels above it (a wall through the
    /// cut keeps its lower part) and `full-bright` lights with the default
    /// sun, white tints and no lamps or fog (draw::View3d).
    #[test]
    fn viewport_cut_y_and_full_bright() {
        let dir = std::env::temp_dir().join(format!("gay-engine-view3d-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        gpu.mount("g", dir.clone());
        // Seen from above: a dark, foggy, red-tinted floor under a blue ceiling
        // at y 3 (in front of the fog), and a green wall from y 0 to 6 on the right.
        let game = serde_json::json!([
            {"camera3d": [0, 10, 0], "target": [0, 0, 0], "up": [0, 0, -1], "fog": {"color": "black", "near": 8, "far": 9}},
            {"light3d": [0, -1, 0], "color": "black", "ambient": "black"},
            {"light3d": true, "pos": [0, 1, 0], "color": "red"},
            {"mesh": "plane", "scale": 20, "color": [1, 0, 0, 1]},
            {"mesh": "plane", "pos": [0, 3, 0], "scale": 20, "color": [0, 0, 1, 1], "unlit": true},
            {"mesh": "cube", "pos": [4, 3, 0], "scale": [2, 6, 2], "color": [0, 1, 0, 1], "unlit": true},
            // A red-tinted crate's top at y 1, top middle.
            {"mesh": "cube", "pos": [0, 0.5, -3], "scale": [2, 1, 2], "color": [1, 0, 0, 1]},
        ]);
        gpu.hosted = draw::Hosted::from([(
            "g".to_string(),
            std::sync::Arc::new(draw::HostedView {
                view: game.as_array().unwrap().clone(),
                size: (32, 32),
                scale: "fit".into(),
                background: serde_json::json!("#000000"),
                error: None,
                linear: false,
            }),
        )]);
        let shoot = |gpu: &mut Gpu, extra: serde_json::Value| {
            let mut port = serde_json::json!({"viewport": "g", "rect": [0, 0, 32, 32]});
            port.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], &[port], None).unwrap()
        };
        let blue = [0, 0, 255, 255];
        let plain = shoot(&mut gpu, serde_json::json!({}));
        assert_eq!(plain.get_pixel(8, 16).0, blue, "the ceiling hides the level");
        assert!(shoot(&mut gpu, serde_json::json!({"cut-y": null, "full-bright": false})) == plain, "off: the same pixels");
        let cut = shoot(&mut gpu, serde_json::json!({"cut-y": 2}));
        assert_eq!(cut.get_pixel(8, 16).0, [0, 0, 0, 255], "cut: the dark, foggy floor shows");
        let both = shoot(&mut gpu, serde_json::json!({"cut-y": 2, "full-bright": true}));
        assert_eq!(both.get_pixel(28, 16).0, [255; 4], "the wall's lower part through the cut: unlit, its tint white, no fog");
        let floor = both.get_pixel(8, 16).0;
        assert!(floor[0] > 60 && floor[0] == floor[1] && floor[1] == floor[2], "full bright: a plain grey floor {floor:?}");
        let top = both.get_pixel(16, 6).0;
        assert!(top[0] > floor[0] + 10 && top[0] == top[1] && top[1] == top[2], "full bright: a crate's top lighter than the floor {top:?} {floor:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The 3D shader's light array is MAX_POINT_LIGHTS long.
    #[test]
    fn shader_3d_light_array_size() {
        assert!(COMMON_3D.contains(&format!("array<PointLight, {}>", crate::mesh::MAX_POINT_LIGHTS)));
        assert_eq!(U3_FLOATS * 4, 528);
    }

    /// With timestamp queries, every pass of a frame is timed (2D, a 3D
    /// scene, post shaders) and the frames come back as GPU ms.
    #[test]
    fn gpu_timing_counts_frames() {
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        if !gpu.gpu_timing() {
            assert_eq!(gpu.gpu_time_take(true), None);
            eprintln!("no timestamp queries on this adapter; skipping");
            return;
        }
        let view = serde_json::json!([
            {"rect": [0, 0, 64, 32], "color": [1, 0, 0, 1]},
            {"camera3d": [0, 0, 1.2]},
            {"mesh": "cube", "color": [0, 1, 0, 1]},
        ]);
        for _ in 0..4 {
            gpu.render_to_image((64, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        }
        // The last frame's numbers come back on the next frame or a take.
        let (ms, frames) = gpu.gpu_time_take(true).unwrap();
        assert_eq!(frames, 4);
        assert!(ms > 0.0 && ms < 4000.0, "{ms} ms");
        assert!(gpu.gpu_ms().is_some_and(|m| m > 0.0));
        assert_eq!(gpu.gpu_time_take(false), Some((0.0, 0)), "a take empties the sum");
    }

    /// A lit group is darkened to its ambient and brightened by its lights;
    /// 2D outside it, `unlit` commands and `defshader` shaders as expected.
    #[test]
    fn lights_2d() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("gay-engine-lights-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.ys"), "!ys-0\ndefn init(env): 0\ndefn update(s i): s\ndefn view(s): vector()\ndefshader flat(uv color): vec4(1.0 1.0 1.0 1.0)\n").unwrap();
        let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
        assert_eq!(game.error, None);
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        assert!(gpu.set_shaders(&game.shaders).is_empty());
        let white = [1, 1, 1, 1];
        let view = serde_json::json!([
            {"rect": [0, 0, 64, 32], "color": white},
            {"group": [
                {"rect": [0, 0, 64, 32], "color": white},
                // A point light at the left, a cone at the right pointing down.
                {"light2d": [16, 16], "radius": 12, "color": [1, 0, 0, 1]},
                {"light2d": [48, 0], "radius": 40, "cone": 1.0, "rot": std::f32::consts::FRAC_PI_2, "color": [0, 1, 0, 1], "soft": 0},
                {"rect": [30, 28, 4, 4], "color": white, "unlit": true},
                {"rect": [0, 28, 4, 4], "shader": "flat"},
            ], "ambient": [0.2, 0.2, 0.2, 1], "clip": [0, 0, 64, 32]},
            {"rect": [60, 0, 4, 4], "color": white},
        ]);
        let img = gpu.render_to_image((64, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        let px = |x, y| img.get_pixel(x, y).0;
        // Colours are sRGB, as everywhere: white times 0.2 grey is 0.2 grey.
        let amb = px(16, 30);
        assert_eq!(amb, [51, 51, 51, 255], "ambient");
        let red = px(16, 16);
        assert_eq!(red[0], 255, "the point light's centre: ambient plus full red {red:?}");
        assert_eq!(red[1], amb[1]);
        let near = px(16, 22);
        assert!(near[0] > amb[0] && near[0] < 255, "it fades with distance {near:?}");
        assert_eq!(px(16, 29), amb, "past its radius");
        let green = px(48, 20);
        assert!(green[1] > 180 && green[0] == amb[0], "in the cone {green:?}");
        assert_eq!(px(30, 4), amb, "beside the cone");
        assert_eq!(px(31, 29), [255; 4], "unlit");
        assert_eq!(px(1, 29), amb, "a defshader shader is lit too");
        assert_eq!(px(61, 1), [255; 4], "outside the group: unlit");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Occluders in a lit group shadow its lights from their far side:
    /// past a box nothing reaches, beside it and on its own face the light
    /// does; `shadows: false` ignores them, and a wide lamp's shadow edge
    /// is soft.
    #[test]
    fn occluder_shadows() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("gay-engine-shadows-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.ys"), "!ys-0\ndefn init(env): 0\ndefn update(s i): s\ndefn view(s): vector()\n").unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        let white = [1, 1, 1, 1];
        let scene = |light: serde_json::Value| {
            serde_json::json!([{"group": [
                {"rect": [0, 0, 128, 64], "color": white},
                // A box in the middle, and a line below it.
                {"rect": [56, 8, 16, 16], "color": white, "occluder": true},
                {"line": [40, 48, 88, 48], "width": 1, "color": white, "occluder": true},
                light,
            ], "ambient": [0, 0, 0, 1]}])
        };
        let hard = scene(serde_json::json!({"light2d": [20, 16], "radius": 200, "energy": 3}));
        let img = gpu.render_to_image((128, 64), [0.0; 4], hard.as_array().unwrap(), None).unwrap();
        let px = |x, y| img.get_pixel(x, y).0;
        assert_eq!(px(100, 16), [0, 0, 0, 255], "behind the box");
        assert!(px(40, 16)[0] > 200, "in front of it {:?}", px(40, 16));
        assert!(px(60, 16)[0] > 200, "its own face is lit {:?}", px(60, 16));
        assert!(px(100, 34)[0] > 150, "beside its shadow {:?}", px(100, 34));
        assert!(px(64, 40)[0] > 150, "above the line {:?}", px(64, 40));
        assert_eq!(px(64, 56), [0, 0, 0, 255], "below the line (it blocks from both sides)");
        let off = scene(serde_json::json!({"light2d": [20, 16], "radius": 200, "energy": 3, "shadows": false}));
        let img = gpu.render_to_image((128, 64), [0.0; 4], off.as_array().unwrap(), None).unwrap();
        assert!(img.get_pixel(100, 16).0[0] > 150, "shadows: false");
        // The box's shadow edge (past its top right corner) crosses x = 100
        // near y = 4; a wide lamp blurs it, a point lamp doesn't.
        let edge = |img: &image::RgbaImage| (0..14).filter(|&y| { let v = img.get_pixel(100, y).0[0]; v > 20 && v < 230 }).count();
        let soft = scene(serde_json::json!({"light2d": [20, 16], "radius": 200, "energy": 3, "penumbra": 16}));
        let soft_img = gpu.render_to_image((128, 64), [0.0; 4], soft.as_array().unwrap(), None).unwrap();
        let hard_img = gpu.render_to_image((128, 64), [0.0; 4], hard.as_array().unwrap(), None).unwrap();
        assert!(edge(&soft_img) > edge(&hard_img) + 2, "penumbra: {} vs {} grey pixels", edge(&soft_img), edge(&hard_img));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A normal-mapped sprite in a lit group is lit by the lights it faces;
    /// its normals turn with flips and rotation; a flat normal map under a
    /// light right above it, and a normal map outside a lit group, draw as
    /// a plain sprite does.
    #[test]
    fn normal_maps_2d() {
        let dir = std::env::temp_dir().join(format!("gay-engine-normals-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fill = |name: &str, c: [u8; 4]| image::RgbaImage::from_pixel(4, 4, image::Rgba(c)).save(dir.join(format!("{name}.png"))).unwrap();
        fill("wall", [255, 255, 255, 255]);
        // Every pixel's surface faces right (+x); and one facing the viewer.
        fill("right", [255, 128, 128, 255]);
        fill("flat", [128, 128, 255, 255]);
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        // The red channel at the sprite's centre (8, 16), lit by one white
        // light at `light` (height 4) over an ambient of 0.2 grey.
        let lit_by = |gpu: &mut Gpu, sprite: serde_json::Value, light: [f32; 2], energy: f32| {
            let view = serde_json::json!([{"group": [sprite, {"light2d": light, "radius": 100, "height": 4, "energy": energy}], "ambient": [0.2, 0.2, 0.2, 1]}]);
            let img = gpu.render_to_image((64, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
            img.get_pixel(8, 16).0[0]
        };
        let lit = |gpu: &mut Gpu, sprite: serde_json::Value, light: [f32; 2]| lit_by(gpu, sprite, light, 1.0);
        let sprite = |more: serde_json::Value| {
            let mut s = serde_json::json!({"sprite": "wall", "x": 8, "y": 16, "w": 16, "h": 16, "pivot": [0.5, 0.5], "normal": "right"});
            s.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            s
        };
        let (right, left, below) = ([40.0, 16.0], [-24.0, 16.0], [8.0, 48.0]);
        let amb = 51;
        assert!(lit(&mut gpu, sprite(serde_json::json!({})), right) > 200, "facing the light");
        assert_eq!(lit(&mut gpu, sprite(serde_json::json!({})), left), amb, "facing away: ambient only");
        assert!(lit(&mut gpu, sprite(serde_json::json!({"flip-x": true})), left) > 200, "flipped, it faces left");
        assert_eq!(lit(&mut gpu, sprite(serde_json::json!({"flip-x": true})), right), amb);
        assert_eq!(lit(&mut gpu, sprite(serde_json::json!({"flip-y": true})), left), amb, "flip-y keeps it facing right");
        assert!(lit(&mut gpu, sprite(serde_json::json!({"rot": std::f32::consts::PI})), left) > 200, "turned half round");
        assert!(lit(&mut gpu, sprite(serde_json::json!({"rot": std::f32::consts::FRAC_PI_2})), below) > 200, "a quarter turn faces down");
        assert_eq!(lit(&mut gpu, sprite(serde_json::json!({"rot": std::f32::consts::FRAC_PI_2})), right), amb);
        // A group's turn turns it too.
        let turned = serde_json::json!({"group": [sprite(serde_json::json!({}))], "rot": std::f32::consts::PI, "origin": [8, 16]});
        assert!(lit(&mut gpu, turned, left) > 200, "in a turned group");
        // Batches: sprites and tilemap take it as sprite does.
        let many = serde_json::json!({"sprites": [0, 8, 16, 16], "sprite": "wall", "normal": "right"});
        assert_eq!(lit(&mut gpu, many.clone(), left), amb, "sprites");
        assert!(lit(&mut gpu, many, right) > 200);
        let tiles = serde_json::json!({"tilemap": [[0]], "sheet": "wall", "tile": 4, "size": 16, "x": 0, "y": 8, "normal": "right"});
        assert_eq!(lit(&mut gpu, tiles.clone(), left), amb, "tilemap");
        assert!(lit(&mut gpu, tiles, right) > 200);
        // Flat, right under the light: as bright as without a normal map.
        let plain = serde_json::json!({"sprite": "wall", "x": 0, "y": 8, "w": 16, "h": 16});
        let flat = serde_json::json!({"sprite": "wall", "x": 0, "y": 8, "w": 16, "h": 16, "normal": "flat"});
        let (flat, plain) = (lit_by(&mut gpu, flat, [8.5, 16.5], 0.3), lit_by(&mut gpu, plain, [8.5, 16.5], 0.3));
        assert!(flat > amb + 40 && flat.abs_diff(plain) <= 1, "flat {flat}, plain {plain}");
        // Outside a lit group a normal map changes nothing.
        let unlit = |gpu: &mut Gpu, cmd: serde_json::Value| {
            let img = gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], &[cmd], None).unwrap();
            img.into_raw()
        };
        assert_eq!(unlit(&mut gpu, sprite(serde_json::json!({}))), unlit(&mut gpu, sprite(serde_json::json!({"normal": null}))));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `blend: add` on 3D draws adds their colour (times alpha) over what is
    /// behind, and doesn't write depth: a glow nearer the camera doesn't hide
    /// another behind it, while an opaque mesh in front still does.
    #[test]
    fn additive_3d_draws() {
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        let px = |gpu: &mut Gpu, cmds: serde_json::Value| {
            let mut view = vec![serde_json::json!({"rect": [0, 0, 16, 16], "color": [1, 0, 0, 1]}), serde_json::json!({"camera3d": [0, 0, 3]})];
            view.extend(cmds.as_array().unwrap().iter().cloned());
            gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], &view, None).unwrap().get_pixel(8, 8).0
        };
        let green = |z: f32, blend: &str| serde_json::json!({"mesh": "cube", "pos": [0, 0, z], "color": [0, 1, 0, 1], "unlit": true, "blend": blend});
        let blue = |z: f32, blend: &str| serde_json::json!({"mesh": "cube", "pos": [0, 0, z], "color": [0, 0, 1, 1], "unlit": true, "blend": blend});
        assert_eq!(px(&mut gpu, serde_json::json!([green(0.0, "alpha")])), [0, 255, 0, 255], "alpha covers");
        assert_eq!(px(&mut gpu, serde_json::json!([green(0.0, "add")])), [255, 255, 0, 255], "add adds to the 2D behind");
        // Two glows: the nearer one drawn first doesn't hide the farther one.
        assert_eq!(px(&mut gpu, serde_json::json!([green(1.0, "add"), blue(-1.0, "add")])), [255, 255, 255, 255]);
        // An opaque mesh in front hides a glow behind it, whatever the command order.
        assert_eq!(px(&mut gpu, serde_json::json!([green(-1.0, "add"), blue(1.0, "alpha")])), [0, 0, 255, 255]);
        // Half alpha adds half (in linear light: 188 in sRGB), and a group's
        // blend reaches its meshes. A flat plane seen from above: a closed
        // mesh adds each face the ray passes, back faces included.
        let view = serde_json::json!([
            {"rect": [0, 0, 16, 16], "color": [1, 0, 0, 1]},
            {"camera3d": [0, 3, 0], "target": [0, 0, 0], "up": [0, 0, -1]},
            {"group": [{"mesh": "plane", "color": [0, 1, 0, 0.5], "unlit": true}], "blend": "add"}
        ]);
        let half = gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap().get_pixel(8, 8).0;
        assert_eq!((half[0], half[2]), (255, 0));
        assert!((186..=189).contains(&half[1]), "{half:?}");
    }

    /// A `ribbon` draws a strip turned to the camera, with per-point
    /// colours, hidden behind opaque meshes, and added with `blend: add`.
    #[test]
    fn ribbons_draw() {
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        let shot = |gpu: &mut Gpu, cmds: serde_json::Value| {
            let mut view = vec![serde_json::json!({"camera3d": [0, 0, 5]})];
            view.extend(cmds.as_array().unwrap().iter().cloned());
            gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], &view, None).unwrap()
        };
        // Left half red, right half blue, one unit tall across the middle.
        let ribbon = serde_json::json!({"ribbon": [-2, 0, 0, 0, 0, 0, 2, 0, 0], "width": 1, "colors": ["red", "red", "blue"]});
        let img = shot(&mut gpu, serde_json::json!([ribbon]));
        let (l, r) = (img.get_pixel(6, 16).0, img.get_pixel(25, 16).0);
        assert!(l[0] > 200 && l[2] < 60, "{l:?}");
        assert!(r[2] > 150 && r[0] < 120, "{r:?}");
        assert_eq!(img.get_pixel(16, 2).0, [0, 0, 0, 255], "nothing far above it");
        // A cube in front hides it; added, it brightens what's behind.
        let hide = shot(&mut gpu, serde_json::json!([{"mesh": "cube", "pos": [-1, 0, 1], "color": [0, 1, 0, 1], "unlit": true}, ribbon]));
        assert_eq!(hide.get_pixel(10, 16).0, [0, 255, 0, 255]);
        let add = shot(&mut gpu, serde_json::json!([{"mesh": "plane", "rot": [1.5708, 0, 0], "scale": 10, "pos": [0, 0, -1], "color": [0, 1, 0, 1], "unlit": true},
            {"ribbon": [-2, 0, 0, 2, 0, 0], "width": 1, "color": [1, 0, 0, 1], "blend": "add"}]));
        assert_eq!(add.get_pixel(16, 16).0, [255, 255, 0, 255]);
    }

    /// `shader:` on meshes, billboards and ribbons: the shader's colour is
    /// lit and fogged like a texture's; mesh inputs (`world-pos`) work there
    /// and make a shader mesh-only; params are per draw.
    #[test]
    fn defshader_on_meshes() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("gay-engine-mesh-shader-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = "!ys-0\ndefshader tint(uv color):\n  =>: vec4(r 0 1 1)\n\
                   defshader height(uv color):\n  =>: vec4(0 step(0 world-pos.y) 0 1)\n\
                   defshader facing(uv color):\n  =>: vec4(0 0 abs(dot(world-normal view-dir)) 1)\n\
                   defshader eye(uv color):\n  =>: vec4(0 step(2.5 cam-pos.z) 0 1)\n\
                   defshader screen(uv color):\n  =>: vec4(0 step((size.x * 0.25) xy.x) 0 1)\n\
                   defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
        std::fs::write(dir.join("main.ys"), src).unwrap();
        let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
        assert_eq!(game.error, None);
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        assert!(gpu.set_shaders(&game.shaders).is_empty(), "mesh-only shaders are not broken");
        let shot = |gpu: &mut Gpu, cmds: serde_json::Value| {
            let mut view = vec![serde_json::json!({"camera3d": [0, 0, 3]})];
            view.extend(cmds.as_array().unwrap().iter().cloned());
            gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], &view, None).unwrap()
        };
        let cube = |shader: &str, r: f32, extra: serde_json::Value| {
            let mut c = serde_json::json!({"mesh": "cube", "unlit": true, "shader": shader, "params": {"r": r}});
            c.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            c
        };
        assert_eq!(shot(&mut gpu, serde_json::json!([cube("tint", 1.0, serde_json::json!({}))])).get_pixel(8, 8).0, [255, 0, 255, 255]);
        assert_eq!(shot(&mut gpu, serde_json::json!([cube("tint", 0.0, serde_json::json!({}))])).get_pixel(8, 8).0, [0, 0, 255, 255], "params are per draw");
        // Lit like any colour: no sun and no ambient leaves it black.
        let dark = shot(&mut gpu, serde_json::json!([{"light3d": [0, 0, -1], "color": "black", "ambient": "black"}, {"mesh": "cube", "shader": "tint", "params": {"r": 1}}]));
        assert_eq!(dark.get_pixel(8, 8).0, [0, 0, 0, 255]);
        // world-pos: green above y 0 only.
        let h = shot(&mut gpu, serde_json::json!([{"mesh": "plane", "rot": [1.5708, 0, 0], "scale": 4, "unlit": true, "shader": "height", "params": {}}]));
        assert_eq!((h.get_pixel(8, 3).0, h.get_pixel(8, 13).0), ([0, 255, 0, 255], [0, 0, 0, 255]));
        // world-normal and view-dir: a face turned to the camera is full blue.
        let f = shot(&mut gpu, serde_json::json!([{"mesh": "cube", "unlit": true, "shader": "facing", "params": {}}]));
        assert_eq!(f.get_pixel(8, 8).0, [0, 0, 255, 255]);
        // cam-pos is the scene's camera (at z 3) on meshes too.
        let e = shot(&mut gpu, serde_json::json!([{"mesh": "cube", "unlit": true, "shader": "eye", "params": {}}]));
        assert_eq!(e.get_pixel(8, 8).0, [0, 255, 0, 255]);
        // xy is the pixel's own place on the canvas, also across a floor seen
        // at a slant (it was divided per vertex, which bent it there).
        let floor = shot(&mut gpu, serde_json::json!([{"mesh": "plane", "pos": [0, -1, 0], "scale": 40, "unlit": true, "shader": "screen", "params": {}}]));
        for y in 9..16 {
            assert_eq!((floor.get_pixel(3, y).0, floor.get_pixel(4, y).0), ([0, 0, 0, 255], [0, 255, 0, 255]), "row {y}");
        }
        // Billboards and ribbons take shaders too.
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 255, 255, 255])).save(dir.join("assets/w.png")).unwrap();
        let b = shot(&mut gpu, serde_json::json!([{"billboard": "w", "w": 2, "unlit": true, "shader": "tint", "params": {"r": 1}}]));
        assert_eq!(b.get_pixel(8, 8).0, [255, 0, 255, 255]);
        let r = shot(&mut gpu, serde_json::json!([{"ribbon": [-2, 0, 0, 2, 0, 0], "width": 1, "shader": "tint", "params": {"r": 0}}]));
        assert_eq!(r.get_pixel(8, 8).0, [0, 0, 255, 255]);
        // Every shader's 3D pipelines are built on the first 3D frame, used or
        // not, so a shader's first draw later doesn't stall (#729).
        gpu.set_shaders(&serde_json::json!({}));
        assert!(gpu.set_shaders(&game.shaders).is_empty());
        shot(&mut gpu, serde_json::json!([{"mesh": "cube"}]));
        assert_eq!(gpu.three.as_ref().unwrap().shaders.len(), 5, "all five shaders are warm");
        // A mesh-only shader on a 2D shape: the built-in shader, and a problem said.
        let mut b2 = crate::draw::Builder::new(&mut gpu);
        let e = b2.command(&serde_json::json!({"rect": [0, 0, 4, 4], "shader": "height"})).unwrap_err();
        assert!(e.contains("only meshes have"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `defshader-vertex`: a mesh shader's vertex part moves vertices
    /// before they are drawn, shares the shader's params, and its draws are
    /// never culled (their bounds say nothing). Alone, it draws the mesh's
    /// colours; a 2D shape can't use it; it can't read fragment inputs.
    #[test]
    fn defshader_vertex_part() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("gay-engine-vertex-shader-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = "!ys-0\ndefshader-vertex shift(p):\n  =>: p + vec3(dx 0 0)\n\
                   defshader shift(uv color):\n  =>: vec4(r step(0 world-pos.x) 0 1)\n\
                   defshader-vertex bare(p):\n  =>: p + vec3(dx 0 0)\n\
                   defshader-vertex bad(p):\n  =>: p + vec3(uv.x 0 0)\n\
                   defshader-vertex tiled(p):\n  =>: p + vec3(get(tile 1).x 0 0)\n\
                   defshader tiled(uv color):\n  tile =: param(vec4 2)\n  =>: get(tile 0)\n\
                   defshader back(uv color):\n  =>: vec4(get(off 0) 0 0 1)\n\
                   defshader-vertex back(p):\n  off =: param(float 2)\n  =>: p + vec3(get(off 1) 0 0)\n\
                   defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
        std::fs::write(dir.join("main.ys"), src).unwrap();
        let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
        assert_eq!(game.error, None);
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        let problems = gpu.set_shaders(&game.shaders);
        assert!(problems.len() == 1 && problems[0].contains("shader bad: vertex part") && problems[0].contains("uv"), "{problems:?}");
        let shot = |gpu: &mut Gpu, cmd: serde_json::Value| {
            let view = vec![serde_json::json!({"camera3d": [0, 0, 3]}), cmd];
            gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], &view, None).unwrap()
        };
        // Drawn 40 units to the left, moved back by the vertex part: never
        // culled, and world-pos is where the vertex part put it (x >= 0
        // right of the middle).
        let img = shot(&mut gpu, serde_json::json!({"mesh": "cube", "pos": [-40, 0, 0], "unlit": true, "shader": "shift", "params": {"dx": 40, "r": 1}}));
        assert_eq!((img.get_pixel(6, 8).0, img.get_pixel(10, 8).0), ([255, 0, 0, 255], [255, 255, 0, 255]));
        // Params are shared by both parts and per draw.
        let img = shot(&mut gpu, serde_json::json!({"mesh": "cube", "unlit": true, "shader": "shift", "params": {"dx": 40, "r": 0}}));
        assert_eq!(img.get_pixel(8, 8).0, [0, 0, 0, 255], "moved out of sight");
        // A param declared in one part counts in the other, whichever
        // part comes first.
        let img = shot(&mut gpu, serde_json::json!({"mesh": "cube", "pos": [-40, 0, 0], "unlit": true, "shader": "tiled", "params": {"tile": [[0, 1, 0, 1], [40, 0, 0, 0]]}}));
        assert_eq!(img.get_pixel(8, 8).0, [0, 255, 0, 255]);
        let img = shot(&mut gpu, serde_json::json!({"mesh": "cube", "pos": [-40, 0, 0], "unlit": true, "shader": "back", "params": {"off": [1, 40]}}));
        assert_eq!(img.get_pixel(8, 8).0, [255, 0, 0, 255]);
        // A vertex part alone: the mesh's own colour.
        let img = shot(&mut gpu, serde_json::json!({"mesh": "cube", "pos": [-40, 0, 0], "unlit": true, "color": [0, 0, 1, 1], "shader": "bare", "params": {"dx": 40}}));
        assert_eq!(img.get_pixel(8, 8).0, [0, 0, 255, 255]);
        let mut b2 = crate::draw::Builder::new(&mut gpu);
        let e = b2.command(&serde_json::json!({"rect": [0, 0, 4, 4], "shader": "bare", "params": {"dx": 1}})).unwrap_err();
        assert!(e.contains("vertex part"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn group_clips_and_clipped_3d() {
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        let (red, green, blue, white) = ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255, 255, 255, 255]);
        let view = serde_json::json!([
            // A full red rect cut to the left half's top quarter.
            {"group": [{"rect": [0, 0, 64, 32], "color": [1, 0, 0, 1]}], "clip": [0, 0, 32, 8]},
            // A cube filling the screen in the view's scene, and a clipped
            // group on the right with its own camera, far back: its square
            // view shows a small cube in the middle of its rect.
            {"camera3d": [0, 0, 1.2]},
            {"mesh": "cube", "color": [0, 1, 0, 1], "unlit": true},
            {"group": [
                {"rect": [0, 0, 32, 32], "color": [1, 1, 1, 1]},
                {"camera3d": [0, 0, 6]},
                {"mesh": "cube", "color": [0, 0, 1, 1], "unlit": true}
            ], "clip": [32, 0, 32, 32], "x": 32},
        ]);
        let img = gpu.render_to_image((64, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        assert_eq!(img.get_pixel(1, 1).0, red, "inside the clip");
        assert_eq!(img.get_pixel(20, 12).0, green, "below the clip: the view's cube");
        assert_eq!(img.get_pixel(48, 16).0, blue, "the clipped scene's cube, in the middle of its rect");
        assert_eq!(img.get_pixel(34, 2).0, white, "its own 2D behind it, over the view's scene");
        assert_eq!(img.get_pixel(30, 16).0, green, "the clipped group draws nothing left of its rect");
    }

    #[test]
    fn invalidating_written_assets_reloads_only_those() {
        use crate::draw::Textures;
        let dir = std::env::temp_dir().join(format!("gay-engine-inval-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let quad = |s: f32| format!("v -{s} -{s} 0\nv {s} -{s} 0\nv {s} {s} 0\nv -{s} {s} 0\nf 1 2 3 4\n");
        std::fs::write(dir.join("a.obj"), quad(1.0)).unwrap();
        std::fs::write(dir.join("b.obj"), quad(1.0)).unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        let (a, b) = (gpu.mesh("a").unwrap(), gpu.mesh("b").unwrap());
        let width = |gpu: &mut Gpu, m| gpu.mesh_bounds(m).map(|(lo, hi)| hi[0] - lo[0]).unwrap();
        assert_eq!((width(&mut gpu, a), width(&mut gpu, b)), (2.0, 2.0));
        // Both files change on disk; only a was written through the game's fs effect.
        std::fs::write(dir.join("a.obj"), quad(3.0)).unwrap();
        std::fs::write(dir.join("b.obj"), quad(3.0)).unwrap();
        gpu.invalidate_assets(&["assets/a.obj".to_string()]);
        assert_eq!(gpu.mesh("a").unwrap(), a, "the slot is reused, not grown");
        assert_eq!(width(&mut gpu, a), 6.0, "the written mesh is read again");
        let b2 = gpu.mesh("b").unwrap();
        assert_eq!((b2, width(&mut gpu, b2)), (b, 2.0), "an untouched mesh is not reloaded");
        assert_eq!(gpu.meshes.len(), 2);
        // A rewritten sprite keeps its slot; one in a renamed folder is read again.
        std::fs::create_dir_all(dir.join("d")).unwrap();
        image::RgbaImage::new(1, 1).save(dir.join("s.png")).unwrap();
        image::RgbaImage::new(1, 1).save(dir.join("d/t.png")).unwrap();
        let (s, t) = (gpu.sprite("s").unwrap().0, gpu.sprite("d/t").unwrap().0);
        let count = gpu.textures.len();
        image::RgbaImage::new(3, 2).save(dir.join("s.png")).unwrap();
        image::RgbaImage::new(5, 4).save(dir.join("d/t.png")).unwrap();
        gpu.invalidate_assets(&["assets/s.png".to_string(), "assets/d".to_string()]);
        assert_eq!(gpu.sprite("s"), Some((s, 3.0, 2.0)));
        assert_eq!(gpu.sprite("d/t"), Some((t, 5.0, 4.0)));
        assert_eq!(gpu.textures.len(), count, "no texture slot grows");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `meshes` and `billboards` batches draw the same pixels as the single
    /// commands they stand for, with culling and the near-to-far order in
    /// play (some items behind the camera, overlapping cubes in any order).
    #[test]
    fn mesh_and_billboard_batches_draw_like_single_commands() {
        let dir = std::env::temp_dir().join(format!("gay-engine-batch3d-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 4x4: a red tree with clear corners, and a soft-edged copy.
        let mut tree = image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 30, 30, 255]));
        for (x, y) in [(0, 0), (3, 0), (0, 3), (3, 3)] {
            tree.put_pixel(x, y, image::Rgba([0, 0, 0, 0]));
        }
        tree.save(dir.join("tree.png")).unwrap();
        let mut soft = tree.clone();
        soft.put_pixel(1, 0, image::Rgba([30, 200, 30, 128]));
        soft.save(dir.join("soft.png")).unwrap();
        let instance = instance();
        let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
            eprintln!("no GPU adapter; skipping");
            return;
        };
        let pos = [[-2.0, 0.0, 0.0], [0.0, 0.5, -1.0], [0.4, 0.0, 0.5], [0.0, 0.0, 9.0], [2.0, -0.5, -3.0], [1.0, 1.0, 0.0]];
        let flat: Vec<f64> = pos.iter().flatten().copied().collect();
        let (rots, colors) = ([0.3, 1.0, 2.0, 0.0, 0.7, 1.5], ["red", "green", "blue", "white", "yellow", "#ff8000"]);
        let cam = serde_json::json!({"camera3d": [1, 2, 6], "target": [0, 0, 0]});
        let shot = |gpu: &mut Gpu, view: Vec<serde_json::Value>| {
            let mut v = vec![cam.clone()];
            v.extend(view);
            gpu.render_to_image((96, 64), [0.1, 0.1, 0.2, 1.0], &v, None).unwrap()
        };
        let singles: Vec<serde_json::Value> = (0..pos.len())
            .map(|i| serde_json::json!({"mesh": "cube", "pos": pos[i], "rot": rots[i], "scale": 1.2, "color": colors[i], "texture": "tree"}))
            .chain((0..pos.len()).map(|i| serde_json::json!({"billboard": "soft", "pos": pos[i], "w": 0.8, "pivot": [0.5, 1], "color": colors[i]})))
            .collect();
        let batches = vec![
            serde_json::json!({"meshes": flat, "mesh": "cube", "rots": rots, "scale": 1.2, "colors": colors, "texture": "tree"}),
            serde_json::json!({"billboards": flat, "billboard": "soft", "w": 0.8, "pivot": [0.5, 1], "colors": colors}),
        ];
        let one = shot(&mut gpu, singles.clone());
        assert_eq!(one, shot(&mut gpu, batches), "batches draw as the single commands do");
        // Opaque meshes in the other order: the depth buffer decides, the same pixels.
        let mut reversed = singles[..pos.len()].to_vec();
        reversed.reverse();
        reversed.extend_from_slice(&singles[pos.len()..]);
        assert_eq!(one, shot(&mut gpu, reversed), "opaque order doesn't change pixels");
        assert_ne!(one, shot(&mut gpu, vec![]), "something was drawn");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn image_alpha_kinds() {
        assert_eq!(Alpha::of(&[1, 2, 3, 255, 0, 0, 0, 255]), Alpha::Opaque);
        assert_eq!(Alpha::of(&[1, 2, 3, 255, 0, 0, 0, 0, 9, 9, 9, 2]), Alpha::Cutout);
        assert_eq!(Alpha::of(&[1, 2, 3, 255, 0, 0, 0, 0, 9, 9, 9, 128]), Alpha::Soft);
    }
}
