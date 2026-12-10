//! The register VM (`gay_ys::vm`) answers as the tree evaluator does: the same
//! values, the same errors at the same places. Each program runs in a fresh
//! runtime on both cores; scripts/vm-parity.sh does the same for whole games.

use gay_ys::Runtime;
use gay_ys::value::{pr_str, Value};

/// Load `src` and evaluate `expr` on one core: the value, or the error with
/// its kind and every location.
fn run(vm: bool, src: &str, expr: &str) -> String {
    gay_ys::vm::set_enabled(vm);
    let mut rt = Runtime::new();
    let out = match rt.load_named("prog.clj", src).and_then(|_| rt.load_named("expr.clj", expr)) {
        Ok(v) => format!("ok {}", pr_str(&v)),
        Err(e) => format!("err {:?} {} {:?}", e.kind, e.message, e.at),
    };
    gay_ys::vm::set_enabled(false);
    out
}

fn same(src: &str, exprs: &[&str]) {
    for expr in exprs {
        let tree = run(false, src, expr);
        let vm = run(true, src, expr);
        assert_eq!(tree, vm, "{expr}\nin\n{src}");
    }
}

#[test]
fn numbers_and_compares() {
    same(
        "(defn ar [a b] [(+ a b) (add+ a b) (- a b) (* a b) (/ a b) (< a b) (> a b) (<= a b) (>= a b) (if (< a b) :lt :ge)])",
        &[
            "(ar 1 2)", "(ar 7 2)", "(ar 6 3)", "(ar 1.5 2)", "(ar 2 0.5)", "(ar -0.0 -0.0)", "(ar 9223372036854775807 1)",
            "(ar 1 0)", "(ar 1.0 0)", "(ar (clojure.math/sqrt -1) 1)", "(ar \"a\" \"b\")", "(ar nil 1)", "(ar 1 :k)",
        ],
    );
}

#[test]
fn locals_moves_and_argument_order() {
    same(
        "(defn spawn [r acc] (assoc r \"t\" (- acc (int acc))))
         (defn step [f] (assoc f \"x\" (+ (get+ f 'x) 1) \"y\" (+ (get+ f 'y) 2)))
         (defn twice [m] [(assoc m :a 1) (assoc m :b 2) m])
         (defn keep-old [m] (let [n (assoc m :a 2)] [m n]))",
        &[
            "(spawn {} 2.75)", "(step {\"x\" 1 \"y\" 2})", "(twice {:z 0})", "(keep-old {:a 1})",
            "(let [f {\"x\" 1.5 \"y\" 0}] [(step f) f])",
        ],
    );
}

#[test]
fn loops_recur_and_branches() {
    same(
        "(defn sum [n] (loop [i 0 acc 0] (if (< i n) (recur (inc i) (+ acc i)) acc)))
         (defn count-down [n] (if (> n 0) (recur (dec n)) :done))
         (defn nested [n] (loop [i 0 out []] (if (< i n) (recur (inc i) (conj out (loop [j 0 s 0] (if (< j i) (recur (inc j) (+ s j)) s)))) out)))
         (defn cond-chain [x] (cond (= x 1) :one (< x 0) :neg (nil? x) :nil :else :other))
         (defn when-nil [x] (when x (str x \"!\")))",
        &[
            "(sum 100)", "(count-down 5)", "(nested 6)", "(map cond-chain [1 -3 nil 9])", "(map when-nil [nil false 0 \"a\"])",
            "(sum :x)",
        ],
    );
}

#[test]
fn calls_closures_and_arities() {
    same(
        "(defn adder [n] (fn [x] (+ x n)))
         (defn multi ([] :none) ([a] [:one a]) ([a b & more] [:many a b more]))
         (defn named [] ((fn fact [n] (if (<= n 1) 1 (* n (fact (dec n))))) 10))
         (defn apply-all [fs x] (mapv (fn [f] (f x)) fs))
         (defn kw-call [m] [(:a m) (m :a) (get m :b 7)])
         (defn self-ref [n] (if (> n 0) (do (self-ref 0) (recur (dec n))) :done))",
        &[
            "((adder 3) 4)", "[(multi) (multi 1) (multi 1 2) (multi 1 2 3 4)]", "(named)",
            "(apply-all [inc dec str (adder 10)] 5)", "(kw-call {:a 1})", "(self-ref 3)",
            "(multi 1 2 3 4 5 6)", "((adder 1))", "(apply-all [1] 2)", "(apply-all [nil] 2)",
        ],
    );
}

#[test]
fn literals_defs_and_throw() {
    same(
        "(defn lits [a b] [[a b] {:a a :b b} #{a b} {a b} (hash-map \"x\" a \"y\" b)])
         (defn def-in [v] (def made v) made)
         (defn thrower [x] (if x (throw (ex-info \"boom\" {:x x})) :fine))
         (defn catcher [x] (try (thrower x) (catch Exception e [:caught (ex-message e) (ex-data e)]) (finally :ignored)))
         (defn recur-in-try [n] (loop [i n] (if (> i 0) (recur (dec i)) (try (/ 1 0) (catch Exception e :div)))))",
        &[
            "(lits 1 2)", "(lits 1 1)", "(lits nil [])", "[(def-in 5) made]", "(thrower nil)", "(thrower 3)",
            "(catcher 3)", "(catcher nil)", "(recur-in-try 4)",
        ],
    );
}

/// `m.x` (`get+` with a symbol) goes through a cache per read on the VM:
/// one read site sees maps of one layout, others with `x` at another slot,
/// keys of every kind (a symbol beats a string, a string beats a keyword),
/// strings made at run time, a big map, missing keys and non-maps.
#[test]
fn field_reads_answer_the_same_through_the_cache() {
    let big: String = (0..40).map(|i| format!("\"k{i}\" {i} ")).collect();
    same(
        &format!(
            "(defn fx [m] (get+ m 'x))
             (defn mk [a b] {{\"x\" a \"y\" b}})
             (defn mk2 [a] {{\"y\" 0 \"x\" a}})
             (def big (assoc (hash-map {big}) \"x\" :big))
             (defn reads [ms] (mapv fx ms))
             (defn sum-x [n] (loop [i 0 acc 0] (if (< i n) (recur (inc i) (+ acc (fx (mk i 1)))) acc)))"
        ),
        &[
            "(reads [(mk 1 2) (mk 3 4) (mk2 5) (mk 6 7) (mk2 8)])",
            "(reads [{\"x\" 1} {'x 2 \"x\" 3} {\"x\" 4 'x 5} {\"x\" 6} {:x 7 \"x\" 8} {:x 9} {\"x\" 10 :x 11} {:x 12}])",
            "(reads [{(str \"x\") 1} {(str \"x\") 2} (assoc (mk 1 2) \"x\" :new) (dissoc (mk 1 2) \"x\") (mk 3 4)])",
            "(reads [(mk 1 2) big (mk 3 4) big {} {\"y\" 1} (mk 5 6)])",
            "(reads [(mk 1 2) nil (mk 3 4)])",
            "(reads [(mk 1 2) [1 2] (mk 3 4)])",
            "(reads [(mk 1 2) \"str\" (mk 3 4)])",
            // The same key string at the cached slot, with a key that wins added.
            "(let [b {\"x\" 1}] (reads [b (assoc b 'x 2) (assoc b :x 3) b]))",
            "(let [k {:x 1}] (reads [k (assoc k \"x\" 2) k (assoc k 'x 3) k]))",
            "(sum-x 1000)",
        ],
    );
}

#[test]
fn errors_name_the_same_places() {
    same(
        "(defn inner [x]\n  (+ x nil))\n(defn outer [y]\n  (inner (* y 2)))\n(defn unknown [] (no-such-fn 1))\n(defn bad-call [] (5 1))",
        &["(outer 2)", "(unknown)", "(bad-call)", "(nth [1 2] 5)", "(outer \"s\")"],
    );
}

#[test]
fn redefinition_takes_effect_at_once() {
    same(
        "(defn helper [] 1)
         (defn uses [] (helper))
         (defn redefine-mid-call [] (let [a (helper)] (defn helper [] 2) [a (helper)]))",
        &["[(uses) (redefine-mid-call) (uses)]"],
    );
}

#[test]
fn deep_recursion_is_the_same_error() {
    std::thread::Builder::new()
        .stack_size(8 << 20)
        .spawn(|| {
            same(
                "(defn f [n] (if (= n 0) 0 (+ 1 (f (- n 1)))))",
                &["(f 500)", "(f 1000000)", "(try (f 1000000) (catch Exception e :caught))"],
            );
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn an_endless_loop_stops_at_the_time_limit() {
    for vm in [false, true] {
        gay_ys::vm::set_enabled(vm);
        let mut rt = Runtime::new();
        rt.load("(defn spin [] (loop [i 0] (recur (inc i)))) (defn spin-calls [n] (spin-calls (inc n)))").unwrap();
        let e = gay_ys::eval::with_time_limit(50.0, || rt.call("spin", &[])).unwrap_err();
        assert_eq!(e.kind, gay_ys::ErrorKind::Timeout, "vm {vm}: {e}");
        gay_ys::vm::set_enabled(false);
    }
}

/// What the debugger records, on one core: every stop (where, how deep,
/// what kind, the locals) and every frame.
/// Each run is on a thread of its own: the debugger's last call position is
/// per thread, and a top-level call records it as its caller's.
fn debug_run(vm: bool, src: &str, f: &str, args: &[Value], watch: gay_ys::debug::Watch) -> String {
    let (src, f) = (src.to_string(), f.to_string());
    let args: Vec<String> = args.iter().map(pr_str).collect();
    std::thread::spawn(move || {
        let args: Vec<Value> = args.iter().map(|a| Runtime::new().load(a).unwrap()).collect();
        debug_run_here(vm, &src, &f, &args, watch)
    })
    .join()
    .unwrap()
}

fn debug_run_here(vm: bool, src: &str, f: &str, args: &[Value], watch: gay_ys::debug::Watch) -> String {
    gay_ys::vm::set_enabled(vm);
    let mut rt = Runtime::new();
    rt.load_named("game.clj", src).unwrap();
    rt.debug(Some(watch));
    let r = rt.call(f, args);
    let rec = rt.debug_take();
    gay_ys::vm::set_enabled(false);
    format!("{:?}\n{:?}", r.map(|v| pr_str(&v)).map_err(|e| e.message), rec)
}

#[test]
fn the_debugger_records_the_same_stops() {
    use gay_ys::debug::Watch;
    let src = "(defn leaf [x]\n  (let [y (* x 2)]\n    (inc y)))\n(defn top [n]\n  (let [a (leaf n)]\n    (+ a\n       (leaf 5))))\n\
               (defn looped [xs]\n  (reduce (fn [a x] (+ a (* x x))) 0 xs))\n\
               (defn branchy [m]\n  (if (< (:n m) 3)\n    (assoc m :n (inc (:n m)) :seen (conj (:seen m) (:n m)))\n    (hash-map \"done\" (:n m) \"k\" (str (:seen m)))))\n\
               (defn deep [n]\n  (if (> n 0)\n    (do (deep (dec n)) (recur (dec n)))\n    (try (/ 1 0) (catch Exception e :caught))))\n";
    let calls: [(&str, Vec<Value>); 5] = [
        ("top", vec![Value::Int(1)]),
        ("looped", vec![Value::vec((1..=3).map(Value::Int).collect())]),
        ("branchy", vec![Runtime::new().load("{:n 1 :seen []}").unwrap()]),
        ("branchy", vec![Runtime::new().load("{:n 5 :seen [1]}").unwrap()]),
        ("deep", vec![Value::Int(2)]),
    ];
    let watches = [
        Watch { breakpoints: vec![("game.clj".into(), 5)], ..Default::default() },
        Watch { break_next: true, ..Default::default() },
        Watch { breakpoints: vec![("game.clj".into(), 2), ("game.clj".into(), 9), ("game.clj".into(), 12)], ..Default::default() },
    ];
    for (f, args) in &calls {
        for w in &watches {
            let tree = debug_run(false, src, f, args, w.clone());
            let vm = debug_run(true, src, f, args, w.clone());
            assert_eq!(tree, vm, "{f} {w:?}");
        }
    }
}

#[test]
fn the_profiler_counts_the_same_calls() {
    let src = "(defn leaf [x] (* x 2))\n(defn mid [x] (+ (leaf x) (leaf (inc x))))\n\
               (defn top [n] (reduce (fn [a i] (+ a (mid i))) 0 (range n)))\n(defn fib [n] (if (< n 2) n (+ (fib (- n 1)) (fib (- n 2)))))\n";
    let mut out = Vec::new();
    for vm in [false, true] {
        gay_ys::vm::set_enabled(vm);
        let mut rt = Runtime::new();
        rt.load_named("game.clj", src).unwrap();
        rt.profile(true);
        rt.call("top", &[Value::Int(50)]).unwrap();
        rt.call("fib", &[Value::Int(12)]).unwrap();
        let p = rt.profile_take_all();
        let mut rows: Vec<(String, String, u32, u64)> = p.rows.iter().map(|r| (r.name.clone(), r.file.clone(), r.line, r.calls)).collect();
        rows.sort();
        let stacks: Vec<String> = p.stacks.iter().map(|s| format!("{} {}", s.name, s.calls)).collect();
        rt.profile(false);
        gay_ys::vm::set_enabled(false);
        out.push(format!("{rows:?}\n{stacks:?}"));
    }
    assert_eq!(out[0], out[1]);
    assert!(out[0].contains("\"fib\""), "{}", out[0]);
}
