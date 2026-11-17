//! Runtime behaviour: isolation between instances, error positions.

use ysc::{Runtime, value::Value};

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
}

#[test]
fn malformed_special_forms_are_errors() {
    let mut rt = Runtime::new();
    for (src, n) in [("(if)", 0), ("(if true)", 1), ("(if true 1 2 3)", 4)] {
        let e = rt.load(src).unwrap_err();
        assert!(e.message.contains(&format!("wrong number of args to if, had: {n}")), "{e}");
    }
    assert_eq!(rt.load("(if false 1)").unwrap(), Value::Nil);
    for src in ["(fn*)", "(let*)", "(let* [x])", "(loop*)", "(def)", "(defonce x)", "(throw)", "(var)", "(defmacro)", "(try (catch))", "(try 1 (catch E))"] {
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
