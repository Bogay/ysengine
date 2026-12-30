//! The memory limit (`gay_ys::mem`): code under `with_time_limit` stops with an
//! `OutOfMemory` error when the program's memory goes past the limit. Its
//! own test binary, since the count and the limit are the process's.

use gay_ys::{ErrorKind, Runtime, value::Value};

#[global_allocator]
static GLOBAL: gay_ys::mem::Counting<std::alloc::System> = gay_ys::mem::Counting(std::alloc::System);

const MB: usize = 1 << 20;

#[test]
fn runaway_allocations_stop_at_the_limit() {
    // The evaluator recurses on the native stack (as in tests/runtime.rs).
    std::thread::Builder::new()
        .stack_size(64 * MB)
        .spawn(runaway)
        .unwrap()
        .join()
        .unwrap();
}

fn runaway() {
    let mut rt = Runtime::new();
    rt.load(
        "(defn grow [] (loop [v []] (recur (conj v [1 2 3]))))
         (defn grow-lazy [] (count (vec (take 400000000 (iterate inc 0)))))
         (defn grow-caught [] (try (grow) (catch Exception e :caught)))
         (defn big-range [] (count (range 400000000)))
         (defn zero-step [] [(count (range 0 10 0)) (count (range 0.0 1.0 0.0))])
         (defn big-repeat [] (count (repeat 400000000 :x)))
         (defn big-string [] (count (mul+ \"abcdefgh\" 400000000)))
         (defn big-join [] (count (clojure.string/join (mul+ \"ab\" 10000000) (range 100))))
         (defn big-join-items [] (count (clojure.string/join (repeat 100 (mul+ \"ab\" 10000000)))))
         (defn big-replace [] (count (clojure.string/replace (mul+ \"a\" 100) \"a\" (mul+ \"ab\" 10000000))))
         (defn big-replace-regex [] (count (clojure.string/replace (mul+ \"a\" 100) #\"a\" (mul+ \"ab\" 10000000))))
         (defn big-str [] (count (apply str (repeat 100 (mul+ \"ab\" 10000000)))))
         (defn big-characters [] (count (mapv str (mul+ \"abcdefgh\" 6000000))))
         (defn small [] (count (range 1000)))",
    )
    .unwrap();
    let base = gay_ys::mem::live();
    assert!(base > 0, "the counting allocator is installed");
    gay_ys::mem::set_limit(Some(base + 64 * MB));
    for name in [
        "grow",
        "grow-lazy",
        "grow-caught",
        "big-range",
        "big-repeat",
        "big-string",
        "big-join",
        "big-join-items",
        "big-replace",
        "big-replace-regex",
        "big-str",
        "big-characters",
    ] {
        gay_ys::mem::reset_peak();
        let t = std::time::Instant::now();
        let e = gay_ys::eval::with_time_limit(60_000.0, || rt.call(name, &[])).unwrap_err();
        assert_eq!(e.kind, ErrorKind::OutOfMemory, "{name}: {e}");
        assert!(e.message.contains("memory went over its limit"), "{name}: {e}");
        assert!(t.elapsed().as_secs() < 20, "{name} took {:?}", t.elapsed());
        assert!(gay_ys::mem::peak() < base + 256 * MB, "{name}: {} MB at its most", gay_ys::mem::peak() / MB);
        // What it built is freed on the way out.
        assert!(
            gay_ys::mem::live() < base + 16 * MB,
            "{name}: {} MB still allocated",
            (gay_ys::mem::live() - base) / MB
        );
    }
    // A step of 0 makes an empty range, as without a limit.
    let ok = gay_ys::eval::with_time_limit(60_000.0, || rt.call("zero-step", &[]));
    assert_eq!(ok.unwrap(), gay_ys::eval::with_time_limit(60_000.0, || rt.load("[0 0]")).unwrap());
    // The next call runs as before.
    let ok = gay_ys::eval::with_time_limit(60_000.0, || rt.call("small", &[]));
    assert_eq!(ok.unwrap(), Value::Int(1000));
    // Over the limit, any call under a limit stops at once...
    let held: Vec<u8> = vec![1; 80 * MB];
    let e = gay_ys::eval::with_time_limit(60_000.0, || rt.call("small", &[])).unwrap_err();
    assert_eq!(e.kind, ErrorKind::OutOfMemory, "{e}");
    // ...but code outside one (the engine's own) isn't stopped.
    assert_eq!(rt.call("small", &[]).unwrap(), Value::Int(1000));
    drop(held);
    // No limit: nothing stops.
    gay_ys::mem::set_limit(None);
    let ok = gay_ys::eval::with_time_limit(60_000.0, || rt.load("(count (vec (range 3000000)))"));
    assert_eq!(ok.unwrap(), Value::Int(3_000_000));

    // A thread's own budget (gay-server's isolates): it stops that thread's
    // runaway, and another thread's calls go on.
    let other = std::thread::Builder::new()
        .stack_size(64 * MB)
        .spawn(|| {
            let mut rt = Runtime::new();
            rt.load("(defn grow [] (loop [v []] (recur (conj v [1 2 3])))) (defn small [] (count (range 1000)))").unwrap();
            let base = gay_ys::mem::thread_live();
            assert!(base > 0, "a thread counts its own allocations");
            gay_ys::mem::set_thread_budget(Some(32 * MB));
            let e = gay_ys::eval::with_time_limit(60_000.0, || rt.call("grow", &[])).unwrap_err();
            assert_eq!(e.kind, ErrorKind::OutOfMemory, "{e}");
            assert!(e.message.contains("this call allocated more than its 32 MB"), "{e}");
            assert!(gay_ys::mem::thread_live() < base + 8 * MB, "freed on the way out");
            let ok = gay_ys::eval::with_time_limit(60_000.0, || rt.call("small", &[]));
            assert_eq!(ok.unwrap(), Value::Int(1000));
        })
        .unwrap();
    other.join().unwrap();
    // This thread has no limit of its own: 64 MB more is fine here.
    assert_eq!(gay_ys::mem::thread_budget(), None);
    let ok = gay_ys::eval::with_time_limit(60_000.0, || rt.load("(count (vec (range 3000000)))"));
    assert_eq!(ok.unwrap(), Value::Int(3_000_000));
}
