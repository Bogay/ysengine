//! The register VM (`ysc::vm`) answers as the tree evaluator does: the same
//! values, the same errors at the same places. Each program runs in a fresh
//! runtime on both cores; scripts/vm-parity.sh does the same for whole games.

use ysc::Runtime;
use ysc::value::pr_str;

/// Load `src` and evaluate `expr` on one core: the value, or the error with
/// its kind and every location.
fn run(vm: bool, src: &str, expr: &str) -> String {
    ysc::vm::set_enabled(vm);
    let mut rt = Runtime::new();
    let out = match rt.load_named("prog.clj", src).and_then(|_| rt.load_named("expr.clj", expr)) {
        Ok(v) => format!("ok {}", pr_str(&v)),
        Err(e) => format!("err {:?} {} {:?}", e.kind, e.message, e.at),
    };
    ysc::vm::set_enabled(false);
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
        ysc::vm::set_enabled(vm);
        let mut rt = Runtime::new();
        rt.load("(defn spin [] (loop [i 0] (recur (inc i)))) (defn spin-calls [n] (spin-calls (inc n)))").unwrap();
        let e = ysc::eval::with_time_limit(50.0, || rt.call("spin", &[])).unwrap_err();
        assert_eq!(e.kind, ysc::ErrorKind::Timeout, "vm {vm}: {e}");
        ysc::vm::set_enabled(false);
    }
}
