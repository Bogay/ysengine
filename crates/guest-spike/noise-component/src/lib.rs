//! SPIKE: the noise plugin as a component. `fbm` is all numbers, so the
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

wit_bindgen::generate!({ world: "noise", path: "wit" });

struct Noise;

impl Guest for Noise {
    fn fbm(x: f64, y: f64, octaves: i32) -> f64 {
        let (mut sum, mut amp, mut freq) = (0.0, 0.5, 1.0);
        for _ in 0..octaves {
            sum += amp * value(x * freq, y * freq);
            amp *= 0.5;
            freq *= 2.0;
        }
        sum
    }

    fn call(index: u32, args: Vec<u8>) -> Vec<u8> {
        let out = match (index, decode_all(&args)) {
            (0, Some(Val::Vec(a))) => centroid(a.first().unwrap_or(&Val::Nil)),
            _ => Val::Map(vec![(Val::Str("error".into()), Val::Str("bad call".into()))]),
        };
        let mut b = Vec::new();
        encode(&out, &mut b);
        b
    }
}

export!(Noise);
