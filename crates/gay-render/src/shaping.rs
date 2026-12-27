//! Shaping for TTF text (#909): kerning, ligatures and scripts that join or
//! reorder, with HarfRust (the HarfBuzz project's Rust port) and unicode-bidi.
//!
//! One function, [`shape_line`], serves both the renderer (which glyphs go
//! where) and the prelude's `text-width` and `text-wrap` (how wide each
//! character is: `text-impl-advs` in crates/gay-core/src/text_fns.rs), so
//! measured text is as wide as drawn text. It is pure: the same font bytes,
//! text and features give the same numbers on the desktop, in the browser's
//! module and in headless tests.

use crate::fonts::cell_advance;
use harfrust::{Buffer, BufferFlags, Direction, Script, ShapeOptions, ShapePlan, ShapePlanKey, ShaperFont};
use std::collections::HashMap;
use std::str::FromStr;
use std::sync::{Arc, Mutex, OnceLock, RwLock};

pub use harfrust::Feature;

/// A font ready for shaping, registered by its bytes (`register`): the id is
/// a hash of the file, so the same bytes are one `Face` however many games,
/// threads or names ask for them. It keeps the shape plans it has built
/// (one per script, direction and feature list) for the next line.
pub struct Face {
    id: u64,
    font: harfrust::Font,
    plans: Mutex<Vec<Arc<ShapePlan>>>,
}

/// Most plans one face keeps before it starts over.
const MAX_PLANS: usize = 64;

impl Face {
    /// A face of these bytes that is not registered (the fuzz cases shape
    /// with one, so their inputs don't pile up in the registry).
    pub fn new(bytes: Vec<u8>) -> Result<Face, String> {
        let id = hash_bytes(&bytes);
        let font = crate::load::load::<crate::load_media::ShapeFont>(bytes).map_err(|e| e.to_string())?.0;
        Ok(Face { id, font, plans: Mutex::new(Vec::new()) })
    }

    /// The id the prelude's metrics carry as `"shaper"`: 16 hex digits.
    pub fn id(&self) -> String {
        format!("{:016x}", self.id)
    }

    fn plan(&self, direction: Direction, script: Option<Script>, features: &[Feature]) -> Arc<ShapePlan> {
        let key = ShapePlanKey::new(&self.font, script, direction).features(features);
        let mut plans = self.plans.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(p) = plans.iter().find(|p| key.matches(p)) {
            return p.clone();
        }
        if plans.len() >= MAX_PLANS {
            plans.clear();
        }
        let plan = Arc::new(ShapePlan::new(&self.font, direction, script, None, features));
        plans.push(plan.clone());
        plan
    }
}

/// FNV-1a over the file: a stable id, the same on every platform.
fn hash_bytes(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)) ^ bytes.len() as u64
}

type Faces = RwLock<HashMap<u64, Arc<Face>>>;

fn faces() -> &'static Faces {
    static FACES: OnceLock<Faces> = OnceLock::new();
    FACES.get_or_init(Default::default)
}

/// Register a font file for shaping, or find it again: the same bytes give
/// the same `Face` (and id) wherever they come from. Faces stay for the
/// life of the process.
pub fn register(bytes: Vec<u8>) -> Result<Arc<Face>, String> {
    let id = hash_bytes(&bytes);
    if let Some(f) = faces().read().unwrap_or_else(|e| e.into_inner()).get(&id) {
        return Ok(f.clone());
    }
    let face = Arc::new(Face::new(bytes)?);
    Ok(faces().write().unwrap_or_else(|e| e.into_inner()).entry(id).or_insert(face).clone())
}

/// The registered face with this id (`Face::id`).
pub fn face(id: &str) -> Option<Arc<Face>> {
    let n = u64::from_str_radix(id, 16).ok()?;
    faces().read().unwrap_or_else(|e| e.into_inner()).get(&n).cloned()
}

/// The faces of a stack of ids (the font, then its fallbacks), or None when
/// one is not registered.
pub fn stack_of<S: AsRef<str>>(ids: &[S]) -> Option<Vec<Arc<Face>>> {
    ids.iter().map(|i| face(i.as_ref())).collect()
}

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
    /// Each character's box on the line, left edge and width in ems, for
    /// carets. A ligature's box is split evenly between its characters.
    pub lefts: Vec<f64>,
    pub widths: Vec<f64>,
    /// Whether each character is in a right-to-left run.
    pub rtl: Vec<bool>,
}

impl Shaped {
    /// The x of a caret before each character and after the last (one more
    /// than there are characters), in ems: a character's leading edge (its
    /// left edge, or its right edge in a right-to-left run), and the last
    /// character's trailing edge. Left-to-right text is its running advances.
    pub fn carets(&self) -> Vec<f64> {
        let mut out: Vec<f64> = (0..self.lefts.len()).map(|i| if self.rtl[i] { self.lefts[i] + self.widths[i] } else { self.lefts[i] }).collect();
        out.push(match self.lefts.len() {
            0 => 0.0,
            n if self.rtl[n - 1] => self.lefts[n - 1],
            n => self.lefts[n - 1] + self.widths[n - 1],
        });
        out
    }
}

/// What both readers of a `features` value (the draw command's, the
/// prelude's natives) say when it isn't a list.
pub const FEATURES_NOT_A_LIST: &str = "text features needs a list of names like [\"liga\" \"-kern\"]";

/// OpenType features from the items of a `features` list, which a draw
/// command and the prelude's natives read the same way: names like "liga",
/// "-kern" (off), "ss01" or "salt=2". `name` gives an item's string (None if
/// it is not one) and `show` how to print it in the message. A range
/// (`"kern[3:5]"`) is not supported: features apply to the whole line.
pub fn parse_feature_items<T>(items: impl IntoIterator<Item = T>, name: impl Fn(&T) -> Option<String>, show: impl Fn(&T) -> String) -> Result<Vec<Feature>, String> {
    items
        .into_iter()
        .enumerate()
        .map(|(i, item)| {
            let Some(s) = name(&item) else {
                return Err(format!("text features: item {i} ({}) is not a name like \"liga\" or \"-kern\"", show(&item)));
            };
            let f = Feature::from_str(&s).map_err(|_| format!("text features: bad OpenType feature {s:?} (like \"liga\", \"-kern\" or \"ss01\")"))?;
            if f.start != Feature::GLOBAL_START || f.end != Feature::GLOBAL_END {
                return Err(format!("text features: {s:?}: ranges are not supported, a feature applies to the whole text"));
            }
            Ok(f)
        })
        .collect()
}

/// [`parse_feature_items`] for a list of strings.
pub fn parse_features<S: AsRef<str>>(list: &[S]) -> Result<Vec<Feature>, String> {
    parse_feature_items(list, |s| Some(s.as_ref().to_string()), |s| s.as_ref().to_string())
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
pub fn shape_line(stack: &[&Face], line: &str, features: &[Feature]) -> Result<Shaped, String> {
    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    let maps: Vec<_> = stack.iter().map(|f| f.font.charmap()).collect();
    let raw = raw_scripts(&chars);
    let fonts = pick(&maps, &chars, &raw);
    let scripts = resolve_scripts(&raw);
    let (levels, paras) = bidi_levels(line, &chars);
    let mut out = Shaped { glyphs: Vec::with_capacity(n), advances: vec![0.0; n], width: 0.0, lefts: vec![0.0; n], widths: vec![0.0; n], rtl: vec![false; n] };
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
            out.rtl[r.range.clone()].fill(rtl);
            if r.font == CELL {
                let cells = &chars[r.range.clone()];
                let at = |k: usize| if rtl { cells.len() - 1 - k } else { k };
                for k in 0..cells.len() {
                    let (c, i) = (cells[at(k)], r.range.start + at(k));
                    let a = f64::from(cell_advance(c).unwrap_or(0.0));
                    out.glyphs.push(Glyph { key: GlyphKey::Char(c), x: pen, y: 0.0 });
                    (out.advances[i], out.lefts[i], out.widths[i]) = (a, pen, a);
                    pen += a;
                }
                continue;
            }
            let face = stack[r.font as usize];
            let sf = shapers[r.font as usize].get_or_insert_with(|| ShaperFont::new(&face.font));
            let upem = f64::from(face.font.units_per_em().max(1));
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
            let plan = face.plan(buf.direction(), buf.script(), features);
            harfrust::shape(sf, &mut buf, ShapeOptions::new().plan(Some(&plan)).features(features)).map_err(|e| e.to_string())?;
            let len = r.range.len();
            let run_start = pen;
            let (mut units, mut left, mut count) = (vec![0i64; len], vec![f64::NAN; len], vec![0u8; len]);
            for (info, pos) in buf.glyph_infos().iter().zip(buf.glyph_positions()) {
                let cluster = (info.cluster as usize).min(len - 1);
                units[cluster] += i64::from(pos.x_advance);
                count[cluster] = count[cluster].saturating_add(1);
                if left[cluster].is_nan() || pen < left[cluster] {
                    left[cluster] = pen;
                }
                let id = u16::try_from(info.glyph_id).unwrap_or(0);
                out.glyphs.push(Glyph {
                    key: GlyphKey::Id { font: r.font, id },
                    x: pen + f64::from(pos.x_offset) / upem,
                    y: -f64::from(pos.y_offset) / upem,
                });
                pen += f64::from(pos.x_advance) / upem;
            }
            for (k, u) in units.iter().enumerate() {
                out.advances[r.range.start + k] = *u as f64 / upem;
            }
            // Each character's box: a cluster's characters share its box when
            // it is one glyph for several (a ligature), else the first has it
            // all and the marks after it sit at its far edge.
            let starts: Vec<usize> = (0..len).filter(|&k| !left[k].is_nan()).collect();
            for k in 0..starts.first().copied().unwrap_or(len) {
                out.lefts[r.range.start + k] = run_start;
            }
            for (si, &s) in starts.iter().enumerate() {
                let t = starts.get(si + 1).copied().unwrap_or(len);
                let w = units[s] as f64 / upem;
                let m = (t - s) as f64;
                let split = t - s > 1 && count[s] == 1 && !(s + 1..t).any(|k| raw[r.range.start + k] == Script::INHERITED);
                for k in s..t {
                    let (l, cw) = match (split, k == s, rtl) {
                        (true, _, _) => {
                            let at = if rtl { t - 1 - k } else { k - s };
                            (left[s] + w / m * at as f64, w / m)
                        }
                        (false, true, _) => (left[s], w),
                        (false, false, true) => (left[s], 0.0),
                        (false, false, false) => (left[s] + w, 0.0),
                    };
                    (out.lefts[r.range.start + k], out.widths[r.range.start + k]) = (l, cw);
                }
            }
        }
    }
    out.width = out.advances.iter().fold(0.0, |w, a| w + a);
    Ok(out)
}

/// Most lines the shaping cache keeps before it starts over.
const MAX_LINES: usize = 1024;

/// What a cached line is found by: the stack's face ids, the text, the features.
type LineKey = (Vec<u64>, String, Vec<(u32, u32)>);

/// [`shape_line`] through a cache: the same line again (text-width of a
/// label every frame, a text command that doesn't change) is a lookup. The
/// cache is shared by the renderer and the prelude's natives, and holds at
/// most `MAX_LINES` lines.
pub fn shape_cached(stack: &[&Face], line: &str, features: &[Feature]) -> Result<Arc<Shaped>, String> {
    static LINES: OnceLock<Mutex<HashMap<LineKey, Arc<Shaped>>>> = OnceLock::new();
    let cache = LINES.get_or_init(Default::default);
    let key: LineKey = (stack.iter().map(|f| f.id).collect(), line.to_string(), features.iter().map(|f| (u32::from_be_bytes(f.tag.to_be_bytes()), f.value)).collect());
    if let Some(hit) = cache.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Ok(hit.clone());
    }
    let shaped = Arc::new(shape_line(stack, line, features)?);
    let mut lines = cache.lock().unwrap_or_else(|e| e.into_inner());
    if lines.len() >= MAX_LINES {
        lines.clear();
    }
    lines.insert(key, shaped.clone());
    Ok(shaped)
}

/// The advance in ems of every character of `text`, a line break counting 0:
/// each line shaped by [`shape_cached`]. This is what the prelude measures with.
pub fn advances(stack: &[&Face], text: &str, features: &[Feature]) -> Result<Vec<f64>, String> {
    let mut out = Vec::with_capacity(text.len());
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push(0.0);
        }
        out.extend(shape_cached(stack, line, features)?.advances.iter());
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
