//! KYAML: the strict, flow-style subset of YAML the multiplayer wire speaks
//! (protocol VERSION 2, crates/gay-formats/src/wire.rs). Every KYAML text is
//! YAML, and every JSON text is KYAML, so any YAML or JSON library can make
//! or read a message, but this reader takes only the subset, which leaves
//! no YAML surprise for a relay or a game to trip on:
//!
//! - maps `{a: 1, "b c": 2}` and lists `[1, 2]` only, never block style; a
//!   trailing comma is fine, and so are `#` comments (at a line's start or
//!   after a space) and line breaks between items
//! - strings in double quotes with JSON's escapes (and `\x` / `\U` none);
//!   no plain (unquoted) or single-quoted strings
//! - a map's key is a string in double quotes or a bare name
//!   `[A-Za-z_][A-Za-z0-9_-]*` (a string, never true/false/null), followed by
//!   `: ` (a quoted key's colon may touch its value, as in JSON)
//! - numbers as JSON writes them, `true`, `false`, `null`
//! - no anchors, aliases, tags, directives, document markers, or more than
//!   one document; no key twice in one map
//!
//! The reader is only called from crates/gay-formats/src/load.rs
//! (`NetMessage`, an InputKind with a fuzz case).

use serde_json::{Map, Number, Value};

/// How deep maps and lists may nest.
pub const MAX_DEPTH: usize = 64;

/// Why a text is not KYAML: what, and the byte it was found at.
#[derive(Debug, Clone, PartialEq)]
pub struct Error {
    pub at: usize,
    pub what: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (at byte {})", self.what, self.at)
    }
}

impl std::error::Error for Error {}

/// Read one KYAML value (all of `text`).
pub fn read(text: &str) -> Result<Value, Error> {
    let mut r = Reader { s: text.as_bytes(), i: 0, text };
    r.space()?;
    let v = r.value(0)?;
    r.space()?;
    if r.i < r.s.len() {
        return Err(r.err("more after the value (one value per message)"));
    }
    Ok(v)
}

struct Reader<'a> {
    s: &'a [u8],
    i: usize,
    text: &'a str,
}

/// Whether a bare map key may be written as `b`.
pub fn bare_key(b: &str) -> bool {
    let mut cs = b.bytes();
    matches!(cs.next(), Some(c) if c.is_ascii_alphabetic() || c == b'_')
        && cs.all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
        && !["true", "false", "null"].iter().any(|w| w.eq_ignore_ascii_case(b))
}

impl<'a> Reader<'a> {
    fn err(&self, what: impl Into<String>) -> Error {
        Error { at: self.i, what: what.into() }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    /// Spaces, tabs, line breaks and comments.
    fn space(&mut self) -> Result<(), Error> {
        while let Some(c) = self.peek() {
            match c {
                b' ' | b'\t' | b'\n' | b'\r' => self.i += 1,
                b'#' => {
                    // YAML: a comment starts at a line's start or after a space.
                    let before = self.i.checked_sub(1).and_then(|i| self.s.get(i));
                    if before.is_some_and(|c| !matches!(c, b' ' | b'\t' | b'\n' | b'\r')) {
                        return Err(self.err("a # comment needs a space before it"));
                    }
                    while let Some(c) = self.peek() {
                        if c == b'\n' || c == b'\r' {
                            break;
                        }
                        self.i += 1;
                    }
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn value(&mut self, depth: usize) -> Result<Value, Error> {
        let rest = self.text.get(self.i..).unwrap_or_default();
        if rest.starts_with("---") || rest.starts_with("...") {
            return Err(self.err("a document marker (--- or ...)"));
        }
        match self.peek() {
            None => Err(self.err("no value")),
            Some(b'{') => self.map(depth + 1),
            Some(b'[') => self.list(depth + 1),
            Some(b'"') => self.string().map(Value::String),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(c) if c.is_ascii_alphabetic() => {
                let start = self.i;
                while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-') {
                    self.i += 1;
                }
                let word = self.since(start);
                let v = match word {
                    "true" => Value::Bool(true),
                    "false" => Value::Bool(false),
                    "null" => Value::Null,
                    _ => {
                        self.i = start;
                        return Err(self.err(format!("{word:?} isn't in double quotes (strings are \"...\")")));
                    }
                };
                self.end_of_scalar()?;
                Ok(v)
            }
            Some(b'\'') => Err(self.err("single-quoted string (strings are \"...\")")),
            Some(b'&') => Err(self.err("an anchor (&)")),
            Some(b'*') => Err(self.err("an alias (*)")),
            Some(b'!') => Err(self.err("a tag (!)")),
            Some(b'|' | b'>') => Err(self.err("a block scalar (| or >)")),
            Some(b'%') => Err(self.err("a directive (%)")),
            Some(_) => Err(self.err(format!("{:?} can't start a value", self.char_here()))),
        }
    }

    fn char_here(&self) -> char {
        self.text.get(self.i..).and_then(|t| t.chars().next()).unwrap_or(' ')
    }

    /// The text from `start` to here (both between characters).
    fn since(&self, start: usize) -> &'a str {
        self.text.get(start..self.i).unwrap_or_default()
    }

    /// After a bare word or a number: the end, a space, or `,` `]` `}`.
    fn end_of_scalar(&self) -> Result<(), Error> {
        match self.peek() {
            None | Some(b' ' | b'\t' | b'\n' | b'\r' | b',' | b']' | b'}') => Ok(()),
            Some(_) => Err(self.err(format!("{:?} right after a value (strings are \"...\")", self.char_here()))),
        }
    }

    fn map(&mut self, depth: usize) -> Result<Value, Error> {
        if depth > MAX_DEPTH {
            return Err(self.err(format!("nested more than {MAX_DEPTH} deep")));
        }
        self.i += 1;
        let mut m = Map::new();
        loop {
            self.space()?;
            if self.peek() == Some(b'}') {
                self.i += 1;
                return Ok(Value::Object(m));
            }
            let at = self.i;
            let (key, quoted) = match self.peek() {
                Some(b'"') => (self.string()?, true),
                Some(c) if c.is_ascii_alphabetic() || c == b'_' => {
                    while self.peek().is_some_and(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-') {
                        self.i += 1;
                    }
                    let k = self.since(at);
                    if !bare_key(k) {
                        self.i = at;
                        return Err(self.err(format!("{k} as a key is a {}, not a string: write \"{k}\"", k.to_ascii_lowercase())));
                    }
                    (k.to_string(), false)
                }
                None => return Err(self.err("a map with no closing }")),
                Some(_) => return Err(self.err(format!("{:?} can't start a key (\"...\" or a bare name)", self.char_here()))),
            };
            if !quoted && self.peek() != Some(b':') {
                return Err(self.err(format!("{:?} in the bare key {key} (quote it: \"...\")", self.char_here())));
            }
            self.space()?;
            if self.peek() != Some(b':') {
                return Err(self.err(format!("no : after the key {key:?}")));
            }
            self.i += 1;
            if !quoted && !matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
                return Err(self.err(format!("no space after {key}: (a bare key's colon needs one)")));
            }
            self.space()?;
            let v = self.value(depth)?;
            if m.insert(key.clone(), v).is_some() {
                self.i = at;
                return Err(self.err(format!("the key {key:?} twice")));
            }
            self.space()?;
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b'}') => {}
                None => return Err(self.err("a map with no closing }")),
                Some(_) => return Err(self.err(format!("{:?} where , or }} goes", self.char_here()))),
            }
        }
    }

    fn list(&mut self, depth: usize) -> Result<Value, Error> {
        if depth > MAX_DEPTH {
            return Err(self.err(format!("nested more than {MAX_DEPTH} deep")));
        }
        self.i += 1;
        let mut out = Vec::new();
        loop {
            self.space()?;
            if self.peek() == Some(b']') {
                self.i += 1;
                return Ok(Value::Array(out));
            }
            if self.peek().is_none() {
                return Err(self.err("a list with no closing ]"));
            }
            out.push(self.value(depth)?);
            self.space()?;
            match self.peek() {
                Some(b',') => self.i += 1,
                Some(b']') => {}
                None => return Err(self.err("a list with no closing ]")),
                Some(_) => return Err(self.err(format!("{:?} where , or ] goes", self.char_here()))),
            }
        }
    }

    /// A JSON number.
    fn number(&mut self) -> Result<Value, Error> {
        let start = self.i;
        let digits = |r: &mut Self| {
            let from = r.i;
            while r.peek().is_some_and(|c| c.is_ascii_digit()) {
                r.i += 1;
            }
            r.i - from
        };
        if self.peek() == Some(b'-') {
            self.i += 1;
        }
        let int_at = self.i;
        let n = digits(self);
        if n == 0 {
            return Err(self.err("a number with no digits"));
        }
        if n > 1 && self.s.get(int_at) == Some(&b'0') {
            self.i = int_at;
            return Err(self.err("a number with a leading 0"));
        }
        if self.peek() == Some(b'.') {
            self.i += 1;
            if digits(self) == 0 {
                return Err(self.err("no digits after a number's ."));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if digits(self) == 0 {
                return Err(self.err("no digits in a number's exponent"));
            }
        }
        self.end_of_scalar()?;
        let text = self.since(start);
        match text.parse::<Number>() {
            Ok(n) => Ok(Value::Number(n)),
            // Past f64 (1e999): serde_json won't hold it.
            Err(_) => Err(Error { at: start, what: format!("the number {text} is out of range") }),
        }
    }

    /// A double-quoted string with JSON's escapes.
    fn string(&mut self) -> Result<String, Error> {
        self.i += 1;
        let mut out = String::new();
        loop {
            let start = self.i;
            while self.peek().is_some_and(|c| c != b'"' && c != b'\\' && c >= 0x20 && c != 0x7f) {
                self.i += 1;
            }
            out.push_str(self.since(start));
            match self.peek() {
                None => return Err(self.err("a string with no closing \"")),
                Some(b'"') => {
                    self.i += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.i += 1;
                    let c = self.peek().ok_or_else(|| self.err("a string with no closing \""))?;
                    self.i += 1;
                    match c {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => out.push(self.unicode()?),
                        _ => {
                            self.i -= 2;
                            return Err(self.err(format!("the escape \\{} (JSON's escapes only)", c as char)));
                        }
                    }
                }
                Some(_) => return Err(self.err("a control character in a string (escape it: \\n, \\u0001)")),
            }
        }
    }

    fn hex4(&mut self) -> Result<u32, Error> {
        let h = self.text.get(self.i..self.i + 4).filter(|h| h.bytes().all(|c| c.is_ascii_hexdigit())).ok_or_else(|| self.err("\\u needs four hex digits"))?;
        self.i += 4;
        Ok(u32::from_str_radix(h, 16).unwrap_or(0))
    }

    /// After `\u`: a character, from a surrogate pair too.
    fn unicode(&mut self) -> Result<char, Error> {
        let hi = self.hex4()?;
        let code = if (0xd800..0xdc00).contains(&hi) {
            if self.s.get(self.i..self.i + 2) != Some(b"\\u") {
                return Err(self.err("a lone surrogate in \\u"));
            }
            self.i += 2;
            let lo = self.hex4()?;
            if !(0xdc00..0xe000).contains(&lo) {
                return Err(self.err("a lone surrogate in \\u"));
            }
            0x10000 + ((hi - 0xd800) << 10) + (lo - 0xdc00)
        } else {
            hi
        };
        char::from_u32(code).ok_or_else(|| self.err("a lone surrogate in \\u"))
    }
}

/// A value as KYAML on one line: `{type: "hello", version: 2}`.
pub fn write(v: &Value) -> String {
    let mut out = String::new();
    write_to(&mut out, v);
    out
}

fn write_to(out: &mut String, v: &Value) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&n.to_string()),
        Value::String(s) => write_string(out, s),
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_to(out, x);
            }
            out.push(']');
        }
        Value::Object(m) => {
            out.push('{');
            for (i, (k, x)) in m.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                if bare_key(k) {
                    out.push_str(k);
                } else {
                    write_string(out, k);
                }
                out.push_str(": ");
                write_to(out, x);
            }
            out.push('}');
        }
    }
}

/// A string in double quotes: JSON's escapes, and \u for what YAML
/// doesn't let a document hold as is (C0 and C1 controls, DEL, BOM, U+FFFE/F).
fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || ('\u{7f}'..='\u{9f}').contains(&c) || matches!(c, '\u{feff}' | '\u{fffe}' | '\u{ffff}') => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ok(t: &str) -> Value {
        read(t).unwrap_or_else(|e| panic!("{t}: {e}"))
    }

    fn bad(t: &str) -> String {
        match read(t) {
            Ok(v) => panic!("{t} read as {v}"),
            Err(e) => e.to_string(),
        }
    }

    #[test]
    fn reads_the_subset() {
        assert_eq!(ok(r#"{type: "hello", version: 2, room: "r-1", seats: [1, 2.5, -3e2], ok: true, x: null}"#), json!({"type": "hello", "version": 2, "room": "r-1", "seats": [1, 2.5, -300.0], "ok": true, "x": null}));
        assert_eq!(ok(r#"{"a b":1,"c":[]}"#), json!({"a b": 1, "c": []}));
        assert_eq!(ok("# a message\n{\n  a: 1,  # one\n  b: [\n    2,\n  ],\n}\n"), json!({"a": 1, "b": [2]}));
        assert_eq!(ok(r#"{s: "\"\\\/\b\f\n\r\t\u00e9\ud83d\ude00"}"#), json!({"s": "\"\\/\u{8}\u{c}\n\r\té😀"}));
        assert_eq!(ok("{under_score-dash: 1, _x: 2}"), json!({"under_score-dash": 1, "_x": 2}));
        assert_eq!(ok("[]"), json!([]));
    }

    #[test]
    fn refuses_the_rest() {
        for (t, why) in [
            ("{a: b}", "double quotes"),
            ("{a: 'b'}", "single-quoted"),
            ("a: 1", "\"a\" isn't in double quotes"),
            ("{a: &x 1, b: *x}", "anchor"),
            ("{a: *x}", "alias"),
            ("{a: !!str 1}", "tag"),
            ("{a: |\n  x\n}", "block scalar"),
            ("--- {a: 1}", "document marker"),
            ("{a: 1}\n---\n{b: 2}", "more after"),
            ("{a: ...}", "document marker"),
            ("{a: 1} {b: 2}", "more after"),
            ("{a:1}", "no space after a:"),
            ("{a: 1, a: 2}", "twice"),
            ("{true: 1}", "write \"true\""),
            ("{Null: 1}", "write \"Null\""),
            ("{a.b: 1}", "bare key"),
            ("{a: 01}", "leading 0"),
            ("{a: 1.}", "no digits after"),
            ("{a: .5}", "can't start"),
            ("{a: +1}", "can't start"),
            ("{a: 1e999}", "out of range"),
            ("{a: 0x10}", "right after"),
            ("{a: 1, # c\n}x", "more after"),
            ("{a: 1}# c", "space before"),
            ("{a: \"\\x41\"}", "escape"),
            ("{a: \"line\nbreak\"}", "control character"),
            ("{a: \"\\ud800\"}", "surrogate"),
            ("{a: 1", "closing }"),
            ("[1, 2", "closing ]"),
            ("{a: tru}", "double quotes"),
            ("{a: true1}", "double quotes"),
            ("", "no value"),
            ("- 1", "no digits"),
        ] {
            let e = bad(t);
            assert!(e.contains(why), "{t:?}: {e}");
        }
        let deep = "[".repeat(MAX_DEPTH + 1) + &"]".repeat(MAX_DEPTH + 1);
        assert!(bad(&deep).contains("nested"));
        let fine = "[".repeat(MAX_DEPTH) + &"]".repeat(MAX_DEPTH);
        ok(&fine);
    }

    #[test]
    fn writes_what_it_reads() {
        let v = json!({"type": "input", "tick": 12, "input": {"keys": ["a", "b c"], "x": 0.5, "on": false, "nil": null},
            "weird key": "q\"uote\\ \n\t\u{1}\u{7f}\u{85}\u{feff} é 😀", "true": 1, "a.b": [], "m": {}});
        let w = write(&v);
        assert!(!w.contains('\n'), "{w}");
        assert!(w.starts_with('{') && w.contains("type: \"input\"") && w.contains("tick: 12"), "{w}");
        assert!(w.contains("\"true\": 1") && w.contains("\"a.b\": []") && w.contains("\\u0001") && w.contains("\\u007f"), "{w}");
        assert_eq!(read(&w).unwrap(), v);
    }
}
