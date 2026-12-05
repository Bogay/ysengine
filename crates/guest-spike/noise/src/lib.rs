//! SPIKE: a WebAssembly plugin for gay-wasm. `fbm` is all numbers, so the
//! engine calls it straight; `centroid` takes data, so it goes through
//! `gay_call` and the gay-guest-abi bytes.

use gay_guest_abi::{Val, decode_all, encode};

fn hash(ix: i64, iy: i64) -> f64 {
    let h = (ix * 1619 + iy * 31337) & 0x3ff;
    let h = (h * (h * h * 60493 + 19990303) + 1376312589) & 0x7fffffff;
    h as f64 / 2147483647.0
}

fn value(x: f64, y: f64) -> f64 {
    let (ix, iy) = (x.floor(), y.floor());
    let (fx, fy) = (x - ix, y - iy);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let (ix, iy) = (ix as i64, iy as i64);
    let a = hash(ix, iy);
    let b = hash(ix + 1, iy);
    let c = hash(ix, iy + 1);
    let d = hash(ix + 1, iy + 1);
    let top = a + (b - a) * sx;
    let bot = c + (d - c) * sx;
    top + (bot - top) * sy
}

#[unsafe(no_mangle)]
pub extern "C" fn fbm(x: f64, y: f64, octaves: i32) -> f64 {
    let (mut sum, mut amp, mut freq) = (0.0, 0.5, 1.0);
    for _ in 0..octaves {
        sum += amp * value(x * freq, y * freq);
        amp *= 0.5;
        freq *= 2.0;
    }
    sum
}

fn centroid(points: &Val) -> Val {
    let Val::Vec(ps) = points else { return Val::Map(vec![(Val::Str("error".into()), Val::Str("points: want a list".into()))]) };
    let (mut sx, mut sy) = (0.0, 0.0);
    for p in ps {
        sx += p.get("x").and_then(Val::as_f64).unwrap_or(0.0);
        sy += p.get("y").and_then(Val::as_f64).unwrap_or(0.0);
    }
    let n = ps.len().max(1) as f64;
    Val::Map(vec![
        (Val::Str("x".into()), Val::Float(sx / n)),
        (Val::Str("y".into()), Val::Float(sy / n)),
        (Val::Str("n".into()), Val::Int(ps.len() as i64)),
    ])
}

static mut OUT: Vec<u8> = Vec::new();

fn give(v: &Val) -> i64 {
    #[allow(static_mut_refs)]
    let out = unsafe { &mut OUT };
    out.clear();
    encode(v, out);
    ((out.as_ptr() as i64) << 32) | out.len() as i64
}

#[unsafe(no_mangle)]
pub extern "C" fn gay_alloc(len: i32) -> i32 {
    let mut v = vec![0u8; len as usize];
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn gay_exports() -> i64 {
    give(&Val::Vec(vec![Val::Str("centroid".into())]))
}

#[unsafe(no_mangle)]
pub extern "C" fn gay_call(index: i32, ptr: i32, len: i32) -> i64 {
    let bytes = unsafe { Vec::from_raw_parts(ptr as *mut u8, len as usize, len as usize) };
    let args = match decode_all(&bytes) {
        Some(Val::Vec(a)) => a,
        _ => return give(&Val::Map(vec![(Val::Str("error".into()), Val::Str("bad arguments".into()))])),
    };
    let out = match index {
        0 => centroid(args.first().unwrap_or(&Val::Nil)),
        _ => Val::Map(vec![(Val::Str("error".into()), Val::Str("no such function".into()))]),
    };
    give(&out)
}
