//! The values a WebAssembly plugin and GAY Engine pass each other, and
//! their bytes. YS data is a tree (maps of vectors of maps...), so a call
//! that takes or gives data crosses into the plugin's memory as bytes in
//! this format; a function of numbers only doesn't need it. No
//! dependencies and `no_std`, so a plugin crate uses it too.
//!
//! Format: one tag byte, then
//! - `0` nil, `1` false, `2` true
//! - `3` int: 8 bytes little-endian i64
//! - `4` float: 8 bytes little-endian f64 bits
//! - `5` string: u32 length + UTF-8
//! - `6` keyword: as a string (comes back to YS as a keyword)
//! - `7` vector: u32 count + items
//! - `8` map: u32 count + key, value pairs (in the map's order)
//! - `9` bytes: u32 length + them. YS has no such value: it is a stored file, in
//!   or out, of gay-server's `plugin-file` (docs/server.md, "WebAssembly plugins")
//!
//! A function's answer (what `gay_call` gives back) is one more byte in
//! front: `0` and the value, or `1` and an error message as a string
//! ([`encode_answer`], [`decode_answer`]).
//!
//! A plugin written in Rust gets the rest from [`plugin!`]: `gay_alloc`,
//! `gay_exports` and `gay_call` for its functions of data (docs/plugins.md,
//! "WebAssembly plugins").
//!
//! Vectors and maps nest at most [`MAX_DEPTH`] deep: bytes that go deeper
//! don't decode, so a plugin can't overflow the engine's stack.

#![no_std]
extern crate alloc;
use alloc::string::String;
use alloc::vec::Vec;

/// A value as plain data: what YS gives a plugin and gets back.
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
    /// A file's (gay-server's `plugin-file` only).
    Bytes(Vec<u8>),
}

impl Val {
    /// A number as a float.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Val::Int(i) => Some(*i as f64),
            Val::Float(f) => Some(*f),
            _ => None,
        }
    }
    /// A number as an int (a float is cut toward zero).
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Val::Int(i) => Some(*i),
            Val::Float(f) => Some(*f as i64),
            _ => None,
        }
    }
    /// The value under string or keyword `key` of a map.
    pub fn get(&self, key: &str) -> Option<&Val> {
        match self {
            Val::Map(m) => m.iter().find(|(k, _)| matches!(k, Val::Str(s) | Val::Kw(s) if s == key)).map(|(_, v)| v),
            _ => None,
        }
    }
}

/// Append `v`'s bytes to `out`.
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
        Val::Bytes(b) => {
            out.push(9);
            out.extend_from_slice(&(b.len() as u32).to_le_bytes());
            out.extend_from_slice(b);
        }
    }
}

/// How deep vectors and maps may nest in bytes that [`decode`] reads.
pub const MAX_DEPTH: usize = 256;

/// Read one value from the front of `b`; the rest after it. None when the
/// bytes aren't one value (or nest deeper than [`MAX_DEPTH`]).
pub fn decode(b: &[u8]) -> Option<(Val, &[u8])> {
    decode_at(b, 0)
}

fn decode_at(b: &[u8], depth: usize) -> Option<(Val, &[u8])> {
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
        9 => {
            let (n, b) = u32_at(b)?;
            let (x, rest) = b.split_at_checked(n)?;
            (Val::Bytes(x.to_vec()), rest)
        }
        7 | 8 if depth >= MAX_DEPTH => return None,
        7 => {
            let (n, mut b) = u32_at(b)?;
            let mut xs = Vec::with_capacity(n.min(b.len()));
            for _ in 0..n {
                let (x, r) = decode_at(b, depth + 1)?;
                xs.push(x);
                b = r;
            }
            (Val::Vec(xs), b)
        }
        8 => {
            let (n, mut b) = u32_at(b)?;
            let mut kv = Vec::with_capacity(n.min(b.len() / 2));
            for _ in 0..n {
                let (k, r) = decode_at(b, depth + 1)?;
                let (x, r) = decode_at(r, depth + 1)?;
                kv.push((k, x));
                b = r;
            }
            (Val::Map(kv), b)
        }
        _ => return None,
    })
}

/// Append a function's answer: the value, or an error message.
pub fn encode_answer(answer: Result<&Val, &str>, out: &mut Vec<u8>) {
    match answer {
        Ok(v) => {
            out.push(0);
            encode(v, out);
        }
        Err(msg) => {
            out.push(1);
            encode(&Val::Str(String::from(msg)), out);
        }
    }
}

/// Read a whole buffer as a function's answer. None when it isn't one.
pub fn decode_answer(b: &[u8]) -> Option<Result<Val, String>> {
    match b.split_first()? {
        (0, v) => Some(Ok(decode_all(v)?)),
        (1, m) => match decode_all(m)? {
            Val::Str(s) => Some(Err(s)),
            _ => None,
        },
        _ => None,
    }
}

/// Gives a plugin crate the three functions the engine calls a module's
/// functions of data through: `gay_alloc`, `gay_exports` and `gay_call`.
/// Name each function, `fn(&[Val]) -> Result<Val, String>` (its arguments,
/// and its answer or an error message):
///
/// ```ignore
/// use gay_guest_abi::Val;
///
/// fn centroid(args: &[Val]) -> Result<Val, String> { ... }
/// fn hull(args: &[Val]) -> Result<Val, String> { ... }
///
/// gay_guest_abi::plugin!(centroid, hull);
/// ```
///
/// Functions of numbers only don't need it: write them as
/// `#[unsafe(no_mangle)] pub extern "C" fn fbm(x: f64, y: f64, octaves: i32) -> f64`.
#[macro_export]
macro_rules! plugin {
    ($($f:ident),* $(,)?) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn gay_alloc(len: i32) -> i32 {
            $crate::__rt::alloc(len)
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn gay_exports() -> i64 {
            $crate::__rt::names(&[$(stringify!($f)),*])
        }

        #[unsafe(no_mangle)]
        pub extern "C" fn gay_call(index: i32, ptr: i32, len: i32) -> i64 {
            let fns: &[$crate::__rt::Fn] = &[$($f),*];
            $crate::__rt::call(fns.get(index as usize).copied(), ptr, len)
        }
    };
}

/// What [`plugin!`] expands to calls (not for plugins' own code).
#[doc(hidden)]
pub mod __rt {
    use super::{Val, decode_all, encode_answer};
    use alloc::string::String;
    use alloc::vec::Vec;
    use core::cell::UnsafeCell;

    /// A plugin's function of data.
    pub type Fn = fn(&[Val]) -> Result<Val, String>;

    /// The last answer's bytes, which the engine reads before it calls again.
    struct Out(UnsafeCell<Vec<u8>>);
    // A WebAssembly module runs on one thread.
    unsafe impl Sync for Out {}
    static OUT: Out = Out(UnsafeCell::new(Vec::new()));

    /// `len` bytes for the engine to write the arguments into; `call`
    /// takes them back.
    pub fn alloc(len: i32) -> i32 {
        let mut v = Vec::<u8>::with_capacity(len.max(0) as usize);
        let p = v.as_mut_ptr();
        core::mem::forget(v);
        p as usize as i32
    }

    /// Put bytes in OUT (`write` gets it cleared); where they are.
    fn out(write: impl FnOnce(&mut Vec<u8>)) -> i64 {
        // SAFETY: one thread, and no reference to OUT outlives this call.
        let out = unsafe { &mut *OUT.0.get() };
        out.clear();
        write(out);
        ((out.as_ptr() as usize as u32 as i64) << 32) | out.len() as i64
    }

    fn give(answer: Result<&Val, &str>) -> i64 {
        out(|o| encode_answer(answer, o))
    }

    /// The function names, for `gay_exports`: a plain list (no answer byte).
    pub fn names(names: &[&str]) -> i64 {
        out(|o| super::encode(&Val::Vec(names.iter().map(|n| Val::Str(String::from(*n))).collect()), o))
    }

    /// Call `f` with the arguments at `ptr` (from `alloc`), for `gay_call`.
    pub fn call(f: Option<Fn>, ptr: i32, len: i32) -> i64 {
        // SAFETY: the engine wrote `len` bytes where `alloc(len)` said.
        let bytes = unsafe { Vec::from_raw_parts(ptr as usize as *mut u8, len.max(0) as usize, len.max(0) as usize) };
        let Some(f) = f else { return give(Err("no such function")) };
        // Each copy of the arguments goes as soon as the next one is made: a
        // file in them may be a quarter of the module's memory.
        let args = decode_all(&bytes);
        drop(bytes);
        match args {
            Some(Val::Vec(args)) => {
                let answer = f(&args);
                drop(args);
                give(answer.as_ref().map_err(String::as_str))
            }
            _ => give(Err("arguments that aren't a list")),
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    fn s(x: &str) -> Val {
        Val::Str(x.into())
    }

    #[test]
    fn every_kind_comes_back_the_same() {
        let v = Val::Vec(vec![
            Val::Nil,
            Val::Bool(false),
            Val::Bool(true),
            Val::Int(-1 << 60),
            Val::Float(-0.0),
            Val::Float(f64::NAN),
            s("héllo"),
            Val::Kw("k".into()),
            Val::Bytes(vec![0, 255]),
            Val::Map(vec![(s("b"), Val::Int(1)), (Val::Kw("a".into()), Val::Vec(vec![]))]),
        ]);
        let mut b = Vec::new();
        encode(&v, &mut b);
        let back = decode_all(&b).unwrap();
        // NaN != NaN: compare the bits.
        let mut again = Vec::new();
        encode(&back, &mut again);
        assert_eq!(b, again);
        assert_eq!(back.get("x"), None);
        let Val::Vec(xs) = back else { panic!() };
        assert_eq!(xs[9].get("a"), Some(&Val::Vec(vec![])));
        assert_eq!(xs[9].get("b").and_then(Val::as_i64), Some(1));
    }

    #[test]
    fn bad_bytes_dont_decode() {
        assert_eq!(decode_all(&[]), None);
        assert_eq!(decode_all(&[9]), None);
        assert_eq!(decode_all(&[9, 2, 0, 0, 0, 1]), None, "fewer bytes than it says");
        assert_eq!(decode_all(&[10]), None);
        assert_eq!(decode_all(&[0, 0]), None, "something after the value");
        assert_eq!(decode_all(&[3, 1, 2]), None, "short int");
        assert_eq!(decode_all(&[5, 255, 255, 255, 255, b'a']), None, "string longer than the bytes");
        assert_eq!(decode_all(&[5, 1, 0, 0, 0, 0xff]), None, "not UTF-8");
        assert_eq!(decode_all(&[7, 255, 255, 255, 255]), None, "huge count, no items");
    }

    #[test]
    fn answers_carry_a_value_or_an_error() {
        let mut b = Vec::new();
        encode_answer(Ok(&Val::Int(7)), &mut b);
        assert_eq!(decode_answer(&b), Some(Ok(Val::Int(7))));
        b.clear();
        encode_answer(Err("no"), &mut b);
        assert_eq!(decode_answer(&b), Some(Err("no".into())));
        assert_eq!(decode_answer(&[2, 0]), None);
        assert_eq!(decode_answer(&[1, 0]), None, "an error must be a string");
    }

    #[test]
    fn nesting_is_capped() {
        let nest = |n: usize| {
            let mut b = Vec::new();
            for _ in 0..n {
                b.extend_from_slice(&[7, 1, 0, 0, 0]);
            }
            b.push(0);
            b
        };
        assert!(decode_all(&nest(MAX_DEPTH)).is_some());
        assert_eq!(decode_all(&nest(MAX_DEPTH + 1)), None);
        assert_eq!(decode_all(&nest(100_000)), None);
    }
}
