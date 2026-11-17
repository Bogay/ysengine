//! A reader for the Clojure text YS compiles to.

use crate::value::{Map, Set, Value};
use std::rc::Rc;

pub struct Reader<'a> {
    s: &'a [u8],
    pub pos: usize,
}

type R<T> = Result<T, String>;

impl<'a> Reader<'a> {
    pub fn new(s: &'a str) -> Self {
        Reader { s: s.as_bytes(), pos: 0 }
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
        let Some(c) = self.peek() else { return Ok(None) };
        let v = match c {
            b'(' => {
                self.pos += 1;
                Value::list(self.read_until(b')')?)
            }
            b'[' => {
                self.pos += 1;
                Value::vec(self.read_until(b']')?)
            }
            b'{' => {
                self.pos += 1;
                let items = self.read_until(b'}')?;
                let mut m = Map::default();
                for kv in items.chunks(2) {
                    m.insert(kv[0].clone(), kv.get(1).cloned().unwrap_or(Value::Nil));
                }
                Value::map(m)
            }
            b')' | b']' | b'}' => return Err(format!("unexpected '{}' at {}", c as char, self.pos)),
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
                        let re = regex::Regex::new(&src).map_err(|e| format!("bad regex {src:?}: {e}"))?;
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
                        self.pos += 1;
                        let body = Value::list(self.read_until(b')')?);
                        anon_fn(body)
                    }
                    other => return Err(format!("unsupported dispatch #{:?}", other.map(|c| c as char))),
                }
            }
            b'\\' => {
                self.pos += 1;
                let start = self.pos;
                self.pos += 1;
                while let Some(c) = self.peek() {
                    if c.is_ascii_alphanumeric() {
                        self.pos += 1;
                    } else {
                        break;
                    }
                }
                let tok = std::str::from_utf8(&self.s[start..self.pos]).unwrap();
                let ch = match tok {
                    "newline" => "\n".to_string(),
                    "space" => " ".to_string(),
                    "tab" => "\t".to_string(),
                    t => {
                        // a single (maybe multibyte) char
                        let mut it = std::str::from_utf8(&self.s[start..]).unwrap().chars();
                        let c = it.next().unwrap();
                        self.pos = start + c.len_utf8();
                        if t.len() > 1 && c.is_ascii_alphanumeric() && t.chars().count() > 1 {
                            return Err(format!("unsupported char literal \\{t}"));
                        }
                        c.to_string()
                    }
                };
                // Characters are one-char strings in this runtime.
                Value::str(&ch)
            }
            _ => self.read_atom()?,
        };
        Ok(Some(v))
    }

    fn read_req(&mut self) -> R<Value> {
        self.read()?.ok_or_else(|| "unexpected end of input".to_string())
    }

    fn read_until(&mut self, close: u8) -> R<Vec<Value>> {
        let mut out = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                None => return Err(format!("missing '{}'", close as char)),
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
                None => return Err("unterminated regex".into()),
                Some(b'\\') => self.pos += 2,
                Some(b'"') => {
                    let s = std::str::from_utf8(&self.s[start..self.pos]).unwrap().to_string();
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
                None => return Err("unterminated string".into()),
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
                        b'u' => {
                            let hex = std::str::from_utf8(&self.s[self.pos..self.pos + 4]).unwrap();
                            self.pos += 4;
                            let ch = char::from_u32(u32::from_str_radix(hex, 16).map_err(|e| e.to_string())?)
                                .ok_or("bad \\u escape")?;
                            let mut b = [0; 4];
                            out.extend_from_slice(ch.encode_utf8(&mut b).as_bytes());
                        }
                        other => return Err(format!("unsupported escape \\{}", other as char)),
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
        let tok = std::str::from_utf8(&self.s[start..self.pos]).unwrap();
        Ok(parse_atom(tok))
    }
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
    let b = tok.as_bytes();
    let numeric = b[0].is_ascii_digit() || (b.len() > 1 && (b[0] == b'-' || b[0] == b'+') && b[1].is_ascii_digit());
    if numeric {
        let t = tok.trim_end_matches('N').trim_end_matches('M');
        if let Ok(i) = t.parse::<i64>() {
            return Value::Int(i);
        }
        if let Some(h) = t.strip_prefix("0x") {
            if let Ok(i) = i64::from_str_radix(h, 16) {
                return Value::Int(i);
            }
        }
        if let Some((n, d)) = t.split_once('/') {
            if let (Ok(n), Ok(d)) = (n.parse::<f64>(), d.parse::<f64>()) {
                return Value::Float(n / d);
            }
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

/// #(... % %2 ...) to (fn [%1 %2 & %&] ...)
fn anon_fn(body: Value) -> Value {
    fn walk(v: &Value, max: &mut usize, rest: &mut bool) -> Value {
        match v {
            Value::Sym(s) if s.starts_with('%') => {
                let name = &s[1..];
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
            Value::List(l) => Value::list(l.as_slice().iter().map(|x| walk(x, max, rest)).collect()),
            Value::Vec(x) => Value::vec(x.iter().map(|x| walk(x, max, rest)).collect()),
            other => other.clone(),
        }
    }
    let (mut max, mut rest) = (0, false);
    let body = walk(&body, &mut max, &mut rest);
    let mut params: Vec<Value> = (1..=max).map(|i| Value::sym(&format!("%{i}"))).collect();
    if rest {
        params.push(Value::sym("&"));
        params.push(Value::sym("%&"));
    }
    Value::list(vec![Value::sym("fn"), Value::vec(params), body])
}

pub fn read_all(src: &str) -> R<Vec<Value>> {
    let mut r = Reader::new(src);
    let mut out = Vec::new();
    while let Some(v) = r.read()? {
        out.push(v);
    }
    Ok(out)
}
