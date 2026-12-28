//! The column types and what a value is in one: telling dates, numbers and
//! bools apart, showing, ordering and searching values.

use gay_ys::value::{Value, pr_str};
use std::cmp::Ordering;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Number,
    Bool,
    Date,
    Text,
    Empty,
}

impl Kind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Number => "number",
            Kind::Bool => "bool",
            Kind::Date => "date",
            Kind::Text => "text",
            Kind::Empty => "empty",
        }
    }

    pub(crate) fn from_name(s: &str) -> Option<Kind> {
        Some(match s {
            "number" => Kind::Number,
            "bool" => Kind::Bool,
            "date" => Kind::Date,
            "text" => Kind::Text,
            "empty" => Kind::Empty,
            _ => return None,
        })
    }
}

/// Does `s` start with an ISO date, `YYYY-MM-DD`, and nothing else or a
/// time after it (`T` or a space)?
pub fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 10 {
        return false;
    }
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    if !(digits(0..4) && b[4] == b'-' && digits(5..7) && b[7] == b'-' && digits(8..10)) {
        return false;
    }
    let month = (b[5] - b'0') * 10 + (b[6] - b'0');
    let day = (b[8] - b'0') * 10 + (b[9] - b'0');
    (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && (b.len() == 10 || b[10] == b'T' || b[10] == b' ')
}

/// A CSV field as a number, if it is one: an optional sign, digits with at
/// most one point, and an optional exponent. Not `inf`, `nan`, hex or `1_000`.
pub fn parse_number(s: &str) -> Option<Value> {
    let t = s.trim();
    let b = t.as_bytes();
    if b.is_empty() || b.len() > 64 {
        return None;
    }
    let mut i = usize::from(b[0] == b'+' || b[0] == b'-');
    let (mut digits, mut point, mut exp) = (0, false, false);
    while i < b.len() {
        match b[i] {
            b'0'..=b'9' => digits += 1,
            b'.' if !point && !exp => point = true,
            b'e' | b'E' if digits > 0 && !exp => {
                exp = true;
                if i + 1 < b.len() && (b[i + 1] == b'+' || b[i + 1] == b'-') {
                    i += 1;
                }
                if i + 1 >= b.len() {
                    return None;
                }
            }
            _ => return None,
        }
        i += 1;
    }
    if digits == 0 {
        return None;
    }
    if !point
        && !exp
        && let Ok(n) = t.trim_start_matches('+').parse::<i64>()
    {
        return Some(Value::Int(n));
    }
    t.parse::<f64>()
        .ok()
        .filter(|f| f.is_finite())
        .map(Value::Float)
}

pub(crate) fn parse_bool(s: &str) -> Option<bool> {
    let t = s.trim();
    if t.eq_ignore_ascii_case("true") {
        Some(true)
    } else if t.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

/// The type of a column of CSV fields (empty ones left out).
pub(crate) fn kind_of_fields<'a>(fields: impl Iterator<Item = &'a str> + Clone) -> Kind {
    let mut any = false;
    let (mut num, mut boolean, mut date) = (true, true, true);
    for f in fields {
        if f.trim().is_empty() {
            continue;
        }
        any = true;
        num = num && parse_number(f).is_some();
        boolean = boolean && parse_bool(f).is_some();
        date = date && is_date(f.trim());
        if !(num || boolean || date) {
            return Kind::Text;
        }
    }
    match () {
        _ if !any => Kind::Empty,
        _ if num => Kind::Number,
        _ if boolean => Kind::Bool,
        _ if date => Kind::Date,
        _ => Kind::Text,
    }
}

/// The type of a column of YS values (nils left out).
pub(crate) fn kind_of_values<'a>(vals: impl Iterator<Item = &'a Value>) -> Kind {
    let mut any = false;
    let (mut num, mut boolean, mut date) = (true, true, true);
    for v in vals {
        match v {
            Value::Nil => continue,
            Value::Int(_) | Value::Float(_) => (boolean, date) = (false, false),
            Value::Bool(_) => (num, date) = (false, false),
            Value::Str(s) => (num, boolean, date) = (false, false, date && is_date(s)),
            _ => return Kind::Text,
        }
        any = true;
        if !(num || boolean || date) {
            return Kind::Text;
        }
    }
    match () {
        _ if !any => Kind::Empty,
        _ if num => Kind::Number,
        _ if boolean => Kind::Bool,
        _ if date => Kind::Date,
        _ => Kind::Text,
    }
}

/// A value as the table shows it: whole numbers as they are, others to at
/// most 4 decimals without trailing zeros, nil as nothing.
pub fn display(v: &Value) -> String {
    match v {
        Value::Nil => String::new(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) => float_text(*f),
        Value::Bool(b) => b.to_string(),
        Value::Str(s) => s.to_string(),
        other => pr_str(other),
    }
}

pub(crate) fn float_text(f: f64) -> String {
    if f.fract() == 0.0 && f.abs() < 1e15 {
        return format!("{f:.0}");
    }
    if f.abs() >= 1e15 || (f != 0.0 && f.abs() < 1e-4) {
        return format!("{f:e}");
    }
    let s = format!("{f:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// A value as CSV writes it: numbers in full (they read back the same).
/// `{f:?}` gives `1.0`, not `1`, and `1e300`, which `parse_number` can read.
pub(crate) fn csv_text(v: &Value) -> String {
    match v {
        Value::Float(f) => format!("{f:?}"),
        other => display(other),
    }
}

pub(crate) fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Int(i) => Some(*i as f64),
        Value::Float(f) => Some(*f),
        _ => None,
    }
}

/// The order of two values in one column: nil after everything, numbers by
/// value, false before true, text by its lower case and then its bytes.
pub(crate) fn compare(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::Nil, Value::Nil) => Ordering::Equal,
        (Value::Nil, _) => Ordering::Greater,
        (_, Value::Nil) => Ordering::Less,
        _ => match (number(a), number(b)) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            _ => match (a, b) {
                (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
                _ => {
                    let (x, y) = (display(a), display(b));
                    x.to_lowercase()
                        .cmp(&y.to_lowercase())
                        .then_with(|| x.cmp(&y))
                }
            },
        },
    }
}

/// A value's sort key, worked out once a row so a sort doesn't lower-case
/// text on every comparison. Ordered as [`compare`] orders the values.
pub(crate) enum Key {
    Num(f64),
    Bool(bool),
    Text(String, std::rc::Rc<str>),
    Nil,
}

pub(crate) fn key_of(v: &Value) -> Key {
    match v {
        Value::Nil => Key::Nil,
        Value::Int(i) => Key::Num(*i as f64),
        Value::Float(f) => Key::Num(*f),
        Value::Bool(b) => Key::Bool(*b),
        Value::Str(s) => Key::Text(s.to_lowercase(), s.clone()),
        other => {
            let t = display(other);
            Key::Text(t.to_lowercase(), std::rc::Rc::from(t.as_str()))
        }
    }
}

pub(crate) fn cmp_key(a: &Key, b: &Key) -> Ordering {
    match (a, b) {
        (Key::Nil, Key::Nil) => Ordering::Equal,
        (Key::Nil, _) => Ordering::Greater,
        (_, Key::Nil) => Ordering::Less,
        (Key::Num(x), Key::Num(y)) => x.total_cmp(y),
        (Key::Num(_), _) => Ordering::Less,
        (_, Key::Num(_)) => Ordering::Greater,
        (Key::Bool(x), Key::Bool(y)) => x.cmp(y),
        (Key::Bool(_), _) => Ordering::Less,
        (_, Key::Bool(_)) => Ordering::Greater,
        (Key::Text(a, x), Key::Text(b, y)) => a.cmp(b).then_with(|| x.cmp(y)),
    }
}

/// Does `hay` hold `needle` (already lower case), ignoring case? Without
/// making a lower-case copy when both are ASCII.
fn contains_ci(hay: &str, needle: &str) -> bool {
    if hay.is_ascii() && needle.is_ascii() {
        let (h, n) = (hay.as_bytes(), needle.as_bytes());
        n.is_empty()
            || h.windows(n.len())
                .any(|w| w.iter().zip(n).all(|(a, b)| a.to_ascii_lowercase() == *b))
    } else {
        hay.to_lowercase().contains(needle)
    }
}

/// Does a value's text hold `needle` (lower case)?
pub(crate) fn value_has(v: &Value, needle: &str) -> bool {
    match v {
        Value::Nil => false,
        Value::Str(s) => contains_ci(s, needle),
        // A number's text is digits, a sign, a point and maybe an exponent:
        // no need to write it out to look for anything else.
        Value::Int(_) | Value::Float(_)
            if !needle
                .bytes()
                .all(|b| b.is_ascii_digit() || b"+-.e".contains(&b)) =>
        {
            false
        }
        other => contains_ci(&display(other), needle),
    }
}
