//! Runtime behaviour: isolation between instances, error positions.

use gay_ys::{Runtime, value::Value};

#[test]
fn instances_are_isolated() {
    let mut a = Runtime::new();
    let mut b = Runtime::new();
    a.load("(defn update [s] :mine) (def x 1)").unwrap();
    b.load("(def x 2)").unwrap();
    assert_eq!(a.get("x"), Some(Value::Int(1)));
    assert_eq!(b.get("x"), Some(Value::Int(2)));
    // a's game redefined `update`; b still has clojure.core's.
    assert_eq!(
        b.load("(update {:a 1} :a inc)").unwrap(),
        b.load("{:a 2}").unwrap()
    );
    assert_eq!(a.load("(update 1)").unwrap(), Value::kw("mine"));
    // A function from one instance keeps working when called from another.
    let f = a.load("(fn [n] (+ n x))").unwrap();
    b.load("(defn twice [f n] (f (f n)))").unwrap();
    assert_eq!(
        b.call("twice", &[f, Value::Int(10)]).unwrap(),
        Value::Int(12)
    );
}

#[test]
fn macros_are_per_instance() {
    let mut a = Runtime::new();
    let mut b = Runtime::new();
    a.load("(defmacro twice [x] (list 'do x x))").unwrap();
    assert_eq!(a.load("(twice 5)").unwrap(), Value::Int(5));
    assert!(b.load("(twice 5)").is_err());
}

#[test]
fn runtime_errors_name_file_line_and_callers() {
    let mut rt = Runtime::new();
    let src = "(defn inner [x]\n  (+ x nil))\n(defn outer [y]\n  (inner (* y 2)))\n";
    rt.load_named("game.clj", src).unwrap();
    let e = rt.call("outer", &[Value::Int(3)]).unwrap_err();
    let at: Vec<String> =
        e.at.iter()
            .map(|l| format!("{}:{}:{} {} {}", l.file, l.line, l.col, l.func, l.callee))
            .collect();
    assert_eq!(
        at,
        ["game.clj:2:3 inner +", "game.clj:4:3 outer inner"],
        "{e}"
    );
    assert!(
        e.to_string()
            .contains("at game.clj:2:3 (in inner, calling +)"),
        "{e}"
    );
}

#[test]
fn load_errors_have_positions() {
    let mut rt = Runtime::new();
    let e = rt
        .load_named("bad.clj", "(def a 1)\n\n  (nope 1 2)")
        .unwrap_err();
    assert!(e.message.contains("nope"), "{e}");
    assert_eq!(e.kind, gay_ys::ErrorKind::Runtime, "{e}");
    assert_eq!(
        (e.at[0].file.as_str(), e.at[0].line, e.at[0].col),
        ("bad.clj", 3, 3),
        "{e}"
    );
    let e = rt
        .load_named("bad.clj", "(def a 1)\n(let [x 1]\n  (recur 1 2))")
        .unwrap_err();
    assert_eq!(e.at[0].line, 3, "{e}");
    let e = rt.load_named("bad.clj", "(def a\n  \"open").unwrap_err();
    assert!(e.message.starts_with("bad.clj:2:"), "{e}");
    assert_eq!(e.kind, gay_ys::ErrorKind::Compile, "{e}");
    let e = rt.load("(if)").unwrap_err();
    assert_eq!(e.kind, gay_ys::ErrorKind::Compile, "{e}");
    let e = rt.load("(throw (ex-info \"boom\" {}))").unwrap_err();
    assert_eq!(e.kind, gay_ys::ErrorKind::Runtime, "{e}");
}

#[test]
fn malformed_special_forms_are_errors() {
    let mut rt = Runtime::new();
    for (src, n) in [("(if)", 0), ("(if true)", 1), ("(if true 1 2 3)", 4)] {
        let e = rt.load(src).unwrap_err();
        assert!(
            e.message
                .contains(&format!("wrong number of args to if, had: {n}")),
            "{e}"
        );
    }
    assert_eq!(rt.load("(if false 1)").unwrap(), Value::Nil);
    for src in [
        "(fn*)",
        "(let*)",
        "(let* [x])",
        "(loop*)",
        "(def)",
        "(defonce x)",
        "(throw)",
        "(var)",
        "(defmacro)",
        "(try (catch))",
        "(try 1 (catch E))",
    ] {
        assert!(rt.load(src).is_err(), "{src}");
    }
}

#[test]
fn line_maps_point_at_source_files() {
    let mut rt = Runtime::new();
    let map = vec![("main.ys".to_string(), 10), ("main.ys".to_string(), 12)];
    let e = rt
        .load_mapped("game", "(def a 1)\n(inc nil)", &map)
        .unwrap_err();
    assert_eq!(
        (e.at[0].file.as_str(), e.at[0].line),
        ("main.ys", 12),
        "{e}"
    );
}

#[test]
fn caught_errors_stay_catchable() {
    let mut rt = Runtime::new();
    let v = rt
        .load("(try (throw (ex-info \"boom\" {:a 1})) (catch Exception e (ex-data e)))")
        .unwrap();
    assert_eq!(v, rt.load("{:a 1}").unwrap());
}

#[test]
fn deep_recursion_trace_is_capped() {
    let mut rt = Runtime::new();
    rt.load("(defn down [n] (if (zero? n) (inc nil) (inc (down (dec n)))))")
        .unwrap();
    let e = rt.call("down", &[Value::Int(100)]).unwrap_err();
    assert!(e.at.len() <= 24 && e.more > 0, "{e}");
}

#[test]
fn too_deep_recursion_is_a_catchable_error() {
    // Run with the stack a game gets on the desktop (the main thread's
    // 8 MB); test threads have 2 MB.
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(|| {
            let mut rt = Runtime::new();
            rt.load(
                "(defn f [n] (if (= n 0) 0 (+ 1 (f (- n 1)))))
                 (defn g [n] (if (= n 0) 0 (first (map (fn [x] (+ 1 (g x))) [(- n 1)]))))",
            )
            .unwrap();
            assert_eq!(rt.call("f", &[Value::Int(500)]).unwrap(), Value::Int(500));
            for name in ["f", "g"] {
                let e = rt.call(name, &[Value::Int(1_000_000)]).unwrap_err();
                assert!(e.message.starts_with("stack overflow"), "{e}");
                assert_eq!(e.kind, gay_ys::ErrorKind::StackOverflow, "{e}");
            }
            let caught = rt
                .load("(try (f 1000000) (catch Exception e :caught))")
                .unwrap();
            assert_eq!(caught, Value::kw("caught"));
            // The budget is back to full after the error.
            assert_eq!(rt.call("f", &[Value::Int(1000)]).unwrap(), Value::Int(1000));
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn deeply_nested_values_free_without_overflowing_the_stack() {
    // The browser's native stack is about 1 MB; freeing a value nested
    // 10,000 deep used to recurse once per level and crash the tab.
    std::thread::Builder::new()
        .stack_size(512 << 10)
        .spawn(|| {
            let mut rt = Runtime::new();
            for wrap in ["[v]", "(list v)", "{:a v}", "(cons v nil)"] {
                let src =
                    format!("(count (loop [v [] n 0] (if (< n 200000) (recur {wrap} (inc n)) v)))");
                assert_eq!(rt.load(&src).unwrap(), Value::Int(1), "{wrap}");
            }
            // Kept in a var, then replaced: the old value is freed then.
            rt.load("(def deep (loop [v [] n 0] (if (< n 200000) (recur [v {:k v}] (inc n)) v)))")
                .unwrap();
            rt.load("(def deep nil)").unwrap();
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn endless_loops_stop_after_the_time_limit() {
    let mut rt = Runtime::new();
    rt.load(
        "(defn spin [n] (recur (inc n)))
         (defn spin-loop [] (loop [n 0] (recur (inc n))))
         (defn spin-lazy [] (some neg? (map inc (range))))
         (defn spin-caught [] (loop [] (try (spin 0) (catch Exception e nil)) (recur)))",
    )
    .unwrap();
    for name in ["spin", "spin-loop", "spin-lazy", "spin-caught"] {
        let t = std::time::Instant::now();
        let args = if name == "spin" {
            vec![Value::Int(0)]
        } else {
            vec![]
        };
        let e = gay_ys::eval::with_time_limit(200.0, || rt.call(name, &args)).unwrap_err();
        assert!(e.message.contains("kept running"), "{name}: {e}");
        assert_eq!(e.kind, gay_ys::ErrorKind::Timeout, "{name}: {e}");
        assert!(
            t.elapsed().as_millis() < 2000,
            "{name} took {:?}",
            t.elapsed()
        );
    }
    // The next call has its own time again, and try works as before.
    let ok = gay_ys::eval::with_time_limit(200.0, || {
        rt.load("(try (throw (ex-info \"x\" {})) (catch Exception e :caught))")
    });
    assert_eq!(ok.unwrap(), Value::kw("caught"));
    // Without a limit, code runs as long as it takes.
    assert_eq!(
        rt.load("(loop [n 0] (if (< n 3000000) (recur (inc n)) n))")
            .unwrap(),
        Value::Int(3_000_000)
    );
}

#[test]
fn transient_bulk_edits_keep_immutability() {
    let mut rt = Runtime::new();
    // reduce + assoc over many keys, with and without sharing the initial map.
    let res = rt
        .load(
            "(let [base {:seed 1}
                   built (reduce (fn [m i] (assoc m i (* i 2))) base (range 1000))
                   shared (reduce (fn [m i] (assoc m i i)) built (range 100 150))]
               [(count base) (:seed base)
                (count built) (get built 999)
                (count shared) (get shared 125) (get built 125)])",
        )
        .unwrap();
    assert_eq!(
        res,
        Value::vec(vec![
            Value::Int(1),
            Value::Int(1),
            Value::Int(1001),
            Value::Int(1998),
            Value::Int(1001),
            Value::Int(125),
            Value::Int(250),
        ])
    );

    // loop/recur + assoc with a snapshot kept in an atom mid-loop.
    let loop_res = rt
        .load(
            "(let [snap (atom nil)
                   final (loop [m {} i 0]
                           (when (= i 50) (reset! snap m))
                           (if (< i 200)
                             (recur (assoc m i (* i 3)) (inc i))
                             m))]
               [(count @snap) (get @snap 10) (get @snap 100)
                (count final) (get final 10) (get final 100)])",
        )
        .unwrap();
    assert_eq!(
        loop_res,
        Value::vec(vec![
            Value::Int(50),
            Value::Int(30),
            Value::Nil,
            Value::Int(200),
            Value::Int(30),
            Value::Int(300),
        ])
    );

    // mapv (single & multi-coll), into (vec/map/set/list), multi-kv assoc, conj, merge-with, disj.
    let bulk_res = rt
        .load(
            "(let [v1 (mapv inc [1 2 3])
                   v2 (mapv + [1 2 3] [10 20 30])
                   s0 #{1 2}
                   s1 (into s0 [3 4])
                   l0 '(3 4)
                   l1 (into l0 [2 1])
                   m0 {:a 1}
                   m1 (assoc m0 :b 2 :c 3 :d 4)
                   m2 (merge-with + {:a 1 :b 2} {:b 3 :c 4})
                   c1 (conj '(3 4) 2 1)
                   s2 (disj s1 2 99)]
               [v1 v2 (count s0) (count s1) l0 l1 m0 (count m1) (:b m2) c1 (count s2)])",
        )
        .unwrap();
    assert_eq!(
        bulk_res,
        Value::vec(vec![
            Value::vec(vec![Value::Int(2), Value::Int(3), Value::Int(4)]),
            Value::vec(vec![Value::Int(11), Value::Int(22), Value::Int(33)]),
            Value::Int(2),
            Value::Int(4),
            Value::list(vec![Value::Int(3), Value::Int(4)]),
            Value::list(vec![
                Value::Int(1),
                Value::Int(2),
                Value::Int(3),
                Value::Int(4)
            ]),
            Value::map({
                let mut m = gay_ys::value::Map::default();
                m.insert(Value::kw("a"), Value::Int(1));
                m
            }),
            Value::Int(4),
            Value::Int(5),
            Value::list(vec![
                Value::Int(1),
                Value::Int(2),
                Value::Int(3),
                Value::Int(4)
            ]),
            Value::Int(3),
        ])
    );
}

#[test]
fn move_liveness_handles_loops_branches_closures_and_try() {
    let mut rt = Runtime::new();
    let res = rt
        .load(
            "[(let [outer {:x 10}]
                (loop [i 0 sum 0]
                  (if (< i 3)
                    (recur (inc i) (+ sum (:x outer)))
                    sum)))
              (let [x {:a 1}]
                (if false
                  (assoc x :b 2)
                  (:a x)))
              (let [x {:a 5}
                    f (fn [] (:a x))]
                [(assoc x :b 6) (f)])
              (let [x {:a 7}]
                (try
                  (let [y (assoc x :b 8)]
                    (throw (ex-info \"boom\" {:y y})))
                  (catch Exception e
                    (:a x))))
              (let [outer {:k 42}
                    a (atom 0)]
                (loop []
                  (swap! a + (:k outer))
                  (if (< @a 126) (recur) @a)))
              ((fn f [n]
                 (if (> n 0)
                   (do (f 0) (recur (dec n)))
                   :done))
               2)
              (let [p (partial assoc {:a 1})]
                (p :b 2))
              (reduce (fn [m i] (if (= i 3) (reduced m) (assoc m i i))) {} (range 10))]",
        )
        .unwrap();
    assert_eq!(
        res,
        Value::vec(vec![
            Value::Int(30),
            Value::Int(1),
            Value::vec(vec![
                Value::map({
                    let mut m = gay_ys::value::Map::default();
                    m.insert(Value::kw("a"), Value::Int(5));
                    m.insert(Value::kw("b"), Value::Int(6));
                    m
                }),
                Value::Int(5),
            ]),
            Value::Int(7),
            Value::Int(126),
            Value::kw("done"),
            Value::map({
                let mut m = gay_ys::value::Map::default();
                m.insert(Value::kw("a"), Value::Int(1));
                m.insert(Value::kw("b"), Value::Int(2));
                m
            }),
            Value::map({
                let mut m = gay_ys::value::Map::default();
                m.insert(Value::Int(0), Value::Int(0));
                m.insert(Value::Int(1), Value::Int(1));
                m.insert(Value::Int(2), Value::Int(2));
                m
            }),
        ])
    );
}

#[test]
fn load_spanned_and_friendly_errors() {
    let mut rt = Runtime::new();
    let clj = "(defn f [] (+ 1 missing_sym)) (f)";
    let spans = vec![
        gay_ys::SpanEntry { clj_offset: 0, file: "main.ys".into(), line: 10, col: 3 },
        gay_ys::SpanEntry { clj_offset: 11, file: "main.ys".into(), line: 11, col: 5 },
        gay_ys::SpanEntry { clj_offset: 30, file: "main.ys".into(), line: 12, col: 4 },
    ];
    let e = rt.load_spanned("main.ys", clj, &spans).unwrap_err();
    assert!(e.message.contains("unknown symbol: missing_sym"), "{e}");
    assert_eq!(e.at[0].file, "main.ys");
    assert_eq!(e.at[0].line, 11);
    assert_eq!(e.at[0].col, 5);
    assert_eq!(e.at[0].callee, "missing_sym");

    let e = rt.load("(nil 1)").unwrap_err();
    assert!(e.message.contains("can't call nil (expected a function)"), "{e}");

    let e = rt.load("(merge {:a 1} 42)").unwrap_err();
    assert!(e.message.contains("expected a map, got int"), "{e}");
}

#[test]
fn host_interop_is_a_compile_error() {
    let mut rt = Runtime::new();
    // Wrap in an uncalled fn so we verify these fail at compile time, not runtime.
    for form in [
        "(fn [] (System/exit 1))",
        "(fn [] (System/getenv \"PATH\"))",
        "(fn [] System/getenv)",
        "(fn [] (java.lang.System/getenv \"PATH\"))",
        "(fn [] java.lang.System/exit)",
        "(fn [s] (.toUpperCase s))",
        "(fn [s] (. s toUpperCase))",
        "(fn [x] (.-field x))",
        "(fn [] (new java.io.File \"x\"))",
        "(fn [] (java.io.File. \"x\"))",
        "(fn [] (Object.))",
        "(fn [] (import java.io.File))",
        "(fn [] (import [java.io File]))",
        "(fn [] (clojure.core/new Object))",
        "(fn [] (ys.std/import java.io.File))",
        "(fn [] (clojure.lang.RT/var \"a\" \"b\"))",
        "(fn [] clojure.lang.PersistentVector/EMPTY)",
    ] {
        let e = rt.load(form).unwrap_err();
        assert!(
            e.message.contains("host interop") && e.message.contains("not supported"),
            "{form}: {e}"
        );
    }
    // Integer/parseInt is an explicit allowlisted native and still works.
    assert_eq!(rt.load("(Integer/parseInt \"42\")").unwrap(), Value::Int(42));
}

#[test]
fn eval_and_macros_cannot_bypass_sandbox() {
    let mut rt = Runtime::new();
    for form in [
        "(eval '(System/exit 1))",
        "(eval '(java.lang.System/getenv \"PATH\"))",
        "(eval '(.toUpperCase \"hi\"))",
        "(eval '(new Object))",
        "(eval '(import java.io.File))",
        "(load-string \"(System/getenv \\\"PATH\\\")\")",
        "(load-string \"(.toUpperCase \\\"hi\\\")\")",
        "(do (defmacro bad [] '(System/exit 1)) (bad))",
        "(do (defmacro bad [] '(new java.io.File \"x\")) (bad))",
        "(do (defmacro bad [] '(.toUpperCase \"a\")) (bad))",
        "(do (defmacro bad [] '(import java.io.File)) (bad))",
    ] {
        let e = rt.load(form).unwrap_err();
        assert!(
            e.message.contains("host interop") && e.message.contains("not supported"),
            "{form}: {e}"
        );
    }
    assert_eq!(rt.load("(resolve 'System/exit)").unwrap(), Value::Nil);
    assert_eq!(rt.load("(resolve 'System/getenv)").unwrap(), Value::Nil);
    assert_eq!(rt.load("(resolve 'slurp)").unwrap(), Value::Nil);
    assert_eq!(rt.load("(resolve 'spit)").unwrap(), Value::Nil);
    assert_eq!(rt.load("(resolve 'sh)").unwrap(), Value::Nil);
}

#[test]
fn profiler_counts_calls_and_time() {
    let mut rt = Runtime::new();
    rt.load_named(
        "game.clj",
        "(defn leaf [x] (* x 2))\n(defn fib [n] (if (< n 2) n (+ (fib (- n 1)) (fib (- n 2)))))\n(defn top [] (mapv (fn [x] (leaf x)) (range 10)) (fib 10))\n",
    )
    .unwrap();
    // Off: nothing counted.
    rt.call("top", &[]).unwrap();
    assert!(rt.profile_take().is_empty());
    rt.profile(true);
    rt.call("top", &[]).unwrap();
    rt.call("top", &[]).unwrap();
    let rows = rt.profile_take();
    let row = |n: &str| rows.iter().find(|r| r.name == n).unwrap_or_else(|| panic!("no {n} in {rows:?}"));
    assert_eq!(row("top").calls, 2);
    assert_eq!(row("leaf").calls, 20);
    assert_eq!(row("top/fn").calls, 20);
    // fib(10) makes 177 calls.
    assert_eq!(row("fib").calls, 2 * 177);
    assert_eq!((row("fib").file.as_str(), row("fib").line), ("game.clj", 2));
    assert_eq!(row("top/fn").line, 3);
    // Recursion counts once in total; self never exceeds total.
    for r in &rows {
        assert!(r.self_ms <= r.total_ms + 1e-9, "{r:?}");
    }
    assert!(row("fib").total_ms <= row("top").total_ms + 1e-9);
    // Taking starts again from zero; off forgets.
    assert!(rt.profile_take().is_empty());
    rt.call("top", &[]).unwrap();
    assert_eq!(rt.profile_take().iter().find(|r| r.name == "top").unwrap().calls, 1);
    rt.profile(false);
    rt.call("top", &[]).unwrap();
    assert!(rt.profile_take().is_empty());
}

#[test]
fn profiler_keeps_call_stacks_and_a_timeline() {
    let mut rt = Runtime::new();
    rt.load_named(
        "game.clj",
        "(defn leaf [x] (* x 2))\n(defn mid [] (leaf 1) (leaf 2))\n(defn top [] (mid) (leaf 3))\n",
    )
    .unwrap();
    rt.profile(true);
    assert!(rt.profile_trace(100));
    let t0 = rt.profile_now();
    rt.call("top", &[]).unwrap();
    rt.profile_span("tick 1", t0);
    let p = rt.profile_take_all();
    let path = |i: usize| {
        let mut out = vec![];
        let mut at = Some(i);
        while let Some(n) = at {
            out.push(p.stacks[n].name.as_str());
            at = p.stacks[n].parent;
        }
        out.reverse();
        out.join(";")
    };
    let mut paths: Vec<(String, u64)> = (0..p.stacks.len())
        .map(|i| (path(i), p.stacks[i].calls))
        .collect();
    paths.sort();
    assert_eq!(
        paths,
        [
            ("top".into(), 1),
            ("top;leaf".into(), 1),
            ("top;mid".into(), 1),
            ("top;mid;leaf".into(), 2)
        ]
    );
    for (i, n) in p.stacks.iter().enumerate() {
        assert!(n.parent.is_none_or(|q| q < i), "parents come first");
        assert!(n.self_ms <= n.total_ms + 1e-9);
    }
    // Every call is on the timeline, by start; the outer call first.
    assert_eq!(p.calls.len(), 5);
    assert_eq!(p.stacks[p.calls[0].node].name, "top");
    assert!(p.calls.windows(2).all(|w| w[0].start_ms <= w[1].start_ms));
    assert_eq!(p.spans.len(), 1);
    assert_eq!(p.spans[0].name, "tick 1");
    assert_eq!(p.dropped, 0);
    // The cap keeps the last calls.
    assert!(rt.profile_trace(2));
    rt.call("top", &[]).unwrap();
    let p = rt.profile_take_all();
    assert_eq!((p.calls.len(), p.dropped), (2, 3));
    // The last two to end: leaf (3) and top, by start.
    assert_eq!(p.stacks[p.calls[0].node].name, "top");
    // Taking starts a new tree.
    rt.call("leaf", &[gay_ys::value::Value::Int(1)]).unwrap();
    let p = rt.profile_take_all();
    assert_eq!(p.stacks.len(), 1);
    rt.profile(false);
    assert!(!rt.profile_trace(10));
}

#[test]
fn debugger_records_from_a_breakpoint() {
    use gay_ys::debug::{StopKind, Watch};
    let mut rt = Runtime::new();
    let src = "(defn leaf [x]\n  (let [y (* x 2)]\n    (inc y)))\n(defn top [n]\n  (let [a (leaf n)]\n    (+ a\n       (leaf 5))))\n";
    rt.load_named("game.clj", src).unwrap();
    // Off: nothing recorded.
    rt.call("top", &[Value::Int(1)]).unwrap();
    assert!(rt.debug_take().is_none());
    rt.debug(Some(Watch { breakpoints: vec![("game.clj".into(), 5)], ..Default::default() }));
    assert_eq!(rt.call("top", &[Value::Int(1)]).unwrap(), Value::Int(14));
    let rec = rt.debug_take().expect("a recording");
    let lines: Vec<(u32, u32, bool)> = rec.stops.iter().map(|s| (rt.place(s.pos).line, s.depth, matches!(s.kind, StopKind::Return(_)))).collect();
    // top L5 (hit), leaf L2, L3, leaf returns, top L6, L7, leaf L2, L3, returns, top returns.
    assert_eq!(lines[0], (5, 1, false));
    assert!(rec.stops[0].hit);
    assert_eq!(lines[1], (2, 2, false));
    assert_eq!(lines[2], (3, 2, false));
    assert_eq!(lines[3].2, true);
    assert_eq!((lines[4].0, lines[4].1), (6, 1));
    assert!(matches!(&rec.stops.last().unwrap().kind, StopKind::Return(Value::Int(14))));
    // Locals: at leaf L3, x and y.
    let l3 = &rec.stops[2];
    let names: Vec<&str> = l3.locals.iter().map(|(n, _)| &**n).collect();
    assert_eq!(names, ["x", "y"]);
    assert_eq!(l3.locals[1].1, Value::Int(2));
    // The call stack: leaf called from top at L5.
    let f = &rec.frames[l3.frame.unwrap() as usize];
    assert_eq!(&*f.name, "leaf");
    assert_eq!(rt.place(f.call_pos).line, 5);
    assert_eq!(&*rec.frames[f.parent.unwrap() as usize].name, "top");
    // Next call records again; break_next starts at the first stop.
    rt.debug(Some(Watch { break_next: true, ..Default::default() }));
    rt.call("top", &[Value::Int(1)]).unwrap();
    let rec = rt.debug_take().unwrap();
    assert_eq!(rt.place(rec.stops[0].pos).line, 5);
    rt.call("top", &[Value::Int(1)]).unwrap();
    assert!(rt.debug_take().is_none(), "break_next is used up");
    rt.debug(None);
    rt.call("top", &[Value::Int(1)]).unwrap();
    assert!(rt.debug_take().is_none());
}

#[test]
fn debugger_stops_each_round_of_a_loop() {
    use gay_ys::debug::Watch;
    let mut rt = Runtime::new();
    rt.load_named("g.clj", "(defn f [xs]\n  (reduce (fn [a x] (+ a (* x x))) 0 xs))\n").unwrap();
    rt.debug(Some(Watch { breakpoints: vec![("g.clj".into(), 2)], ..Default::default() }));
    rt.call("f", &[Value::Vec((1..=3).map(Value::Int).collect())]).unwrap();
    let rec = rt.debug_take().unwrap();
    let in_fn = rec.stops.iter().filter(|s| matches!(s.kind, gay_ys::debug::StopKind::Line) && s.depth == 2).count();
    assert_eq!(in_fn, 3, "{:?}", rec.stops.iter().map(|s| (s.depth, s.locals.clone())).collect::<Vec<_>>());
}

/// A sorted set keeps its items in order as they are added (conj, into),
/// removed (disj) and after empty, as Clojure's does; 1 and 1.0 compare
/// equal, so they are one item. A plain set keeps insertion order.
#[test]
fn sorted_sets_stay_sorted() {
    let mut rt = Runtime::new();
    let cases = [
        ("(vec (conj (sorted-set 5 1 3) 4 0 9 3))", "[0 1 3 4 5 9]"),
        ("(vec (into (sorted-set 5 1) [7 2 -1]))", "[-1 1 2 5 7]"),
        ("(first (reduce conj (sorted-set) [[2 1] [1 9] [1 2]]))", "[1 2]"),
        ("(vec (disj (conj (sorted-set 3 1) 2 0) 1))", "[0 2 3]"),
        ("(vec (conj (empty (sorted-set 9)) 8 6 7))", "[6 7 8]"),
        ("(vec (conj (sorted-set 2 1) 1.0))", "[1 2]"),
        ("(contains? (sorted-set 1 2) 1.0)", "true"),
        ("(get (sorted-set 1 2) 1.0)", "1"),
        ("(vec (disj (sorted-set 1 2) 1.0))", "[2]"),
        ("(contains? (sorted-set 1 2) \"a\")", "false"),
        ("(contains? (hash-set 1 2) 1.0)", "false"),
        ("(vec (conj (sorted-set \"b\") \"c\" \"a\"))", "[\"a\" \"b\" \"c\"]"),
        ("(= (conj (sorted-set 2) 1) #{1 2})", "true"),
        ("(vec (conj (hash-set 3) 1 2))", "[3 1 2]"),
        ("(vec (conj (empty #{3}) 2 1))", "[2 1]"),
    ];
    for (src, want) in cases {
        assert_eq!(rt.load(src).unwrap(), rt.load(want).unwrap(), "{src}");
    }
    assert!(rt.load("(conj (sorted-set 1) \"a\")").is_err(), "a number and a string don't compare");
}

/// A thread-local Runtime holding a nested value drops cleanly when its
/// thread ends, even after the drop's own thread-locals are gone, as
/// gay-ys-host's analysis runtime (crates/gay-ys-host/src/code/read.rs `RT`) does.
#[test]
fn a_thread_local_runtime_drops_at_thread_exit() {
    thread_local! {
        static RT: gay_ys::Runtime = {
            let mut rt = gay_ys::Runtime::new();
            rt.define("info", gay_ys::value::from_json(&serde_json::json!({"a": {"b": [1, [2, [3]]]}})));
            rt
        };
    }
    std::thread::spawn(|| {
        RT.with(|_| ());
        // The drop's thread-locals are first used now, after RT's, so they
        // are torn down before it.
        drop(gay_ys::Runtime::new().load("(nth (iterate vector []) 300)").unwrap());
    })
    .join()
    .unwrap();
}
