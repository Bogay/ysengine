//! Inputs the fuzzers (fuzz/, cargo xtask fuzz) found panicking: each must
//! now compile and run to a value or an error. Add new finds here.

use serde_json::json;

/// YS sources, as the REPL, the editor and hosted games run them.
const YS: &[&str] = &[
    // Natives called with too few arguments: (call), (inc), (apply f).
    "!ys-0\nfoo:\n  'bar':\n  \"baz\":\n  call:\n  nada::\n  =>:\n",
    "!ys-0\nx =: 2\nitems:\n- inc()\n",
    "!ys-0\nnested =: identity()\n",
    "!ys-0\na =: apply(inc)\n",
    "!ys-0\nb =: reduce(inc [])\n",
    // Odd binding vectors: let, loop, for, if-let, dotimes.
    "!ys-0\n: a =:\n  fn(*args): nil\nb =:\n ",
    "!ys-0\ndefn foo():\n  _!a _#try:*c =: 1 .. 10\n",
    "!ys-0\ndefn main(n=10):\n  loop a 0, b 1, i 1:\n    say: a\n    for  i < n:\n      recuv: b, (a + b), i.++\n",
    "!ys-0\nm1 =::\n  a: b\nfoo =:\n= when true: foo\nz: 1\n",
    // A macro called with no arguments at all.
    "!ys-0\nwhen:\n",
    "!ys-0\ncond:\n  a: b\n  c\n",
];

/// ysc's Clojure directly (what gay-ys-front never emits, but `eval`,
/// `read-string` and `load-string` reach).
const CLJ: &[&str] = &[
    "\\",
    "(a \\",
    "(str \\é \\x)",
    "\\é1",
    "(let [x])",
    "(loop [a 1 b] a)",
    "(for [x [1 2] :when] x)",
    "(for [] 1)",
    "(if-let [a] 1 2)",
    "(dotimes [n] n)",
    "(let [[a &] [1 2]] a)",
    "(let [[a :as] [1 2]] a)",
    "(fn ())",
    "(letfn [()] 1)",
    "(if-not)",
    "(condp)",
    "(-> )",
    "(assoc-in {} [] 1)",
    "(update-in {} [] identity)",
    "(into)",
    "(into [1])",
    "(Integer/parseInt \"ab\" 0)",
    "(Integer/parseInt \"ab\" 99)",
    "(bit-shift-right 2 -1)",
    "(unsigned-bit-shift-right -1 -1)",
    "(mul+ \"ab\" -1)",
    "(partition -1 [1 2 3])",
    "(partition 2 -1 [1 2 3])",
    "(let [a (atom 1)] (reset! a a) (str a))",
];

#[test]
fn fuzz_finds_are_errors_not_panics() {
    for src in YS {
        let mut ys = gay_ys_host::Instance::new();
        let _ = ys.eval_within(src, 100.0);
    }
    let mut rt = gay_ys::Runtime::new();
    for src in CLJ {
        let _ = rt.load(src);
    }
}

#[test]
fn fuzz_finds_lint_without_panics() {
    for src in YS {
        let sources = vec![("main.ys".to_string(), src.to_string())];
        for req in [
            json!({"op": "lint", "defs": true}),
            json!({"op": "complete", "prefix": "a", "file": "main.ys", "line": 2}),
            json!({"op": "def-of", "name": "foo", "file": "main.ys", "line": 2}),
            json!({"op": "refs", "name": "foo", "file": "main.ys", "line": 2, "col": 1}),
        ] {
            let _ = gay_ys_host::code::request(&req, &sources, "");
        }
    }
}

#[test]
fn too_few_args_is_an_arity_error() {
    let mut rt = gay_ys::Runtime::new();
    let e = rt.load("(inc)").unwrap_err();
    assert!(e.message.contains("wrong number of args (0) passed to inc"), "{}", e.message);
    let e = rt.load("(let [a 1 b] a)").unwrap_err();
    assert!(e.message.contains("even number of forms"), "{}", e.message);
    assert_eq!(rt.load("(into)").unwrap(), rt.load("[]").unwrap());
    assert_eq!(rt.load("(assoc-in {} [] 1)").unwrap(), rt.load("{nil 1}").unwrap());
    assert_eq!(rt.load("(bit-shift-right 256 -60)").unwrap(), gay_ys::value::Value::Int(256 >> 4));
}

/// Forms cut short, which `gay lint` and the editors read before the game runs.
#[test]
fn the_lint_reads_forms_with_empty_lists() {
    for form in ["()", "(fn* ())", "(fn* f ())", "(fn* ([]) ())", "(defn f ())", "(try (catch) ())", "(let* () ())", "(case () ())"] {
        for src in [format!("!ys-0\n=>: {form}\n"), format!("!ys-0\ndefn view(s ui): {form}\n")] {
            let sources = [("main.ys".to_string(), src.clone())];
            let answer = gay_ys_host::code::request(&json!({"op": "lint", "defs": true}), &sources, "");
            assert!(answer.is_ok(), "{src}: {answer:?}");
        }
    }
}
