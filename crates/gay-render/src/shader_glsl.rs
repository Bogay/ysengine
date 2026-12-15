//! Fragment shaders written in GLSL (`defshader-glsl`, docs/drawing.md,
//! "Shaders in GLSL"), Shadertoy style: the game's source defines
//! `void mainImage(out vec4 fragColor, in vec2 fragCoord)`.
//!
//! naga's GLSL front end (Vulkan GLSL 450) parses the source inside a
//! wrapper that declares the engine's bindings as the 2D pipelines lay them
//! out (`Gpu::new`), and its WGSL back end writes the module, to which the
//! shared 2D vertex stage is added. From there a GLSL shader is a WGSL
//! module like a `defshader`'s, so the desktop, WebGPU and WebGL2 build its
//! pipelines the same way.
//!
//! What the wrapper does to the game's source, line for line, so that
//! messages give the game's own line numbers:
//! - `uniform float speed;` (or `vec2`, `vec3`, `vec4`, and arrays of
//!   `vec3` or `vec4`) becomes a parameter, set per draw command in `params:`. naga
//!   takes uniforms only in blocks, so the engine gathers them into one,
//!   laid out by `layout_params` as a `defshader`'s are.
//! - `uniform sampler2D name;` reads the image of that name (a group drawn
//!   `into` it, a canvas, an image fetched over http or `assets/<name>.png`),
//!   as `image("name" uv)` does in a `defshader`.
//! - `#version` lines are dropped: the wrapper gives its own.

use super::{draw, layout_params};

/// The most images a shader reads (`IMAGES` in crates/gay-render/src/gpu/: bindings 2 to 5).
const MAX_IMAGES: usize = 4;

/// Names the wrapper defines; a game's `uniform` of one of these is
/// dropped, since Shadertoy code sometimes declares them itself.
const BUILT_INS: [&str; 9] = ["iTime", "iResolution", "iTexture", "iUV", "iColor", "iChannel0", "iChannel1", "iChannel2", "iChannel3"];

/// Names the module's own stages use (the added vertex stage, and `fs`,
/// the fragment entry point): a game's function, type or global of the
/// same name is renamed so the module still holds together and the
/// entry points keep their names.
const VERTEX_NAMES: [&str; 3] = ["vs", "fs", "YsVOut"];

/// A GLSL shader turned into a WGSL module.
#[derive(Debug)]
pub struct Glsl {
    /// The whole module: the shader's fragment stage (`fs`) and the 2D
    /// vertex stage (`vs`).
    pub wgsl: String,
    pub params: Vec<draw::ShaderParam>,
    /// The images it reads, by slot: `channels` first (`iChannel0` and
    /// on), then the `uniform sampler2D` names.
    pub images: Vec<String>,
}

/// The 2D vertex stage of `COMMON` in crates/gay-render/src/gpu/, written against the uniform
/// block the wrapper declares (`ys_u`).
const VERTEX: &str = r#"
struct YsVOut { @builtin(position) pos: vec4<f32>, @location(0) uv: vec2<f32>, @location(1) color: vec4<f32>, @location(2) xy: vec2<f32> };

@vertex fn vs(@location(0) pos: vec2<f32>, @location(1) uv: vec2<f32>, @location(2) color: vec4<f32>) -> YsVOut {
    var o: YsVOut;
    o.pos = vec4<f32>(pos.x / ys_u.size.x * 2.0 - 1.0, 1.0 - pos.y / ys_u.size.y * 2.0, 0.0, 1.0);
    o.uv = uv;
    o.color = color;
    o.xy = pos;
    return o;
}
"#;

/// Turn a GLSL shader into a WGSL module. `channels` names the images
/// `iChannel0` to `iChannel3` read.
pub fn compile(source: &str, channels: &[String]) -> Result<Glsl, String> {
    if !source.contains("mainImage") {
        return Err("a GLSL shader defines void mainImage(out vec4 fragColor, in vec2 fragCoord)".to_string());
    }
    let (user, uniforms, samplers) = gather(source, channels.len())?;
    let mut images: Vec<String> = channels.to_vec();
    for s in &samplers {
        if !images.contains(s) {
            images.push(s.clone());
        }
    }
    if images.len() > MAX_IMAGES {
        return Err(format!("a shader reads at most {MAX_IMAGES} images, not {} ({})", images.len(), images.join(", ")));
    }
    let list: Vec<serde_json::Value> = uniforms
        .iter()
        .map(|u| serde_json::json!({"name": u.name, "field": u.name, "type": u.ty, "len": u.len}))
        .collect();
    let (params, _) = layout_params(&list)?;

    let mut head = String::from(
        "#version 450\n\
         layout(set = 0, binding = 0) uniform YsU { vec2 size; float time; } ys_u;\n\
         layout(set = 1, binding = 0) uniform texture2D ys_tex;\n\
         layout(set = 1, binding = 1) uniform sampler ys_samp;\n\
         layout(location = 0) in vec2 ys_uv;\n\
         layout(location = 1) in vec4 ys_color;\n\
         layout(location = 2) in vec2 ys_xy;\n\
         layout(location = 0) out vec4 ys_out;\n\
         #define iTime ys_u.time\n\
         #define iResolution vec3(ys_u.size, 1.0)\n\
         #define iTexture sampler2D(ys_tex, ys_samp)\n\
         #define iUV ys_uv\n\
         #define iColor ys_color\n",
    );
    if !images.is_empty() {
        for i in 0..images.len() {
            head.push_str(&format!("layout(set = 3, binding = {}) uniform texture2D ys_img{i};\n", i + 2));
        }
        head.push_str("layout(set = 3, binding = 6) uniform sampler ys_isamp;\n");
        for i in 0..channels.len() {
            head.push_str(&format!("#define iChannel{i} sampler2D(ys_img{i}, ys_isamp)\n"));
        }
        for s in &samplers {
            let i = images.iter().position(|n| n == s).unwrap_or(0);
            head.push_str(&format!("#define {s} sampler2D(ys_img{i}, ys_isamp)\n"));
        }
    }
    if !params.is_empty() {
        head.push_str(&format!("layout(set = 2, binding = 0) uniform YsParams {{ {} }};\n", params_block(&params, &uniforms)));
    }
    let full = format!(
        "{head}{user}\nvoid main() {{\n    vec4 ys_c = vec4(0.0);\n    mainImage(ys_c, vec2(ys_xy.x, ys_u.size.y - ys_xy.y));\n    ys_out = ys_c;\n}}\n"
    );
    // The game's line 1 is the line after the wrapper's head.
    let at = Place { start: head.len(), end: head.len() + user.len(), lines: head.matches('\n').count() };

    let mut frontend = naga::front::glsl::Frontend::default();
    let mut module = frontend
        .parse(&naga::front::glsl::Options::from(naga::ShaderStage::Fragment), &full)
        .map_err(|e| e.errors.iter().map(|e| at.message(&full, &e.kind.to_string(), [e.meta])).collect::<Vec<_>>().join("\n"))?;
    for ep in module.entry_points.iter_mut() {
        ep.name = "fs".to_string();
    }
    rename_clashes(&mut module);
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
        .validate(&module)
        .map_err(|e| at.message(&full, &chain(&e), e.spans().map(|s| s.0)))?;
    check_layout(&module, &params)?;
    let wgsl = naga::back::wgsl::write_string(&module, &info, naga::back::wgsl::WriterFlags::empty()).map_err(|e| format!("can't write it as WGSL: {e}"))?;
    Ok(Glsl { wgsl: format!("{wgsl}{VERTEX}"), params, images })
}

/// A `uniform` the game declared as a parameter.
struct Uniform {
    name: String,
    ty: &'static str,
    len: usize,
}

/// The game's source with its `#version` and loose `uniform` lines blanked
/// (each keeps its line, so line numbers stay), the parameters those
/// uniforms declare, and the image names of its `uniform sampler2D`s.
/// `channels` is how many `iChannelN` the map form binds.
fn gather(source: &str, channels: usize) -> Result<(String, Vec<Uniform>, Vec<String>), String> {
    let (mut out, mut uniforms, mut samplers) = (String::new(), Vec::<Uniform>::new(), Vec::new());
    let mut in_comment = false;
    for (n, line) in source.lines().enumerate() {
        let opened = in_comment;
        let code = strip_comments(line, &mut in_comment);
        let t = code.trim();
        let keep = if t.starts_with("#version") {
            false
        } else if let Some(decls) = loose_uniforms(t) {
            for (ty, names) in decls {
                for (name, len) in names {
                    if let Some(k) = name.strip_prefix("iChannel").and_then(|k| k.parse::<usize>().ok())
                        && ty == "sampler2D"
                        && k >= channels
                    {
                        return Err(format!(
                            "line {}: iChannel{k} reads an image given in channels: (defshader-glsl name:: with glsl: and channels: [image ...]), or name the image: uniform sampler2D glow;",
                            n + 1
                        ));
                    }
                    if BUILT_INS.contains(&name.as_str()) {
                        continue;
                    }
                    if name.starts_with("ys_") {
                        return Err(format!("line {}: names starting ys_ are the engine's", n + 1));
                    }
                    match ty.as_str() {
                        "sampler2D" if len == 0 => samplers.push(name),
                        "sampler2D" => return Err(format!("line {}: uniform sampler2D {name}: an array of images isn't supported; declare each one", n + 1)),
                        "float" | "vec2" | "vec3" | "vec4" => {
                            if (ty == "float" || ty == "vec2") && len > 0 {
                                return Err(format!("line {}: uniform {ty} {name}[{len}]: a {ty} array isn't supported; use a vec4 array, four numbers a value", n + 1));
                            }
                            if uniforms.iter().any(|u| u.name == name) {
                                return Err(format!("line {}: uniform {name} is declared twice", n + 1));
                            }
                            let ty = match ty.as_str() {
                                "float" => "float",
                                "vec2" => "vec2",
                                "vec3" => "vec3",
                                _ => "vec4",
                            };
                            uniforms.push(Uniform { name, ty, len });
                        }
                        "int" | "uint" | "bool" | "ivec2" | "ivec3" | "ivec4" => {
                            return Err(format!("line {}: uniform {ty} {name}: parameters are floats; declare it float (or vec2 to vec4)", n + 1));
                        }
                        other => return Err(format!("line {}: uniform {other} {name}: a parameter is a float, vec2, vec3 or vec4, and an image a sampler2D", n + 1)),
                    }
                }
            }
            false
        } else if let Some(problem) = uniform_problem(t) {
            return Err(format!("line {}: {problem}", n + 1));
        } else {
            true
        };
        if keep {
            out.push_str(line);
        } else {
            // A blanked line keeps the comment it starts or ends in open.
            if opened {
                out.push_str("*/");
            }
            if in_comment {
                out.push_str("/*");
            }
        }
        out.push('\n');
    }
    Ok((out, uniforms, samplers))
}

/// `line` with its `//` comment and the parts inside `/* */` blanked,
/// `in_comment` carrying an open `/*` over to the next line.
fn strip_comments(line: &str, in_comment: &mut bool) -> String {
    let (mut out, mut rest) = (String::new(), line);
    loop {
        if *in_comment {
            match rest.find("*/") {
                Some(i) => {
                    *in_comment = false;
                    out.push(' ');
                    rest = &rest[i + 2..];
                }
                None => return out,
            }
        }
        let line_c = rest.find("//");
        let block = rest.find("/*");
        match (line_c, block) {
            (Some(l), b) if b.is_none_or(|b| l < b) => {
                out.push_str(&rest[..l]);
                return out;
            }
            (_, Some(b)) => {
                out.push_str(&rest[..b]);
                *in_comment = true;
                rest = &rest[b + 2..];
            }
            _ => {
                out.push_str(rest);
                return out;
            }
        }
    }
}

/// What is wrong with a line that declares a uniform the engine can't take
/// (`loose_uniforms` has already turned it down), if it does.
fn uniform_problem(line: &str) -> Option<String> {
    let is_uniform = |p: &str| p.strip_prefix("uniform").is_some_and(|r| r.starts_with(char::is_whitespace));
    let pieces: Vec<&str> = line.split_inclusive(';').map(str::trim).filter(|p| !p.is_empty()).collect();
    let piece = *pieces.iter().find(|p| is_uniform(p))?;
    let why = if loose_uniform(piece).is_some() {
        "put a uniform on a line of its own, or with other uniforms, but not with other code"
    } else if piece.contains('{') || !piece.ends_with(';') {
        "a uniform block isn't supported; declare each parameter as uniform TYPE name;"
    } else if piece.contains('=') {
        "a parameter takes no starting value here; give it in params:"
    } else {
        "write a parameter as uniform TYPE name; (or name[N] for an array)"
    };
    Some(format!("{piece}: {why}"))
}

/// One or more loose uniforms on a line (`uniform float a; uniform vec2 b;`):
/// each one's type and names. None if anything on the line isn't one.
fn loose_uniforms(line: &str) -> Option<Vec<(String, Vec<(String, usize)>)>> {
    let parts: Vec<&str> = line.split_inclusive(';').map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return None;
    }
    parts.into_iter().map(loose_uniform).collect()
}

/// `uniform [precision] TYPE name[, name[N] ...];` on one line, outside a
/// block: its type and names with array lengths (0 for a single value).
/// None for anything else, a block (`uniform Name { ... }`) included.
fn loose_uniform(line: &str) -> Option<(String, Vec<(String, usize)>)> {
    let rest = line.strip_prefix("uniform")?;
    if !rest.starts_with(char::is_whitespace) || rest.contains('{') {
        return None;
    }
    let body = rest.trim().strip_suffix(';')?.trim();
    let mut words = body.splitn(2, char::is_whitespace);
    let mut ty = words.next()?.to_string();
    let mut names = words.next()?.trim().to_string();
    if matches!(ty.as_str(), "lowp" | "mediump" | "highp") {
        let mut w = names.splitn(2, char::is_whitespace);
        ty = w.next()?.to_string();
        names = w.next()?.trim().to_string();
    }
    let mut out = Vec::new();
    for item in names.split(',') {
        let item = item.trim();
        let (name, len) = match item.split_once('[') {
            Some((n, l)) => (n.trim(), l.strip_suffix(']')?.trim().parse::<usize>().ok().filter(|&l| l > 0)?),
            None => (item, 0),
        };
        if !is_identifier(name) {
            return None;
        }
        out.push((name.to_string(), len));
    }
    Some((ty, out))
}

fn is_identifier(s: &str) -> bool {
    let mut c = s.chars();
    c.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && c.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The parameter block's members, at the offsets `layout_params` gave
/// (std140 puts these types where WGSL does), padded to
/// `draw::MAX_PARAMS` floats as the engine's own block is (WebGL2 wants a
/// uniform block a multiple of 16 bytes).
fn params_block(params: &[draw::ShaderParam], uniforms: &[Uniform]) -> String {
    let mut ps: Vec<&draw::ShaderParam> = params.iter().collect();
    ps.sort_by_key(|p| p.offset);
    let (mut at, mut out) = (0, String::new());
    let pad = |at: &mut usize, to: usize, out: &mut String| {
        while *at < to {
            out.push_str(&format!("float ys_pad{at}; "));
            *at += 1;
        }
    };
    for p in ps {
        pad(&mut at, p.offset, &mut out);
        let ty = uniforms.iter().find(|u| u.name == p.name).map_or("float", |u| u.ty);
        if p.len == 0 {
            out.push_str(&format!("{ty} {}; ", p.name));
            at += p.width;
        } else {
            out.push_str(&format!("{ty} {}[{}]; ", p.name, p.len));
            at += p.len * 4;
        }
    }
    pad(&mut at, draw::MAX_PARAMS, &mut out);
    out
}

/// The parameter block as naga laid it out must be where the engine
/// writes each parameter (`draw::ShaderParam::fill`).
fn check_layout(module: &naga::Module, params: &[draw::ShaderParam]) -> Result<(), String> {
    let Some(var) = module.global_variables.iter().map(|(_, v)| v).find(|v| v.binding.as_ref().is_some_and(|b| b.group == 2)) else {
        return Ok(());
    };
    let naga::TypeInner::Struct { members, .. } = &module.types[var.ty].inner else {
        return Err("internal: the parameter block isn't a struct".to_string());
    };
    for p in params {
        let m = members.iter().find(|m| m.name.as_deref() == Some(p.name.as_str()));
        if m.map(|m| m.offset as usize) != Some(p.offset * 4) {
            return Err(format!("internal: parameter {} is at byte {:?}, not {}", p.name, m.map(|m| m.offset), p.offset * 4));
        }
    }
    Ok(())
}

/// Rename the game's functions, types and globals that have a name the
/// added vertex stage uses.
fn rename_clashes(module: &mut naga::Module) {
    let fix = |name: &mut Option<String>| {
        if let Some(n) = name
            && VERTEX_NAMES.contains(&n.as_str())
        {
            n.push_str("_glsl");
        }
    };
    for (_, f) in module.functions.iter_mut() {
        fix(&mut f.name);
    }
    for (_, g) in module.global_variables.iter_mut() {
        fix(&mut g.name);
    }
    for (_, c) in module.constants.iter_mut() {
        fix(&mut c.name);
    }
    let renamed: Vec<_> = module
        .types
        .iter()
        .filter(|(_, t)| t.name.as_deref().is_some_and(|n| VERTEX_NAMES.contains(&n)))
        .map(|(h, t)| (h, t.clone()))
        .collect();
    for (h, mut t) in renamed {
        fix(&mut t.name);
        module.types.replace(h, t);
    }
}

/// An error and the errors under it, one line.
fn chain(e: &dyn std::error::Error) -> String {
    let mut s = e.to_string();
    let mut src = e.source();
    while let Some(e) = src {
        s.push_str(&format!(": {e}"));
        src = e.source();
    }
    s
}

/// Where the game's source sits in the wrapped source.
struct Place {
    start: usize,
    end: usize,
    /// Lines before it.
    lines: usize,
}

impl Place {
    /// A message pointing at the game's own line, under the first span that
    /// falls in its source; the wrapper's lines have no number to give.
    fn message(&self, full: &str, msg: &str, spans: impl IntoIterator<Item = naga::Span>) -> String {
        for span in spans {
            let Some(r) = span.to_range() else { continue };
            if r.start < self.start || r.start >= self.end {
                continue;
            }
            let loc = span.location(full);
            let line = loc.line_number as usize - self.lines;
            let line_start = r.start - (loc.line_position as usize - 1);
            let text = full[line_start..].lines().next().unwrap_or("");
            // Columns count characters, not bytes, so the caret lines up
            // under text that isn't ASCII.
            let column = full[line_start..r.start].chars().count() + 1;
            let end = r.end.min(line_start + text.len()).max(r.start);
            let width = full[r.start..end].chars().count().max(1);
            let gutter = " ".repeat(line.to_string().len());
            return format!(
                "line {line}, column {column}: {msg}\n {line} | {text}\n {gutter} | {}{}",
                " ".repeat(column - 1),
                "^".repeat(width)
            );
        }
        msg.to_string()
    }
}
