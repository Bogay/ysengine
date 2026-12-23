//! Text effects and sprite pieces: nine-slice, repeat, regions, pivots.

use super::*;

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
pub(super) fn parse_repeat<'v, N: Node<'v>>(cmd: N, what: &str) -> Result<[bool; 2], String> {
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
pub(super) fn parse_offset<'v, N: Node<'v>>(cmd: N, what: &str) -> Result<[f32; 2], String> {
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
pub(super) type FxPart = (Vec<f32>, [f32; 4]);

/// A glyph of laid-out TTF text: what it is, its pen x, its offset below
/// the baseline and its plain image.
pub(super) type PlacedChar = (GlyphKey, f32, f32, Option<GlyphImage>);

/// A text command's `features: ["liga" "-kern" "ss01"]`: OpenType features
/// for shaping a TTF font's text.
pub(super) fn text_features<'v, N: Node<'v>>(cmd: N) -> Result<Vec<harfrust::Feature>, String> {
    let Some(v) = cmd.get("features").filter(|v| !v.is_null()) else { return Ok(Vec::new()) };
    let items = v.items().ok_or(crate::shaping::FEATURES_NOT_A_LIST)?;
    crate::shaping::parse_feature_items(items, |f| f.as_str().map(str::to_string), |f| f.to_json().to_string())
}

pub(super) fn text_fx<'v, N: Node<'v>>(cmd: N) -> Result<TextFx, String> {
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
pub(super) fn bitmap_ring(w: f32, size: f32) -> Vec<[f32; 2]> {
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
pub(super) type Runs = Vec<[f32; 4]>;

/// Runs that repeat `len` sheet pixels from `src` at their own size across
/// `span` box units starting at `start`; `off` is the sheet pixel the span
/// starts on (so a growing offset scrolls the image backwards).
pub(super) fn tile_runs(out: &mut Runs, start: f32, span: f32, src: f32, len: f32, off: f32) -> Result<(), String> {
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
pub(super) fn axis_runs(box_len: f32, src: f32, len: f32, border: Option<[f32; 2]>, tile: bool, repeat: bool, off: f32) -> Result<Runs, String> {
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

/// The corners of a sprite drawn at x y w h: with a pivot, x y is where
/// the pivot lands and rot turns around it (flipping mirrors the image
/// around its pivot, so the pivot stays on the same pixel of the art);
/// without, x y is the top-left corner and rot turns around the centre.
pub(super) fn sprite_corners([x, y, w, h]: [f32; 4], pivot: Option<[f32; 2]>, fx: bool, fy: bool, rot: f32) -> [[f32; 2]; 4] {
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
pub(super) fn region_uvs([rx, ry, rw, rh]: [f32; 4], [tw, th]: [f32; 2], fx: bool, fy: bool) -> [[f32; 2]; 4] {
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

pub(super) fn bbox_uv(p: [f32; 2], [x0, y0, x1, y1]: [f32; 4]) -> [f32; 2] {
    [(p[0] - x0) / (x1 - x0).max(1e-6), (p[1] - y0) / (y1 - y0).max(1e-6)]
}

/// Corners of a rect rotated by `rot` radians around its centre.
pub(super) fn rotated([x, y, w, h]: [f32; 4], rot: f32) -> [[f32; 2]; 4] {
    pivoted([x + w / 2.0, y + h / 2.0], [w, h], [0.5, 0.5], rot)
}

/// Corners of a w x h quad whose pivot point (0..1 of its size) sits on
/// `at`, rotated by `rot` radians around that point.
pub(super) fn pivoted(at: [f32; 2], [w, h]: [f32; 2], [px, py]: [f32; 2], rot: f32) -> [[f32; 2]; 4] {
    let (l, t) = (-px * w, -py * h);
    if rot == 0.0 {
        let (l, t) = (at[0] + l, at[1] + t);
        return [[l, t], [l + w, t], [l + w, t + h], [l, t + h]];
    }
    let (s, c) = rot.sin_cos();
    [[l, t], [l + w, t], [l + w, t + h], [l, t + h]].map(|[dx, dy]| [at[0] + dx * c - dy * s, at[1] + dx * s + dy * c])
}
