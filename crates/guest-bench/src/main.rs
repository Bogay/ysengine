//! SPIKE bench (2026-12-05): Lua (piccolo) and WebAssembly (wasmi) plugin
//! functions against the same code in YS (ysc) and in Rust (a native).
//! `cargo run --release -p guest-bench` (build crates/guest-spike/noise
//! for wasm32-unknown-unknown first).
#![allow(clippy::disallowed_methods)]

#[global_allocator]
static GLOBAL: ysc::mem::Counting<std::alloc::System> = ysc::mem::Counting(std::alloc::System);

use std::rc::Rc;
use std::time::Instant;
use ysc::Runtime;
use ysc::eval::{Function, R};
use ysc::value::Value;

const LUA: &str = include_str!("../plugins/noise.lua");
const CLJ: &str = include_str!("../plugins/noise.clj");
const WASM: &[u8] = include_bytes!("../../guest-spike/noise/target/wasm32-unknown-unknown/release/noise_guest.wasm");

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
    let (a, b, c, d) = (hash(ix, iy), hash(ix + 1, iy), hash(ix, iy + 1), hash(ix + 1, iy + 1));
    let top = a + (b - a) * sx;
    let bot = c + (d - c) * sx;
    top + (bot - top) * sy
}
fn fbm(x: f64, y: f64, o: i64) -> f64 {
    let (mut s, mut a, mut f) = (0.0, 0.5, 1.0);
    for _ in 0..o {
        s += a * value(x * f, y * f);
        a *= 0.5;
        f *= 2.0;
    }
    s
}
fn num(v: &Value) -> f64 {
    match v {
        Value::Int(i) => *i as f64,
        Value::Float(f) => *f,
        _ => 0.0,
    }
}
fn rs_fbm(args: &[Value]) -> R<Value> {
    Ok(Value::Float(fbm(num(&args[0]), num(&args[1]), num(&args[2]) as i64)))
}

fn time<T>(what: &str, n: u64, f: impl FnOnce() -> T) -> (T, f64) {
    let t = Instant::now();
    let r = f();
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    if n > 1 {
        println!("{what:<44} {ms:>9.2} ms   {:>8.3} us/call", ms * 1000.0 / n as f64);
    } else {
        println!("{what:<44} {ms:>9.3} ms");
    }
    (r, ms)
}

fn main() {
    let mut rt = Runtime::new();
    rt.load(CLJ).unwrap();
    rt.define("clojure.core/rs-fbm", Value::Fn(Rc::new(Function::Native("rs-fbm", rs_fbm, 3))));
    rt.load("(defn bench [f n o] (loop [i 0 acc 0.0] (if (< i n) (recur (inc i) (+ acc (f (* i 0.37) (* i 0.11) o))) acc)))").unwrap();
    rt.load("(defn bench-c [f n pts] (loop [i 0 acc 0.0] (if (< i n) (recur (inc i) (+ acc (get (f pts) \"x\"))) acc)))").unwrap();
    rt.load("(def pts (vec (for [i (range 1000)] {\"x\" (* i 0.5) \"y\" (* i 0.25)})))").unwrap();

    println!("== startup");
    time("lua: new VM + compile + run chunk", 1, || gay_lua::load("noise", LUA, &["fbm"]).unwrap());
    let ((), _) = time("lua: install into ysc", 1, || {
        gay_lua::install(&mut rt, "lua", LUA, &["fbm", "centroid", "spin", "hog", "leak", "keys", "sin"], None).unwrap();
    });
    let (engine, _) = time("wasm: wasmi Engine", 1, gay_wasm::engine);
    time("wasm: compile + instantiate (20 KB module)", 1, || gay_wasm::load(&engine, "noise", WASM, &["fbm"]).unwrap());
    time("wasm: install into ysc", 1, || {
        gay_wasm::install(&mut rt, &engine, "wasm", WASM, &["fbm", "centroid"], None).unwrap();
    });

    for (octaves, n) in [(0i64, 200_000u64), (4, 100_000), (16, 20_000)] {
        println!("== fbm, {octaves} octaves, {n} calls from a YS loop");
        let mut sums = Vec::new();
        for f in ["ys-fbm", "rs-fbm", "lua-fbm", "wasm-fbm"] {
            let (v, _) = time(f, n, || rt.load(&format!("(bench {f} {n} {octaves})")).unwrap());
            sums.push((f, num(&v)));
        }
        let (rust, _) = time("rust loop, no ysc", n, || (0..n).map(|i| fbm(i as f64 * 0.37, i as f64 * 0.11, octaves)).sum::<f64>());
        for (f, s) in &sums {
            if s.to_bits() != rust.to_bits() {
                println!("   !! {f} sum {s} differs from Rust {rust}");
            }
        }
    }

    println!("== centroid of 1000 points (maps), 1000 calls");
    for f in ["ys-centroid", "lua-centroid", "wasm-centroid"] {
        let (v, _) = time(f, 1000, || rt.load(&format!("(bench-c {f} 1000 pts)")).unwrap());
        println!("   = {}", ysc::value::pr_str(&v));
    }

    println!("== limits and rules");
    let t = Instant::now();
    let r = ysc::eval::with_time_limit(300.0, || rt.load("(lua-spin)"));
    println!("lua endless loop under a 300 ms limit: {:?} after {:.0} ms", r.err().map(|e| e.to_string()), t.elapsed().as_secs_f64() * 1000.0);
    ysc::mem::set_limit(Some(ysc::mem::live() + (200 << 20)));
    let t = Instant::now();
    let r = ysc::eval::with_time_limit(20_000.0, || rt.load("(lua-hog)"));
    println!("lua memory hog under live+200 MB: {:?} after {:.0} ms", r.err().map(|e| e.to_string()), t.elapsed().as_secs_f64() * 1000.0);
    ysc::mem::set_limit(None);
    println!("lua global write: {:?}", rt.load("(lua-leak 3)").err().map(|e| e.to_string()));
    println!("lua map out (keys sorted): {}", ysc::value::pr_str(&rt.load("(lua-keys 5)").unwrap()));
    let v = rt.load("(lua-sin 0.5)").unwrap();
    println!("lua math.sin(0.5) via libm: {:?} (bits {:x}), libm {:x}", v, num(&v).to_bits(), ysc_sin(0.5).to_bits());
    println!("lua take a fn: {:?}", rt.load("(lua-centroid inc)").err().map(|e| e.to_string()));
}

fn ysc_sin(x: f64) -> f64 {
    let mut rt = Runtime::new();
    num(&rt.load(&format!("(Math/sin {x})")).unwrap_or(Value::Float(f64::NAN)))
}
