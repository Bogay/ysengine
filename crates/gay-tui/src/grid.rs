//! The grid as a YS value, flat like `spatial-grid`'s (a ysc vector costs a
//! few KB, so not one per cell):
//!
//! ```yaml
//! "cols" 80  "rows" 24  "cell" [8.0 16.0]
//! "lines"  ["row 0's text" ...]   one string per row
//! "fg"     [0xRRGGBB ...]         cols * rows: each cell's colours, reset resolved
//! "bg"     [0xRRGGBB ...]
//! "mods"   [bits ...]             ratatui's modifier bits (bold 1, dim 2, italic 4, ...)
//! "cursor" [col row] or nil
//! ```
//!
//! A line holds each cell's character in turn, but a wide character (most
//! CJK) fills two cells and is written once. A cell with nothing printable
//! is a space.

use crate::opts::{Opts, rgb};
use crate::read::{self, show};
use ratatui_core::buffer::Cell;
use ratatui_core::layout::Position;
use unicode_width::UnicodeWidthStr;
use ysc::eval::{R, err};
use ysc::map::Map;
use ysc::value::Value;

/// How many cells a cell's symbol covers: 1, or 2 for a wide character.
pub fn width(symbol: &str) -> usize {
    symbol.width().clamp(1, 2)
}

/// A cell's character as a line holds it.
pub fn printable(symbol: &str) -> &str {
    if symbol.width() == 0 { " " } else { symbol }
}

/// Each row's text.
pub fn lines(cells: &[Cell], cols: usize) -> Vec<String> {
    cells
        .chunks(cols.max(1))
        .map(|row| {
            let mut s = String::with_capacity(row.len());
            let mut skip = 0;
            for c in row {
                if skip > 0 {
                    skip -= 1;
                    continue;
                }
                let sym = printable(c.symbol());
                s.push_str(sym);
                skip = width(sym) - 1;
            }
            s
        })
        .collect()
}

pub fn value(cells: &[Cell], cursor: Option<Position>, o: &Opts) -> Value {
    let ints =
        |f: &dyn Fn(&Cell) -> i64| Value::Vec(cells.iter().map(|c| Value::Int(f(c))).collect());
    Value::map(Map::from_distinct(vec![
        (Value::str("cols"), Value::Int(o.cols as i64)),
        (Value::str("rows"), Value::Int(o.rows as i64)),
        (
            Value::str("cell"),
            Value::vec(vec![Value::Float(o.cell.0), Value::Float(o.cell.1)]),
        ),
        (
            Value::str("lines"),
            Value::vec(
                lines(cells, o.cols as usize)
                    .iter()
                    .map(|l| Value::str(l))
                    .collect(),
            ),
        ),
        (
            Value::str("fg"),
            ints(&|c| rgb(c.fg, o.fg, &o.palette) as i64),
        ),
        (
            Value::str("bg"),
            ints(&|c| rgb(c.bg, o.bg, &o.palette) as i64),
        ),
        (Value::str("mods"), ints(&|c| c.modifier.bits() as i64)),
        (
            Value::str("cursor"),
            cursor.map_or(Value::Nil, |p| {
                Value::vec(vec![Value::Int(p.x as i64), Value::Int(p.y as i64)])
            }),
        ),
    ]))
}

/// A grid value's lines, checked.
pub fn read_lines(fname: &str, g: &Value) -> R<Vec<String>> {
    let bad = || {
        err::<Vec<String>>(format!(
            "{fname}: want a grid from tui-buffer, got {}",
            show(g)
        ))
    };
    let Value::Map(m) = g else { return bad() };
    let Some(l) = m.get(&Value::str("lines")) else {
        return bad();
    };
    read::seq(&format!("{fname}: lines"), l)?
        .iter()
        .map(|l| match l {
            Value::Str(s) => Ok(s.to_string()),
            other => err(format!(
                "{fname}: a grid's lines are strings, got {}",
                show(other)
            )),
        })
        .collect()
}
