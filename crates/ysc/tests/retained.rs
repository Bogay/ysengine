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

/// The tests share the allocator's count, so they take turns.
static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn retained_bytes_is_close_to_the_allocator() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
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

/// Time travel measures each kept state as what it adds on top of the one
/// kept before it (`global_entry_bytes` with `prev`), plus one whole state.
/// The sum must match what the allocator holds for all the versions too.
#[test]
fn growth_over_earlier_versions_is_close_to_the_allocator() {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    let cases = [
        (
            "vector of entities",
            "(vec (for [i (range 2000)] {:x (* i 1.5) :y 2.0 :id i}))",
            "(fn [v i] (reduce (fn [v j] (let [k (mod (+ (* i 25) j) 2000)] (assoc v k (assoc (get v k) :x (+ i 0.5))))) v (range 25)))",
        ),
        (
            "big map of entities",
            "(into {} (for [i (range 2000)] [(str \"e\" i) {:x i :y 2.0}]))",
            "(fn [m i] (reduce (fn [m j] (let [k (str \"e\" (mod (+ (* i 25) j) 2000))] (assoc m k (assoc (get m k) :x (+ i 0.5))))) m (range 25)))",
        ),
        (
            "big map growing",
            "(into {} (for [i (range 1000)] [(str \"e\" i) {:x i}]))",
            "(fn [m i] (assoc m (str \"n\" i) {:x i}))",
        ),
        (
            "long vector",
            "(vec (range 5000))",
            "(fn [v i] (assoc v (mod (* i 37) 5000) (+ i 0.5)))",
        ),
    ];
    let mut rt = ysc::Runtime::new();
    let mut bad = Vec::new();
    for (c, (name, start, step)) in cases.iter().enumerate() {
        rt.load(&format!(
            "(defn versions{c} [] (into {{}} (map-indexed vector (reductions {step} {start} (range 200)))))"
        ))
        .unwrap();
        let before = LIVE.load(Relaxed);
        let v = rt.call(&format!("versions{c}"), &[]).unwrap();
        let real = LIVE.load(Relaxed) - before;
        let var = format!("versions{c}-kept");
        rt.define(&var, v);
        let key = |i: i64| ysc::value::Value::Int(i);
        let mut est = rt.global_entry_bytes(&var, &key(0), None);
        for i in 1..=200 {
            est += rt.global_entry_bytes(&var, &key(i), Some(&key(i - 1)));
        }
        let ratio = real as f64 / est.max(1) as f64;
        eprintln!("{name:24} real {real:9} estimate {est:9} ratio {ratio:.2}");
        if !(0.6..=1.6).contains(&ratio) {
            bad.push(format!("{name}: real {real}, estimate {est}"));
        }
    }
    assert!(
        bad.is_empty(),
        "growth estimate off by more than 1.6x: {bad:#?}"
    );
}
