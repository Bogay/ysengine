//! TTF/OTF fonts from a game's `assets/` folder.
//!
//! A text draw command with `font: name` uses `assets/<name>.ttf` (or `.otf`),
//! and `size` is the font size in pixels (the em size, like CSS `font-size`).
//! The same per-em metrics drive both the renderer and the prelude's
//! `text-width`, so measured text lines up with drawn text.

use ab_glyph::{point, Font, FontArc, GlyphId, PxScale};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// Fonts with this many characters or fewer list every advance in `adv`.
/// Bigger ones (CJK, say) list ASCII and Latin-1 there and the rest as
/// `runs`: ranges of consecutive characters with the same advance, which
/// stay short because ideographs, kana and hangul are mostly one width.
const MAX_METRIC_CHARS: usize = 1024;

/// The font at `path`, read by `read`.
pub fn load_with(path: &Path, read: impl Fn(&Path) -> std::io::Result<Vec<u8>>) -> Result<FontArc, String> {
    let bytes = read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    crate::load::load::<crate::load_media::Font>(bytes).map(|f| f.0).map_err(|e| format!("{}: {e}", path.display()))
}

/// The font at `path` registered for shaping (`shaping::register`), read by `read`.
pub fn load_shaper_with(path: &Path, read: impl Fn(&Path) -> std::io::Result<Vec<u8>>) -> Result<std::sync::Arc<crate::shaping::Face>, String> {
    let bytes = read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    crate::shaping::register(bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// Every font in `assets/` by name (file stem), sorted.
#[cfg(any(test, feature = "test-support"))]
pub fn find(assets: &Path) -> Vec<(String, PathBuf)> {
    font_files(std::fs::read_dir(assets).into_iter().flatten().filter_map(|e| e.ok().map(|e| e.path())))
}

/// The fonts among `paths` (the entries of `assets/`) by name, sorted.
pub fn font_files(paths: impl IntoIterator<Item = PathBuf>) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = paths
        .into_iter()
        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ttf") || x.eq_ignore_ascii_case("otf")))
        .filter_map(|p| Some((p.file_stem()?.to_str()?.to_string(), p)))
        .collect();
    out.sort();
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

fn upem(font: &FontArc) -> f32 {
    font.units_per_em().unwrap_or(1000.0)
}

/// The ab_glyph scale for an em size in pixels (ab_glyph scales by
/// ascent - descent, not by the em).
pub fn px_scale(font: &FontArc, em_px: f32) -> PxScale {
    PxScale::from(em_px * font.height_unscaled() / upem(font))
}

/// Horizontal advance of `c` for a 1px em.
pub fn advance(font: &FontArc, c: char) -> f32 {
    font.h_advance_unscaled(font.glyph_id(c)) / upem(font)
}

/// Whether `font` has a glyph for `c`.
pub fn has(font: &FontArc, c: char) -> bool {
    font.glyph_id(c).0 != 0
}

/// The fallback fonts of each font, from the config's `fonts` list: an
/// entry may be a map, `{name: mono, fallback: [huninn, noto-kr]}`, and a
/// character `mono` lacks is drawn and measured with the first of those
/// fonts that has it (#507). Plain names have no fallback.
pub type Fallbacks = std::collections::BTreeMap<String, Vec<String>>;

/// [`Fallbacks`] from the config's `fonts` value; what is wrong with an
/// entry goes to `warn` (config_keys checks the shape too).
pub fn fallbacks(v: Option<&Value>, warn: &mut Vec<String>) -> Fallbacks {
    let mut out = Fallbacks::new();
    for e in v.and_then(Value::as_array).into_iter().flatten() {
        let Some(m) = e.as_object() else { continue };
        let Some(name) = m.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()) else {
            warn.push(format!("fonts: an entry like {{name: mono, fallback: [huninn]}} needs a name, got {e}"));
            continue;
        };
        let list: Vec<String> = m.get("fallback").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        if list.iter().any(|f| f == name) {
            warn.push(format!("fonts: {name} falls back to itself"));
        }
        out.insert(name.to_string(), list.into_iter().filter(|f| f != name).collect());
    }
    out
}

/// `metrics` ([`metrics_of`]) with each font's fallback list as
/// `"fallback" [names]`, for the prelude's text-width; a fallback that is
/// not among the fonts is left out and reported.
pub fn add_fallbacks(metrics: &mut Value, fallbacks: &Fallbacks) -> Vec<String> {
    let mut problems = Vec::new();
    let Some(m) = metrics.as_object_mut() else { return problems };
    let known: std::collections::HashSet<String> = m.keys().cloned().collect();
    for (name, list) in fallbacks {
        if !known.contains(name) {
            problems.push(format!("fonts: no font {name} for its fallback list (put assets/{name}.ttf in the game folder)"));
            continue;
        }
        let (ok, missing): (Vec<&String>, Vec<&String>) = list.iter().partition(|f| known.contains(*f));
        for f in missing {
            problems.push(format!("fonts: {name}'s fallback {f} is not a font (put assets/{f}.ttf in the game folder)"));
        }
        if let Some(entry) = m.get_mut(name).and_then(Value::as_object_mut) {
            entry.insert("fallback".into(), json!(ok));
        }
    }
    problems
}

/// The advance per em of a CJK character a font doesn't have: 1 for wide
/// ones (Han, kana, Hangul, CJK punctuation, fullwidth forms), 1/2 for
/// halfwidth katakana and Hangul; None for any other character, which
/// measures as the font's missing glyph. A fallback font draws these
/// (`Gpu::set_font_fallback`) in a cell of this width, so what text-width
/// says doesn't hang on which font that is. crates/gay-core/prelude/75-text.ys
/// `text-impl-cell` has the same table.
pub fn cell_advance(c: char) -> Option<f32> {
    let n = c as u32;
    let wide = matches!(n,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF
        | 0xA960..=0xA97F | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE10..=0xFE19 | 0xFE30..=0xFE6F
        | 0xFF01..=0xFF60 | 0xFFE0..=0xFFE6 | 0x20000..=0x2FFFD | 0x30000..=0x3FFFD);
    if wide {
        Some(1.0)
    } else if (0xFF61..=0xFFDC).contains(&n) {
        Some(0.5)
    } else {
        None
    }
}

/// `c` from a fallback font, placed in a cell `cell` em wide: centred in it
/// when the font's own advance differs (`cell_advance`).
pub fn rasterize_in_cell(font: &FontArc, c: char, em_px: f32, cell: f32) -> Option<Raster> {
    if !has(font, c) {
        return None;
    }
    let mut r = rasterize(font, c, em_px)?;
    r.offset[0] += (cell - advance(font, c)) * em_px / 2.0;
    Some(r)
}

/// (ascent, line height) for a 1px em. Line height is ascent - descent + gap.
pub fn vmetrics(font: &FontArc) -> (f32, f32) {
    let u = upem(font);
    let (a, d, g) = (font.ascent_unscaled(), font.descent_unscaled(), font.line_gap_unscaled());
    (a / u, (a - d + g) / u)
}

/// What the prelude's `text-width` needs, per 1px em:
/// `{"ascent" "descent" "line" "missing" "adv" {"a" 0.55 ...}}` (`metrics_of`
/// adds `"shaper"`, the id of the font for shaping), and for
/// fonts with more than `MAX_METRIC_CHARS` characters also
/// `"runs" [[first last advance] ...]`: code points first..last (inclusive,
/// sorted, not overlapping `adv`) all measure `advance`, with `"blocks"` to
/// find them quickly (see `blocks`). A character in neither measures
/// `missing`, as ab_glyph draws it.
pub fn metrics(font: &FontArc) -> Value {
    let u = upem(font);
    let mut chars: Vec<char> = font.codepoint_ids().map(|(_, c)| c).filter(|c| !c.is_control()).collect();
    chars.sort();
    chars.dedup();
    let big = chars.len() > MAX_METRIC_CHARS;
    let (listed, rest): (Vec<char>, Vec<char>) = chars.into_iter().partition(|&c| !big || (c as u32) < 256);
    let adv: Map<String, Value> = listed.iter().map(|&c| (c.to_string(), json!(round(advance(font, c))))).collect();
    let (ascent, line) = vmetrics(font);
    let mut out = json!({
        "ascent": round(ascent),
        "descent": round(font.descent_unscaled() / u),
        "line": round(line),
        "missing": round(font.h_advance_unscaled(GlyphId(0)) / u),
        "adv": adv,
    });
    if big {
        let runs = runs(rest.iter().map(|&c| (c as u32, round(advance(font, c)))));
        out["blocks"] = json!(blocks(&runs));
        out["runs"] = json!(runs);
    }
    out
}

/// An index into runs by 256-character block: entry k is the first run
/// that ends at or after code point k * 256, so the runs that can hold a
/// code point in block k are entries k..=k+1 of this list. Lookups then
/// search a run or two instead of all of them (`text-impl-run-adv`).
fn blocks(runs: &[(u32, u32, f64)]) -> Vec<usize> {
    let n = runs.last().map_or(0, |r| r.1 / 256 + 1);
    (0..n).map(|k| runs.partition_point(|r| r.1 < k * 256)).collect()
}

/// Sorted (code point, advance) pairs as [first last advance] ranges of
/// consecutive code points with the same advance.
fn runs(chars: impl Iterator<Item = (u32, f64)>) -> Vec<(u32, u32, f64)> {
    let mut out: Vec<(u32, u32, f64)> = Vec::new();
    for (c, a) in chars {
        match out.last_mut() {
            Some(r) if r.1 + 1 == c && r.2 == a => r.1 = c,
            _ => out.push((c, c, a)),
        }
    }
    out
}

/// Metrics for each of `fonts` (from [`font_files`]), keyed by name, each
/// read by `read`. Fonts that fail to load are reported and left out.
pub fn metrics_of(fonts: Vec<(String, PathBuf)>, read: impl Fn(&Path) -> std::io::Result<Vec<u8>>) -> (Value, Vec<String>) {
    let (mut out, mut problems) = (Map::new(), Vec::new());
    for (name, path) in fonts {
        match load_with(&path, &read) {
            Ok(f) => {
                let mut m = metrics(&f);
                // The id of the same file registered for shaping: the prelude
                // passes it to text-impl-advs (a font HarfRust can't read has none).
                if let Ok(face) = load_shaper_with(&path, &read) {
                    m["shaper"] = json!(face.id());
                }
                out.insert(name, m);
            }
            Err(e) => problems.push(format!("font {e}")),
        }
    }
    (Value::Object(out), problems)
}

/// Keep the JSON short and stable: 6 significant decimals is plenty.
fn round(x: f32) -> f64 {
    (x as f64 * 1e6).round() / 1e6
}

/// A rasterized glyph: white RGBA with coverage in alpha.
pub struct Raster {
    pub w: u32,
    pub h: u32,
    /// Top-left of the bitmap relative to the pen on the baseline, in pixels.
    pub offset: [f32; 2],
    pub rgba: Vec<u8>,
}

/// Rasterize `c` at an em size of `em_px` pixels. None for blank glyphs (space).
pub fn rasterize(font: &FontArc, c: char, em_px: f32) -> Option<Raster> {
    rasterize_glyph(font, font.glyph_id(c), em_px)
}

/// Rasterize glyph `id` of `font` (what shaping picked, which may be no
/// character's: a ligature) at an em size of `em_px` pixels.
pub fn rasterize_glyph(font: &FontArc, id: GlyphId, em_px: f32) -> Option<Raster> {
    let glyph = id.with_scale_and_position(px_scale(font, em_px), point(0.0, 0.0));
    let outlined = font.outline_glyph(glyph)?;
    let b = outlined.px_bounds();
    let (w, h) = (b.width() as u32, b.height() as u32);
    if w == 0 || h == 0 {
        return None;
    }
    let mut rgba = vec![255u8; (w * h * 4) as usize];
    for px in rgba.chunks_mut(4) {
        px[3] = 0;
    }
    outlined.draw(|x, y, cov| {
        if x < w && y < h {
            rgba[((y * w + x) * 4 + 3) as usize] = (cov.clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    });
    Some(Raster { w, h, offset: [b.min.x, b.min.y], rgba })
}

/// The largest outline `dilate` draws, in pixels.
pub const MAX_OUTLINE_PX: f32 = 32.0;

/// A glyph grown by `radius` pixels in every direction, for text outlines:
/// each pixel takes the strongest coverage within a disk around it, the
/// disk's edge softened over one pixel so the outline stays anti-aliased.
/// The bitmap grows by the radius on each side and its offset moves to match.
pub fn dilate(r: &Raster, radius: f32) -> Raster {
    let radius = radius.clamp(0.0, MAX_OUTLINE_PX);
    if radius <= 0.0 {
        return Raster { w: r.w, h: r.h, offset: r.offset, rgba: r.rgba.clone() };
    }
    let pad = radius.ceil() as i32 + 1;
    let (w, h) = (r.w as i32 + 2 * pad, r.h as i32 + 2 * pad);
    // Kernel: (dx, dy, weight) for every offset the softened disk touches.
    let kernel: Vec<(i32, i32, f32)> = (-pad..=pad)
        .flat_map(|dy| (-pad..=pad).map(move |dx| (dx, dy)))
        .filter_map(|(dx, dy)| {
            let k = (radius + 1.0 - ((dx * dx + dy * dy) as f32).sqrt()).clamp(0.0, 1.0);
            (k > 0.0).then_some((dx, dy, k))
        })
        .collect();
    let mut cov = vec![0f32; (w * h) as usize];
    for sy in 0..r.h as i32 {
        for sx in 0..r.w as i32 {
            let a = r.rgba[((sy * r.w as i32 + sx) * 4 + 3) as usize] as f32 / 255.0;
            if a == 0.0 {
                continue;
            }
            let (cx, cy) = (sx + pad, sy + pad);
            for &(dx, dy, k) in &kernel {
                let i = ((cy + dy) * w + cx + dx) as usize;
                cov[i] = cov[i].max(a * k);
            }
        }
    }
    let mut rgba = vec![255u8; (w * h * 4) as usize];
    for (px, c) in rgba.chunks_mut(4).zip(&cov) {
        px[3] = (c * 255.0).round() as u8;
    }
    Raster { w: w as u32, h: h as u32, offset: [r.offset[0] - pad as f32, r.offset[1] - pad as f32], rgba }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outfit() -> FontArc {
        load_with(&Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games/typeset/assets/outfit.ttf"), |p| std::fs::read(p)).unwrap()
    }

    #[test]
    fn metrics_match_advances() {
        let f = outfit();
        let m = metrics(&f);
        let a = m["adv"]["a"].as_f64().unwrap();
        assert!((a - advance(&f, 'a') as f64).abs() < 1e-5);
        assert!(m["ascent"].as_f64().unwrap() > 0.5 && m["descent"].as_f64().unwrap() < 0.0);
        assert!(m["line"].as_f64().unwrap() >= m["ascent"].as_f64().unwrap());
        // An 'i' is narrower than an 'm' in a proportional font.
        assert!(m["adv"]["i"].as_f64() < m["adv"]["m"].as_f64());
    }

    #[test]
    fn dilate_grows_the_glyph() {
        let r = rasterize(&outfit(), 'o', 24.0).unwrap();
        let d = dilate(&r, 2.0);
        assert_eq!((d.w, d.h), (r.w + 6, r.h + 6));
        assert_eq!(d.offset, [r.offset[0] - 3.0, r.offset[1] - 3.0]);
        let a = |r: &Raster, x: u32, y: u32| r.rgba[((y * r.w + x) * 4 + 3) as usize];
        let sum = |r: &Raster| r.rgba.chunks(4).map(|p| p[3] as u32).sum::<u32>();
        assert!(sum(&d) > sum(&r));
        // Every pixel at least as strong as the glyph's own, two pixels out
        // solid where the glyph was solid, and the padding edge empty.
        for y in 0..r.h {
            for x in 0..r.w {
                assert!(a(&d, x + 3, y + 3) >= a(&r, x, y));
                if a(&r, x, y) == 255 && x >= 2 {
                    assert_eq!(a(&d, x + 1, y + 3), 255);
                }
            }
        }
        assert!((0..d.w).all(|x| a(&d, x, 0) == 0 && a(&d, x, d.h - 1) == 0));
        // The ring of the 'o' fills its hole a little: the centre is no emptier.
        assert!(a(&d, d.w / 2, d.h / 2) >= a(&r, r.w / 2, r.h / 2));
        assert_eq!(dilate(&r, 0.0).rgba, r.rgba);
    }

    /// The config's `fonts` entries: names, and maps with a fallback list.
    #[test]
    fn fallback_lists_from_config() {
        let v = json!(["outfit", {"name": "mono", "fallback": ["huninn", "mono", "noto"]}, {"name": "huninn"}, {"fallback": ["x"]}]);
        let mut warn = Vec::new();
        let f = fallbacks(Some(&v), &mut warn);
        assert_eq!(f, Fallbacks::from([("mono".into(), vec!["huninn".into(), "noto".into()]), ("huninn".into(), vec![])]));
        assert_eq!(warn.len(), 2, "{warn:?}");
        assert!(warn[0].contains("itself") && warn[1].contains("needs a name"), "{warn:?}");
        assert!(fallbacks(None, &mut warn).is_empty());
        // Into the metrics, for text-width: only fonts there are.
        let mut m = json!({"mono": {"line": 1}, "huninn": {"line": 1}});
        let problems = add_fallbacks(&mut m, &f);
        assert_eq!(m["mono"]["fallback"], json!(["huninn"]));
        assert_eq!(m["huninn"]["fallback"], json!([]));
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].contains("noto"), "{problems:?}");
    }

    /// tests/fonts/cjk-test.ttf has 1203 characters (see make-cjk-test.py).
    #[test]
    fn big_fonts_measure_every_character() {
        let f = load_with(&Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("tests/fonts/cjk-test.ttf"), |p| std::fs::read(p)).unwrap();
        let m = metrics(&f);
        let adv = m["adv"].as_object().unwrap();
        assert_eq!(adv.len(), 3, "only characters below U+0100 in adv: {adv:?}");
        assert_eq!(m["adv"]["b"], json!(0.75));
        assert_eq!(m["missing"], json!(0.6));
        assert_eq!(
            m["runs"],
            json!([
                [0x3001, 0x3002, 0.5],
                [0x3041, 0x3096, 0.9],
                [0x4E00, 0x4E00, 1.0],
                [0x4E01, 0x4E01, 0.8],
                [0x4E02, 0x54AF, 1.0]
            ])
        );
        // Every character in a run measures what the renderer advances by.
        for r in m["runs"].as_array().unwrap() {
            let (a, b) = (r[0].as_u64().unwrap() as u32, r[1].as_u64().unwrap() as u32);
            for c in [a, b] {
                let c = char::from_u32(c).unwrap();
                assert!((advance(&f, c) as f64 - r[2].as_f64().unwrap()).abs() < 1e-6, "{c}");
            }
        }
        // U+3001 is in block 48, U+4E00 in 78; the last block is U+5400..
        let blocks = m["blocks"].as_array().unwrap();
        assert_eq!(blocks.len(), 0x54 + 1);
        let at: Vec<u64> = [0, 48, 49, 78, 79, 84].iter().map(|&k| blocks[k].as_u64().unwrap()).collect();
        assert_eq!(at, [0, 0, 2, 2, 4, 4]);
        // Small fonts list everything in adv and have no runs.
        assert!(metrics(&outfit()).get("runs").is_none());
    }

    #[test]
    fn rasterizes_glyphs() {
        let f = outfit();
        let r = rasterize(&f, 'H', 32.0).unwrap();
        assert!(r.w > 10 && r.h > 15, "{}x{}", r.w, r.h);
        // The glyph sits above the baseline.
        assert!(r.offset[1] < -15.0);
        assert!(r.rgba.chunks(4).any(|p| p[3] == 255));
        assert!(rasterize(&f, ' ', 32.0).is_none());
    }

    #[test]
    fn finds_fonts() {
        let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games/typeset/assets");
        let names: Vec<String> = find(&dir).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["outfit"]);
    }
}
