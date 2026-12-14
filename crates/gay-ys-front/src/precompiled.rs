//! Sources compiled ahead of time, so [`compile_blocks_mapped`] skips the
//! stages for them. The engine's prelude is ~700 KB of YS that every game
//! load, hot reload and lint compiles again: a build script compiles it once
//! ([`encode`]) and the engine hands the bytes to [`register`] at start.
//!
//! An entry answers only a source of the same length and 64-bit FNV-1a hash
//! as the one it was compiled from (the bytes carry both, so the browser's
//! module needn't hold the source text too): a changed or differently
//! wrapped source just compiles as usual.
//!
//! [`compile_blocks_mapped`]: crate::compile_blocks_mapped

use std::sync::{Arc, Mutex, OnceLock};

use crate::{Mark, MappedBlock, Span};

struct Entry {
    len: u64,
    hash: u64,
    encoded: &'static [u8],
    decoded: OnceLock<Option<Arc<Vec<MappedBlock>>>>,
}

static ENTRIES: Mutex<Vec<Arc<Entry>>> = Mutex::new(Vec::new());

/// Answer the source [`encode`] was given with the blocks it wrote. Empty
/// bytes register nothing; a source registered twice keeps the first.
pub fn register(encoded: &'static [u8]) {
    let mut r = Reader { bytes: encoded, at: 0 };
    let (Some(len), Some(hash)) = (r.u64(), r.u64()) else { return };
    let mut entries = ENTRIES.lock().unwrap_or_else(|e| e.into_inner());
    if entries.iter().any(|e| e.len == len && e.hash == hash) {
        return;
    }
    entries.push(Arc::new(Entry { len, hash, encoded: &encoded[16..], decoded: OnceLock::new() }));
}

/// The registered blocks for `src`, if any.
pub(crate) fn lookup(src: &str) -> Option<Vec<MappedBlock>> {
    let entry = {
        let entries = ENTRIES.lock().unwrap_or_else(|e| e.into_inner());
        if !entries.iter().any(|e| e.len == src.len() as u64) {
            return None;
        }
        let hash = fnv1a(src.as_bytes());
        entries.iter().find(|e| e.len == src.len() as u64 && e.hash == hash).cloned()?
    };
    let blocks = entry.decoded.get_or_init(|| decode_blocks(entry.encoded).map(Arc::new)).as_ref()?;
    Some(blocks.as_ref().clone())
}

/// `src`'s blocks (compiled from it by this front end) as bytes for
/// [`register`]: the source's length and hash, then LEB128 numbers, span
/// offsets as deltas.
pub fn encode(src: &str, blocks: &[MappedBlock]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(src.len() as u64).to_le_bytes());
    out.extend_from_slice(&fnv1a(src.as_bytes()).to_le_bytes());
    out.extend_from_slice(&encode_blocks(blocks));
    out
}

/// Whether `encoded` is for `src` and holds what compiling `src` gives now
/// (a test that the engine's built-in bytes match its sources).
pub fn matches(encoded: &[u8], src: &str) -> bool {
    let mut r = Reader { bytes: encoded, at: 0 };
    r.u64() == Some(src.len() as u64)
        && r.u64() == Some(fnv1a(src.as_bytes()))
        && decode(encoded).is_some_and(|b| crate::compile::compile_uncached(src).is_ok_and(|c| c == b))
}

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}

fn encode_blocks(blocks: &[MappedBlock]) -> Vec<u8> {
    let mut out = Vec::new();
    put(&mut out, blocks.len() as u32);
    for b in blocks {
        put(&mut out, b.code.len() as u32);
        out.extend_from_slice(b.code.as_bytes());
        put(&mut out, b.line);
        put(&mut out, b.spans.len() as u32);
        let mut last = 0;
        for &(off, sp) in &b.spans {
            // Offsets come in order; one that doesn't is written whole.
            let (flag, n) = if off >= last { (0, off - last) } else { (1, off) };
            put(&mut out, n << 1 | flag);
            last = off;
            for m in [sp.start, sp.end] {
                put(&mut out, m.line);
                put(&mut out, m.column);
                put(&mut out, m.index);
            }
        }
    }
    out
}

/// [`encode`]'s bytes as blocks again; None if they don't read as such.
pub fn decode(bytes: &[u8]) -> Option<Vec<MappedBlock>> {
    decode_blocks(bytes.get(16..)?)
}

fn decode_blocks(bytes: &[u8]) -> Option<Vec<MappedBlock>> {
    let mut r = Reader { bytes, at: 0 };
    let n = r.num()?;
    let mut blocks = Vec::with_capacity(n as usize);
    for _ in 0..n {
        let len = r.num()? as usize;
        let code = std::str::from_utf8(bytes.get(r.at..r.at.checked_add(len)?)?).ok()?.to_string();
        r.at += len;
        let line = r.num()?;
        let count = r.num()?;
        let mut spans = Vec::with_capacity(count as usize);
        let mut last = 0u32;
        for _ in 0..count {
            let v = r.num()?;
            let off = if v & 1 == 0 { last.checked_add(v >> 1)? } else { v >> 1 };
            last = off;
            let mut mark = || Some(Mark { line: r.num()?, column: r.num()?, index: r.num()? });
            let start = mark()?;
            let end = mark()?;
            spans.push((off, Span { start, end }));
        }
        blocks.push(MappedBlock { code, line, spans });
    }
    (r.at == bytes.len()).then_some(blocks)
}

fn put(out: &mut Vec<u8>, mut n: u32) {
    loop {
        let b = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn u64(&mut self) -> Option<u64> {
        let b = self.bytes.get(self.at..self.at + 8)?;
        self.at += 8;
        Some(u64::from_le_bytes(b.try_into().ok()?))
    }

    fn num(&mut self) -> Option<u32> {
        let mut n: u32 = 0;
        for shift in (0..35).step_by(7) {
            let b = *self.bytes.get(self.at)?;
            self.at += 1;
            n |= u32::from(b & 0x7f).checked_shl(shift)?;
            if b & 0x80 == 0 {
                return Some(n);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_come_back_as_encoded_and_answer_only_their_source() {
        let src: &'static str = "!ys-0\ndefn f(x): x + 1\nsay: f(2)\n--- !data\na: 1\n";
        let blocks = crate::compile_blocks_mapped(src).unwrap();
        let bytes = encode(src, &blocks);
        assert_eq!(decode(&bytes), Some(blocks.clone()));
        assert_eq!(decode(&bytes[..bytes.len() - 1]), None);
        assert!(matches(&bytes, src));
        assert!(!matches(&bytes, &src.replace("a: 1", "a: 2")));
        register(&[]);
        // A wrong entry for the source shows it is the entry that answers.
        let other = crate::compile_blocks_mapped("!ys-0\nsay: 1\n").unwrap();
        register(Box::leak(encode(src, &other).into_boxed_slice()));
        assert_eq!(crate::compile_blocks_mapped(src).unwrap(), other);
        let near = "!ys-0\ndefn f(x): x + 1\nsay: f(2)\n--- !data\na: 2\n";
        assert_ne!(crate::compile_blocks_mapped(near).unwrap(), other);
    }
}
