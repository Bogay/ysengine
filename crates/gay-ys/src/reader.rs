//! A reader for the Clojure text YS compiles to.
//!
//! Text it can't read is an error and never a panic, which these lints hold it to
//! (gay-formats has the same ones for all outside input).
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::string_slice,
        clippy::panic,
        clippy::unreachable
    )
)]

use crate::value::{Map, Set, Value};
use std::rc::Rc;

/// Where each list form was read: the identity of its items (the address
/// of the shared vector) -> (file, line, column). Values carry no metadata,
/// so positions live beside the forms while they are compiled.
pub type Positions = std::collections::HashMap<usize, (u32, u32, u32)>;

pub struct Reader<'a> {
    s: &'a [u8],
    pub pos: usize,
    /// Lists read so far: (identity, byte offset).
    lists: Vec<(usize, usize)>,
}

type R<T> = Result<T, String>;

impl<'a> Reader<'a> {
    pub fn new(s: &'a str) -> Self {
        Reader {
            s: s.as_bytes(),
            pos: 0,
            lists: Vec::new(),
        }
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.peek() {
            if c.is_ascii_whitespace() || c == b',' {
                self.pos += 1;
            } else if c == b';' {
                while let Some(c) = self.peek() {
                    if c == b'\n' {
                        break;
                    }
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    /// The next form, or None at the end.
    pub fn read(&mut self) -> R<Option<Value>> {
        self.skip_ws();
        let Some(c) = self.peek() else {
            return Ok(None);
        };
        let v = match c {
            b'(' => {
                let at = self.pos;
                self.pos += 1;
                let v = Value::list(self.read_until(b')')?);
                self.note(&v, at);
                v
            }
            b'[' => {
                self.pos += 1;
                Value::vec(self.read_until(b']')?)
            }
            b'{' => {
                self.pos += 1;
                let items = self.read_until(b'}')?;
                let mut m = Map::default();
                let mut items = items.into_iter();
                while let Some(k) = items.next() {
                    m.insert(k, items.next().unwrap_or(Value::Nil));
                }
                Value::map(m)
            }
            b')' | b']' | b'}' => return self.fail(format!("unexpected '{}'", c as char)),
            b'"' => {
                self.pos += 1;
                Value::Str(Rc::from(self.read_string()?))
            }
            b'\'' => {
                self.pos += 1;
                let f = self.read_req()?;
                Value::list(vec![Value::sym("quote"), f])
            }
            b'@' => {
                self.pos += 1;
                let f = self.read_req()?;
                Value::list(vec![Value::sym("deref"), f])
            }
            b'^' => {
                // Metadata: read and drop.
                self.pos += 1;
                self.read_req()?;
                return self.read();
            }
            b'#' => {
                self.pos += 1;
                match self.peek() {
                    Some(b'{') => {
                        self.pos += 1;
                        let items = self.read_until(b'}')?;
                        let mut s = Set::default();
                        for x in items {
                            s.insert(x);
                        }
                        Value::Set(Rc::new(s))
                    }
                    Some(b'"') => {
                        self.pos += 1;
                        let src = self.read_raw_string()?;
                        let re = crate::core::compile_regex(&src)?;
                        Value::Regex(Rc::new(re))
                    }
                    Some(b'_') => {
                        self.pos += 1;
                        self.read_req()?;
                        return self.read();
                    }
                    Some(b'\'') => {
                        self.pos += 1;
                        let f = self.read_req()?;
                        Value::list(vec![Value::sym("var"), f])
                    }
                    Some(b'(') => {
                        // #(...) with %, %1, %2, %&
                        let at = self.pos - 1;
                        self.pos += 1;
                        let body = Value::list(self.read_until(b')')?);
                        let f = anon_fn(body).or_else(|e| self.fail(e))?;
                        if let Value::List(l) = &f
                            && let Some(b) = l.as_slice().get(2)
                        {
                            self.note(b, at);
                        }
                        self.note(&f, at);
                        f
                    }
                    other => {
                        return self.fail(format!(
                            "unsupported dispatch #{:?}",
                            other.map(|c| c as char)
                        ));
                    }
                }
            }
            b'\\' => {
                self.pos += 1;
                let start = self.pos;
                // The source is a &str, so a char starts here unless the
                // input ended.
                let width = match self.peek() {
                    Some(b) if b < 0x80 => 1,
                    Some(b) if b >= 0xf0 => 4,
                    Some(b) if b >= 0xe0 => 3,
                    _ => 2,
                };
                let Some(first) = self
                    .s
                    .get(start..start + width)
                    .and_then(|c| std::str::from_utf8(c).ok())
                    .and_then(|t| t.chars().next())
                else {
                    return self.fail("EOF while reading a character".to_string());
                };
                self.pos += first.len_utf8();
                if first.is_ascii_alphanumeric() {
                    while let Some(c) = self.peek() {
                        if c.is_ascii_alphanumeric() {
                            self.pos += 1;
                        } else {
                            break;
                        }
                    }
                }
                let tok = self.since(start);
                let ch = match tok {
                    "newline" => "\n".to_string(),
                    "space" => " ".to_string(),
                    "tab" => "\t".to_string(),
                    t if t.len() > first.len_utf8() => {
                        return self.fail(format!("unsupported char literal \\{t}"));
                    }
                    _ => first.to_string(),
                };
                // Characters are one-char strings in this runtime.
                Value::str(&ch)
            }
            _ => self.read_atom()?,
        };
        Ok(Some(v))
    }

    /// The text from `start` to here. Both are at an ASCII character's edge in
    /// a text that was a `&str`, so it is never cut inside a character.
    fn since(&self, start: usize) -> &str {
        let read = self.s.get(start..self.pos).unwrap_or_default();
        std::str::from_utf8(read).unwrap_or_default()
    }

    fn note(&mut self, v: &Value, at: usize) {
        if let Value::List(l) = v {
            self.lists.push((Rc::as_ptr(&l.items) as usize, at));
        }
    }

    /// The line and column (1-based, columns in chars) of a byte offset.
    pub fn line_col(&self, at: usize) -> (u32, u32) {
        let before = self.s.get(..at).unwrap_or(self.s);
        let line = before.iter().filter(|&&c| c == b'\n').count() as u32 + 1;
        let last = before.rsplit(|&c| c == b'\n').next().unwrap_or_default();
        let col = String::from_utf8_lossy(last).chars().count() as u32 + 1;
        (line, col)
    }

    /// An error message with the current line and column.
    fn fail<T>(&self, msg: impl std::fmt::Display) -> R<T> {
        let (line, col) = self.line_col(self.pos);
        Err(format!("{line}:{col}: {msg}"))
    }

    fn read_req(&mut self) -> R<Value> {
        self.read()?
            .ok_or_else(|| "unexpected end of input".to_string())
    }

    fn read_until(&mut self, close: u8) -> R<Vec<Value>> {
        let mut out = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                None => return self.fail(format!("missing '{}'", close as char)),
                Some(c) if c == close => {
                    self.pos += 1;
                    return Ok(out);
                }
                _ => out.push(self.read_req()?),
            }
        }
    }

    fn read_raw_string(&mut self) -> R<String> {
        let start = self.pos;
        loop {
            match self.peek() {
                None => return self.fail("unterminated regex"),
                Some(b'\\') => self.pos += 2,
                Some(b'"') => {
                    let s = self.since(start).to_string();
                    self.pos += 1;
                    return Ok(s);
                }
                _ => self.pos += 1,
            }
        }
    }

    fn read_string(&mut self) -> R<String> {
        let mut out = Vec::new();
        loop {
            match self.peek() {
                None => return self.fail("unterminated string"),
                Some(b'"') => {
                    self.pos += 1;
                    return String::from_utf8(out).map_err(|e| e.to_string());
                }
                Some(b'\\') => {
                    self.pos += 1;
                    let c = self.peek().ok_or("bad escape")?;
                    self.pos += 1;
                    match c {
                        b'n' => out.push(b'\n'),
                        b't' => out.push(b'\t'),
                        b'r' => out.push(b'\r'),
                        b'"' => out.push(b'"'),
                        b'\\' => out.push(b'\\'),
                        // JSON's other escapes: serde_json writes \b and \f for
                        // those control characters (found by fuzzing plugin.yaml).
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'/' => out.push(b'/'),
                        b'u' => {
                            let ch = unicode_escape(self.s, self.pos).ok_or("bad \\u escape")?;
                            self.pos += 4;
                            let mut b = [0; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut b).as_bytes());
                        }
                        other => {
                            return self.fail(format!("unsupported escape \\{}", other as char));
                        }
                    }
                }
                Some(c) => {
                    out.push(c);
                    self.pos += 1;
                }
            }
        }
    }

    fn read_atom(&mut self) -> R<Value> {
        let start = self.pos;
        while let Some(c) = self.peek() {
            if c.is_ascii_whitespace() || b"()[]{}\",;".contains(&c) {
                break;
            }
            self.pos += 1;
        }
        Ok(parse_atom(self.since(start)))
    }
}

/// The character of a `\\u` escape whose four hex digits start at `pos`:
/// `None` when fewer than four bytes are left, one isn't a hex digit, or the
/// value is a lone surrogate. Never panics, for any bytes and any `pos` (Kani
/// proves it, and that it reads digits as `u32::from_str_radix` does: proofs
/// below).
fn unicode_escape(s: &[u8], pos: usize) -> Option<char> {
    let digits = s.get(pos..pos.checked_add(4)?)?;
    let mut n = 0u32;
    for &d in digits {
        n = n * 16 + (d as char).to_digit(16)?;
    }
    char::from_u32(n)
}

fn parse_atom(tok: &str) -> Value {
    match tok {
        "nil" => return Value::Nil,
        "true" => return Value::Bool(true),
        "false" => return Value::Bool(false),
        _ => {}
    }
    if let Some(k) = tok.strip_prefix(':') {
        return Value::kw(k.trim_start_matches(':'));
    }
    let digits = tok.strip_prefix(['-', '+']).unwrap_or(tok);
    let numeric = digits.starts_with(|c: char| c.is_ascii_digit());
    if numeric {
        let t = tok.trim_end_matches('N').trim_end_matches('M');
        if let Ok(i) = t.parse::<i64>() {
            return Value::Int(i);
        }
        if let Some(h) = t.strip_prefix("0x")
            && let Ok(i) = i64::from_str_radix(h, 16)
        {
            return Value::Int(i);
        }
        if let Some((n, d)) = t.split_once('/')
            && let (Ok(n), Ok(d)) = (n.parse::<f64>(), d.parse::<f64>())
        {
            return Value::Float(n / d);
        }
        if let Ok(f) = t.parse::<f64>() {
            return Value::Float(f);
        }
    }
    // YS writes namespaces as a::b::c/name in places; Clojure uses dots.
    if tok.contains("::") {
        return Value::sym(&tok.replace("::", "."));
    }
    Value::sym(tok)
}

/// The highest `%N` of a `#(...)`, as in Clojure.
const MAX_ANON_ARGS: usize = 20;

/// #(... % %2 ...) to (fn [%1 %2 & %&] ...)
fn anon_fn(body: Value) -> R<Value> {
    fn walk(v: &Value, max: &mut usize, rest: &mut bool) -> Value {
        match v {
            Value::Sym(s) if s.starts_with('%') => {
                let name = s.strip_prefix('%').unwrap_or_default();
                if name.is_empty() {
                    *max = (*max).max(1);
                    return Value::sym("%1");
                }
                if name == "&" {
                    *rest = true;
                } else if let Ok(n) = name.parse::<usize>() {
                    *max = (*max).max(n);
                }
                v.clone()
            }
            Value::List(l) => {
                Value::list(l.as_slice().iter().map(|x| walk(x, max, rest)).collect())
            }
            Value::Vec(x) => Value::vec(x.iter().map(|x| walk(x, max, rest)).collect()),
            other => other.clone(),
        }
    }
    let (mut max, mut rest) = (0, false);
    let body = walk(&body, &mut max, &mut rest);
    if max > MAX_ANON_ARGS {
        return Err(format!("#(...) takes at most {MAX_ANON_ARGS} arguments, not %{max}"));
    }
    let mut params: Vec<Value> = (1..=max).map(|i| Value::sym(&format!("%{i}"))).collect();
    if rest {
        params.push(Value::sym("&"));
        params.push(Value::sym("%&"));
    }
    Ok(Value::list(vec![Value::sym("fn"), Value::vec(params), body]))
}

pub fn read_all(src: &str) -> R<Vec<Value>> {
    Ok(read_all_with_positions(src, 0)?.0)
}

/// `(list_items_ptr, clj_byte_offset)` pairs recorded while reading Clojure text.
pub type ListOffsets = Vec<(usize, usize)>;

/// Every form and the sorted `(list_ptr, byte_offset)` pairs for every `(` / `#(`.
pub fn read_all_with_offsets(src: &str) -> R<(Vec<Value>, ListOffsets)> {
    let mut r = Reader::new(src);
    let mut out = Vec::new();
    while let Some(v) = r.read()? {
        out.push(v);
    }
    let mut lists = std::mem::take(&mut r.lists);
    lists.sort_by_key(|(_, at)| *at);
    Ok((out, lists))
}

/// Every form, and where each list in them was read (file is the caller's
/// file number, kept in the positions).
pub fn read_all_with_positions(src: &str, file: u32) -> R<(Vec<Value>, Positions)> {
    let (out, lists) = read_all_with_offsets(src)?;
    // Byte offsets to lines and columns in one pass over the text (YS's
    // Clojure can be one very long line).
    let mut pos = Positions::with_capacity(lists.len());
    let mut bytes = src.bytes();
    let (mut i, mut line, mut col) = (0usize, 1u32, 1u32);
    for (id, at) in lists {
        while i < at
            && let Some(b) = bytes.next()
        {
            if b == b'\n' {
                line += 1;
                col = 1;
            } else if b & 0xC0 != 0x80 {
                col += 1;
            }
            i += 1;
        }
        pos.insert(id, (file, line, col));
    }
    Ok((out, pos))
}

/// Kani proofs (`cargo kani -p gay-ys`, `just kani`): for every input up
/// to a few bytes, string reading never panics.
#[cfg(kani)]
mod proofs {
    use super::*;

    /// A `\\u` escape anywhere in any bytes: `None` or a char, never a panic
    /// (the reader used to slice past the end on a short one).
    #[kani::proof]
    #[kani::unwind(6)]
    fn unicode_escape_never_panics() {
        let bytes: [u8; 6] = kani::any();
        let len: usize = kani::any();
        kani::assume(len <= bytes.len());
        let _ = unicode_escape(&bytes[..len], kani::any());
    }

    /// Four hex digits read as the number they spell, like
    /// `u32::from_str_radix(_, 16)`, and anything else (a sign, a space, a
    /// non-ASCII byte) is refused.
    #[kani::proof]
    #[kani::unwind(6)]
    fn unicode_escape_reads_hex() {
        let bytes: [u8; 4] = kani::any();
        let hex = |b: u8| b.is_ascii_hexdigit();
        let value = |b: u8| match b {
            b'0'..=b'9' => (b - b'0') as u32,
            b'a'..=b'f' => (b - b'a' + 10) as u32,
            _ => (b - b'A' + 10) as u32,
        };
        let got = unicode_escape(&bytes, 0);
        if bytes.iter().all(|b| hex(*b)) {
            let n = bytes.iter().fold(0, |n, b| n * 16 + value(*b));
            assert_eq!(got, char::from_u32(n));
        } else {
            assert!(got.is_none());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every escape serde_json writes reads back (plugin.yaml text goes
    /// through serde_json into the line after the prelude).
    #[test]
    fn json_escapes_read_back() {
        let s = "a\u{8}b\u{c}c/d\"\\\n\t\r\u{1}";
        let json = serde_json::to_string(s).unwrap();
        let v = read_all(&json).unwrap();
        assert!(matches!(&v[..], [Value::Str(got)] if &**got == s), "{json}: {v:?}");
        let v = read_all("\"a\\/b\"").unwrap();
        assert!(matches!(&v[..], [Value::Str(got)] if &**got == "a/b"));
    }

    /// Text cut short or wrong anywhere is an error or a value, never a panic.
    #[test]
    fn broken_text_is_an_error() {
        for text in ["#\"a\\", "\"\\u12", "\\", "\\\u{e9}", "#(", "{:a", "'", "%", "+", "-", "#\"\\\u{e9}\"", "{:a 1 :b}"] {
            for end in (0..=text.len()).filter(|i| text.is_char_boundary(*i)) {
                let _ = read_all_with_positions(&text[..end], 0);
            }
        }
        assert!(read_all("#(+ % %20)").is_ok());
        let e = read_all("#(+ % %21)").unwrap_err();
        assert_eq!(e, "1:11: #(...) takes at most 20 arguments, not %21");
    }
}
