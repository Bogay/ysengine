//! The register VM (`gay_ys::vm`) gives the answers the tree evaluator gave:
//! the same values, the same errors at the same places, the same debugger
//! stops and profiler counts. The tree evaluator is gone (0.5.0); its
//! answers, recorded before it went, are in `tests/vm.golden`. Each program
//! runs in a fresh runtime. `GAY_YS_GOLDEN=write cargo test -p gay-ys --test vm`
//! rewrites the file from what the VM answers now (check the diff).

use gay_ys::Runtime;
use gay_ys::value::{pr_str, Value};
use std::sync::Mutex;

/// Load `src` and evaluate `expr`: the value, or the error with its kind and
/// every location.
fn run(src: &str, expr: &str) -> String {
    let mut rt = Runtime::new();
    match rt.load_named("prog.clj", src).and_then(|_| rt.load_named("expr.clj", expr)) {
        Ok(v) => format!("ok {}", pr_str(&v)),
        Err(e) => format!("err {:?} {} {:?}", e.kind, e.message, e.at),
    }
}

const GOLDEN: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/vm.golden");

/// Tests write the golden file one at a time.
static FILE: Mutex<()> = Mutex::new(());

/// The golden file's blocks: a test's name and its answers.
fn blocks(text: &str) -> Vec<(String, Vec<String>)> {
    text.split("\n## ")
        .filter(|b| !b.trim().is_empty())
        .filter_map(|b| {
            let b = b.strip_prefix("## ").unwrap_or(b);
            let (title, body) = b.split_once('\n')?;
            let body = body.strip_prefix("-- ").unwrap_or(body).trim_end_matches('\n');
            Some((title.to_string(), body.split("\n-- ").map(str::to_string).collect()))
        })
        .collect()
}

/// Check `answers` (one per case) against the golden file, or with
/// GAY_YS_GOLDEN=write record them there.
fn check(name: &str, answers: Vec<String>) {
    let _lock = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let text = std::fs::read_to_string(GOLDEN).unwrap_or_default();
    let mut all = blocks(&text);
    if std::env::var("GAY_YS_GOLDEN").is_ok_and(|v| v == "write") {
        all.retain(|(n, _)| n != name);
        all.push((name.to_string(), answers));
        all.sort();
        let out: String = all.iter().map(|(n, a)| format!("## {n}\n-- {}\n", a.join("\n-- "))).collect();
        std::fs::write(GOLDEN, out).unwrap();
        return;
    }
    let want = all.into_iter().find(|(n, _)| n == name).map(|(_, a)| a);
    let want = want.unwrap_or_else(|| panic!("no answers for {name} in tests/vm.golden"));
    assert_eq!(answers.len(), want.len(), "{name}: the number of cases changed; rewrite tests/vm.golden");
    for (i, (got, want)) in answers.iter().zip(&want).enumerate() {
        assert_eq!(got, want, "{name}, case {i}");
    }
}

fn same(name: &str, src: &str, exprs: &[&str]) {
    let answers = exprs.iter().map(|e| format!("{e}\n=> {}", run(src, e))).collect();
    check(name, answers);
}

#[test]
fn numbers_and_compares() {
    same(
        "numbers_and_compares",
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
        "locals_moves_and_argument_order",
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
        "loops_recur_and_branches",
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
        "calls_closures_and_arities",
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
        "literals_defs_and_throw",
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

/// `try`, `defonce` and top-level forms, which ran on the tree evaluator
/// inside the VM until 0.5.0: catch and finally, a throw from deep calls, a
/// rethrow, nested tries, `recur` around and inside a try (out to its loop,
/// through a finally), a try in a loop's value, defonce bound or not.
#[test]
fn try_defonce_and_top_level_forms() {
    same(
        "try_defonce_and_top_level_forms",
        "(defn boom [x] (throw (ex-info \"boom\" {:x x})))
         (def log (atom []))
         (defn note [x] (swap! log conj x) x)
         (defn t1 [x] (try (if x (boom x) :fine) (catch Exception e [:caught (ex-data e)]) (finally (note :f1))))
         (defn t2 [x] (try (boom x) (finally (note :f2))))
         (defn t3 [x] (try (try (boom x) (catch Exception e (throw (ex-info \"again\" {:inner (ex-message e)})))) (catch Exception e [(ex-message e) (ex-data e)])))
         (defn t4 [n] (loop [i n acc []] (if (> i 0) (recur (dec i) (conj acc (try (if (odd? i) (boom i) i) (catch Exception e (- i))))) acc)))
         (defn t5 [n] (loop [i n] (if (> i 0) (do (try (note i) (finally (note :fin))) (recur (dec i))) :out)))
         (defn t5b [] (try (loop [i 3] (if (> i 0) (recur (dec i)) :looped)) (finally (note :t5b))))
         (defn t6 [n] (loop [i 0 s 0] (if (< i n) (let [v (try (/ 10 (- i 2)) (catch Exception e 0))] (recur (inc i) (+ s v))) s)))
         (defn t7 [x] (let [a 1 b (try (+ a x) (catch Exception e a))] [a b]))
         (defn t8 [] (try 1 2 3))
         (defn t9 [x] (try (boom x) (catch Exception e (let [m (ex-message e)] (str m \"!\")))))
         (defonce once (note :once))
         (defonce once (note :twice))
         (defn d1 [] (defonce inner (note :inner)) inner)",
        &[
            "(t1 1)", "(t1 nil)", "(t2 3)", "(t3 4)", "(t4 5)", "[(t5 3) @log]", "[(t5b) @log]", "(fn [] (try (recur) (catch Exception e 1)))", "(t6 5)", "(t7 2)", "(t7 :k)",
            "(t8)", "(t9 1)", "[once @log]", "[(d1) (d1) @log]",
            "(try (boom 1) (catch Exception e (ex-data e)))", "(loop [i 0 acc 0] (if (< i 4) (recur (inc i) (+ acc i)) acc))",
            "(do (def top-a 1) (defonce top-b (+ top-a 1)) (defonce top-b 9) [top-a top-b])",
            "(let [x 2] (try (boom x) (catch Exception e (* x 10)) (finally (note :top))))",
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
        "field_reads_answer_the_same_through_the_cache",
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
        "errors_name_the_same_places",
        "(defn inner [x]\n  (+ x nil))\n(defn outer [y]\n  (inner (* y 2)))\n(defn unknown [] (no-such-fn 1))\n(defn bad-call [] (5 1))",
        &["(outer 2)", "(unknown)", "(bad-call)", "(nth [1 2] 5)", "(outer \"s\")"],
    );
}

#[test]
fn redefinition_takes_effect_at_once() {
    same(
        "redefinition_takes_effect_at_once",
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
                "deep_recursion_is_the_same_error",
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
    let mut rt = Runtime::new();
    rt.load("(defn spin [] (loop [i 0] (recur (inc i)))) (defn spin-calls [n] (spin-calls (inc n)))").unwrap();
    let e = gay_ys::eval::with_time_limit(50.0, || rt.call("spin", &[])).unwrap_err();
    assert_eq!(e.kind, gay_ys::ErrorKind::Timeout, "{e}");
}

/// What the debugger records: every stop (where, how deep,
/// what kind, the locals) and every frame.
/// Each run is on a thread of its own: the debugger's last call position is
/// per thread, and a top-level call records it as its caller's.
fn debug_run(src: &str, f: &str, args: &[Value], watch: gay_ys::debug::Watch) -> String {
    let (src, f) = (src.to_string(), f.to_string());
    let args: Vec<String> = args.iter().map(pr_str).collect();
    std::thread::spawn(move || {
        let args: Vec<Value> = args.iter().map(|a| Runtime::new().load(a).unwrap()).collect();
        debug_run_here(&src, &f, &args, watch)
    })
    .join()
    .unwrap()
}

fn debug_run_here(src: &str, f: &str, args: &[Value], watch: gay_ys::debug::Watch) -> String {
    let mut rt = Runtime::new();
    rt.load_named("game.clj", src).unwrap();
    rt.debug(Some(watch));
    let r = rt.call(f, args);
    let rec = rt.debug_take();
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
    let mut answers = Vec::new();
    for (f, args) in &calls {
        for w in &watches {
            answers.push(format!("{f} {w:?}\n=> {}", debug_run(src, f, args, w.clone())));
        }
    }
    check("the_debugger_records_the_same_stops", answers);
}

#[test]
fn the_profiler_counts_the_same_calls() {
    let src = "(defn leaf [x] (* x 2))\n(defn mid [x] (+ (leaf x) (leaf (inc x))))\n\
               (defn top [n] (reduce (fn [a i] (+ a (mid i))) 0 (range n)))\n(defn fib [n] (if (< n 2) n (+ (fib (- n 1)) (fib (- n 2)))))\n";
    let mut out = Vec::new();
    {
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
        out.push(format!("{rows:?}\n{stacks:?}"));
    }
    assert!(out[0].contains("\"fib\""), "{}", out[0]);
    check("the_profiler_counts_the_same_calls", out);
}

/// A `recur` in a `try`'s catch or finally reaches the loop (or fn) around
/// the `try`: the compiler refuses it only in the body. 0.4.0 answered these
/// on both cores (its tree evaluator ran `try`); they aren't in the golden
/// file, which was recorded before this case was found.
#[test]
fn recur_from_catch_or_finally_goes_to_the_loop_around_the_try() {
    let src = "(defn boom [x] (throw (ex-info \"boom\" {:x x})))
               (def log (atom []))
               (defn note [x] (swap! log conj x) x)
               (defn c1 [n] (if (< n 3) (try (boom n) (catch Exception e (recur (inc n)))) n))
               (defn c2 [] (loop [i 0 acc []] (if (< i 3) (try (boom i) (catch Exception e (recur (inc i) (conj acc (:x (ex-data e)))))) acc)))
               (defn c3 [] (loop [i 0] (if (< i 3) (try i (finally (recur (inc i)))) i)))
               (defn c4 [] (loop [i 0] (if (< i 2) (try (boom i) (catch Exception e (recur (inc i))) (finally (note :fin))) [:done i @log])))";
    for (expr, want) in [
        ("(c1 0)", "ok 3"),
        ("(c2)", "ok [0 1 2]"),
        ("(c3)", "ok 3"),
        ("(c4)", "ok [:done 2 [:fin :fin]]"),
        ("(loop [i 0] (if (< i 3) (try (boom i) (catch Exception e (recur (inc i)))) i))", "ok 3"),
    ] {
        assert_eq!(run(src, expr), want, "{expr}");
    }
}
