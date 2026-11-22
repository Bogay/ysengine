//! `global_retained_bytes` (time travel's cap on kept states) against what
//! the allocator really holds. imbl allocates whole chunks (a vector chunk
//! is 64 values, about 4 KB, even for `[x y]`), so counting items alone was
//! 4-25x low, and the editor's kept states took ~400 MB under a 64 MB cap.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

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
}

#[global_allocator]
static GLOBAL: Counting = Counting;

#[test]
fn retained_bytes_is_close_to_the_allocator() {
    let cases = [
        ("small maps", "(vec (for [i (range 2000)] {:x (* i 1.5) :y 2.0 :id i}))"),
        ("big map", "(into {} (for [i (range 2000)] [(str \"e\" i) i]))"),
        ("big maps of 20", "(vec (for [j (range 100)] (into {} (for [i (range 20)] [(str \"e\" i) i]))))"),
        ("big map of small maps", "(into {} (for [i (range 2000)] [(str \"e\" i) {:x 1.5 :y i}]))"),
        ("long vector", "(vec (map (fn [i] (* i 1.5)) (range 20000)))"),
        ("strings", "(vec (map (fn [i] (str \"name-\" i)) (range 5000)))"),
        ("lists", "(vec (for [i (range 2000)] (list i i i)))"),
        ("short vectors", "(vec (for [i (range 2000)] [i i]))"),
        ("sets", "(vec (for [i (range 2000)] #{i}))"),
        // Kept states: versions that share most of their parts.
        (
            "versions of a big map",
            "(let [m (into {} (for [i (range 1000)] [(str \"e\" i) {:x i}]))]
               (vec (reductions (fn [m i] (assoc m (str \"e\" (mod (* i 37) 1000)) {:x i})) m (range 300))))",
        ),
        (
            "versions of a vector",
            "(let [v (vec (range 5000))]
               (vec (reductions (fn [v i] (assoc v (mod (* i 37) 5000) i)) v (range 300))))",
        ),
    ];
    let mut rt = ysc::Runtime::new();
    let mut bad = Vec::new();
    for (i, (name, src)) in cases.iter().enumerate() {
        rt.load(&format!("(defn build{i} [] {src})")).unwrap();
        let before = LIVE.load(Relaxed);
        let v = rt.call(&format!("build{i}"), &[]).unwrap();
        let real = LIVE.load(Relaxed) - before;
        rt.define(&format!("x{i}"), v);
        let est = rt.global_retained_bytes(&format!("x{i}"));
        let ratio = real as f64 / est.max(1) as f64;
        eprintln!("{name:24} real {real:9} estimate {est:9} ratio {ratio:.2}");
        if !(0.7..=1.6).contains(&ratio) {
            bad.push(format!("{name}: real {real}, estimate {est}"));
        }
    }
    assert!(bad.is_empty(), "estimate off by more than 1.6x: {bad:#?}");
}
