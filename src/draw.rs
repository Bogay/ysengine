//! Turn view() draw commands (JSON) into textured triangle batches.
//!
//! Commands (one map each; coordinates in logical pixels, origin top-left):
//!   {rect: [x y w h], color, fill: true, line: 2, rot: 0}
//!   {circle: [cx cy r], color, fill: true, line: 2}
//!   {line: [x1 y1 x2 y2], color, width: 2}
//!   {poly: [[x y] ...], color, fill: true, line: 2}     (convex when filled)
//!   {text: "hi", x, y, size: 2, color, align: left|center|right}
//!   {sprite: "name", x, y, w, h, rot, color}           (assets/name.png)
//! Colors: "#rgb", "#rrggbb", "#rrggbbaa", a few names, or [r g b a] in 0..1.

use bytemuck::{Pod, Zeroable};
use serde_json::Value;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Vertex {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

pub struct Batch {
    pub texture: u32,
    /// Pipeline index: 0 is the built-in shader, others come from `defshader`.
    pub shader: u32,
    /// Values for the shader's parameters, in the order the shader lists them.
    pub params: [f32; MAX_PARAMS],
    pub verts: Vec<Vertex>,
}

pub const MAX_PARAMS: usize = 8;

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
pub fn parse_color(v: &Value) -> Option<[f32; 4]> {
    let lin = |c: f32| if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) };
    parse_srgb(v).map(|[r, g, b, a]| [lin(r), lin(g), lin(b), a])
}

fn parse_srgb(v: &Value) -> Option<[f32; 4]> {
    match v {
        Value::String(s) => {
            let named = match s.as_str() {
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
        }
        Value::Array(a) if a.len() >= 3 => {
            let f = |i: usize| a.get(i).and_then(Value::as_f64).map(|x| x as f32);
            Some([f(0)?, f(1)?, f(2)?, f(3).unwrap_or(1.0)])
        }
        _ => None,
    }
}

fn nums(v: Option<&Value>) -> Vec<f32> {
    v.and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_f64).map(|x| x as f32).collect())
        .unwrap_or_default()
}

fn num(cmd: &Value, k: &str, d: f32) -> f32 {
    cmd.get(k).and_then(Value::as_f64).map(|x| x as f32).unwrap_or(d)
}

/// Looks up (texture id, width, height) for a sprite name.
pub trait Textures {
    fn sprite(&mut self, name: &str) -> Option<(u32, f32, f32)>;
    /// Looks up (pipeline index, parameter names) for a shader name.
    fn shader(&mut self, _name: &str) -> Option<(u32, Vec<String>)> {
        None
    }
}

pub struct Builder<'a> {
    pub batches: Vec<Batch>,
    textures: &'a mut dyn Textures,
    shader: u32,
    params: [f32; MAX_PARAMS],
}

impl<'a> Builder<'a> {
    pub fn new(textures: &'a mut dyn Textures) -> Self {
        Builder { batches: Vec::new(), textures, shader: 0, params: [0.0; MAX_PARAMS] }
    }

    fn out(&mut self, texture: u32) -> &mut Vec<Vertex> {
        let key = (texture, self.shader, self.params);
        if self.batches.last().map(|b| (b.texture, b.shader, b.params)) != Some(key) {
            self.batches.push(Batch { texture, shader: self.shader, params: self.params, verts: Vec::new() });
        }
        &mut self.batches.last_mut().unwrap().verts
    }

    /// `bbox` (x0 y0 x1 y1) gives custom shaders a 0..1 `uv` across the shape.
    fn tri(&mut self, p: [[f32; 2]; 3], color: [f32; 4], bbox: [f32; 4]) {
        let custom = self.shader != 0;
        let v = self.out(0);
        for pos in p {
            let uv = if custom { bbox_uv(pos, bbox) } else { WHITE_UV };
            v.push(Vertex { pos, uv, color });
        }
    }

    fn quad(&mut self, tex: u32, p: [[f32; 2]; 4], uv: [[f32; 2]; 4], color: [f32; 4]) {
        let v = self.out(tex);
        for i in [0, 1, 2, 0, 2, 3] {
            v.push(Vertex { pos: p[i], uv: uv[i], color });
        }
    }

    fn solid_quad(&mut self, p: [[f32; 2]; 4], color: [f32; 4]) {
        let uv = if self.shader != 0 { [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]] } else { [WHITE_UV; 4] };
        self.quad(0, p, uv, color);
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
        if fill && pts.len() >= 3 {
            let mut bbox = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for p in pts {
                bbox = [bbox[0].min(p[0]), bbox[1].min(p[1]), bbox[2].max(p[0]), bbox[3].max(p[1])];
            }
            for i in 1..pts.len() - 1 {
                self.tri([pts[0], pts[i], pts[i + 1]], color, bbox);
            }
        } else {
            for i in 0..pts.len() {
                self.line(pts[i], pts[(i + 1) % pts.len()], width, color);
            }
        }
    }

    pub fn text(&mut self, s: &str, x: f32, y: f32, size: f32, color: [f32; 4]) {
        let g = 8.0 * size;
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
                self.quad(
                    0,
                    [[cx, cy], [cx + g, cy], [cx + g, cy + g], [cx, cy + g]],
                    [[u0, v0], [u1, v0], [u1, v1], [u0, v1]],
                    color,
                );
            }
            cx += g;
        }
    }

    /// Returns an error message for a malformed command (skipped, not fatal).
    pub fn command(&mut self, cmd: &Value) -> Result<(), String> {
        (self.shader, self.params) = (0, [0.0; MAX_PARAMS]);
        let mut problem = Ok(());
        if let Some(name) = cmd.get("shader").and_then(Value::as_str) {
            match self.textures.shader(name) {
                Some((id, names)) => {
                    self.shader = id;
                    for (i, n) in names.iter().enumerate().take(MAX_PARAMS) {
                        self.params[i] = cmd.pointer(&format!("/params/{n}")).and_then(Value::as_f64).unwrap_or(0.0) as f32;
                    }
                }
                None => problem = Err(format!("unknown or broken shader {name:?}")),
            }
        }
        let r = self.shape(cmd);
        (self.shader, self.params) = (0, [0.0; MAX_PARAMS]);
        r.and(problem)
    }

    fn shape(&mut self, cmd: &Value) -> Result<(), String> {
        let color = cmd.get("color").and_then(parse_color).unwrap_or([1.0; 4]);
        let fill = cmd.get("fill").and_then(Value::as_bool).unwrap_or(true);
        let lw = num(cmd, "line", 2.0);
        let rot = num(cmd, "rot", 0.0);
        if let Some(r) = cmd.get("rect") {
            let r = nums(Some(r));
            let [x, y, w, h] = r[..] else { return Err("rect needs [x y w h]".into()) };
            let pts = rotated([x, y, w, h], rot);
            if fill {
                self.solid_quad(pts, color);
            } else {
                self.polygon(&pts, false, lw, color);
            }
        } else if let Some(c) = cmd.get("circle") {
            let c = nums(Some(c));
            let [x, y, r] = c[..] else { return Err("circle needs [x y r]".into()) };
            let n = ((r * 0.8) as usize).clamp(12, 64);
            let pts: Vec<[f32; 2]> = (0..n)
                .map(|i| {
                    let a = i as f32 / n as f32 * std::f32::consts::TAU;
                    [x + r * a.cos(), y + r * a.sin()]
                })
                .collect();
            self.polygon(&pts, fill, lw, color);
        } else if let Some(l) = cmd.get("line") {
            let l = nums(Some(l));
            let [x1, y1, x2, y2] = l[..] else { return Err("line needs [x1 y1 x2 y2]".into()) };
            self.line([x1, y1], [x2, y2], num(cmd, "width", 2.0), color);
        } else if let Some(Value::Array(p)) = cmd.get("poly") {
            let pts: Vec<[f32; 2]> = p
                .iter()
                .filter_map(|q| match nums(Some(q))[..] {
                    [x, y] => Some([x, y]),
                    _ => None,
                })
                .collect();
            self.polygon(&pts, fill, lw, color);
        } else if let Some(t) = cmd.get("text") {
            let s = match t {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            let size = num(cmd, "size", 2.0);
            let width = s.lines().map(|l| l.chars().count()).max().unwrap_or(0) as f32 * 8.0 * size;
            let mut x = num(cmd, "x", 0.0);
            match cmd.get("align").and_then(Value::as_str) {
                Some("center") => x -= width / 2.0,
                Some("right") => x -= width,
                _ => {}
            }
            self.text(&s, x, num(cmd, "y", 0.0), size, color);
        } else if let Some(name) = cmd.get("sprite").and_then(Value::as_str) {
            let Some((tex, tw, th)) = self.textures.sprite(name) else {
                return Err(format!("no sprite assets/{name}.png"));
            };
            let (w, h) = (num(cmd, "w", tw), num(cmd, "h", th));
            let pts = rotated([num(cmd, "x", 0.0), num(cmd, "y", 0.0), w, h], rot);
            self.quad(tex, pts, [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]], color);
        } else {
            return Err(format!("unknown draw command: {cmd}"));
        }
        Ok(())
    }
}

fn bbox_uv(p: [f32; 2], [x0, y0, x1, y1]: [f32; 4]) -> [f32; 2] {
    [(p[0] - x0) / (x1 - x0).max(1e-6), (p[1] - y0) / (y1 - y0).max(1e-6)]
}

/// Corners of a rect rotated by `rot` radians around its centre.
fn rotated([x, y, w, h]: [f32; 4], rot: f32) -> [[f32; 2]; 4] {
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    let (s, c) = rot.sin_cos();
    [[-w, -h], [w, -h], [w, h], [-w, h]].map(|[dx, dy]| {
        let (dx, dy) = (dx / 2.0, dy / 2.0);
        [cx + dx * c - dy * s, cy + dx * s + dy * c]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
}
