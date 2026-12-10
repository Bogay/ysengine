//! What the small vector form buys and costs: bytes for 10,000 small vectors
//! (counted by the allocator), then the time of `conj`, `nth`, `assoc`, `pop`
//! and building by `conj` on vectors of 3, 16, 32, 64 and 1000 items.
//!
//!   cargo run --release -p gay-ys --example vecbench
//!
//! Each timing is a loop of N calls inside YS, minus the same loop with an
//! empty body, so it is the operation's own cost plus the interpreter's call
//! overhead for it (the same before and after a change).

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

static LIVE: AtomicUsize = AtomicUsize::new(0);

struct Counting;
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        LIVE.fetch_add(l.size(), Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        LIVE.fetch_add(n, Relaxed);
        LIVE.fetch_sub(l.size(), Relaxed);
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

const LOOP: usize = 200_000;

fn main() {
    let mut rt = gay_ys::Runtime::new();
    println!("memory: 10,000 vectors, real bytes (allocator) and the engine's estimate");
    println!(
        "{:<28} {:>12} {:>12} {:>10}",
        "vectors", "real", "estimate", "per vector"
    );
    for (name, body) in [
        ("[x y z]", "[i i i]"),
        ("[x y]", "[i i]"),
        ("8 items", "[i i i i i i i i]"),
        ("16 items", "[i i i i i i i i i i i i i i i i]"),
        ("17 items", "[i i i i i i i i i i i i i i i i i]"),
        (
            "32 items",
            "[i i i i i i i i i i i i i i i i i i i i i i i i i i i i i i i i]",
        ),
        (
            "33 items",
            "[i i i i i i i i i i i i i i i i i i i i i i i i i i i i i i i i i]",
        ),
        ("empty", "[]"),
    ] {
        let id = name.replace(|c: char| !c.is_alphanumeric(), "");
        rt.load(&format!(
            "(defn mem-{id} [] (vec (for [i (range 10000)] {body})))"
        ))
        .unwrap();
        let before = LIVE.load(Relaxed);
        let v = rt.call(&format!("mem-{id}"), &[]).unwrap();
        let real = LIVE.load(Relaxed) - before;
        rt.define(&format!("m-{id}"), v);
        let est = rt.global_retained_bytes(&format!("m-{id}"));
        println!(
            "{name:<28} {real:>12} {est:>12} {:>10.0}",
            real as f64 / 10000.0
        );
    }

    println!();
    println!("speed: ns per operation (loop of {LOOP}, empty loop subtracted), best of 5");
    println!(
        "{:<14} {:>8} {:>8} {:>8} {:>8} {:>8}",
        "items", "conj", "nth", "assoc", "pop", "build"
    );
    rt.load(&format!(
        "(defn loop-empty [v] (loop [i 0] (if (< i {LOOP}) (recur (inc i)) i)))
         (defn loop-conj [v] (loop [i 0] (if (< i {LOOP}) (do (conj v i) (recur (inc i))) i)))
         (defn loop-nth [v] (let [k (dec (count v))] (loop [i 0] (if (< i {LOOP}) (do (nth v k) (recur (inc i))) i))))
         (defn loop-assoc [v] (let [k (quot (count v) 2)] (loop [i 0] (if (< i {LOOP}) (do (assoc v k i) (recur (inc i))) i))))
         (defn loop-pop [v] (loop [i 0] (if (< i {LOOP}) (do (pop v) (recur (inc i))) i)))
         (defn loop-build [n] (loop [i 0] (if (< i {LOOP}) (do (loop [v [] j 0] (if (< j n) (recur (conj v j) (inc j)) v)) (recur (+ i n))) i)))"
    ))
    .unwrap();
    for n in [3usize, 16, 32, 64, 1000] {
        let r = rt
            .call("range", &[gay_ys::value::Value::Int(n as i64)])
            .unwrap();
        let v = rt.call("vec", &[r]).unwrap();
        let time = |rt: &mut gay_ys::Runtime, f: &str, arg: &gay_ys::value::Value| {
            (0..5)
                .map(|_| {
                    let t = Instant::now();
                    rt.call(f, std::slice::from_ref(arg)).unwrap();
                    t.elapsed().as_secs_f64()
                })
                .fold(f64::MAX, f64::min)
        };
        let base = time(&mut rt, "loop-empty", &v);
        let per = |t: f64, iters: usize| ((t - base) * 1e9 / iters as f64).max(0.0);
        let conj = per(time(&mut rt, "loop-conj", &v), LOOP);
        let nth = per(time(&mut rt, "loop-nth", &v), LOOP);
        let assoc = per(time(&mut rt, "loop-assoc", &v), LOOP);
        let pop = per(time(&mut rt, "loop-pop", &v), LOOP);
        // Building by conj: ns per item, the loop of n items counted LOOP/n times.
        let build = per(
            time(&mut rt, "loop-build", &gay_ys::value::Value::Int(n as i64)),
            LOOP,
        );
        println!("{n:<14} {conj:>8.0} {nth:>8.0} {assoc:>8.0} {pop:>8.0} {build:>8.0}");
    }
}
