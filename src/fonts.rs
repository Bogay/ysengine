//! TTF/OTF fonts from a game's `assets/` folder.
//!
//! A text draw command with `font: name` uses `assets/<name>.ttf` (or `.otf`),
//! and `size` is the font size in pixels (the em size, like CSS `font-size`).
//! The same per-em metrics drive both the renderer and the prelude's
//! `text-width`, so measured text lines up with drawn text.

use ab_glyph::{point, Font, FontArc, GlyphId, PxScale};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// Fonts with this many characters or fewer list every advance for
/// `text-width`; bigger ones (CJK, say) list ASCII and Latin-1 only, and the
/// rest measure as the font's missing-glyph advance.
const MAX_METRIC_CHARS: usize = 1024;

/// `assets/<name>.ttf`, or `.otf`, if either exists.
pub fn font_path(assets: &Path, name: &str) -> Option<PathBuf> {
    ["ttf", "otf"].iter().map(|e| assets.join(format!("{name}.{e}"))).find(|p| p.is_file())
}

pub fn load(path: &Path) -> Result<FontArc, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    FontArc::try_from_vec(bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// Every font in `assets/` by name (file stem), sorted.
pub fn find(assets: &Path) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = std::fs::read_dir(assets)
        .into_iter()
        .flatten()
        .filter_map(|e| e.ok().map(|e| e.path()))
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

/// (ascent, line height) for a 1px em. Line height is ascent - descent + gap.
pub fn vmetrics(font: &FontArc) -> (f32, f32) {
    let u = upem(font);
    let (a, d, g) = (font.ascent_unscaled(), font.descent_unscaled(), font.line_gap_unscaled());
    (a / u, (a - d + g) / u)
}

/// What the prelude's `text-width` needs, per 1px em:
/// `{"ascent" "descent" "line" "missing" "adv" {"a" 0.55 ...}}`.
pub fn metrics(font: &FontArc) -> Value {
    let u = upem(font);
    let mut chars: Vec<char> = font.codepoint_ids().map(|(_, c)| c).filter(|c| !c.is_control()).collect();
    if chars.len() > MAX_METRIC_CHARS {
        chars.retain(|&c| (c as u32) < 256);
    }
    chars.sort();
    let adv: Map<String, Value> = chars.iter().map(|&c| (c.to_string(), json!(round(advance(font, c))))).collect();
    let (ascent, line) = vmetrics(font);
    json!({
        "ascent": round(ascent),
        "descent": round(font.descent_unscaled() / u),
        "line": round(line),
        "missing": round(font.h_advance_unscaled(GlyphId(0)) / u),
        "adv": adv,
    })
}

/// Metrics for every font in `assets/`, keyed by name. Fonts that fail to
/// load are reported and left out.
pub fn all_metrics(assets: &Path) -> (Value, Vec<String>) {
    let (mut out, mut problems) = (Map::new(), Vec::new());
    for (name, path) in find(assets) {
        match load(&path) {
            Ok(f) => {
                out.insert(name, metrics(&f));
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
    let glyph = font.glyph_id(c).with_scale_and_position(px_scale(font, em_px), point(0.0, 0.0));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn outfit() -> FontArc {
        load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("games/typeset/assets/outfit.ttf")).unwrap()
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
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("games/typeset/assets");
        let names: Vec<String> = find(&dir).into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, ["outfit"]);
        assert!(font_path(&dir, "outfit").is_some() && font_path(&dir, "nope").is_none());
    }
}
