// Ported from go-yaml (internal/goyamlparser in YAMLScript 0.3.7):
// Copyright 2006-2010 Kirill Simonov
// Copyright 2011-2019 Canonical Ltd
// Copyright 2025 The go-yaml Project Contributors
// SPDX-License-Identifier: Apache-2.0 AND MIT
// See NOTICE in this crate.

//! Character classes, as in go-yaml. Reads past the end see NUL, as go-yaml's
//! buffer does once the input is used up.

pub(super) fn at(b: &[u8], i: usize) -> u8 {
    b.get(i).copied().unwrap_or(0)
}

pub(super) fn is_alpha(b: &[u8], i: usize) -> bool {
    let c = at(b, i);
    c.is_ascii_alphanumeric() || c == b'_' || c == b'-'
}

pub(super) fn is_flow_indicator(b: &[u8], i: usize) -> bool {
    matches!(at(b, i), b'[' | b']' | b'{' | b'}' | b',')
}

pub(super) fn is_anchor_char(b: &[u8], i: usize) -> bool {
    is_printable(b, i)
        && !is_line_break(b, i)
        && !is_blank(b, i)
        && !is_bom(b, 0)
        && !is_flow_indicator(b, i)
        && at(b, i) <= 0x7F
}

pub(super) fn is_tag_uri_char(b: &[u8], i: usize, verbatim: bool) -> bool {
    if is_alpha(b, i) {
        return true;
    }
    match at(b, i) {
        b';' | b'/' | b'?' | b':' | b'@' | b'&' | b'=' | b'+' | b'$' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'('
        | b')' | b'%' => true,
        b',' | b'[' | b']' | b'{' | b'}' => verbatim,
        _ => false,
    }
}

pub(super) fn is_digit(b: &[u8], i: usize) -> bool {
    at(b, i).is_ascii_digit()
}

pub(super) fn is_hex(b: &[u8], i: usize) -> bool {
    at(b, i).is_ascii_hexdigit()
}

pub(super) fn as_hex(b: &[u8], i: usize) -> u32 {
    (at(b, i) as char).to_digit(16).unwrap_or(0)
}

fn is_printable(b: &[u8], i: usize) -> bool {
    let (c, c1, c2) = (at(b, i), at(b, i + 1), at(b, i + 2));
    c == 0x0A
        || (0x20..=0x7E).contains(&c)
        || (c == 0xC2 && c1 >= 0xA0)
        || (c > 0xC2 && c < 0xED)
        || (c == 0xED && c1 < 0xA0)
        || c == 0xEE
        || (c == 0xEF && !(c1 == 0xBB && c2 == 0xBF) && !(c1 == 0xBF && (c2 == 0xBE || c2 == 0xBF)))
}

pub(super) fn is_zero(b: &[u8], i: usize) -> bool {
    at(b, i) == 0
}

/// go-yaml's `isBOM(b, i)` ignores `i` and checks the start of its decode
/// buffer, so callers pass 0. The reader has already dropped a leading BOM,
/// so this is true only when the input starts with two BOMs; a BOM later in
/// the input is never skipped (go-yaml then rejects it as a stray character).
/// Past go-yaml's first buffer refill (about 1.5 KB) its buffer start moves,
/// which this port does not model.
pub(super) fn is_bom(b: &[u8], i: usize) -> bool {
    at(b, i) == 0xEF && at(b, i + 1) == 0xBB && at(b, i + 2) == 0xBF
}

pub(super) fn is_space(b: &[u8], i: usize) -> bool {
    at(b, i) == b' '
}

pub(super) fn is_tab(b: &[u8], i: usize) -> bool {
    at(b, i) == b'\t'
}

pub(super) fn is_blank(b: &[u8], i: usize) -> bool {
    matches!(at(b, i), b' ' | b'\t')
}

pub(super) fn is_line_break(b: &[u8], i: usize) -> bool {
    let (c, c1, c2) = (at(b, i), at(b, i + 1), at(b, i + 2));
    c == b'\r' || c == b'\n' || (c == 0xC2 && c1 == 0x85) || (c == 0xE2 && c1 == 0x80 && (c2 == 0xA8 || c2 == 0xA9))
}

pub(super) fn is_crlf(b: &[u8], i: usize) -> bool {
    at(b, i) == b'\r' && at(b, i + 1) == b'\n'
}

pub(super) fn is_break_or_zero(b: &[u8], i: usize) -> bool {
    is_line_break(b, i) || is_zero(b, i)
}

pub(super) fn is_blank_or_zero(b: &[u8], i: usize) -> bool {
    is_blank(b, i) || is_break_or_zero(b, i)
}

pub(super) fn is_end_of_scalar_in_flow(b: &[u8], i: usize) -> bool {
    match at(b, i) {
        b',' | b'[' | b']' | b'{' | b'}' => true,
        b':' => matches!(at(b, i + 1), b' ' | b',' | b']' | b'}'),
        _ => false,
    }
}

pub(super) fn width(c: u8) -> usize {
    if c & 0x80 == 0 {
        1
    } else if c & 0xE0 == 0xC0 {
        2
    } else if c & 0xF0 == 0xE0 {
        3
    } else if c & 0xF8 == 0xF0 {
        4
    } else {
        0
    }
}
