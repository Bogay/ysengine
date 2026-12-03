//! The grid drawn with the engine's draw commands, inside one `group` at the
//! options' `x`, `y`:
//!
//! 1. the background: one rect for the default colour, then one `rects`
//!    command with a rect per run of cells with another background;
//! 2. box drawing (U+2500-257F), block elements (U+2580-259F) and braille
//!    (U+2800-28FF) as shapes, not glyphs, as kitty, WezTerm and Alacritty
//!    do: one more `rects` command (and a `polyline` per rounded corner, a
//!    `line` per diagonal). Borders join exactly at any cell size, and the
//!    bitmap font, which is ASCII only, needs no such glyphs. Underlines and
//!    strike-throughs go in the same batch;
//! 3. text: one `text` command per run of ASCII cells with the same look on
//!    a row, and one per other character, centred on its cell (two cells for
//!    a wide character, in `wide-font` if there is one). The bitmap font has
//!    no other characters, so they are drawn as a hollow box;
//! 4. the cursor.

use crate::grid::width;
use crate::opts::{CursorStyle, Opts, rgb};
use crate::read::show;
use ratatui_core::buffer::Cell;
use ratatui_core::style::Modifier;
use std::collections::HashMap;
use std::sync::OnceLock;
use unicode_segmentation::UnicodeSegmentation;
use ysc::eval::{R, err};
use ysc::map::Map;
use ysc::value::Value;

/// One cell as the view needs it.
#[derive(Clone)]
pub struct VCell {
    pub sym: String,
    /// 1 or 2 (a wide character), or 0 for the second cell of a wide one.
    pub width: u8,
    pub fg: u32,
    pub bg: u32,
    pub mods: Modifier,
}

/// The cells of a frame just drawn.
pub fn from_cells(cells: &[Cell], o: &Opts) -> Vec<VCell> {
    let mut out = Vec::with_capacity(cells.len());
    for row in cells.chunks(o.cols.max(1) as usize) {
        let mut skip = 0;
        for c in row {
            let (sym, w) = if skip > 0 {
                skip -= 1;
                (String::new(), 0)
            } else {
                let s = if crate::grid::printable(c.symbol()) == " " {
                    " "
                } else {
                    c.symbol()
                };
                let w = width(s);
                skip = w - 1;
                (s.to_string(), w as u8)
            };
            out.push(VCell {
                sym,
                width: w,
                fg: rgb(c.fg, o.fg, &o.palette),
                bg: rgb(c.bg, o.bg, &o.palette),
                mods: c.modifier,
            });
        }
    }
    out
}

/// The cells of a grid value from `tui-buffer`, with its size, cell size
/// and cursor.
pub struct GridIn {
    pub cols: u16,
    pub rows: u16,
    pub cell: (f64, f64),
    pub cells: Vec<VCell>,
    pub cursor: Option<(u16, u16)>,
}

pub fn from_grid(fname: &str, g: &Value) -> R<GridIn> {
    let bad = |what: &str| {
        err::<GridIn>(format!(
            "{fname}: want a grid from tui-buffer ({what}), got {}",
            show(g)
        ))
    };
    let Value::Map(m) = g else {
        return bad("a map");
    };
    let get = |k: &str| m.get(&Value::str(k));
    let int = |v: Option<&Value>| match v {
        Some(Value::Int(i)) => Some(*i),
        _ => None,
    };
    let (Some(cols), Some(rows)) = (int(get("cols")), int(get("rows"))) else {
        return bad("cols and rows");
    };
    if !(1..=crate::opts::MAX_SIDE as i64).contains(&cols)
        || !(1..=crate::opts::MAX_SIDE as i64).contains(&rows)
        || (cols * rows) as usize > crate::opts::MAX_CELLS
    {
        return bad("its size");
    }
    let (cols, rows) = (cols as u16, rows as u16);
    let n = cols as usize * rows as usize;
    let cell = match get("cell") {
        Some(c) => {
            let c = crate::read::seq(&format!("{fname}: cell"), c)?;
            match c.as_slice() {
                [w, h] => (
                    crate::read::num(&format!("{fname}: cell"), w)?,
                    crate::read::num(&format!("{fname}: cell"), h)?,
                ),
                _ => return bad("cell"),
            }
        }
        None => return bad("cell"),
    };
    if cell.0 <= 0.0 || cell.1 <= 0.0 {
        return bad("cell");
    }
    let ints = |k: &str| -> R<Vec<i64>> {
        let Some(Value::Vec(v)) = get(k) else {
            return err(format!(
                "{fname}: want a grid from tui-buffer (its {k}), got {}",
                show(g)
            ));
        };
        if v.len() != n {
            return err(format!(
                "{fname}: the grid's {k} has {} cells, not {n}",
                v.len()
            ));
        }
        v.iter()
            .map(|x| match x {
                Value::Int(i) => Ok(*i),
                other => err(format!(
                    "{fname}: the grid's {k} are numbers, got {}",
                    show(other)
                )),
            })
            .collect()
    };
    let (fg, bg, mods) = (ints("fg")?, ints("bg")?, ints("mods")?);
    let lines = crate::grid::read_lines(fname, g)?;
    let mut cells = Vec::with_capacity(n);
    for r in 0..rows as usize {
        let mut syms: Vec<(String, u8)> = Vec::with_capacity(cols as usize);
        for gr in lines.get(r).map_or("", String::as_str).graphemes(true) {
            if syms.len() >= cols as usize {
                break;
            }
            let w = width(gr);
            syms.push((gr.to_string(), w as u8));
            if w == 2 && syms.len() < cols as usize {
                syms.push((String::new(), 0));
            }
        }
        syms.resize(cols as usize, (" ".to_string(), 1));
        for (c, (sym, w)) in syms.into_iter().enumerate() {
            let i = r * cols as usize + c;
            // A wide character cut off at the end of the row is a space.
            let (sym, w) = if w == 2 && c + 1 == cols as usize {
                (" ".to_string(), 1)
            } else {
                (sym, w)
            };
            cells.push(VCell {
                sym,
                width: w,
                fg: (fg[i] & 0xffffff) as u32,
                bg: (bg[i] & 0xffffff) as u32,
                mods: Modifier::from_bits_truncate(mods[i] as u16),
            });
        }
    }
    let cursor = match get("cursor") {
        None | Some(Value::Nil) => None,
        Some(c) => match crate::read::seq(&format!("{fname}: cursor"), c)?.as_slice() {
            [Value::Int(x), Value::Int(y)]
                if (0..cols as i64).contains(x) && (0..rows as i64).contains(y) =>
            {
                Some((*x as u16, *y as u16))
            }
            _ => None,
        },
    };
    Ok(GridIn {
        cols,
        rows,
        cell,
        cells,
        cursor,
    })
}

// ---------------------------------------------------------------- building

fn hex(c: u32, alpha: u8) -> Value {
    if alpha == 255 {
        Value::str(&format!("#{:06x}", c & 0xffffff))
    } else {
        Value::str(&format!("#{:06x}{alpha:02x}", c & 0xffffff))
    }
}

fn cmd(pairs: Vec<(&str, Value)>) -> Value {
    Value::map(Map::from_distinct(
        pairs.into_iter().map(|(k, v)| (Value::str(k), v)).collect(),
    ))
}

fn f(x: f64) -> Value {
    Value::Float(x)
}

/// A quick hasher for the rect ends (std's SipHash was most of the view's
/// time): multiply and rotate, as rustc's FxHash does.
#[derive(Default)]
struct Fx(u64);

impl core::hash::Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u64(*b as u64);
        }
    }
    fn write_u8(&mut self, n: u8) {
        self.write_u64(n as u64);
    }
    fn write_u32(&mut self, n: u32) {
        self.write_u64(n as u64);
    }
    fn write_u64(&mut self, n: u64) {
        self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}

type FxMap<K, V> = HashMap<K, V, core::hash::BuildHasherDefault<Fx>>;

/// A colour, 0xRRGGBB, and its alpha.
type Rgba = (u32, u8);

/// Shapes in one `rects` batch, plus the odd polyline and line.
#[derive(Default)]
struct Shapes {
    rects: Vec<([f64; 4], Rgba)>,
    others: Vec<Value>,
    /// The rects a rect could carry on: by (y, h, colour, right edge) and
    /// by (x, w, colour, bottom edge).
    ends_x: FxMap<(u64, u64, Rgba, u64), usize>,
    ends_y: FxMap<(u64, u64, Rgba, u64), usize>,
}

impl Shapes {
    /// A rect; one that carries on another along a row (a line, a bar of
    /// blocks) or down a column makes that one longer instead.
    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, color: Rgba) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let k = f64::to_bits;
        if let Some(i) = self.ends_x.remove(&(k(y), k(h), color, k(x))) {
            let r = &mut self.rects[i].0;
            self.ends_y
                .remove(&(k(r[0]), k(r[2]), color, k(r[1] + r[3])));
            r[2] += w;
            self.ends_x.insert((k(y), k(h), color, k(r[0] + r[2])), i);
            return;
        }
        if let Some(i) = self.ends_y.remove(&(k(x), k(w), color, k(y))) {
            let r = &mut self.rects[i].0;
            self.ends_x
                .remove(&(k(r[1]), k(r[3]), color, k(r[0] + r[2])));
            r[3] += h;
            self.ends_y.insert((k(x), k(w), color, k(r[1] + r[3])), i);
            return;
        }
        let i = self.rects.len();
        self.rects.push(([x, y, w, h], color));
        self.ends_x.insert((k(y), k(h), color, k(x + w)), i);
        self.ends_y.insert((k(x), k(w), color, k(y + h)), i);
    }

    fn command(self) -> Vec<Value> {
        let mut out = Vec::new();
        if !self.rects.is_empty() {
            let mut names: HashMap<Rgba, Value> = HashMap::new();
            let mut nums = Vec::with_capacity(self.rects.len() * 4);
            let mut colors = Vec::with_capacity(self.rects.len());
            for (r, c) in self.rects {
                nums.extend(r.map(f));
                colors.push(names.entry(c).or_insert_with(|| hex(c.0, c.1)).clone());
            }
            out.push(cmd(vec![
                ("rects", Value::vec(nums)),
                ("colors", Value::vec(colors)),
            ]));
        }
        out.extend(self.others);
        out
    }
}

/// A cell's box on screen.
#[derive(Clone, Copy)]
struct Bx {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    /// A light line's thickness.
    lw: f64,
}

// ---------------------------------------------------------------- box drawing

/// U+2500 to U+257F: each character's arms, up, right, down and left:
/// 0 none, 1 light, 2 heavy, 3 double. Dashed lines, rounded corners and
/// diagonals are listed with their arms and drawn their own way.
const BOX: &str = "\
0101 0202 1010 2020 0101 0202 1010 2020 0101 0202 1010 2020 0110 0210 0120 0220 \
0011 0012 0021 0022 1100 1200 2100 2200 1001 1002 2001 2002 1110 1210 2110 1120 \
2120 2210 1220 2220 1011 1012 2011 1021 2021 2012 1022 2022 0111 0112 0211 0212 \
0121 0122 0221 0222 1101 1102 1201 1202 2101 2102 2201 2202 1111 1112 1211 1212 \
2111 1121 2121 2112 2211 1122 1221 2212 1222 2122 2221 2222 0101 0202 1010 2020 \
0303 3030 0310 0130 0330 0013 0031 0033 1300 3100 3300 1003 3001 3003 1310 3130 \
3330 1013 3031 3033 0313 0131 0333 1303 3101 3303 1313 3131 3333 0110 0011 1001 \
1100 0000 0000 0000 0001 1000 0100 0010 0002 2000 0200 0020 0201 1020 0102 2010";

fn arms(c: u32) -> Option<[u8; 4]> {
    static TABLE: OnceLock<Vec<[u8; 4]>> = OnceLock::new();
    let t = TABLE.get_or_init(|| {
        BOX.split_whitespace()
            .map(|s| core::array::from_fn(|i| s.as_bytes()[i] - b'0'))
            .collect()
    });
    t.get(c.checked_sub(0x2500)? as usize).copied()
}

/// How many dashes a dashed line has (0 for a solid one).
fn dashes(c: u32) -> usize {
    match c {
        0x2504..=0x2507 => 3,
        0x2508..=0x250b => 4,
        0x254c..=0x254f => 2,
        _ => 0,
    }
}

/// A box-drawing character as shapes; false if it isn't one.
fn box_drawing(c: u32, b: Bx, color: Rgba, sh: &mut Shapes) -> bool {
    if !(0x2500..=0x257f).contains(&c) {
        return false;
    }
    let (cx, cy, lw) = (b.x + b.w / 2.0, b.y + b.h / 2.0, b.lw);
    match c {
        0x256d..=0x2570 => {
            // Rounded corners: a quarter ellipse between two edge midpoints.
            let (ox, oy, a0) = match c {
                0x256d => (b.x + b.w, b.y + b.h, 1.0),
                0x256e => (b.x, b.y + b.h, 1.5),
                0x256f => (b.x, b.y, 0.0),
                _ => (b.x + b.w, b.y, 0.5),
            };
            let pts = (0..=8)
                .map(|i| {
                    let a = (a0 + i as f64 / 16.0) * core::f64::consts::PI;
                    Value::vec(vec![
                        f(ox + b.w / 2.0 * a.cos()),
                        f(oy + b.h / 2.0 * a.sin()),
                    ])
                })
                .collect();
            sh.others.push(cmd(vec![
                ("polyline", Value::vec(pts)),
                ("width", f(lw)),
                ("color", hex(color.0, color.1)),
            ]));
            return true;
        }
        0x2571..=0x2573 => {
            let (x0, y0, x1, y1) = (b.x, b.y, b.x + b.w, b.y + b.h);
            if c != 0x2572 {
                sh.others.push(cmd(vec![
                    ("line", Value::vec(vec![f(x0), f(y1), f(x1), f(y0)])),
                    ("width", f(lw)),
                    ("color", hex(color.0, color.1)),
                ]));
            }
            if c != 0x2571 {
                sh.others.push(cmd(vec![
                    ("line", Value::vec(vec![f(x0), f(y0), f(x1), f(y1)])),
                    ("width", f(lw)),
                    ("color", hex(color.0, color.1)),
                ]));
            }
            return true;
        }
        _ => {}
    }
    let Some([u, r, d, l]) = arms(c) else {
        return false;
    };
    let thick = |w: u8| match w {
        0 => 0.0,
        2 => 2.0 * lw,
        3 => 3.0 * lw,
        _ => lw,
    };
    let n = dashes(c);
    if n > 0 {
        // A dashed line across the cell: `n` dashes with gaps between.
        let horizontal = r > 0;
        let t = thick(r.max(u));
        let (len, step) = if horizontal {
            (b.w, b.w / n as f64)
        } else {
            (b.h, b.h / n as f64)
        };
        let gap = (step * 0.35).max(1.0).min(step / 2.0);
        for i in 0..n {
            let a = i as f64 * step + gap / 2.0;
            let dash = (step - gap).min(len - a);
            if horizontal {
                sh.rect(b.x + a, cy - t / 2.0, dash, t, color);
            } else {
                sh.rect(cx - t / 2.0, b.y + a, t, dash, color);
            }
        }
        return true;
    }
    // How far into the centre an arm reaches: past the middle by half the
    // crossing lines' thickness, so the joins are filled.
    let tv = thick(u.max(d));
    let th = thick(l.max(r));
    let (o, h) = (lw, lw / 2.0); // a double line's offset and half thickness
    // A straight light or heavy line is one rect across the cell, which
    // the next cell's carries on.
    let straight = |a: u8, b: u8| a == b && (a == 1 || a == 2);
    if straight(l, r) {
        let t = thick(l);
        sh.rect(b.x, cy - t / 2.0, b.w, t, color);
    }
    if straight(u, d) {
        let t = thick(u);
        sh.rect(cx - t / 2.0, b.y, t, b.h, color);
    }
    // Horizontal arms.
    for (w, right) in [(l, false), (r, true)] {
        if straight(l, r) {
            break;
        }
        if w == 0 {
            continue;
        }
        if w == 3 {
            // Two lines; each stops at the inner or outer line of a vertical arm.
            for (oy, toward) in [(-o, u > 0), (o, d > 0)] {
                let y = cy + oy - h;
                if right {
                    let x0 = if toward { cx + o } else { cx - o } - h;
                    sh.rect(x0, y, b.x + b.w - x0, lw, color);
                } else {
                    let x1 = if toward { cx - o } else { cx + o } + h;
                    sh.rect(b.x, y, x1 - b.x, lw, color);
                }
            }
        } else {
            let t = thick(w);
            let reach = if tv > 0.0 { tv / 2.0 } else { t / 2.0 };
            if right {
                sh.rect(cx - reach, cy - t / 2.0, b.x + b.w - (cx - reach), t, color);
            } else {
                sh.rect(b.x, cy - t / 2.0, cx + reach - b.x, t, color);
            }
        }
    }
    // Vertical arms.
    for (w, down) in [(u, false), (d, true)] {
        if straight(u, d) {
            break;
        }
        if w == 0 {
            continue;
        }
        if w == 3 {
            for (ox, toward) in [(-o, l > 0), (o, r > 0)] {
                let x = cx + ox - h;
                if down {
                    let y0 = if toward { cy + o } else { cy - o } - h;
                    sh.rect(x, y0, lw, b.y + b.h - y0, color);
                } else {
                    let y1 = if toward { cy - o } else { cy + o } + h;
                    sh.rect(x, b.y, lw, y1 - b.y, color);
                }
            }
        } else {
            let t = thick(w);
            let reach = if th > 0.0 { th / 2.0 } else { t / 2.0 };
            if down {
                sh.rect(cx - t / 2.0, cy - reach, t, b.y + b.h - (cy - reach), color);
            } else {
                sh.rect(cx - t / 2.0, b.y, t, cy + reach - b.y, color);
            }
        }
    }
    true
}

// ---------------------------------------------------------------- blocks, braille

/// A block element (U+2580-259F) or braille (U+2800-28FF) as shapes; false
/// if it is neither. `fg` is the colour without alpha, `alpha` its alpha.
fn block_or_braille(c: u32, b: Bx, color: Rgba, sh: &mut Shapes) -> bool {
    let part = |sh: &mut Shapes, x0: f64, y0: f64, x1: f64, y1: f64| {
        sh.rect(
            b.x + x0 * b.w,
            b.y + y0 * b.h,
            (x1 - x0) * b.w,
            (y1 - y0) * b.h,
            color,
        )
    };
    match c {
        0x2580 => part(sh, 0.0, 0.0, 1.0, 0.5),
        0x2581..=0x2588 => part(sh, 0.0, 1.0 - (c - 0x2580) as f64 / 8.0, 1.0, 1.0),
        0x2589..=0x258f => part(sh, 0.0, 0.0, (0x2590 - c) as f64 / 8.0, 1.0),
        0x2590 => part(sh, 0.5, 0.0, 1.0, 1.0),
        0x2591..=0x2593 => {
            // Shades: the colour a quarter, half or three quarters over the background.
            let a = (color.1 as u32 * (c - 0x2590) / 4) as u8;
            sh.rect(b.x, b.y, b.w, b.h, (color.0, a));
        }
        0x2594 => part(sh, 0.0, 0.0, 1.0, 0.125),
        0x2595 => part(sh, 0.875, 0.0, 1.0, 1.0),
        0x2596..=0x259f => {
            // Quadrants: upper left, upper right, lower left, lower right.
            let q: [u8; 10] = [
                0b0010, 0b0001, 0b1000, 0b1011, 0b1001, 0b1110, 0b1101, 0b0100, 0b0110, 0b0111,
            ];
            let bits = q[(c - 0x2596) as usize];
            for (i, (x, y)) in [(0.0, 0.0), (0.5, 0.0), (0.0, 0.5), (0.5, 0.5)]
                .into_iter()
                .enumerate()
            {
                if bits & (0b1000 >> i) != 0 {
                    part(sh, x, y, x + 0.5, y + 0.5);
                }
            }
        }
        0x2800..=0x28ff => {
            // Braille: dots 1-3 and 7 down the left, 4-6 and 8 down the right.
            let dots = c - 0x2800;
            let at = [
                (0, 0),
                (0, 1),
                (0, 2),
                (1, 0),
                (1, 1),
                (1, 2),
                (0, 3),
                (1, 3),
            ];
            // Dots on whole pixels, about half their slot, so a gap of at
            // least a pixel stays between them even in small cells (at
            // 8 x 12, fractional dots blur into solid lines).
            let (dw, dh) = (b.w / 2.0, b.h / 4.0);
            let (sw, sv) = ((dw / 2.0).round().max(1.0), (dh / 2.0).round().max(1.0));
            for (bit, (col, row)) in at.into_iter().enumerate() {
                if dots & (1 << bit) != 0 {
                    let (x, y) = (
                        (b.x + col as f64 * dw + (dw - sw) / 2.0).round(),
                        (b.y + row as f64 * dh + (dh - sv) / 2.0).round(),
                    );
                    sh.rect(x, y, sw, sv, color);
                }
            }
        }
        _ => return false,
    }
    true
}

/// Sextants and octants (the canvas's finer markers): which of a 2 x 3 or
/// 2 x 4 grid of sub-cells each fills, from ratatui's own tables.
fn pixels(c: u32) -> Option<(usize, usize, u8)> {
    use ratatui_core::symbols::pixel::{OCTANTS, SEXTANTS};
    static MAP: OnceLock<HashMap<u32, (usize, usize, u8)>> = OnceLock::new();
    let m = MAP.get_or_init(|| {
        let mut m = HashMap::new();
        for (bits, ch) in OCTANTS.iter().enumerate() {
            m.insert(*ch as u32, (2, 4, bits as u8));
        }
        for (bits, ch) in SEXTANTS.iter().enumerate() {
            m.insert(*ch as u32, (2, 3, bits as u8));
        }
        m
    });
    m.get(&c).copied()
}

/// Sub-cell patterns, arrows, triangles and the bullet as shapes; false if
/// `c` is none of them.
fn other_shapes(c: u32, b: Bx, color: Rgba, sh: &mut Shapes) -> bool {
    let poly = |sh: &mut Shapes, pts: &[(f64, f64)]| {
        let pts = pts
            .iter()
            .map(|(x, y)| Value::vec(vec![f(b.x + x * b.w), f(b.y + y * b.h)]))
            .collect();
        sh.others.push(cmd(vec![
            ("poly", Value::vec(pts)),
            ("color", hex(color.0, color.1)),
        ]));
    };
    match c {
        0x2022 => {
            // • a dot in the middle
            let d = (b.w.min(b.h) * 0.4).max(1.0);
            sh.rect(b.x + (b.w - d) / 2.0, b.y + (b.h - d) / 2.0, d, d, color);
        }
        0x25b2 | 0x25b4 => poly(sh, &[(0.5, 0.25), (0.85, 0.75), (0.15, 0.75)]),
        0x25bc | 0x25be => poly(sh, &[(0.15, 0.25), (0.85, 0.25), (0.5, 0.75)]),
        0x25b6 | 0x25b8 | 0x25ba => poly(sh, &[(0.2, 0.25), (0.85, 0.5), (0.2, 0.75)]),
        0x25c0 | 0x25c2 | 0x25c4 => poly(sh, &[(0.8, 0.25), (0.15, 0.5), (0.8, 0.75)]),
        0x2190..=0x2193 => {
            // ← ↑ → ↓: a shaft and a head.
            let t = b.lw;
            let (cx, cy) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
            match c {
                0x2190 => {
                    sh.rect(b.x + b.w * 0.3, cy - t / 2.0, b.w * 0.6, t, color);
                    poly(sh, &[(0.1, 0.5), (0.45, 0.3), (0.45, 0.7)]);
                }
                0x2192 => {
                    sh.rect(b.x + b.w * 0.1, cy - t / 2.0, b.w * 0.6, t, color);
                    poly(sh, &[(0.9, 0.5), (0.55, 0.3), (0.55, 0.7)]);
                }
                0x2191 => {
                    sh.rect(cx - t / 2.0, b.y + b.h * 0.35, t, b.h * 0.45, color);
                    poly(sh, &[(0.5, 0.2), (0.85, 0.42), (0.15, 0.42)]);
                }
                _ => {
                    sh.rect(cx - t / 2.0, b.y + b.h * 0.2, t, b.h * 0.45, color);
                    poly(sh, &[(0.5, 0.8), (0.85, 0.58), (0.15, 0.58)]);
                }
            }
        }
        _ => {
            let Some((w, h, bits)) = pixels(c) else {
                return false;
            };
            let (dw, dh) = (b.w / w as f64, b.h / h as f64);
            for i in 0..w * h {
                if bits & (1 << i) != 0 {
                    sh.rect(
                        b.x + (i % w) as f64 * dw,
                        b.y + (i / w) as f64 * dh,
                        dw,
                        dh,
                        color,
                    );
                }
            }
        }
    }
    true
}

// ---------------------------------------------------------------- the view

/// The draw commands for `cells` (cols x rows) with the cursor at `cursor`.
pub fn view(cells: &[VCell], cursor: Option<(u16, u16)>, o: &Opts) -> Value {
    let (cols, rows) = (o.cols as usize, o.rows as usize);
    let (cw, ch) = o.cell;
    let lw = (cw.min(ch) / 8.0).round().max(1.0);
    let blink_off = o.t.is_some_and(|t| (t * 2.0).floor() as i64 % 2 == 1);
    let bitmap = o.font.is_none();
    // The bitmap font's glyphs are 8 x 8 times the size, top left; a TTF's
    // line starts at the top of the cell.
    let glyph = 8.0 * o.size;
    let dy = if bitmap {
        ((ch - glyph) / 2.0).max(0.0)
    } else {
        0.0
    };
    // Runs need each character to advance exactly one cell.
    let runs = !o.snap && (!bitmap || (glyph - cw).abs() < 1e-9);

    let mut out = vec![cmd(vec![
        (
            "rect",
            Value::vec(vec![
                f(0.0),
                f(0.0),
                f(cols as f64 * cw),
                f(rows as f64 * ch),
            ]),
        ),
        ("color", hex(o.bg, 255)),
    ])];
    let mut bg = Shapes::default();
    let mut sh = Shapes::default();
    let mut texts: Vec<Value> = Vec::new();

    // What a cell looks like: its foreground and background after reversed,
    // dim, hidden and blink.
    let look = |c: &VCell| {
        let (mut fg, bg) = if c.mods.contains(Modifier::REVERSED) {
            (c.bg, c.fg)
        } else {
            (c.fg, c.bg)
        };
        let alpha = if c.mods.contains(Modifier::DIM) {
            0x80
        } else {
            0xff
        };
        let gone = c.mods.contains(Modifier::HIDDEN)
            || (blink_off
                && c.mods
                    .intersects(Modifier::SLOW_BLINK | Modifier::RAPID_BLINK));
        if gone {
            fg = bg;
        }
        (fg, bg, alpha, gone)
    };

    for r in 0..rows {
        let row = &cells[r * cols..(r + 1) * cols];
        let y = r as f64 * ch;
        // Backgrounds, a rect per run of the same colour that isn't the default.
        let mut c0 = 0;
        while c0 < cols {
            let b0 = look(&row[c0]).1;
            let mut c1 = c0 + 1;
            while c1 < cols && look(&row[c1]).1 == b0 {
                c1 += 1;
            }
            if b0 != o.bg {
                bg.rect(c0 as f64 * cw, y, (c1 - c0) as f64 * cw, ch, (b0, 255));
            }
            c0 = c1;
        }
        // Text runs: (start column, text, fg, alpha, bold, italic).
        let mut run: Option<(usize, String, u32, u8, bool, bool)> = None;
        let mut spaces = 0;
        let flush = |run: &mut Option<(usize, String, u32, u8, bool, bool)>,
                     texts: &mut Vec<Value>| {
            if let Some((c, s, fg, a, bold, italic)) = run.take() {
                texts.push(text_cmd(
                    &s,
                    c as f64 * cw,
                    y + dy,
                    None,
                    fg,
                    a,
                    bold,
                    italic,
                    o,
                    false,
                ));
            }
        };
        for (c, cell) in row.iter().enumerate() {
            if cell.width == 0 {
                continue;
            }
            let (fg, _, alpha, gone) = look(cell);
            let x = c as f64 * cw;
            let span = if cell.width == 2 { 2.0 * cw } else { cw };
            let b = Bx {
                x,
                y,
                w: span,
                h: ch,
                lw,
            };
            let color = (fg, alpha);
            if !gone {
                if cell.mods.contains(Modifier::UNDERLINED) {
                    sh.rect(x, y + ch - lw, span, lw, color);
                }
                if cell.mods.contains(Modifier::CROSSED_OUT) {
                    sh.rect(x, y + ch / 2.0 - lw / 2.0, span, lw, color);
                }
            }
            let mut chars = cell.sym.chars();
            let one = match (chars.next(), chars.next()) {
                (Some(ch1), None) => Some(ch1 as u32),
                _ => None,
            };
            if gone || cell.sym.trim().is_empty() {
                spaces += 1;
                continue;
            }
            if let Some(u) = one
                && (box_drawing(u, b, color, &mut sh)
                    || block_or_braille(u, b, color, &mut sh)
                    || other_shapes(u, b, color, &mut sh))
            {
                flush(&mut run, &mut texts);
                spaces = 0;
                continue;
            }
            let ascii = one.is_some_and(|u| (0x21..0x7f).contains(&u));
            let (bold, italic) = (
                cell.mods.contains(Modifier::BOLD),
                cell.mods.contains(Modifier::ITALIC),
            );
            if ascii && runs {
                match &mut run {
                    Some((_, s, rf, ra, rb, ri))
                        if (*rf, *ra, *rb, *ri) == (fg, alpha, bold, italic) =>
                    {
                        s.extend(core::iter::repeat_n(' ', spaces));
                        s.push_str(&cell.sym);
                    }
                    _ => {
                        flush(&mut run, &mut texts);
                        run = Some((c, cell.sym.clone(), fg, alpha, bold, italic));
                    }
                }
                spaces = 0;
                continue;
            }
            flush(&mut run, &mut texts);
            spaces = 0;
            if bitmap && !ascii {
                // The bitmap font has no such glyph: a hollow box.
                let (ix, iy) = (span * 0.15, ch * 0.15);
                let (bx, by, bw, bh) = (x + ix, y + iy, span - 2.0 * ix, ch - 2.0 * iy);
                sh.rect(bx, by, bw, lw, color);
                sh.rect(bx, by + bh - lw, bw, lw, color);
                sh.rect(bx, by, lw, bh, color);
                sh.rect(bx + bw - lw, by, lw, bh, color);
                continue;
            }
            let font = if cell.width == 2 {
                o.wide_font.as_deref().or(o.font.as_deref())
            } else {
                o.font.as_deref()
            };
            texts.push(text_cmd(
                &cell.sym,
                x + span / 2.0,
                y + dy,
                font,
                fg,
                alpha,
                bold,
                italic,
                o,
                true,
            ));
        }
        flush(&mut run, &mut texts);
    }

    out.extend(bg.command());
    out.extend(sh.command());
    out.extend(texts);
    if let Some((cx, cy)) = cursor
        && o.cursor != CursorStyle::None
        && !blink_off
    {
        let i = cy as usize * cols + cx as usize;
        // The cell the cursor is on, or the wide character it is the second half of.
        let i = if cells[i].width == 0 && cx > 0 {
            i - 1
        } else {
            i
        };
        let cell = &cells[i];
        let (fg, bg, _, _) = look(cell);
        let (x, y) = ((i % cols) as f64 * cw, cy as f64 * ch);
        let span = if cell.width == 2 { 2.0 * cw } else { cw };
        let mut cur = Shapes::default();
        match o.cursor {
            CursorStyle::Bar => cur.rect(x, y, lw, ch, (fg, 255)),
            CursorStyle::Underline => cur.rect(x, y + ch - 2.0 * lw, span, 2.0 * lw, (fg, 255)),
            _ => cur.rect(x, y, span, ch, (fg, 255)),
        }
        out.extend(cur.command());
        if o.cursor == CursorStyle::Block && !cell.sym.trim().is_empty() {
            // The character again, in the background's colour.
            let font = if cell.width == 2 {
                o.wide_font.as_deref().or(o.font.as_deref())
            } else {
                o.font.as_deref()
            };
            let mut sh = Shapes::default();
            let b = Bx {
                x,
                y,
                w: span,
                h: ch,
                lw,
            };
            let one = cell
                .sym
                .chars()
                .next()
                .map(|c| c as u32)
                .filter(|_| cell.sym.chars().count() == 1);
            let color = (bg, 255);
            let drawn = one.is_some_and(|u| {
                box_drawing(u, b, color, &mut sh)
                    || block_or_braille(u, b, color, &mut sh)
                    || other_shapes(u, b, color, &mut sh)
            });
            if drawn {
                out.extend(sh.command());
            } else if !(bitmap && !cell.sym.is_ascii()) {
                out.push(text_cmd(
                    &cell.sym,
                    x + span / 2.0,
                    y + dy,
                    font,
                    bg,
                    255,
                    false,
                    false,
                    o,
                    true,
                ));
            }
        }
    }
    let group = cmd(vec![
        ("group", Value::vec(out)),
        ("x", f(o.x)),
        ("y", f(o.y)),
    ]);
    Value::vec(vec![group])
}

#[allow(clippy::too_many_arguments)]
fn text_cmd(
    s: &str,
    x: f64,
    y: f64,
    font: Option<&str>,
    fg: u32,
    alpha: u8,
    bold: bool,
    italic: bool,
    o: &Opts,
    centred: bool,
) -> Value {
    let mut c = vec![
        ("text", Value::str(s)),
        ("x", f(x)),
        ("y", f(y)),
        ("size", f(o.size)),
        ("color", hex(fg, alpha)),
    ];
    if let Some(font) = font.or(o.font.as_deref()) {
        c.push(("font", Value::str(font)));
    }
    if centred {
        c.push(("align", Value::str("center")));
    }
    if bold {
        c.push(("bold", Value::Bool(true)));
    }
    if italic {
        c.push(("italic", Value::Bool(true)));
    }
    cmd(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_table_has_every_character() {
        assert_eq!(BOX.split_whitespace().count(), 128);
        assert_eq!(arms(0x250c), Some([0, 1, 1, 0])); // ┌
        assert_eq!(arms(0x2554), Some([0, 3, 3, 0])); // ╔
        assert_eq!(arms(0x253c), Some([1, 1, 1, 1])); // ┼
        assert_eq!(arms(0x254b), Some([2, 2, 2, 2])); // ╋
        assert_eq!(arms(0x256c), Some([3, 3, 3, 3])); // ╬
        assert_eq!(arms(0x2574), Some([0, 0, 0, 1])); // ╴
        assert_eq!(arms(0x257f), Some([2, 0, 1, 0])); // ╿
        assert_eq!(arms(0x2580), None);
    }

    fn rects(sh: &Shapes) -> Vec<[f64; 4]> {
        sh.rects.iter().map(|(r, _)| *r).collect()
    }

    #[test]
    fn lines_meet_at_the_centre() {
        let b = Bx {
            x: 0.0,
            y: 0.0,
            w: 8.0,
            h: 16.0,
            lw: 1.0,
        };
        let mut sh = Shapes::default();
        let red = (0xff0000, 255);
        assert!(box_drawing(0x250c, b, red, &mut sh)); // ┌
        // The right arm from the middle (less half the down arm) to the edge,
        // the down arm from the middle to the bottom.
        assert_eq!(rects(&sh), vec![[3.5, 7.5, 4.5, 1.0], [3.5, 7.5, 1.0, 8.5]]);
        let mut sh = Shapes::default();
        assert!(box_drawing(0x2550, b, red, &mut sh)); // ═: two lines all the way
        assert_eq!(
            rects(&sh),
            vec![
                [0.0, 6.5, 5.5, 1.0],
                [0.0, 8.5, 5.5, 1.0],
                [2.5, 6.5, 5.5, 1.0],
                [2.5, 8.5, 5.5, 1.0]
            ]
        );
        assert!(!box_drawing('a' as u32, b, red, &mut sh));
    }

    #[test]
    fn blocks_and_braille() {
        let b = Bx {
            x: 0.0,
            y: 0.0,
            w: 8.0,
            h: 16.0,
            lw: 1.0,
        };
        let red = (0xff0000, 255);
        let mut sh = Shapes::default();
        assert!(block_or_braille(0x2584, b, red, &mut sh)); // ▄ lower half
        assert!(block_or_braille(0x258c, b, red, &mut sh)); // ▌ left half
        assert!(block_or_braille(0x2588, b, red, &mut sh)); // █
        assert_eq!(
            rects(&sh),
            vec![
                [0.0, 8.0, 8.0, 8.0],
                [0.0, 0.0, 4.0, 16.0],
                [0.0, 0.0, 8.0, 16.0]
            ]
        );
        let mut sh = Shapes::default();
        assert!(block_or_braille(0x2592, b, red, &mut sh)); // ▒ half shade
        assert_eq!(sh.rects[0].1, (0xff0000, 0x7f));
        let mut sh = Shapes::default();
        assert!(block_or_braille(0x28ff, b, red, &mut sh)); // ⣿ all 8 dots
        assert_eq!(sh.rects.len(), 8);
        assert!(!block_or_braille('x' as u32, b, red, &mut sh));
        // In a small cell (8 x 12) the dots stay on whole pixels, with gaps.
        let mut sh = Shapes::default();
        assert!(block_or_braille(
            0x2847,
            Bx {
                x: 0.0,
                y: 0.0,
                w: 8.0,
                h: 12.0,
                lw: 1.0
            },
            red,
            &mut sh
        )); // ⡇ left column
        assert_eq!(
            rects(&sh),
            vec![
                [1.0, 1.0, 2.0, 2.0],
                [1.0, 4.0, 2.0, 2.0],
                [1.0, 7.0, 2.0, 2.0],
                [1.0, 10.0, 2.0, 2.0]
            ]
        );
    }

    #[test]
    fn sextants_arrows_and_triangles() {
        let b = Bx {
            x: 0.0,
            y: 0.0,
            w: 8.0,
            h: 12.0,
            lw: 1.0,
        };
        let red = (0xff0000, 255);
        let mut sh = Shapes::default();
        assert!(other_shapes(0x1fb00, b, red, &mut sh)); // 🬀: the top left sixth
        assert_eq!(rects(&sh), vec![[0.0, 0.0, 4.0, 4.0]]);
        let mut sh = Shapes::default();
        assert!(other_shapes(0x25b2, b, red, &mut sh)); // ▲
        assert!(other_shapes(0x2193, b, red, &mut sh)); // ↓
        assert!(other_shapes(0x2022, b, red, &mut sh)); // •
        assert_eq!(sh.others.len(), 2);
        assert_eq!(sh.rects.len(), 2);
        assert!(!other_shapes('x' as u32, b, red, &mut sh));
    }
}
