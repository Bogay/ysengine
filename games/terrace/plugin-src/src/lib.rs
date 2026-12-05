//! terra: a GAY Engine plugin in Rust, built to a WebAssembly module
//! (`kind: wasm`, docs/plugins.md "WebAssembly plugins").
//!
//! - `fbm(x, y, octaves)`: fractal value noise in 0..1. Numbers in, a number
//!   out, so the engine calls it straight: YS `terra-fbm`.
//! - `hull(points)`: the convex hull of a list of `{x y}` maps, as a list
//!   of them going round. It takes YS data, so it goes through
//!   `gay_guest_abi::plugin!`: YS `terra-hull`.
//!
//! Both are pure: the same arguments always give the same answer, which
//! rollback and time travel need (`gay-engine test` checks it).
//!
//! It uses std: on wasm32-unknown-unknown that imports nothing, which the
//! engine requires of a module (it can't reach files, the clock or
//! randomness anyway).

use gay_guest_abi::Val;

/// A hash of a lattice point, in 0..1.
fn hash(ix: i64, iy: i64) -> f64 {
    let h = (ix.wrapping_mul(1619) + iy.wrapping_mul(31337)) & 0x3ff;
    let h = (h * (h * h * 60493 + 19990303) + 1376312589) & 0x7fffffff;
    h as f64 / 2147483647.0
}

/// Smoothly blended value noise at (x, y).
fn value(x: f64, y: f64) -> f64 {
    let (ix, iy) = (x.floor(), y.floor());
    let (fx, fy) = (x - ix, y - iy);
    let (sx, sy) = (fx * fx * (3.0 - 2.0 * fx), fy * fy * (3.0 - 2.0 * fy));
    let (ix, iy) = (ix as i64, iy as i64);
    let top = hash(ix, iy) + (hash(ix + 1, iy) - hash(ix, iy)) * sx;
    let bot = hash(ix, iy + 1) + (hash(ix + 1, iy + 1) - hash(ix, iy + 1)) * sx;
    top + (bot - top) * sy
}

/// Fractal noise: `octaves` layers of value noise, each twice as fine and
/// half as strong, scaled back to 0..1.
#[unsafe(no_mangle)]
pub extern "C" fn fbm(x: f64, y: f64, octaves: i32) -> f64 {
    let (mut sum, mut amp, mut freq, mut total) = (0.0, 0.5, 1.0, 0.0);
    for _ in 0..octaves.clamp(0, 16) {
        sum += amp * value(x * freq, y * freq);
        total += amp;
        amp *= 0.5;
        freq *= 2.0;
    }
    if total > 0.0 { sum / total } else { 0.0 }
}

/// The convex hull of `points` (a list of maps with `x` and `y`), counter-
/// clockwise from the lowest-leftmost point (Andrew's monotone chain).
fn hull(args: &[Val]) -> Result<Val, String> {
    let Some(Val::Vec(points)) = args.first() else {
        return Err(String::from("hull wants a list of points, like [{x: 1, y: 2} ...]"));
    };
    let mut ps: Vec<(f64, f64)> = Vec::with_capacity(points.len());
    for p in points {
        match (p.get("x").and_then(Val::as_f64), p.get("y").and_then(Val::as_f64)) {
            (Some(x), Some(y)) => ps.push((x, y)),
            _ => return Err(String::from("hull: each point needs a number x and y")),
        }
    }
    ps.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    ps.dedup();
    if ps.len() < 3 {
        return Ok(Val::Vec(ps.into_iter().map(point).collect()));
    }
    let cross = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut out: Vec<(f64, f64)> = Vec::with_capacity(ps.len() * 2);
    for pass in 0..2 {
        let start = out.len();
        let it: &mut dyn Iterator<Item = &(f64, f64)> = if pass == 0 { &mut ps.iter() } else { &mut ps.iter().rev() };
        for &p in it {
            while out.len() >= start + 2 && cross(out[out.len() - 2], out[out.len() - 1], p) <= 0.0 {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
    }
    Ok(Val::Vec(out.into_iter().map(point).collect()))
}

fn point((x, y): (f64, f64)) -> Val {
    Val::Map(vec![(Val::Str("x".into()), Val::Float(x)), (Val::Str("y".into()), Val::Float(y))])
}

gay_guest_abi::plugin!(hull);
