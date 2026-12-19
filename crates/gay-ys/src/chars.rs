//! Character indexes into strings. YS indexes strings by character, Rust by
//! byte: these find the byte offsets without copying the text (ASCII text,
//! most code and data, directly; other text walked only up to the index).
//! `subs` used to collect the whole string into a `Vec<char>` per call, so a
//! text area's per-row `subs` cost the size of the whole file.

use crate::eval::{R, err};
use crate::value::Value;

/// The byte offset of character `i` of `s` (`s.len()` for `i` == its
/// character count), or None past the end.
pub(crate) fn char_byte(s: &str, i: usize) -> Option<usize> {
    if s.is_ascii() {
        return (i <= s.len()).then_some(i);
    }
    match s.char_indices().nth(i) {
        Some((b, _)) => Some(b),
        None => (s.chars().count() == i).then_some(s.len()),
    }
}

/// `(subs s start)` and `(subs s start end)`, by character.
pub(crate) fn subs(a: &[Value]) -> R<Value> {
    let Value::Str(s) = &a[0] else {
        return err("subs takes a string");
    };
    let st = crate::core::int(&a[1])?;
    let e = if a.len() > 2 { Some(crate::core::int(&a[2])?) } else { None };
    let range = || -> Option<(usize, usize)> {
        let st = usize::try_from(st).ok()?;
        let bs = char_byte(s, st)?;
        let be = match e {
            Some(e) => bs + char_byte(&s[bs..], usize::try_from(e).ok()?.checked_sub(st)?)?,
            None => s.len(),
        };
        Some((bs, be))
    };
    match range() {
        Some((bs, be)) => Ok(Value::str(&s[bs..be])),
        None => err("subs index out of range"),
    }
}
