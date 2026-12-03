//! The options a call takes: the grid's size, where it goes, its font and
//! its colours.

use crate::read::{self, Fields, num};
use ratatui_core::style::Color;
use ysc::eval::{R, err};
use ysc::value::Value;

/// The most columns or rows, and cells, a grid may have.
pub const MAX_SIDE: u16 = 1000;
pub const MAX_CELLS: usize = 250_000;

/// The 16 named colours by default: a readable modern set (Windows
/// Terminal's Campbell), in ratatui's order (black, red, ..., white).
pub const PALETTE: [u32; 16] = [
    0x0c0c0c, 0xc50f1f, 0x13a10e, 0xc19c00, 0x0037da, 0x881798, 0x3a96dd, 0xcccccc, //
    0x767676, 0xe74856, 0x16c60c, 0xf9f1a5, 0x3b78ff, 0xb4009e, 0x61d6d6, 0xf2f2f2,
];

pub const KEYS: [&str; 16] = [
    "cols",
    "rows",
    "w",
    "h",
    "cell",
    "x",
    "y",
    "font",
    "size",
    "wide-font",
    "fg",
    "bg",
    "palette",
    "t",
    "cursor",
    "snap",
];

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum CursorStyle {
    Block,
    Bar,
    Underline,
    None,
}

pub struct Opts {
    pub cols: u16,
    pub rows: u16,
    /// A cell's size in pixels.
    pub cell: (f64, f64),
    pub x: f64,
    pub y: f64,
    /// A TTF font in assets/, or None for the bitmap font.
    pub font: Option<String>,
    pub wide_font: Option<String>,
    /// The font size: multiples of 8 px for the bitmap font, pixels for a TTF.
    pub size: f64,
    /// What `reset` is, as 0xRRGGBB.
    pub fg: u32,
    pub bg: u32,
    pub palette: [u32; 16],
    /// Seconds, for blinking; None never blinks.
    pub t: Option<f64>,
    pub cursor: CursorStyle,
    /// One text command per cell, for a font that isn't quite monospace.
    pub snap: bool,
}

fn font_name(path: &str, v: &Value) -> R<String> {
    match v {
        Value::Str(s) | Value::Kw(s) if !s.is_empty() => Ok(s.to_string()),
        other => err(format!(
            "{path} must be a font's name, got {}",
            read::show(other)
        )),
    }
}

/// A colour as 0xRRGGBB, through the palette; `reset` is `default`.
pub fn rgb(c: Color, default: u32, palette: &[u32; 16]) -> u32 {
    match c {
        Color::Reset => default,
        Color::Rgb(r, g, b) => (r as u32) << 16 | (g as u32) << 8 | b as u32,
        Color::Indexed(i) => indexed(i, palette),
        named => read::ansi_index(named).map_or(default, |i| palette[i]),
    }
}

/// One of the 256 terminal colours: the palette's 16, then xterm's 6x6x6
/// cube and its 24 greys.
fn indexed(i: u8, palette: &[u32; 16]) -> u32 {
    match i {
        0..=15 => palette[i as usize],
        16..=231 => {
            let level = |n: u8| if n == 0 { 0 } else { 55 + 40 * n as u32 };
            let n = i - 16;
            level(n / 36) << 16 | level(n / 6 % 6) << 8 | level(n % 6)
        }
        _ => {
            let g = 8 + 10 * (i - 232) as u32;
            g << 16 | g << 8 | g
        }
    }
}

impl Opts {
    pub fn read(fname: &str, v: &Value) -> R<Opts> {
        Opts::read_with(fname, v, None)
    }

    /// The options, with the grid's size and cell size from `grid` when it
    /// is given (`tui-view` draws a grid that is already made).
    pub fn read_with(fname: &str, v: &Value, grid: Option<(u16, u16, (f64, f64))>) -> R<Opts> {
        let path = format!("{fname}: opts");
        let f = Fields::new(v, &path, "opts", &KEYS)?;
        let font = f
            .get("font")
            .map(|v| font_name(&f.at("font"), v))
            .transpose()?;
        let wide_font = f
            .get("wide-font")
            .map(|v| font_name(&f.at("wide-font"), v))
            .transpose()?;
        let size = match f.get("size") {
            Some(v) => num(&f.at("size"), v)?,
            None if font.is_some() => 16.0,
            None => 2.0,
        };
        if size <= 0.0 {
            return err(format!("{path}.size must be more than 0, got {size}"));
        }
        let cell = match (f.get("cell"), &font) {
            _ if grid.is_some() => grid.unwrap().2,
            (Some(c), _) => {
                let c = read::seq(&f.at("cell"), c)?;
                let (Some(w), Some(h), 2) = (c.first(), c.get(1), c.len()) else {
                    return err(format!("{path}.cell must be [w h] in pixels"));
                };
                (num(&f.at("cell[0]"), w)?, num(&f.at("cell[1]"), h)?)
            }
            // The bitmap font's glyphs are 8 x 8 times the size.
            (None, None) => (8.0 * size, 8.0 * size),
            (None, Some(_)) => {
                return err(format!(
                    "{path}: with a font, give the cell size too: cell [w h] in pixels, such as [text-width(\"M\" font size) text-line-height(font size)]"
                ));
            }
        };
        if cell.0 <= 0.0 || cell.1 <= 0.0 {
            return err(format!(
                "{path}.cell must be more than 0 each way, got [{} {}]",
                cell.0, cell.1
            ));
        }
        let side = |k: &str, px: &str, c: f64| -> R<u16> {
            let n = match (f.get(k), f.get(px)) {
                (Some(n), _) => num(&f.at(k), n)?,
                (None, Some(p)) => num(&f.at(px), p)? / c,
                (None, None) => {
                    return err(format!("{path}: give {k} (in cells), or {px} (in pixels)"));
                }
            };
            Ok(n.floor().clamp(1.0, MAX_SIDE as f64) as u16)
        };
        let (cols, rows) = match grid {
            Some((c, r, _)) => (c, r),
            None => (side("cols", "w", cell.0)?, side("rows", "h", cell.1)?),
        };
        if cols as usize * rows as usize > MAX_CELLS {
            return err(format!(
                "{path}: {cols} x {rows} is more than {MAX_CELLS} cells"
            ));
        }
        let mut palette = PALETTE;
        if let Some(p) = f.get("palette") {
            let p = read::seq(&f.at("palette"), p)?;
            if p.len() != 16 {
                return err(format!(
                    "{path}.palette must be 16 colours (black, red, ... white), got {}",
                    p.len()
                ));
            }
            for (i, c) in p.iter().enumerate() {
                let at = format!("{path}.palette[{i}]");
                palette[i] = match read::color(&at, c)? {
                    Color::Rgb(r, g, b) => (r as u32) << 16 | (g as u32) << 8 | b as u32,
                    _ => {
                        return err(format!(
                            "{at} must be #rrggbb or [r g b], not a terminal colour's name"
                        ));
                    }
                };
            }
        }
        let fg = f
            .get("fg")
            .map(|c| read::color(&f.at("fg"), c))
            .transpose()?
            .map_or(palette[7], |c| rgb(c, palette[7], &palette));
        let bg = f
            .get("bg")
            .map(|c| read::color(&f.at("bg"), c))
            .transpose()?
            .map_or(palette[0], |c| rgb(c, palette[0], &palette));
        let cursor = match f.get("cursor") {
            None => CursorStyle::Block,
            Some(v) => {
                match read::name(&f.at("cursor"), v, &["block", "bar", "underline", "none"])? {
                    "bar" => CursorStyle::Bar,
                    "underline" => CursorStyle::Underline,
                    "none" => CursorStyle::None,
                    _ => CursorStyle::Block,
                }
            }
        };
        Ok(Opts {
            cols,
            rows,
            cell,
            x: f.get("x")
                .map(|v| num(&f.at("x"), v))
                .transpose()?
                .unwrap_or(0.0),
            y: f.get("y")
                .map(|v| num(&f.at("y"), v))
                .transpose()?
                .unwrap_or(0.0),
            font,
            wide_font,
            size,
            fg,
            bg,
            palette,
            t: f.get("t").map(|v| num(&f.at("t"), v)).transpose()?,
            cursor,
            snap: f
                .get("snap")
                .map(|v| read::boolean(&f.at("snap"), v))
                .transpose()?
                .unwrap_or(false),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::t::Check;
    use ysc::value::from_json;

    fn opts(j: serde_json::Value) -> R<Opts> {
        Opts::read("tui-buffer", &from_json(&j))
    }

    #[test]
    fn sizes() {
        let o = opts(serde_json::json!({"cols": 80, "rows": 24})).ok_();
        assert_eq!((o.cols, o.rows, o.cell), (80, 24, (16.0, 16.0)));
        let o = opts(serde_json::json!({"w": 640, "h": 360, "cell": [8, 16]})).ok_();
        assert_eq!((o.cols, o.rows), (80, 22));
        // Too small is one cell, too big is capped.
        let o = opts(serde_json::json!({"w": 3, "rows": 5000})).ok_();
        assert_eq!((o.cols, o.rows), (1, 1000));
        assert!(
            opts(serde_json::json!({"cols": 1000, "rows": 1000}))
                .msg()
                .contains("250000")
        );
        let e = opts(serde_json::json!({"cols": 10, "rows": 2, "font": "mono"})).msg();
        assert!(e.contains("give the cell size"), "{e}");
        let e = opts(serde_json::json!({"cols": 10})).msg();
        assert!(e.contains("give rows"), "{e}");
        let e = opts(serde_json::json!({"cols": 10, "rows": 2, "colour": 1})).msg();
        assert!(e.contains("opts has no key `colour`"), "{e}");
    }

    #[test]
    fn colours_through_the_palette() {
        let p = PALETTE;
        assert_eq!(rgb(Color::Red, 0, &p), 0xc50f1f);
        assert_eq!(rgb(Color::Reset, 0x123456, &p), 0x123456);
        assert_eq!(rgb(Color::Indexed(9), 0, &p), p[9]);
        assert_eq!(rgb(Color::Indexed(16), 0, &p), 0x000000);
        assert_eq!(rgb(Color::Indexed(196), 0, &p), 0xff0000);
        assert_eq!(rgb(Color::Indexed(208), 0, &p), 0xff8700);
        assert_eq!(rgb(Color::Indexed(232), 0, &p), 0x080808);
        assert_eq!(rgb(Color::Indexed(255), 0, &p), 0xeeeeee);
        let o =
            opts(serde_json::json!({"cols": 1, "rows": 1, "fg": "light-green", "bg": "#102030"}))
                .ok_();
        assert_eq!((o.fg, o.bg), (p[10], 0x102030));
    }
}
