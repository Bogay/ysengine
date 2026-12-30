//! A view packed into bytes, read in place through [`Node`].
//!
//! In the browser the view goes from the YS runtime to the renderer (both in
//! web/engine's wasm module) as these bytes instead of JSON text (ysc perf F1). crates/gay-ys-host/src/pack.rs writes
//! them; the page's code that reads a view in JS unpacks them through
//! web/engine's `unpackView`.
//!
//! A value is a tag byte and its body, little endian:
//!
//! | tag | value | body |
//! |---|---|---|
//! | 0 | null | none |
//! | 1, 2 | false, true | none |
//! | 3 | whole number | i64 |
//! | 4 | other number | f64 |
//! | 5 | string | u32 byte length, UTF-8 |
//! | 6 | list | u32 count, u32 byte length of the items, the items |
//! | 7 | map | u32 count, u32 byte length of the entries, then per entry the key (u32 byte length, UTF-8) and the value |
//!
//! It holds what the value's JSON would: keys are strings, and a value with no
//! JSON (a non-finite float, a function) is null.

use crate::node::Node;
use std::borrow::Cow;

pub const NULL: u8 = 0;
pub const FALSE: u8 = 1;
pub const TRUE: u8 = 2;
pub const INT: u8 = 3;
pub const FLOAT: u8 = 4;
pub const STR: u8 = 5;
pub const LIST: u8 = 6;
pub const MAP: u8 = 7;

/// One packed value: the bytes and where it starts. Bytes that end early or
/// carry an unknown tag read as null.
#[derive(Clone, Copy, Debug)]
pub struct Packed<'a> {
    buf: &'a [u8],
    at: usize,
}

fn u32_at(buf: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(buf.get(at..at + 4)?.try_into().ok()?) as usize)
}

fn str_at(buf: &[u8], at: usize) -> Option<(&str, usize)> {
    let n = u32_at(buf, at)?;
    let s = std::str::from_utf8(buf.get(at + 4..at + 4 + n)?).ok()?;
    Some((s, at + 4 + n))
}

impl<'a> Packed<'a> {
    /// The value packed in `buf`.
    pub fn new(buf: &'a [u8]) -> Packed<'a> {
        Packed { buf, at: 0 }
    }

    fn tag(self) -> u8 {
        self.buf.get(self.at).copied().unwrap_or(NULL)
    }

    /// Where the value after this one starts.
    fn end(self) -> usize {
        let a = self.at;
        match self.tag() {
            INT | FLOAT => a + 9,
            STR => (a + 5).saturating_add(u32_at(self.buf, a + 1).unwrap_or(0)),
            LIST | MAP => (a + 9).saturating_add(u32_at(self.buf, a + 5).unwrap_or(0)),
            _ => a + 1,
        }
        .min(self.buf.len())
    }

    /// (count, where the first item or entry starts, where they end). In broken bytes the
    /// count is at most the bytes that are there, so it is safe to make room for.
    fn body(self) -> Option<(usize, usize, usize)> {
        let n = u32_at(self.buf, self.at + 1)?;
        let len = u32_at(self.buf, self.at + 5)?;
        let (at, end) = (self.at + 9, (self.at + 9).saturating_add(len).min(self.buf.len()));
        Some((n.min(end - at), at, end))
    }

    fn num_bytes(self) -> Option<[u8; 8]> {
        self.buf.get(self.at + 1..self.at + 9)?.try_into().ok()
    }
}

/// A packed list's items.
#[derive(Clone)]
pub struct Items<'a> {
    buf: &'a [u8],
    at: usize,
    end: usize,
    left: usize,
}

impl<'a> Iterator for Items<'a> {
    type Item = Packed<'a>;
    fn next(&mut self) -> Option<Packed<'a>> {
        if self.left == 0 || self.at >= self.end {
            return None;
        }
        let p = Packed { buf: self.buf, at: self.at };
        self.at = p.end();
        self.left -= 1;
        Some(p)
    }
}

/// A packed map's entries.
#[derive(Clone)]
pub struct Entries<'a> {
    buf: &'a [u8],
    at: usize,
    end: usize,
    left: usize,
}

impl<'a> Iterator for Entries<'a> {
    type Item = (Cow<'a, str>, Packed<'a>);
    fn next(&mut self) -> Option<Self::Item> {
        if self.left == 0 || self.at >= self.end {
            return None;
        }
        let (k, v) = str_at(self.buf, self.at)?;
        let p = Packed { buf: self.buf, at: v };
        self.at = p.end();
        self.left -= 1;
        Some((Cow::Borrowed(k), p))
    }
}

impl<'a> Node<'a> for Packed<'a> {
    type Items = Items<'a>;
    type Entries = Entries<'a>;

    fn get(self, k: &str) -> Option<Self> {
        // Compared as bytes: a command is asked for dozens of keys, and most of them
        // differ in length already.
        let mut it = self.entries()?;
        while it.left > 0 && it.at < it.end {
            let v = it.at + 4 + u32_at(it.buf, it.at)?;
            let p = Packed { buf: self.buf, at: v };
            if it.buf.get(it.at + 4..v)? == k.as_bytes() {
                return Some(p);
            }
            it.at = p.end();
            it.left -= 1;
        }
        None
    }
    fn as_str(self) -> Option<&'a str> {
        (self.tag() == STR).then(|| str_at(self.buf, self.at + 1).map(|(s, _)| s)).flatten()
    }
    fn as_f64(self) -> Option<f64> {
        match self.tag() {
            INT => Some(i64::from_le_bytes(self.num_bytes()?) as f64),
            FLOAT => Some(f64::from_le_bytes(self.num_bytes()?)),
            _ => None,
        }
    }
    fn as_u64(self) -> Option<u64> {
        match self.tag() {
            INT => u64::try_from(i64::from_le_bytes(self.num_bytes()?)).ok(),
            _ => None,
        }
    }
    fn as_bool(self) -> Option<bool> {
        match self.tag() {
            FALSE => Some(false),
            TRUE => Some(true),
            _ => None,
        }
    }
    fn is_null(self) -> bool {
        !matches!(self.tag(), FALSE | TRUE | INT | FLOAT | STR | LIST | MAP)
    }
    fn items(self) -> Option<Items<'a>> {
        if self.tag() != LIST {
            return None;
        }
        let (left, at, end) = self.body()?;
        Some(Items { buf: self.buf, at, end, left })
    }
    fn len(self) -> Option<usize> {
        if self.tag() != LIST {
            return None;
        }
        self.body().map(|(n, _, _)| n)
    }
    /// Every number takes nine bytes, so a list of `n` items in `9 n` bytes has them at
    /// known places; any other tag there is a list of something else.
    fn numbers(self) -> Option<Vec<f32>> {
        if self.tag() != LIST {
            return None;
        }
        let (n, at, end) = self.body()?;
        let (items, rest) = self.buf.get(at..end)?.as_chunks::<9>();
        if items.len() != n || !rest.is_empty() {
            return None;
        }
        let mut out = Vec::with_capacity(n);
        for &[tag, a, b, c, d, e, f, g, h] in items {
            let bytes = [a, b, c, d, e, f, g, h];
            out.push(match tag {
                FLOAT => f64::from_le_bytes(bytes) as f32,
                INT => i64::from_le_bytes(bytes) as f64 as f32,
                _ => return None,
            });
        }
        Some(out)
    }
    fn entries(self) -> Option<Entries<'a>> {
        if self.tag() != MAP {
            return None;
        }
        let (left, at, end) = self.body()?;
        Some(Entries { buf: self.buf, at, end, left })
    }
    fn to_json(self) -> serde_json::Value {
        use serde_json::Value;
        match self.tag() {
            FALSE => Value::Bool(false),
            TRUE => Value::Bool(true),
            INT => self.num_bytes().map_or(Value::Null, |b| Value::from(i64::from_le_bytes(b))),
            FLOAT => self.as_f64().and_then(serde_json::Number::from_f64).map_or(Value::Null, Value::Number),
            STR => self.as_str().map_or(Value::Null, Value::from),
            LIST => Value::Array(self.items().into_iter().flatten().map(Packed::to_json).collect()),
            MAP => Value::Object(self.entries().into_iter().flatten().map(|(k, v)| (k.into_owned(), v.to_json())).collect()),
            _ => Value::Null,
        }
    }
}

/// The commands of a packed view: a list's items, nothing for null, else the
/// one command (as the engine reads a view).
pub fn commands(buf: &[u8]) -> Items<'_> {
    let root = Packed::new(buf);
    match root.items() {
        Some(it) => it,
        None if root.is_null() => Items { buf, at: 0, end: 0, left: 0 },
        None => Items { buf, at: 0, end: root.end(), left: 1 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads all of a value, in every way a command is read.
    fn read(p: Packed, depth: usize) {
        if depth > 8 {
            return;
        }
        let _ = (p.as_str(), p.as_f64(), p.as_u64(), p.get("ab"), p.get(""));
        if let Some(n) = p.numbers() {
            assert_eq!(n.len(), p.len().unwrap());
        }
        assert!(p.len().unwrap_or(0) <= p.buf.len());
        p.items().into_iter().flatten().for_each(|x| read(x, depth + 1));
        p.entries().into_iter().flatten().for_each(|(_, x)| read(x, depth + 1));
    }

    #[test]
    fn broken_bytes_are_read_without_a_panic() {
        // [{"ab": [1 2.5]} "x"], each length and count right.
        let mut numbers = vec![LIST, 2, 0, 0, 0, 18, 0, 0, 0, INT];
        numbers.extend(1i64.to_le_bytes());
        numbers.push(FLOAT);
        numbers.extend(2.5f64.to_le_bytes());
        let mut good = vec![LIST, 2, 0, 0, 0, 48, 0, 0, 0, MAP, 1, 0, 0, 0, 33, 0, 0, 0, 2, 0, 0, 0, b'a', b'b'];
        good.extend(&numbers);
        good.extend([STR, 1, 0, 0, 0, b'x']);
        let list = |b| Packed::new(b).at(0).and_then(|m| m.get("ab")).and_then(Packed::numbers);
        assert_eq!(list(&good), Some(vec![1.0, 2.5]));
        for cut in 0..good.len() {
            read(Packed::new(&good[..cut]), 0);
            for byte in [0, 1, 3, 4, 5, 6, 7, 9, 127, 255] {
                let mut bad = good.clone();
                bad[cut] = byte;
                read(Packed::new(&bad), 0);
                // A length of up to 4 GB.
                bad[cut..].iter_mut().take(4).for_each(|b| *b = byte);
                read(Packed::new(&bad), 0);
            }
        }
    }
}
