//! SPIKE (WASM component / Lua plugin spike, 2026-12-05).
//!
//! The values a guest plugin and the engine pass each other, and their
//! bytes. YS data is a tree (maps of vectors of maps...), and WIT has no
//! recursive types, so a call that takes or gives data crosses the
//! boundary as bytes in this format. Numbers-only functions don't need it.
//!
//! Format: one tag byte, then
//! - `0` nil, `1` false, `2` true
//! - `3` int: 8 bytes little-endian i64
//! - `4` float: 8 bytes little-endian f64 bits
//! - `5` string: u32 length + UTF-8
//! - `6` keyword: as a string (comes back to YS as a keyword)
//! - `7` vector: u32 count + items
//! - `8` map: u32 count + key, value pairs (in the map's order)

#![no_std]
extern crate alloc;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Nil,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Kw(String),
    Vec(Vec<Val>),
    Map(Vec<(Val, Val)>),
}

impl Val {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Val::Int(i) => Some(*i as f64),
            Val::Float(f) => Some(*f),
            _ => None,
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Val::Int(i) => Some(*i),
            Val::Float(f) => Some(*f as i64),
            _ => None,
        }
    }
    pub fn get(&self, key: &str) -> Option<&Val> {
        match self {
            Val::Map(m) => m.iter().find(|(k, _)| matches!(k, Val::Str(s) | Val::Kw(s) if s == key)).map(|(_, v)| v),
            _ => None,
        }
    }
}

pub fn encode(v: &Val, out: &mut Vec<u8>) {
    match v {
        Val::Nil => out.push(0),
        Val::Bool(b) => out.push(if *b { 2 } else { 1 }),
        Val::Int(i) => {
            out.push(3);
            out.extend_from_slice(&i.to_le_bytes());
        }
        Val::Float(f) => {
            out.push(4);
            out.extend_from_slice(&f.to_bits().to_le_bytes());
        }
        Val::Str(s) | Val::Kw(s) => {
            out.push(if matches!(v, Val::Str(_)) { 5 } else { 6 });
            out.extend_from_slice(&(s.len() as u32).to_le_bytes());
            out.extend_from_slice(s.as_bytes());
        }
        Val::Vec(xs) => {
            out.push(7);
            out.extend_from_slice(&(xs.len() as u32).to_le_bytes());
            for x in xs {
                encode(x, out);
            }
        }
        Val::Map(kv) => {
            out.push(8);
            out.extend_from_slice(&(kv.len() as u32).to_le_bytes());
            for (k, x) in kv {
                encode(k, out);
                encode(x, out);
            }
        }
    }
}

/// Read one value from the front of `b`; the rest after it.
pub fn decode(b: &[u8]) -> Option<(Val, &[u8])> {
    let (&tag, b) = b.split_first()?;
    Some(match tag {
        0 => (Val::Nil, b),
        1 => (Val::Bool(false), b),
        2 => (Val::Bool(true), b),
        3 | 4 => {
            let (n, rest) = b.split_at_checked(8)?;
            let bits = u64::from_le_bytes(n.try_into().ok()?);
            (if tag == 3 { Val::Int(bits as i64) } else { Val::Float(f64::from_bits(bits)) }, rest)
        }
        5 | 6 => {
            let (n, b) = u32_at(b)?;
            let (s, rest) = b.split_at_checked(n)?;
            let s = String::from(core::str::from_utf8(s).ok()?);
            (if tag == 5 { Val::Str(s) } else { Val::Kw(s) }, rest)
        }
        7 => {
            let (n, mut b) = u32_at(b)?;
            let mut xs = Vec::with_capacity(n.min(b.len()));
            for _ in 0..n {
                let (x, r) = decode(b)?;
                xs.push(x);
                b = r;
            }
            (Val::Vec(xs), b)
        }
        8 => {
            let (n, mut b) = u32_at(b)?;
            let mut kv = Vec::with_capacity(n.min(b.len() / 2));
            for _ in 0..n {
                let (k, r) = decode(b)?;
                let (x, r) = decode(r)?;
                kv.push((k, x));
                b = r;
            }
            (Val::Map(kv), b)
        }
        _ => return None,
    })
}

fn u32_at(b: &[u8]) -> Option<(usize, &[u8])> {
    let (n, rest) = b.split_at_checked(4)?;
    Some((u32::from_le_bytes(n.try_into().ok()?) as usize, rest))
}

/// A whole buffer as one value (nothing may follow it).
pub fn decode_all(b: &[u8]) -> Option<Val> {
    match decode(b)? {
        (v, []) => Some(v),
        _ => None,
    }
}
