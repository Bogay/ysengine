//! Reading the YS data a game describes its ui with: maps with known keys,
//! numbers, colours, styles and text. Every error names where it is
//! (`children[1].list.highlight.fg`), and a key a map doesn't know is an
//! error, so a typo shows up instead of doing nothing.

use ratatui_core::style::{Color, Modifier, Style};
use ratatui_core::text::{Line, Span, Text};
use ysc::eval::{R, err};
use ysc::map::Map;
use ysc::value::{Value, pr_str};

/// A key's name: a string or a keyword.
pub fn key_name(k: &Value) -> Option<&str> {
    match k {
        Value::Str(s) | Value::Kw(s) => Some(s),
        _ => None,
    }
}

/// A map whose keys are checked against a list, read by name. A key whose
/// value is nil counts as left out, so `if` in YS can drop a field.
pub struct Fields<'a> {
    m: &'a Map,
    pub path: String,
}

impl<'a> Fields<'a> {
    pub fn new(v: &'a Value, path: &str, what: &str, known: &[&str]) -> R<Fields<'a>> {
        let Value::Map(m) = v else {
            return err(format!("{path}: {what} must be a map, got {}", show(v)));
        };
        for (k, _) in m.iter() {
            match key_name(k) {
                Some(name) if known.contains(&name) => {}
                Some(name) => {
                    return err(format!(
                        "{path}: {what} has no key `{name}` (it takes {})",
                        known.join(", ")
                    ));
                }
                None => {
                    return err(format!(
                        "{path}: {what}'s keys must be names, got {}",
                        show(k)
                    ));
                }
            }
        }
        Ok(Fields {
            m,
            path: path.to_string(),
        })
    }

    /// The value of `k`, if it is there and not nil.
    pub fn get(&self, k: &str) -> Option<&'a Value> {
        let v = self
            .m
            .get(&Value::str(k))
            .or_else(|| self.m.get(&Value::kw(k)))?;
        (!matches!(v, Value::Nil)).then_some(v)
    }

    pub fn has(&self, k: &str) -> bool {
        self.get(k).is_some()
    }

    /// The path of the field `k`, for errors.
    pub fn at(&self, k: &str) -> String {
        format!("{}.{k}", self.path)
    }
}

/// A value as an error message shows it: its type, and itself if short.
pub fn show(v: &Value) -> String {
    let s = pr_str(v);
    if s.chars().count() <= 40 {
        format!("{} {s}", v.type_name())
    } else {
        format!("a {}", v.type_name())
    }
}

/// A finite number.
pub fn num(path: &str, v: &Value) -> R<f64> {
    let f = match v {
        Value::Int(i) => *i as f64,
        Value::Float(f) => *f,
        other => return err(format!("{path} must be a number, got {}", show(other))),
    };
    if !f.is_finite() {
        return err(format!("{path} must be a finite number, got {f}"));
    }
    Ok(f)
}

/// A whole number of cells, 0 or more: a float is rounded down, and anything
/// past `u16::MAX` is `u16::MAX` (no grid is that big).
pub fn cells(path: &str, v: &Value) -> R<u16> {
    let f = num(path, v)?;
    if f < 0.0 {
        return err(format!("{path} must be 0 or more, got {f}"));
    }
    Ok(f.floor().min(u16::MAX as f64) as u16)
}

/// A count or index, 0 or more, as `cells` but up to a million.
pub fn count(path: &str, v: &Value) -> R<usize> {
    let f = num(path, v)?;
    if f < 0.0 {
        return err(format!("{path} must be 0 or more, got {f}"));
    }
    Ok(f.floor().min(1_000_000.0) as usize)
}

pub fn boolean(path: &str, v: &Value) -> R<bool> {
    match v {
        Value::Bool(b) => Ok(*b),
        other => err(format!("{path} must be true or false, got {}", show(other))),
    }
}

/// A name from a list (`left`, `rounded`, ...).
pub fn name<'v>(path: &str, v: &'v Value, names: &[&str]) -> R<&'v str> {
    match key_name(v) {
        Some(s) if names.contains(&s) => Ok(s),
        _ => err(format!(
            "{path} must be one of {}, got {}",
            names.join(", "),
            show(v)
        )),
    }
}

/// The items of a vector or list (nil is none), cloned out: imbl vectors
/// aren't slices, and a clone of a value is a reference count.
pub fn seq(path: &str, v: &Value) -> R<Vec<Value>> {
    match v {
        Value::Nil => Ok(vec![]),
        Value::Vec(x) => Ok(x.iter().cloned().collect()),
        Value::List(l) => Ok(l.as_slice().to_vec()),
        other => err(format!("{path} must be a vector, got {}", show(other))),
    }
}

// ---------------------------------------------------------------- colours

/// The colour names, in ratatui's (and the ANSI) order: 0 to 15.
pub const ANSI: [&str; 16] = [
    "black",
    "red",
    "green",
    "yellow",
    "blue",
    "magenta",
    "cyan",
    "gray",
    "dark-gray",
    "light-red",
    "light-green",
    "light-yellow",
    "light-blue",
    "light-magenta",
    "light-cyan",
    "white",
];

fn ansi_color(i: usize) -> Color {
    [
        Color::Black,
        Color::Red,
        Color::Green,
        Color::Yellow,
        Color::Blue,
        Color::Magenta,
        Color::Cyan,
        Color::Gray,
        Color::DarkGray,
        Color::LightRed,
        Color::LightGreen,
        Color::LightYellow,
        Color::LightBlue,
        Color::LightMagenta,
        Color::LightCyan,
        Color::White,
    ][i]
}

/// A colour's place in the 16 named ones, if it is one of them.
pub fn ansi_index(c: Color) -> Option<usize> {
    (0..16).find(|&i| ansi_color(i) == c)
}

/// `#rgb` or `#rrggbb`.
pub fn hex(s: &str) -> Option<(u8, u8, u8)> {
    let h = s.strip_prefix('#')?;
    if !h.is_ascii() {
        return None;
    }
    let d = |i: usize, n: usize| u8::from_str_radix(&h[i..i + n], 16).ok();
    match h.len() {
        3 => Some((d(0, 1)? * 17, d(1, 1)? * 17, d(2, 1)? * 17)),
        6 => Some((d(0, 2)?, d(2, 2)?, d(4, 2)?)),
        _ => None,
    }
}

/// A colour: a name (`red`, `light-red`, `dark-gray`, ..., or `reset`, the
/// default), `#rgb` / `#rrggbb`, `[r g b]` in 0..1, or `{ansi: 208}`, one of
/// the 256 terminal colours. Terminal colours are opaque.
pub fn color(path: &str, v: &Value) -> R<Color> {
    let bad = || {
        err(format!(
            "{path} must be a colour (a name such as red or light-blue, reset, #rrggbb, [r g b] or {{ansi: n}}), got {}",
            show(v)
        ))
    };
    match v {
        Value::Str(s) | Value::Kw(s) => {
            if &**s == "reset" {
                return Ok(Color::Reset);
            }
            if let Some(i) = ANSI.iter().position(|n| n == &&**s) {
                return Ok(ansi_color(i));
            }
            if s.starts_with('#') && s.len() == 9 {
                return err(format!(
                    "{path}: terminal colours are opaque, so #rrggbbaa isn't one (got {s})"
                ));
            }
            match hex(s) {
                Some((r, g, b)) => Ok(Color::Rgb(r, g, b)),
                None => bad(),
            }
        }
        Value::Vec(_) | Value::List(_) => {
            let c = seq(path, v)?;
            if c.len() != 3 && c.len() != 4 {
                return bad();
            }
            let mut rgb = [0u8; 3];
            for (i, x) in c.iter().take(3).enumerate() {
                let f = num(&format!("{path}[{i}]"), x)?;
                rgb[i] = (f.clamp(0.0, 1.0) * 255.0).round() as u8;
            }
            if let Some(a) = c.get(3)
                && num(&format!("{path}[3]"), a)? < 1.0
            {
                return err(format!(
                    "{path}: terminal colours are opaque, so the alpha must be 1"
                ));
            }
            Ok(Color::Rgb(rgb[0], rgb[1], rgb[2]))
        }
        Value::Map(_) => {
            let f = Fields::new(v, path, "a colour", &["ansi"])?;
            let Some(n) = f.get("ansi") else { return bad() };
            let i = num(&f.at("ansi"), n)?;
            if !(0.0..=255.0).contains(&i) || i.fract() != 0.0 {
                return err(format!(
                    "{path}.ansi must be a whole number from 0 to 255, got {i}"
                ));
            }
            Ok(Color::Indexed(i as u8))
        }
        _ => bad(),
    }
}

// ---------------------------------------------------------------- styles

/// The style keys and the modifier each turns on.
const MODS: [(&str, Modifier); 8] = [
    ("bold", Modifier::BOLD),
    ("italic", Modifier::ITALIC),
    ("dim", Modifier::DIM),
    ("underline", Modifier::UNDERLINED),
    ("reversed", Modifier::REVERSED),
    ("crossed", Modifier::CROSSED_OUT),
    ("blink", Modifier::SLOW_BLINK),
    ("hidden", Modifier::HIDDEN),
];

const STYLE_KEYS: [&str; 10] = [
    "fg",
    "bg",
    "bold",
    "italic",
    "dim",
    "underline",
    "reversed",
    "crossed",
    "blink",
    "hidden",
];

/// A style: `{fg bg bold italic dim underline reversed crossed blink hidden}`.
/// A modifier set to false takes it off what the style is patched onto.
pub fn style(path: &str, v: &Value) -> R<Style> {
    let f = Fields::new(v, path, "a style", &STYLE_KEYS)?;
    let mut s = Style::new();
    if let Some(c) = f.get("fg") {
        s = s.fg(color(&f.at("fg"), c)?);
    }
    if let Some(c) = f.get("bg") {
        s = s.bg(color(&f.at("bg"), c)?);
    }
    for (k, m) in MODS {
        if let Some(b) = f.get(k) {
            s = if boolean(&f.at(k), b)? {
                s.add_modifier(m)
            } else {
                s.remove_modifier(m)
            };
        }
    }
    Ok(s)
}

/// An optional style field.
pub fn style_of(f: &Fields, k: &str) -> R<Style> {
    match f.get(k) {
        Some(v) => style(&f.at(k), v),
        None => Ok(Style::new()),
    }
}

// ---------------------------------------------------------------- text

/// `[string style]`: one styled span, wherever text, a line or a span goes.
fn styled_span(path: &str, v: &Value) -> R<Option<Span<'static>>> {
    let parts = match v {
        Value::Vec(x) if x.len() == 2 => [x[0].clone(), x[1].clone()],
        Value::List(l) if l.as_slice().len() == 2 => {
            [l.as_slice()[0].clone(), l.as_slice()[1].clone()]
        }
        _ => return Ok(None),
    };
    match &parts {
        [Value::Str(s), m @ Value::Map(_)] => Ok(Some(Span::styled(
            s.to_string(),
            style(&format!("{path}[1]"), m)?,
        ))),
        _ => Ok(None),
    }
}

/// A span: a string (or a number, printed), or `[string style]`.
pub fn span(path: &str, v: &Value) -> R<Span<'static>> {
    if let Some(s) = styled_span(path, v)? {
        return Ok(s);
    }
    match v {
        Value::Str(s) => Ok(Span::raw(s.to_string())),
        Value::Int(_) | Value::Float(_) | Value::Kw(_) | Value::Bool(_) => Ok(Span::raw(pr_str(v))),
        other => err(format!(
            "{path} must be text: a string, or [string style], got {}",
            show(other)
        )),
    }
}

/// A line: a string, `[string style]`, or a vector of spans. A newline in a
/// string ends nothing here: a line is one row.
pub fn line(path: &str, v: &Value) -> R<Line<'static>> {
    if let Some(s) = styled_span(path, v)? {
        return Ok(Line::from(s));
    }
    match v {
        Value::Vec(_) | Value::List(_) => {
            let spans = seq(path, v)?
                .iter()
                .enumerate()
                .map(|(i, s)| span(&format!("{path}[{i}]"), s))
                .collect::<R<Vec<_>>>()?;
            Ok(Line::from(spans))
        }
        _ => Ok(Line::from(span(path, v)?)),
    }
}

/// Text: a string (its newlines start new lines), `[string style]`, or a
/// vector of lines.
pub fn text(path: &str, v: &Value) -> R<Text<'static>> {
    if let Some(s) = styled_span(path, v)? {
        return Ok(Text::from(s));
    }
    match v {
        Value::Str(s) => Ok(Text::raw(s.to_string())),
        Value::Vec(_) | Value::List(_) => {
            let lines = seq(path, v)?
                .iter()
                .enumerate()
                .map(|(i, l)| line(&format!("{path}[{i}]"), l))
                .collect::<R<Vec<_>>>()?;
            Ok(Text::from(lines))
        }
        Value::Nil => Ok(Text::default()),
        _ => Ok(Text::from(span(path, v)?)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::t::Check;
    use ysc::value::from_json;

    fn v(j: serde_json::Value) -> Value {
        from_json(&j)
    }

    #[test]
    fn colours() {
        assert_eq!(color("c", &v("light-red".into())).ok_(), Color::LightRed);
        assert_eq!(color("c", &v("#f80".into())).ok_(), Color::Rgb(255, 136, 0));
        assert_eq!(
            color("c", &v(serde_json::json!([1, 0.5, 0]))).ok_(),
            Color::Rgb(255, 128, 0)
        );
        assert_eq!(
            color("c", &v(serde_json::json!({"ansi": 208}))).ok_(),
            Color::Indexed(208)
        );
        assert_eq!(color("c", &v("reset".into())).ok_(), Color::Reset);
        let e = color("x.fg", &v("redd".into())).msg();
        assert!(e.contains("x.fg must be a colour"), "{e}");
        let e = color("x.fg", &v("#ff000080".into())).msg();
        assert!(e.contains("opaque"), "{e}");
    }

    #[test]
    fn styles_and_unknown_keys() {
        let s = style(
            "s",
            &v(serde_json::json!({"fg": "red", "bold": true, "underline": false})),
        )
        .ok_();
        assert_eq!(s.fg, Some(Color::Red));
        assert!(s.add_modifier.contains(Modifier::BOLD));
        assert!(s.sub_modifier.contains(Modifier::UNDERLINED));
        let e = style("p.style", &v(serde_json::json!({"colour": "red"}))).msg();
        assert!(e.contains("p.style: a style has no key `colour`"), "{e}");
    }

    #[test]
    fn text_shapes() {
        // A string's newlines are lines.
        assert_eq!(text("t", &v("a\nb".into())).ok_().lines.len(), 2);
        // [string style] is one span.
        let t = text("t", &v(serde_json::json!(["hp", {"fg": "red"}]))).ok_();
        assert_eq!(t.lines.len(), 1);
        assert_eq!(t.lines[0].spans[0].style.fg, Some(Color::Red));
        // A vector of lines, each a string or a vector of spans.
        let t = text(
            "t",
            &v(serde_json::json!(["one", [["HP ", {"bold": true}], ["42", {"fg": "green"}]]])),
        )
        .ok_();
        assert_eq!(t.lines.len(), 2);
        assert_eq!(t.lines[1].spans.len(), 2);
        let e = text("t", &v(serde_json::json!(["ok", [{"a": 1}]]))).msg();
        assert!(e.contains("t[1][0] must be text"), "{e}");
    }
}
