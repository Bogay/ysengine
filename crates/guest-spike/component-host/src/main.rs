//! SPIKE: a WebAssembly *component* (WIT world gay:plugin/noise) on
//! wasmtime, called from ysc through gay-guest. Desktop only: wasmtime
//! compiles to machine code and doesn't build for wasm32.
#![allow(clippy::disallowed_methods)]

use gay_guest::{Export, Guest};
use gay_guest_abi::{Val, decode_all, encode};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;
use wasmtime::component::{Component, Linker};
use wasmtime::{Config, Engine, Store};
use ysc::Runtime;
use ysc::eval::{R, err};
use ysc::value::Value;

wasmtime::component::bindgen!({ world: "noise", path: "../noise-component/wit" });

const WASM: &[u8] = include_bytes!("../../noise-component/target/noise.component.wasm");
const FUEL_PER_SLICE: u64 = 1 << 30;

struct Comp {
    st: RefCell<(Store<()>, Noise)>,
}

fn num(v: &Value) -> f64 {
    match v {
        Value::Int(i) => *i as f64,
        Value::Float(f) => *f,
        _ => 0.0,
    }
}

impl Guest for Comp {
    fn call(&self, index: usize, args: &[Value]) -> R<Value> {
        let mut st = self.st.borrow_mut();
        let (store, noise) = &mut *st;
        store.set_fuel(FUEL_PER_SLICE).ok();
        match index {
            0 => noise
                .call_fbm(&mut *store, num(&args[0]), num(&args[1]), num(&args[2]) as i32)
                .map(Value::Float)
                .or_else(|e| err(e.to_string())),
            _ => {
                let vals = Val::Vec(args.iter().map(gay_guest::to_val).collect::<R<_>>()?);
                let mut buf = Vec::new();
                encode(&vals, &mut buf);
                let out = noise.call_call(&mut *store, 0, &buf).or_else(|e| err(e.to_string()))?;
                Ok(gay_guest::from_val(decode_all(&out).unwrap_or(Val::Nil)))
            }
        }
    }
}

fn main() {
    let t = Instant::now();
    let mut cfg = Config::new();
    cfg.consume_fuel(true);
    // Same answers as wasmi and the browser: NaNs made canonical.
    cfg.cranelift_nan_canonicalization(true);
    let engine = Engine::new(&cfg).unwrap();
    println!("wasmtime Engine                              {:>8.3} ms", t.elapsed().as_secs_f64() * 1000.0);
    let t = Instant::now();
    let comp = Component::new(&engine, WASM).unwrap();
    println!("compile component ({} KB, cranelift)         {:>8.3} ms", WASM.len() / 1024, t.elapsed().as_secs_f64() * 1000.0);
    let t = Instant::now();
    let pre = comp.serialize().unwrap();
    println!("  (precompiled: {} KB; serialize {:.3} ms)", pre.len() / 1024, t.elapsed().as_secs_f64() * 1000.0);
    let t = Instant::now();
    let comp2 = unsafe { Component::deserialize(&engine, &pre) }.unwrap();
    println!("load precompiled component                   {:>8.3} ms", t.elapsed().as_secs_f64() * 1000.0);
    let _ = comp;
    let t = Instant::now();
    let linker = Linker::<()>::new(&engine);
    let mut store = Store::new(&engine, ());
    store.set_fuel(u64::MAX / 2).unwrap();
    let noise = Noise::instantiate(&mut store, &comp2, &linker).unwrap();
    println!("instantiate                                  {:>8.3} ms", t.elapsed().as_secs_f64() * 1000.0);

    let mut rt = Runtime::new();
    let ex = [
        Export { name: "comp-fbm".into(), args: "x y o".into(), min_args: 3, doc: String::new() },
        Export { name: "comp-centroid".into(), args: "pts".into(), min_args: 1, doc: String::new() },
    ];
    gay_guest::install(&mut rt, &ex, Rc::new(Comp { st: RefCell::new((store, noise)) }), None);
    rt.load("(defn bench [f n o] (loop [i 0 acc 0.0] (if (< i n) (recur (inc i) (+ acc (f (* i 0.37) (* i 0.11) o))) acc)))").unwrap();
    rt.load("(defn bench-c [f n pts] (loop [i 0 acc 0.0] (if (< i n) (recur (inc i) (+ acc (get (f pts) \"x\"))) acc)))").unwrap();
    rt.load("(def pts (vec (for [i (range 1000)] {\"x\" (* i 0.5) \"y\" (* i 0.25)})))").unwrap();
    for (o, n) in [(0, 200_000u64), (4, 100_000), (16, 20_000)] {
        let t = Instant::now();
        let v = rt.load(&format!("(bench comp-fbm {n} {o})")).unwrap();
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        let rust: f64 = (0..n).map(|i| fbm(i as f64 * 0.37, i as f64 * 0.11, o)).sum();
        println!("comp-fbm {o:>2} octaves {n:>6} calls             {ms:>9.2} ms {:>8.3} us/call  same bits as Rust: {}", ms * 1000.0 / n as f64, num(&v).to_bits() == rust.to_bits());
    }
    let t = Instant::now();
    rt.load("(bench-c comp-centroid 1000 pts)").unwrap();
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    println!("comp-centroid 1000 pts x1000                 {ms:>9.2} ms {:>8.3} us/call", ms);
}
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
