//! The one YAML (and JSON) writer: what `fs` write effects put on disk.
//!
//! Scene and prefab files are written by the editor and read by people in
//! diffs, so the output is fixed down to the byte, and the browser writes the
//! same bytes: web/engine uses it too (crates/gay-core/src/fs_check.rs
//! writes with it, and `yamlDump` gives it to the page). It is checked
//! against the expected files in crates/gay/src/testdata/yaml/.
//!
//! - Block style, two-space indent; a sequence under a key is not indented
//!   (`entities:` then `- id: crate1`).
//! - Keys sorted by code point, except that `id`, then `name`, come first.
//!   A save over a file that is already there writes only what changed
//!   (yaml_patch.rs); a value it writes again keeps its key order
//!   (`to_yaml_ordered`, with an [`Order`] read from the text), new keys going
//!   after it in the order above.
//! - A sequence or map of only scalars with at most 8 items is written in flow
//!   style: `[1, 2]`, `{a: 1}`. Empty ones are `[]` and `{}`.
//! - Strings are quoted only when they would not read back as the same string
//!   (single quotes, or double quotes with escapes for control characters).
//! - Numbers print the way JavaScript prints them, and a float with no
//!   fraction prints as an integer (2.0 is 2), because the browser can't tell
//!   them apart. Comments are not kept (there are none in the data).
//!
//! Only serde_json is used, so web/engine can include this file as it is.

use serde_json::{Map, Value};

/// At most this many scalars go on one line in flow style.
const FLOW_MAX: usize = 8;

pub use crate::load::Order;

static LEAF: Order = Order::Leaf;

impl Order {
    pub(crate) fn key(&self, k: &str) -> &Order {
        match self {
            Order::Map(ks) => ks.iter().find(|(n, _)| n == k).map(|(_, o)| o).unwrap_or(&LEAF),
            _ => &LEAF,
        }
    }

    fn item(&self, i: usize, v: &Value) -> &Order {
        let Order::List(items) = self else { return &LEAF };
        if let Some(id) = v.get("id").and_then(Value::as_str) {
            if let Some((_, o)) = items.iter().find(|(n, _)| n.as_deref() == Some(id)) {
                return o;
            }
        }
        match items.get(i) {
            Some((None, o)) => o,
            _ => &LEAF,
        }
    }
}

/// `v` as a YAML document, ending in a newline.
pub fn to_yaml(v: &Value) -> String {
    to_yaml_ordered(v, &LEAF)
}

/// `to_yaml`, with the keys `order` knows in its order.
pub fn to_yaml_ordered(v: &Value, order: &Order) -> String {
    let mut out = String::new();
    if is_flow(v) {
        out.push_str(&inline(v, order));
        out.push('\n');
    } else {
        block(v, 0, order, &mut out);
    }
    out
}

/// `v` as indented JSON (two spaces, keys in the same order as YAML, numbers
/// as in YAML), ending in a newline.
pub fn to_json(v: &Value) -> String {
    let mut out = String::new();
    json(v, 0, &mut out);
    out.push('\n');
    out
}

/// A number as JavaScript's `String(x)` writes it, but with any whole float
/// below 2^53 written as an integer. Not-a-number and infinities are None.
pub fn number(n: &serde_json::Number) -> Option<String> {
    if let Some(i) = n.as_i64() {
        return Some(i.to_string());
    }
    if let Some(u) = n.as_u64() {
        return Some(u.to_string());
    }
    let x = n.as_f64()?;
    float(x)
}

fn float(x: f64) -> Option<String> {
    if !x.is_finite() {
        return None;
    }
    if x.fract() == 0.0 && x.abs() < 9007199254740992.0 {
        return Some((x as i64).to_string());
    }
    // Shortest round-trip digits and the exponent, then JavaScript's layout
    // (Number::toString): plain between 1e-7 and 1e21, exponent outside.
    let sci = format!("{:e}", x.abs());
    let (mant, exp) = sci.split_once('e')?;
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let exp: i64 = exp.parse().ok()?;
    let k = digits.len() as i64;
    let n = exp + 1; // the decimal point sits after `n` digits
    let sign = if x < 0.0 { "-" } else { "" };
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        let (whole, part) = digits.split_at(n as usize);
        format!("{whole}.{part}")
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let e = n - 1;
        let es = if e < 0 { format!("-{}", -e) } else { format!("+{e}") };
        if k == 1 {
            format!("{digits}e{es}")
        } else {
            let (first, others) = digits.split_at(1);
            format!("{first}.{others}e{es}")
        }
    };
    Some(format!("{sign}{body}"))
}

fn is_scalar(v: &Value) -> bool {
    !matches!(v, Value::Array(_) | Value::Object(_))
}

/// Written on one line: scalars, and small collections of scalars.
pub(crate) fn is_flow(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.len() <= FLOW_MAX && a.iter().all(is_scalar),
        Value::Object(m) => m.len() <= FLOW_MAX && m.values().all(is_scalar),
        _ => true,
    }
}

/// Keys in writing order: `id`, `name`, then the rest by code point (which
/// is byte order in UTF-8).
pub fn keys(m: &Map<String, Value>) -> Vec<&String> {
    keys_by(m, &LEAF)
}

/// `keys`, but the keys `order` has come first, in its order.
pub(crate) fn keys_by<'a>(m: &'a Map<String, Value>, order: &Order) -> Vec<&'a String> {
    let rank = |k: &str| match k {
        "id" => 0,
        "name" => 1,
        _ => 2,
    };
    let mut ks: Vec<&String> = m.keys().collect();
    let known = |k: &str| match order {
        Order::Map(ks) => ks.iter().position(|(n, _)| n == k),
        _ => None,
    };
    ks.sort_by(|a, b| match (known(a), known(b)) {
        (Some(x), Some(y)) => x.cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => rank(a).cmp(&rank(b)).then_with(|| a.as_bytes().cmp(b.as_bytes())),
    });
    ks
}

/// A scalar or flow collection on one line. `flow` is true inside `[...]` or
/// `{...}`, where more characters need quotes.
pub(crate) fn inline(v: &Value, order: &Order) -> String {
    match v {
        Value::Array(a) => {
            let items: Vec<String> = a.iter().enumerate().map(|(i, x)| in_flow(x, order.item(i, x))).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(m) => {
            let items: Vec<String> = keys_by(m, order).into_iter().map(|k| format!("{}: {}", string(k, true), in_flow(&m[k], order.key(k)))).collect();
            format!("{{{}}}", items.join(", "))
        }
        _ => scalar(v, false),
    }
}

/// A value inside `[...]` or `{...}`.
fn in_flow(v: &Value, order: &Order) -> String {
    match v {
        Value::Array(_) | Value::Object(_) => inline(v, order),
        _ => scalar(v, true),
    }
}

fn scalar(v: &Value, flow: bool) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => match number(n) {
            Some(s) => s,
            None => match n.as_f64() {
                Some(x) if x.is_nan() => ".nan".into(),
                Some(x) if x < 0.0 => "-.inf".into(),
                _ => ".inf".into(),
            },
        },
        Value::String(s) => string(s, flow),
        _ => inline(v, &LEAF),
    }
}

fn block(v: &Value, indent: usize, order: &Order, out: &mut String) {
    match v {
        Value::Object(m) => {
            for k in keys_by(m, order) {
                block_entry(k, &m[k], indent, order.key(k), out);
            }
        }
        Value::Array(a) => {
            for (i, item) in a.iter().enumerate() {
                block_item(item, indent, order.item(i, item), out);
            }
        }
        _ => {
            out.push_str(&" ".repeat(indent));
            out.push_str(&inline(v, order));
            out.push('\n');
        }
    }
}

/// `key: value` in a block map at `indent`; `order` is the value's.
pub(crate) fn block_entry(k: &str, v: &Value, indent: usize, order: &Order, out: &mut String) {
    out.push_str(&" ".repeat(indent));
    out.push_str(&string(k, false));
    out.push(':');
    if is_flow(v) {
        out.push(' ');
        out.push_str(&inline(v, order));
        out.push('\n');
    } else {
        out.push('\n');
        block(v, if v.is_object() { indent + 2 } else { indent }, order, out);
    }
}

/// `- value` in a block sequence at `indent`; `order` is the value's.
pub(crate) fn block_item(v: &Value, indent: usize, order: &Order, out: &mut String) {
    out.push_str(&" ".repeat(indent));
    out.push_str("- ");
    if is_flow(v) {
        out.push_str(&inline(v, order));
        out.push('\n');
    } else {
        // The item's first line goes after the dash.
        let mut inner = String::new();
        block(v, indent + 2, order, &mut inner);
        out.push_str(inner.split_at(indent + 2).1);
    }
}

fn json(v: &Value, indent: usize, out: &mut String) {
    let pad = " ".repeat(indent + 2);
    match v {
        Value::Array(a) if !a.is_empty() => {
            out.push_str("[\n");
            for (i, x) in a.iter().enumerate() {
                out.push_str(&pad);
                json(x, indent + 2, out);
                out.push_str(if i + 1 < a.len() { ",\n" } else { "\n" });
            }
            out.push_str(&" ".repeat(indent));
            out.push(']');
        }
        Value::Object(m) if !m.is_empty() => {
            out.push_str("{\n");
            let ks = keys(m);
            for (i, k) in ks.iter().enumerate() {
                out.push_str(&pad);
                out.push_str(&Value::String((*k).clone()).to_string());
                out.push_str(": ");
                json(&m[*k], indent + 2, out);
                out.push_str(if i + 1 < ks.len() { ",\n" } else { "\n" });
            }
            out.push_str(&" ".repeat(indent));
            out.push('}');
        }
        Value::Array(_) => out.push_str("[]"),
        Value::Object(_) => out.push_str("{}"),
        Value::Number(n) => out.push_str(&number(n).unwrap_or_else(|| "null".into())),
        other => out.push_str(&other.to_string()),
    }
}

/// Characters a plain or single-quoted scalar can't hold.
fn needs_escape(c: char) -> bool {
    (c as u32) < 0x20
        || ('\u{7f}'..='\u{9f}').contains(&c)
        || matches!(c, '\u{2028}' | '\u{2029}' | '\u{feff}' | '\u{fffe}' | '\u{ffff}')
}

/// Words that YAML readers (1.1 and 1.2) take for something else than a
/// string, compared in lower case.
const RESERVED: [&str; 12] = ["null", "true", "false", "y", "yes", "n", "no", "on", "off", "~", "<<", "="];

/// Can `s` be written without quotes and read back as the same string?
fn plain(s: &str, flow: bool) -> bool {
    let Some(first) = s.chars().next() else { return false };
    let last = s.chars().last().unwrap_or(first);
    if matches!(first, ' ' | '\t') || matches!(last, ' ' | '\t' | ':') {
        return false;
    }
    // Indicators, and anything that may start a number (+1, .5, 3).
    if "-?:,[]{}#&*!|>'\"%@`+.".contains(first) || first.is_ascii_digit() {
        return false;
    }
    if s.chars().any(needs_escape) || s.contains(": ") || s.contains(" #") {
        return false;
    }
    if flow && s.chars().any(|c| ",[]{}:".contains(c)) {
        return false;
    }
    !RESERVED.contains(&s.to_lowercase().as_str())
}

fn string(s: &str, flow: bool) -> String {
    if plain(s, flow) {
        return s.to_string();
    }
    if !s.chars().any(needs_escape) {
        return format!("'{}'", s.replace('\'', "''"));
    }
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if needs_escape(c) => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::Path;

    /// Each crates/gay/src/testdata/yaml/<case>.json gives <case>.yaml (and, when there
    /// is one, <case>.out.json).
    #[test]
    fn writes_the_expected_files() {
        let dir = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("crates/gay/src/testdata/yaml");
        let mut cases = 0;
        for e in std::fs::read_dir(&dir).unwrap() {
            let p = e.unwrap().path();
            let name = p.file_name().unwrap().to_str().unwrap().to_string();
            let Some(stem) = name.strip_suffix(".in.json") else { continue };
            let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            // GAY_BLESS=1 cargo test yaml_out writes the expected files.
            if std::env::var_os("GAY_BLESS").is_some() {
                std::fs::write(dir.join(format!("{stem}.yaml")), to_yaml(&v)).unwrap();
                std::fs::write(dir.join(format!("{stem}.out.json")), to_json(&v)).unwrap();
            }
            let want = std::fs::read_to_string(dir.join(format!("{stem}.yaml"))).unwrap();
            assert_eq!(to_yaml(&v), want, "{stem}.yaml");
            let back = crate::load::load::<crate::load::Yaml>(&want).unwrap().0;
            assert_eq!(normalize(&back), normalize(&v), "{stem}.yaml reads back as the input");
            if let Ok(want) = std::fs::read_to_string(dir.join(format!("{stem}.out.json"))) {
                assert_eq!(to_json(&v), want, "{stem}.out.json");
                let back: Value = serde_json::from_str(&want).unwrap();
                assert_eq!(normalize(&back), normalize(&v));
            }
            cases += 1;
        }
        assert!(cases >= 3, "only {cases} cases in {}", dir.display());
    }

    /// Numbers as f64, so 2 and 2.0 compare equal.
    fn normalize(v: &Value) -> Value {
        match v {
            Value::Number(n) => json!(n.as_f64()),
            Value::Array(a) => Value::Array(a.iter().map(normalize).collect()),
            Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), normalize(v))).collect()),
            v => v.clone(),
        }
    }

    #[test]
    fn numbers_print_like_javascript() {
        let cases = [
            (1.0, "1"),
            (-0.0, "0"),
            (0.5, "0.5"),
            (0.1 + 0.2, "0.30000000000000004"),
            (1e-6, "0.000001"),
            (1e-7, "1e-7"),
            (1.5e-7, "1.5e-7"),
            (123456.789, "123456.789"),
            (1e21, "1e+21"),
            (1.25e22, "1.25e+22"),
            (9007199254740993.0, "9007199254740992"),
            (2f64.powi(60), "1152921504606847000"),
            (-2.5, "-2.5"),
        ];
        for (x, want) in cases {
            assert_eq!(float(x).unwrap(), want, "{x:e}");
        }
    }

    #[test]
    fn strings_quote_only_when_needed() {
        for (s, want) in [
            ("crate", "crate"),
            ("hello world", "hello world"),
            ("a,b", "a,b"),
            ("", "''"),
            ("yes", "'yes'"),
            ("Null", "'Null'"),
            ("12", "'12'"),
            ("2026-11-14", "'2026-11-14'"),
            ("#b07a45", "'#b07a45'"),
            ("a: b", "'a: b'"),
            ("it's", "it's"),
            ("'q'", "'''q'''"),
            ("two\nlines", "\"two\\nlines\""),
            ("tab\there", "\"tab\\there\""),
            (" pad", "' pad'"),
            ("ends:", "'ends:'"),
            ("ünï", "ünï"),
        ] {
            assert_eq!(string(s, false), want, "{s:?}");
        }
        assert_eq!(string("a,b", true), "'a,b'");
        assert_eq!(string("a:b", true), "'a:b'");
    }
}
