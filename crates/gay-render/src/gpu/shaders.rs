//! WGSL sources: the built-in shaders (in shaders/*.wgsl) and turning a game's defshaders into modules.

use super::*;

/// Shader ids from here up name built-in passes (`Gpu::builtin`), not
/// `defshader` pipelines: BLOOM_SHADER + k runs `BUILTIN_FS[k]`.
pub(super) const BLOOM_SHADER: u32 = 0xFFFF_FF00;
/// The particle programs' shader (crates/gay-render/src/particles_gpu.rs).
pub(super) const PARTICLE_SHADER: u32 = u32::MAX;
/// The built-in tone map's pass (`BUILTIN_FS[4]`).
pub(super) const TONEMAP_SHADER: u32 = BLOOM_SHADER + 4;

/// What an `hdr` frame is drawn in: colours past white are kept.
pub(super) const HDR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The most times bloom halves the frame.
pub(super) const BLOOM_LEVELS: usize = 5;

/// The module for one built-in pass: the shared WGSL, the params as the
/// built-in shader lays them out, and its fragment stage.
pub(super) fn builtin_module_source(fs: &str) -> String {
    format!(
        "{}struct YsParams {{ p: array<vec4<f32>, 14>, ys_ambient: vec4<f32>, ys_lit: vec4<f32> }};\n\
         @group(2) @binding(0) var<uniform> ys_params: YsParams;\n{fs}",
        common()
    )
}

/// The shared WGSL with the light array's size filled in.
pub(super) fn common() -> String {
    COMMON.replace("MAX_LIGHTS", &format!("{}u", draw::MAX_LIGHTS)).replace("SHADOW_W", &format!("{SHADOW_W}u"))
}

/// Columns (angles) of the shadow map: one row per light.
pub(super) const SHADOW_W: u32 = 1024;
/// The occluder edge texture's width (draw::MAX_EDGES texels in all).
pub(super) const EDGES_W: u32 = 256;

/// The shadow map pass: one full-screen triangle over the rows of the
/// frame's lights, each texel walking its light's group's occluder edges
/// for the nearest one its ray crosses from behind (see draw::LightSet).
pub(super) const SHADOW_FS: &str = include_str!("shaders/shadow-fs.wgsl");

/// Wrap a `defshader` body (WGSL statements made by the prelude) into a
/// module. The body reads inputs as `in.*`/`u.*` and parameters as
/// `ys_params.<field>`; user names are prefixed, so they cannot clash.
/// `fields` is the parameter struct's members, laid out by `layout_params`.
pub(super) fn shader_module_source(body: &str, fields: &str, each: &EachParams) -> String {
    let EachParams { decl, shared, .. } = each;
    // Then the lit batches' light (see `ys_light`); the game's shader runs
    // first and its colour is lit after.
    format!(
        "{}{}struct YsParams {{ {fields}ys_ambient: vec4<f32>, ys_lit: vec4<f32>, }};\n\
         @group(2) @binding(0) var<uniform> ys_params: YsParams;\n{decl}\
         fn ys_shader(in: VOut) -> vec4<f32> {{\n{shared}{body}}}\n\
         @fragment fn fs(in: VOut) -> @location(0) vec4<f32> {{\n    return ys_light(ys_shader(in), in.xy, in.uv);\n}}\n",
        common(),
        format!("{}{}{}", if body.contains("ys_img") { IMAGES } else { "" }, noise_for(&[body]), if post_sun::calls_sun_at(body) { post_sun::sun_at_2d() } else { String::new() })
    )
}

/// The hash and noise built-ins (`hash`, `hash2`, `hash3`, `noise`, `noise2`,
/// `noise3` in a `defshader`), for a shader that calls any of them.
pub(super) fn noise_for(parts: &[&str]) -> &'static str {
    if parts.iter().any(|b| b.contains("ys_hash") || b.contains("ys_noise")) { NOISE } else { "" }
}

/// A PCG hash of the bits of the input, so every GPU gives the same
/// numbers (no `sin` of a big number, no float tricks): `ys_hashN` gives
/// 0..1 (24 bits, so exact in an f32) and `ys_noiseN` is value noise: the
/// hash at the whole-number points, blended smoothly (quintic) between.
/// WGSL has no overloads, hence a name per input type.
pub(super) const NOISE: &str = "fn ys_pcg(v: u32) -> u32 {\n\
    let s = v * 747796405u + 2891336453u;\n\
    let w = ((s >> ((s >> 28u) + 4u)) ^ s) * 277803737u;\n\
    return (w >> 22u) ^ w;\n\
}\n\
fn ys_u01(h: u32) -> f32 { return f32(h >> 8u) / 16777216.0; }\n\
fn ys_hash1(p: f32) -> f32 { return ys_u01(ys_pcg(bitcast<u32>(p))); }\n\
fn ys_hash2(p: vec2<f32>) -> f32 {\n\
    let u = bitcast<vec2<u32>>(p);\n\
    return ys_u01(ys_pcg(u.x + ys_pcg(u.y)));\n\
}\n\
fn ys_hash3(p: vec3<f32>) -> f32 {\n\
    let u = bitcast<vec3<u32>>(p);\n\
    return ys_u01(ys_pcg(u.x + ys_pcg(u.y + ys_pcg(u.z))));\n\
}\n\
fn ys_fade(f: f32) -> f32 { return f * f * f * (f * (f * 6.0 - 15.0) + 10.0); }\n\
fn ys_noise1(p: f32) -> f32 {\n\
    let i = floor(p);\n\
    return mix(ys_hash1(i), ys_hash1(i + 1.0), ys_fade(p - i));\n\
}\n\
fn ys_noise2(p: vec2<f32>) -> f32 {\n\
    let i = floor(p);\n\
    let f = p - i;\n\
    let w = vec2<f32>(ys_fade(f.x), ys_fade(f.y));\n\
    let a = ys_hash2(i);\n\
    let b = ys_hash2(i + vec2<f32>(1.0, 0.0));\n\
    let c = ys_hash2(i + vec2<f32>(0.0, 1.0));\n\
    let d = ys_hash2(i + vec2<f32>(1.0, 1.0));\n\
    return mix(mix(a, b, w.x), mix(c, d, w.x), w.y);\n\
}\n\
fn ys_noise3(p: vec3<f32>) -> f32 {\n\
    let i = floor(p);\n\
    let f = p - i;\n\
    let w = vec3<f32>(ys_fade(f.x), ys_fade(f.y), ys_fade(f.z));\n\
    let a = mix(mix(ys_hash3(i), ys_hash3(i + vec3<f32>(1.0, 0.0, 0.0)), w.x), mix(ys_hash3(i + vec3<f32>(0.0, 1.0, 0.0)), ys_hash3(i + vec3<f32>(1.0, 1.0, 0.0)), w.x), w.y);\n\
    let b = mix(mix(ys_hash3(i + vec3<f32>(0.0, 0.0, 1.0)), ys_hash3(i + vec3<f32>(1.0, 0.0, 1.0)), w.x), mix(ys_hash3(i + vec3<f32>(0.0, 1.0, 1.0)), ys_hash3(i + vec3<f32>(1.0, 1.0, 1.0)), w.x), w.y);\n\
    return mix(a, b, w.z);\n\
}\n";

/// A shader that reads images by name (`image("glow" uv)`) gets them in
/// group 3 after the normal map (`Gpu::image_layout`), sampled smoothly:
/// the edge goes on past 0..1, or (`image-repeat`) the image tiles.
/// `ys_pixel` (`image-pixel`) reads one pixel without mixing. A mesh
/// shader's vertex part reads them too.
pub(super) const IMAGES: &str = "@group(3) @binding(2) var ys_img0: texture_2d<f32>;\n\
@group(3) @binding(3) var ys_img1: texture_2d<f32>;\n\
@group(3) @binding(4) var ys_img2: texture_2d<f32>;\n\
@group(3) @binding(5) var ys_img3: texture_2d<f32>;\n\
@group(3) @binding(6) var ys_isamp: sampler;\n\
@group(3) @binding(7) var ys_irep: sampler;\n\
fn ys_pixel(t: texture_2d<f32>, uv: vec2<f32>) -> vec4<f32> {\n\
    let d = vec2<i32>(textureDimensions(t));\n\
    return textureLoad(t, clamp(vec2<i32>(floor(uv * vec2<f32>(d))), vec2<i32>(0, 0), d - vec2<i32>(1, 1)), 0);\n\
}\n";

/// Add the vertex part's parameters to the fragment part's: a name in
/// both must be declared alike (type, length, `each`).
pub(super) fn merge_params(list: &mut Vec<serde_json::Value>, more: &[serde_json::Value]) -> Result<(), String> {
    let key = |p: &serde_json::Value| (p.get("each").and_then(|v| v.as_bool()).unwrap_or(false), p.get("type").and_then(|v| v.as_str()).unwrap_or("float").to_string(), p.get("len").and_then(|v| v.as_u64()).unwrap_or(0));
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
pub(super) fn layout_params(list: &[serde_json::Value]) -> Result<(Vec<draw::ShaderParam>, String), String> {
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
        out.push(draw::ShaderParam { name: p.name.to_string(), width: p.width, len: p.len, offset: at, each: None });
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

/// The WGSL of a shader's `each` params (`param(float each)`), which it
/// reads as `ys_each.<field>`: empty when it has none.
#[derive(Default)]
pub(super) struct EachParams {
    /// The struct and the variable the shader reads.
    decl: String,
    /// Sets it from the shared params: 2D shapes have no items.
    shared: String,
    /// Its fields from an item's two vec4s, `$a` and `$b`.
    item: String,
}

impl EachParams {
    fn is_empty(&self) -> bool {
        self.decl.is_empty()
    }

    /// Sets the variable from the vec4s named `a` and `b`.
    fn item_code(&self, a: &str, b: &str) -> String {
        self.item.replace("$a", a).replace("$b", b)
    }
}

/// Place a shader's `each` params in an item's `draw::MAX_EACH` floats (none
/// across the two vec4s), noting where in `params`.
pub(super) fn layout_each(list: &[serde_json::Value], params: &mut [draw::ShaderParam]) -> Result<EachParams, String> {
    let is_each = |p: &serde_json::Value| p.get("each").and_then(|v| v.as_bool()) == Some(true);
    let mut ps: Vec<(&mut draw::ShaderParam, &str)> = params
        .iter_mut()
        .filter_map(|p| {
            let q = list.iter().find(|q| is_each(q) && q.get("name").and_then(|v| v.as_str()) == Some(&p.name))?;
            Some((p, q.get("field").and_then(|v| v.as_str())?))
        })
        .collect();
    if ps.is_empty() {
        return Ok(EachParams::default());
    }
    // Widest first, each in the first vec4 with room for it.
    ps.sort_by(|a, b| b.0.width.cmp(&a.0.width).then(a.0.name.cmp(&b.0.name)));
    let (mut used, mut decl, mut shared, mut item) = ([0usize; draw::MAX_EACH / 4], String::new(), Vec::new(), Vec::new());
    let names: Vec<String> = ps.iter().map(|(p, _)| p.name.clone()).collect();
    for (p, field) in ps {
        let Some(k) = used.iter().position(|u| u + p.width <= 4) else {
            return Err(format!("params each item has its own value of take more than {} floats, or don't fit as two vec4s ({})", draw::MAX_EACH, names.join(", ")));
        };
        p.each = Some(k * 4 + used[k]);
        let ty = if p.width == 1 { "f32".to_string() } else { format!("vec{}<f32>", p.width) };
        decl.push_str(&format!("{field}: {ty}, "));
        shared.push(format!("ys_params.{field}"));
        item.push(format!("{}.{}", ["$a", "$b"][k], &"xyzw"[used[k]..used[k] + p.width]));
        used[k] += p.width;
    }
    let set = |v: Vec<String>| format!("    ys_each = YsEach({});\n", v.join(", "));
    Ok(EachParams { decl: format!("struct YsEach {{ {decl}}};\nvar<private> ys_each: YsEach;\n"), shared: set(shared), item: set(item) })
}

/// A shader from the game's `defshader` table, checked and ready to build.
#[derive(Clone)]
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
    /// It reads the scene's sun (`sun-dir`, `sun-color`, `ambient`,
    /// `sunlit` or `scene-light`), so it lights its meshes itself (`Gpu::sun_shaders`).
    pub reads_sun: bool,
    /// As a post, it reads the sun or the fog of the 3D under it
    /// (`Gpu::post_sun_shaders`).
    pub reads_post_sun: bool,
    /// The images it reads by name, by slot (`image("glow" uv)`).
    pub images: Vec<String>,
    /// It has a vertex part (`defshader-vertex`), which moves the vertices
    /// of the meshes it draws, so their bounds say nothing about where
    /// they show: its draws are never culled.
    pub warps: bool,
    /// Its vertex part reads `smooth-normal`, so a posed mesh it draws needs
    /// its outline normals (`Gpu::posed_mesh`).
    pub reads_smooth: bool,
}

/// Turn the `defshader` table into WGSL modules. Shaders that failed to
/// convert or validate are left out and reported as messages.
pub fn compile_shaders(shaders: &serde_json::Value) -> (Vec<ShaderSource>, Vec<String>) {
    let (mut ok, mut problems) = (Vec::new(), Vec::new());
    for (name, info) in shaders.as_object().into_iter().flatten() {
        match compile_shader(name, info) {
            Ok(sh) => ok.push(sh),
            Err(e) => problems.push(e),
        }
    }
    (ok, problems)
}

/// One shader of the `defshader` table, or the message that says what is
/// wrong with it. Depends on nothing but its arguments (`Gpu::set_shaders`
/// keeps the answer).
pub(super) fn compile_shader(name: &str, info: &serde_json::Value) -> Result<ShaderSource, String> {
    if let Some(e) = info.get("error").and_then(|v| v.as_str()) {
        return Err(format!("shader {name}: {}", e.trim_end()));
    }
    // `defshader-glsl`: a whole module from GLSL, for 2D only.
    if let Some(src) = info.get("glsl").and_then(|v| v.as_str()) {
        let channels: Vec<String> = info.get("channels").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
        let g = glsl::compile(src, &channels).and_then(|g| validate_wgsl(&g.wgsl).map(|()| g)).map_err(|e| format!("shader {name}:\n{}", e.trim_end()))?;
        return Ok(ShaderSource {
            name: name.to_string(),
            wgsl: Ok(g.wgsl),
            wgsl3d: Err("it is a GLSL shader (defshader-glsl), which draws 2D shapes, posts and images, not meshes".to_string()),
            params: g.params.into(),
            reads_depth: false,
            reads_sun: false,
            reads_post_sun: false,
            images: g.images,
            warps: false,
            reads_smooth: false,
        });
    }
    let mut list = info.get("params").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let vertex = info.get("vertex");
    if let Some(e) = vertex.and_then(|v| v.get("error")).and_then(|v| v.as_str()) {
        return Err(format!("shader {name}: vertex part: {}", e.trim_end()));
    }
    // The vertex part shares the shader's parameters: one list, by name.
    if let Some(vlist) = vertex.and_then(|v| v.get("params")).and_then(|v| v.as_array()) {
        merge_params(&mut list, vlist).map_err(|e| format!("shader {name}: {e}"))?;
    }
    let laid = layout_params(&list).and_then(|(mut params, fields)| layout_each(&list, &mut params).map(|each| (params, fields, each)));
    let (params, fields, each) = laid.map_err(|e| format!("shader {name}: {e}"))?;
    // A vertex part alone draws the mesh's own colours and texture.
    let body = info.get("wgsl").and_then(|v| v.as_str()).unwrap_or("  return in.color * textureSample(tex, samp, in.uv);\n");
    let vbody = vertex.and_then(|v| v.get("wgsl")).and_then(|v| v.as_str());
    let wgsl = shader_module_source(body, &fields, &each);
    let wgsl3d = shader_module_source_3d(body, vbody, &fields, &each);
    let two = match vbody {
        // Only meshes have vertices to move.
        Some(_) => Err("it has a vertex part (defshader-vertex), which moves a mesh's vertices".to_string()),
        None => validate_wgsl(&wgsl).map(|()| wgsl),
    };
    let three = validate_wgsl(&wgsl3d).map(|()| wgsl3d);
    match (two, three) {
        // Broken for both: the mesh message for a shader that reads what
        // only a mesh has (its 2D message is about that), else the 2D one.
        (Err(e), Err(e3)) => {
            let for_meshes = vbody.is_some() || reads_sun(body) || ["in.world", "in.normal", "ys_sky_at("].iter().any(|k| body.contains(k));
            Err(format!("shader {name}:\n{}", if for_meshes { e3 } else { e }))
        }
        (wgsl, wgsl3d) => {
            let reads_depth = ["ys_depth(", "ys_world_at(", "ys_depth_size("].iter().any(|k| body.contains(k));
            // The vertex part's list starts with the fragment's: they share the slots.
            let images = vertex.unwrap_or(info).get("images").and_then(|v| v.as_array()).into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
            Ok(ShaderSource { name: name.to_string(), wgsl, wgsl3d, params: params.into(), reads_depth, reads_sun: reads_sun(body), reads_post_sun: post_sun::reads_post_sun(body), images, warps: vbody.is_some(), reads_smooth: vbody.is_some_and(|v| v.contains("ys_vsmooth")) })
        }
    }
}

/// Whether a shader's body reads the sun, which only 3D draws have.
fn reads_sun(body: &str) -> bool {
    ["u.sun_dir", "u.sun_color", "ys_ambient_at(", "ys_sunlit(", "ys_light_at("].iter().any(|k| body.contains(k))
}

/// Check WGSL with naga before handing it to wgpu (which panics on bad shaders).
pub(super) fn validate_wgsl(src: &str) -> Result<(), String> {
    let module = naga::front::wgsl::parse_str(src).map_err(|e| e.emit_to_string(src))?;
    naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .map(|_| ())
        .map_err(|e| e.emit_to_string(src))
}

/// A `defshader` shader on meshes: its colour, then the scene's light and
/// fog, as the built-in shader does with the texture's. With a vertex part
/// (`vertex`, the body of `ys_vertex`), its vertex shader moves vertices.
/// `each` params come in as two more instance attributes, and go on to the
/// fragment stage as they are.
pub(super) fn shader_module_source_3d(body: &str, vertex: Option<&str>, fields: &str, each: &EachParams) -> String {
    // `cam-pos` compiles to `u.cam_pos`, which only posts' `U` has; a mesh's
    // camera is `u.eye`.
    let body = body.replace("u.cam_pos", "u.eye");
    let vs = match vertex {
        Some(v) => format!("fn ys_vertex(ys_wpos: vec3<f32>, ys_vnormal: vec3<f32>, ys_vcolor: vec4<f32>, ys_vuv: vec2<f32>, ys_vsmooth: vec3<f32>) -> vec3<f32> {{\n{v}}}\n{VS_3D_WARP}"),
        None => VS_3D.to_string(),
    };
    let (mut common, mut vs) = (COMMON_3D.to_string(), vs);
    let mut from_item = String::new();
    if !each.is_empty() {
        common = common.replace("clip: vec4<f32> };", "clip: vec4<f32>, @location(7) @interpolate(flat, either) each0: vec4<f32>, @location(8) @interpolate(flat, either) each1: vec4<f32> };");
        vs = vs.replace(") -> VOut {\n    var o: VOut;\n", &format!("    @location(14) each0: vec4<f32>, @location(15) each1: vec4<f32>,\n) -> VOut {{\n    var o: VOut;\n    o.each0 = each0;\n    o.each1 = each1;\n{}", each.item_code("each0", "each1")));
        from_item = each.item_code("i.each0", "i.each1");
    }
    let decl = &each.decl;
    let images = if [&body, vertex.unwrap_or("")].iter().any(|b| b.contains("ys_img")) { IMAGES } else { "" };
    let noise = noise_for(&[&body, vertex.unwrap_or("")]);
    let depth = if ["ys_depth(", "ys_world_at(", "ys_screen_pos(", "ys_depth_size("].iter().any(|k| body.contains(k)) { DEPTH_3D } else { "" };
    let sun_at = if post_sun::calls_sun_at(&body) { SUN_AT } else { "" };
    format!(
        "{common}{images}{noise}{depth}{sun_at}struct YsParams {{ {fields}ys_ambient: vec4<f32>, ys_lit: vec4<f32>, }};\n\
         @group(2) @binding(0) var<uniform> ys_params: YsParams;\n{decl}\
         {vs}{FINISH_3D}\
         fn ys_shader(in: VOut) -> vec4<f32> {{\n{body}}}\n\
         @fragment fn fs(i: VOut) -> @location(0) vec4<f32> {{\n{from_item}    var j = i;\n    j.xy = ys_xy(i.clip);\n    return ys_finish3(i, ys_shader(j));\n}}\n"
    )
}
