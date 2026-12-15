//! Pack a ysc value into the bytes the browser's renderer reads in place
//! (the format is in crates/gay-render/src/packed.rs). It holds what `gay_ys::value::to_json`
//! would make of the value, without building JSON: strings, keywords and
//! symbols are strings, vectors, lists and sets are lists, map keys are
//! strings (others printed), and what has no JSON is null.

use gay_ys::value::{print, Value};

const NULL: u8 = 0;
const FALSE: u8 = 1;
const TRUE: u8 = 2;
const INT: u8 = 3;
const FLOAT: u8 = 4;
const STR: u8 = 5;
const LIST: u8 = 6;
const MAP: u8 = 7;

/// Append `v`, packed, to `out`.
pub fn pack(v: &Value, out: &mut Vec<u8>) {
    match v {
        Value::Nil => out.push(NULL),
        Value::Bool(false) => out.push(FALSE),
        Value::Bool(true) => out.push(TRUE),
        Value::Int(i) => {
            out.push(INT);
            out.extend_from_slice(&i.to_le_bytes());
        }
        Value::Float(f) if f.is_finite() => {
            out.push(FLOAT);
            out.extend_from_slice(&f.to_le_bytes());
        }
        Value::Str(s) | Value::Kw(s) | Value::Sym(s) => {
            out.push(STR);
            string(s, out);
        }
        Value::Vec(x) => list(x.len(), x.iter(), out),
        Value::List(l) => list(l.as_slice().len(), l.as_slice().iter(), out),
        Value::Set(s) => list(s.len(), s.iter(), out),
        Value::Map(m) => {
            out.push(MAP);
            let head = out.len();
            out.extend_from_slice(&[0; 8]);
            for (k, v) in m.iter() {
                match k {
                    Value::Str(s) | Value::Kw(s) | Value::Sym(s) => string(s, out),
                    other => {
                        let mut s = String::new();
                        print(other, false, &mut s);
                        string(&s, out);
                    }
                }
                pack(v, out);
            }
            close(out, head, m.len());
        }
        _ => out.push(NULL),
    }
}

fn string(s: &str, out: &mut Vec<u8>) {
    out.extend_from_slice(&(s.len() as u32).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn list<'a>(n: usize, items: impl Iterator<Item = &'a Value>, out: &mut Vec<u8>) {
    out.push(LIST);
    let head = out.len();
    out.extend_from_slice(&[0; 8]);
    for v in items {
        pack(v, out);
    }
    close(out, head, n);
}

/// Fill in the count and byte length of the list or map whose header is at `head`.
fn close(out: &mut [u8], head: usize, n: usize) {
    let len = (out.len() - head - 8) as u32;
    out[head..head + 4].copy_from_slice(&(n as u32).to_le_bytes());
    out[head + 4..head + 8].copy_from_slice(&len.to_le_bytes());
}
