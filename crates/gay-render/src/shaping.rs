//! Shaping for TTF text (#909): kerning, ligatures and scripts that join or
//! reorder, with HarfRust (the HarfBuzz project's Rust port) and unicode-bidi.
//!
//! One function, [`shape_line`], serves both the renderer (which glyphs go
//! where) and the prelude's `text-width` and `text-wrap` (how wide each
//! character is: `text-impl-advs` in crates/gay-core/src/text_fns.rs), so
//! measured text is as wide as drawn text. It is pure: the same font bytes,
//! text and features give the same numbers on the desktop, in the browser's
//! module and in headless tests.

use crate::fonts::{cell_advance, Fallbacks};
use harfrust::{Buffer, BufferFlags, Direction, Script, ShapeOptions, ShaperFont};
use std::cell::RefCell;
use std::collections::HashMap;
use std::str::FromStr;

pub use harfrust::Feature;

/// A font ready for shaping (loaded by `load_media::ShapeFont`). Cloning
/// shares the file.
pub type Font = harfrust::Font;

/// What to draw for one shaped glyph.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum GlyphKey {
    /// Glyph `id` of the font at `font` in the stack (0 is the font itself,
    /// then its fallback fonts in order).
    Id { font: u8, id: u16 },
    /// A character drawn on its own, as `Textures::glyph` does: a CJK
    /// character no font has (it takes its cell, `cell_advance`), or any
    /// character of a font that can't be shaped.
    Char(char),
}

/// A glyph placed on a line: `x` from the line's left edge and `y` below
/// the baseline, in ems.
#[derive(Clone, Copy, Debug)]
pub struct Glyph {
    pub key: GlyphKey,
    pub x: f64,
    pub y: f64,
}

/// One shaped line.
#[derive(Debug)]
pub struct Shaped {
    /// In visual order, left to right.
    pub glyphs: Vec<Glyph>,
    /// The advance in ems of each character of the line, in reading order:
    /// what the character's cluster adds to the line. A ligature's first
    /// character has all of its width, the others 0. Lines wrap by adding
    /// these up.
    pub advances: Vec<f64>,
    /// `advances` added in order, from 0.
    pub width: f64,
}

/// OpenType features from a draw command's or text-width's `features`: tags
/// like "liga", "-kern" (off) and "ss01", or "salt=2". A range ("kern[3:5]")
/// is not supported: features apply to the whole line.
pub fn parse_features<S: AsRef<str>>(list: &[S]) -> Result<Vec<Feature>, String> {
    list.iter()
        .map(|s| {
            let s = s.as_ref();
            let f = Feature::from_str(s).map_err(|_| format!("bad OpenType feature {s:?} (like \"liga\", \"-kern\" or \"ss01\")"))?;
            if f.start != Feature::GLOBAL_START || f.end != Feature::GLOBAL_END {
                return Err(format!("OpenType feature {s:?}: ranges are not supported, a feature applies to the whole text"));
            }
            Ok(f)
        })
        .collect()
}

/// Whether the font has a glyph for `c`.
fn has(map: &harfrust::font::charmap::Charmap<'_>, c: char) -> bool {
    map.map_unicode(c as u32).is_some_and(|g| g.to_u32() != 0)
}

/// Which font of the stack draws each character: the first that has it. A
/// mark that sits on a character takes that character's font when it has
/// the mark. A character no font has is a cell (`CELL`) when it is CJK,
/// else the main font's missing glyph.
const CELL: u8 = u8::MAX;

fn pick(maps: &[harfrust::font::charmap::Charmap<'_>], chars: &[char], raw: &[Script]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(chars.len());
    for (i, &c) in chars.iter().enumerate() {
        let prev = out.last().copied().filter(|&k| k != CELL && raw[i] == Script::INHERITED);
        let k = match prev {
            Some(k) if has(&maps[k as usize], c) => k,
            _ => match maps.iter().position(|m| has(m, c)) {
                Some(k) => k as u8,
                None if cell_advance(c).is_some() => CELL,
                None => 0,
            },
        };
        out.push(k);
    }
    out
}

/// The script of each character as Unicode has it (ASCII without a table).
fn raw_scripts(chars: &[char]) -> Vec<Script> {
    let one = |c: char| match c {
        'a'..='z' | 'A'..='Z' => Script::LATIN,
        _ if c.is_ascii() => Script::COMMON,
        _ => harfrust::unicode::script(c as u32),
    };
    chars.iter().map(|&c| one(c)).collect()
}

/// Common, inherited and unknown characters (spaces, digits, punctuation,
/// marks) take the script of the text before them, or of the first script
/// in the line, so a run isn't split at a space.
fn resolve_scripts(raw: &[Script]) -> Vec<Script> {
    let real = |s: Script| !matches!(s, Script::COMMON | Script::INHERITED | Script::UNKNOWN);
    let mut cur = raw.iter().copied().find(|&s| real(s)).unwrap_or(Script::COMMON);
    raw.iter()
        .map(|&s| {
            if real(s) {
                cur = s;
            }
            cur
        })
        .collect()
}

/// Paragraphs as ranges of characters.
type Paragraphs = Vec<std::ops::Range<usize>>;

/// Embedding level of each character: 0 for text with nothing right to left
/// (the common case, found without running the bidi algorithm), else from
/// unicode-bidi, with its paragraphs as ranges of characters.
fn bidi_levels(line: &str, chars: &[char]) -> (Vec<u8>, Paragraphs) {
    let one = || std::iter::once(0..chars.len()).collect::<Paragraphs>();
    if chars.iter().all(|&c| (c as u32) < 0x590) {
        return (vec![0; chars.len()], one());
    }
    let info = unicode_bidi::BidiInfo::new(line, None);
    if !info.has_rtl() {
        return (vec![0; chars.len()], one());
    }
    let mut levels = vec![0u8; chars.len()];
    let mut paras = Vec::new();
    let mut ci = 0;
    for p in &info.paragraphs {
        let ls = info.reordered_levels(p, p.range.clone());
        let start = ci;
        let mut b = line[p.range.start..].char_indices();
        while ci < chars.len() {
            let Some((off, _)) = b.next() else { break };
            let at = p.range.start + off;
            if at >= p.range.end {
                break;
            }
            levels[ci] = ls[at].number();
            ci += 1;
        }
        paras.push(start..ci);
    }
    if ci < chars.len() {
        paras.push(ci..chars.len());
    }
    (levels, paras)
}

/// Run indexes in visual order (rule L2): from the highest level down to the
/// lowest odd one, each stretch of runs at that level or above is reversed.
fn visual_order(levels: &[u8]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    let Some(&max) = levels.iter().max() else { return order };
    let Some(&min_odd) = levels.iter().filter(|l| *l % 2 == 1).min() else { return order };
    for level in (min_odd..=max).rev() {
        let mut i = 0;
        while i < order.len() {
            if levels[order[i]] >= level {
                let mut j = i;
                while j < order.len() && levels[order[j]] >= level {
                    j += 1;
                }
                order[i..j].reverse();
                i = j;
            } else {
                i += 1;
            }
        }
    }
    order
}

/// A stretch of characters shaped together: one font, script and direction.
struct Run {
    range: std::ops::Range<usize>,
    level: u8,
    font: u8,
    script: Script,
}

/// Shape one line of text (no line breaks) in `stack` (the font, then its
/// fallback fonts) with `features` on top of the font's defaults (kerning
/// and the common ligatures are on). The text is split into runs by font,
/// script and direction, the runs ordered visually, each shaped by HarfRust.
/// An error means HarfRust could not shape a run; callers then measure and
/// draw the line a character at a time.
pub fn shape_line(stack: &[&Font], line: &str, features: &[Feature]) -> Result<Shaped, String> {
    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    let maps: Vec<_> = stack.iter().map(|f| f.charmap()).collect();
    let raw = raw_scripts(&chars);
    let fonts = pick(&maps, &chars, &raw);
    let scripts = resolve_scripts(&raw);
    let (levels, paras) = bidi_levels(line, &chars);
    let mut out = Shaped { glyphs: Vec::with_capacity(n), advances: vec![0.0; n], width: 0.0 };
    let mut shapers: Vec<Option<ShaperFont>> = stack.iter().map(|_| None).collect();
    let mut buf = Buffer::new();
    let mut pen = 0.0f64;
    for para in paras {
        // Runs: stretches with one level, font and script (marks and
        // joiners go with the character before).
        let mut runs: Vec<Run> = Vec::new();
        for i in para.clone() {
            let script = if fonts[i] == CELL { Script::COMMON } else { scripts[i] };
            match runs.last_mut() {
                Some(r) if r.level == levels[i] && r.font == fonts[i] && r.script == script => r.range.end = i + 1,
                _ => runs.push(Run { range: i..i + 1, level: levels[i], font: fonts[i], script }),
            }
        }
        let order = visual_order(&runs.iter().map(|r| r.level).collect::<Vec<_>>());
        for ri in order {
            let r = &runs[ri];
            let rtl = r.level % 2 == 1;
            if r.font == CELL {
                let cells = &chars[r.range.clone()];
                let at = |k: usize| if rtl { cells.len() - 1 - k } else { k };
                for k in 0..cells.len() {
                    let (c, i) = (cells[at(k)], r.range.start + at(k));
                    let a = f64::from(cell_advance(c).unwrap_or(0.0));
                    out.glyphs.push(Glyph { key: GlyphKey::Char(c), x: pen, y: 0.0 });
                    out.advances[i] = a;
                    pen += a;
                }
                continue;
            }
            let font = stack[r.font as usize];
            let sf = shapers[r.font as usize].get_or_insert_with(|| ShaperFont::new(font));
            let upem = f64::from(font.units_per_em().max(1));
            buf.clear();
            for (k, &c) in chars[r.range.clone()].iter().enumerate() {
                buf.push(c as u32, k as u32);
            }
            buf.set_direction(if rtl { Direction::RightToLeft } else { Direction::LeftToRight });
            buf.set_script(Some(r.script).filter(|s| *s != Script::COMMON));
            buf.guess_segment_properties();
            let mut flags = BufferFlags::default();
            if r.range.start == para.start {
                flags |= BufferFlags::BEGINNING_OF_TEXT;
            }
            if r.range.end == para.end {
                flags |= BufferFlags::END_OF_TEXT;
            }
            buf.set_flags(flags);
            harfrust::shape(sf, &mut buf, ShapeOptions::new().features(features)).map_err(|e| e.to_string())?;
            let mut units = vec![0i64; r.range.len()];
            for (info, pos) in buf.glyph_infos().iter().zip(buf.glyph_positions()) {
                let cluster = (info.cluster as usize).min(units.len().saturating_sub(1));
                units[cluster] += i64::from(pos.x_advance);
                let id = u16::try_from(info.glyph_id).unwrap_or(0);
                out.glyphs.push(Glyph {
                    key: GlyphKey::Id { font: r.font, id },
                    x: pen + f64::from(pos.x_offset) / upem,
                    y: -f64::from(pos.y_offset) / upem,
                });
                pen += f64::from(pos.x_advance) / upem;
            }
            for (k, u) in units.into_iter().enumerate() {
                out.advances[r.range.start + k] = u as f64 / upem;
            }
        }
    }
    out.width = out.advances.iter().fold(0.0, |w, a| w + a);
    Ok(out)
}

/// The advance in ems of every character of `text`, a line break counting 0:
/// each line shaped by [`shape_line`]. This is what the prelude measures with.
pub fn advances(stack: &[&Font], text: &str, features: &[Feature]) -> Result<Vec<f64>, String> {
    let mut out = Vec::with_capacity(text.len());
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push(0.0);
        }
        out.extend(shape_line(stack, line, features)?.advances);
    }
    Ok(out)
}

/// The fonts shaping knows by name, for the prelude's natives (a plain
/// `fn` can't hold them): set where the game's fonts are loaded
/// (`set_fonts`), read by `shape_named`. One game runs per thread (ysc's
/// runtime is bound to its thread, too), so this is per thread.
#[derive(Default)]
struct Registry {
    fonts: HashMap<String, Font>,
    fallbacks: Fallbacks,
}

thread_local! {
    static REGISTRY: RefCell<Registry> = RefCell::new(Registry::default());
}

/// Replace the fonts the prelude shapes with, and their fallback lists
/// (config `fonts`; names with no font here are skipped when shaping).
pub fn set_fonts(fonts: impl IntoIterator<Item = (String, Font)>, fallbacks: &Fallbacks) {
    REGISTRY.with(|r| *r.borrow_mut() = Registry { fonts: fonts.into_iter().collect(), fallbacks: fallbacks.clone() });
}

/// Add (or replace) one font, for the browser, which loads them one by one.
pub fn add_font(name: &str, font: Font) {
    REGISTRY.with(|r| r.borrow_mut().fonts.insert(name.to_string(), font));
}

/// Replace the fallback lists (see [`set_fonts`]).
pub fn set_fallbacks(fallbacks: &Fallbacks) {
    REGISTRY.with(|r| r.borrow_mut().fallbacks = fallbacks.clone());
}

/// `f` with the stack of font `name` (it, then its fallback fonts), or None
/// when there is no such font to shape with.
pub fn with_stack<T>(name: &str, f: impl FnOnce(&[&Font]) -> T) -> Option<T> {
    REGISTRY.with(|r| {
        let r = r.borrow();
        let main = r.fonts.get(name)?;
        let mut stack = vec![main];
        stack.extend(r.fallbacks.get(name).into_iter().flatten().filter_map(|n| r.fonts.get(n)));
        Some(f(&stack))
    })
}

#[cfg(test)]
mod tests;
