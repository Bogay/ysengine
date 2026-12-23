//! clojure.core and clojure.math functions added for the example games:
//! partition-by, update-vals, update-keys, memoize, replace-first, a function
//! as a replacement (#464), and the rest of clojure.math (#473).

use gay_ys::Runtime;

fn same(rt: &mut Runtime, got: &str, want: &str) {
    let g = rt.load(got).unwrap_or_else(|e| panic!("{got}: {e:?}"));
    let w = rt.load(want).unwrap();
    assert!(g == w, "{got}: got {g:?}, want {w:?}");
}

fn near(rt: &mut Runtime, got: &str, want: f64) {
    match rt.load(got).unwrap_or_else(|e| panic!("{got}: {e:?}")) {
        gay_ys::value::Value::Float(x) => assert!((x - want).abs() < 1e-12, "{got}: {x} != {want}"),
        v => panic!("{got}: not a float: {v:?}"),
    }
}

#[test]
fn partition_by_splits_runs() {
    let mut rt = Runtime::new();
    same(&mut rt, "(partition-by odd? [1 3 2 4 5])", "'((1 3) (2 4) (5))");
    same(&mut rt, "(partition-by identity [])", "'()");
    same(&mut rt, "(partition-by count [\"a\" \"b\" \"cc\"])", "'((\"a\" \"b\") (\"cc\"))");
}

#[test]
fn update_vals_and_keys() {
    let mut rt = Runtime::new();
    same(&mut rt, "(update-vals {\"a\" 1 \"b\" 2} inc)", "{\"a\" 2 \"b\" 3}");
    same(&mut rt, "(update-keys {\"a\" 1} keyword)", "{:a 1}");
    same(&mut rt, "(update-vals nil inc)", "{}");
    assert!(rt.load("(update-vals [1] inc)").is_err());
}

#[test]
fn memoize_calls_once_per_arguments() {
    let mut rt = Runtime::new();
    rt.load("(def calls (atom 0)) (def slow (memoize (fn [a b] (swap! calls inc) (+ a b))))")
        .unwrap();
    same(&mut rt, "[(slow 1 2) (slow 1 2) (slow 2 1) @calls]", "[3 3 3 2]");
    // nil and false results are kept too.
    rt.load("(def n (atom 0)) (def f (memoize (fn [x] (swap! n inc) nil)))").unwrap();
    same(&mut rt, "[(f 1) (f 1) @n]", "[nil nil 1]");
}

#[test]
fn replace_first_and_function_replacements() {
    let mut rt = Runtime::new();
    same(&mut rt, "(clojure.string/replace-first \"a-b-c\" \"-\" \"+\")", "\"a+b-c\"");
    same(&mut rt, "(clojure.string/replace-first \"a1b22\" #\"\\d+\" \"#\")", "\"a#b22\"");
    same(&mut rt, "(clojure.string/replace \"a1b22\" #\"\\d+\" (fn [m] (str (count m))))", "\"a1b2\"");
    same(&mut rt, "(clojure.string/replace \"k=v\" #\"(\\w)=(\\w)\" (fn [[_ a b]] (str b a)))", "\"vk\"");
    same(&mut rt, "(clojure.string/replace-first \"xx\" \"x\" (fn [m] \"y\"))", "\"yx\"");
    same(&mut rt, "(clojure.string/replace \"a1\" #\"(\\d)\" \"<$1>\")", "\"a<1>\"");
}

#[test]
fn the_rest_of_clojure_math() {
    let mut rt = Runtime::new();
    near(&mut rt, "(clojure.math/asin 1.0)", std::f64::consts::FRAC_PI_2);
    near(&mut rt, "(clojure.math/acos 1.0)", 0.0);
    near(&mut rt, "(clojure.math/sinh 0.0)", 0.0);
    near(&mut rt, "(clojure.math/cosh 0.0)", 1.0);
    near(&mut rt, "(clojure.math/tanh 0.0)", 0.0);
    near(&mut rt, "(clojure.math/cbrt 27.0)", 3.0);
    near(&mut rt, "(clojure.math/hypot 3 4)", 5.0);
    near(&mut rt, "(clojure.math/expm1 0.0)", 0.0);
    near(&mut rt, "(clojure.math/log1p 0.0)", 0.0);
    near(&mut rt, "(clojure.math/signum -2.5)", -1.0);
    near(&mut rt, "(clojure.math/to-degrees clojure.math/PI)", 180.0);
    near(&mut rt, "(clojure.math/to-radians 180)", std::f64::consts::PI);
    same(&mut rt, "[(clojure.math/floor-div -7 2) (clojure.math/floor-mod -7 2) (clojure.math/floor-mod 7 -2)]", "[-4 1 -1]");
    assert!(rt.load("(clojure.math/floor-div 1 0)").is_err());
    // Long/MIN_VALUE by -1 overflows to itself, as in Java, without a panic.
    same(&mut rt, "(let [m (- -9223372036854775807 1)] [(= m (clojure.math/floor-div m -1)) (clojure.math/floor-mod m -1)])", "[true 0]");
}

#[test]
fn m4_mul_and_compose_natives() {
    // The prelude's m4-mul and m4-compose call these (#550).
    let mut rt = Runtime::new();
    let id = "[1 0 0 0 0 1 0 0 0 0 1 0 0 0 0 1]";
    let t = "[1 0 0 0 0 1 0 0 0 0 1 0 1 2 3 1]";
    // Whole numbers stay integers (a cell with a float in it is a float,
    // as YS's arithmetic makes it); a * b applies b first.
    same(&mut rt, &format!("(gay.m4/mul {id} {t})"), t);
    same(&mut rt, &format!("(gay.m4/mul {t} {t})"), "[1 0 0 0 0 1 0 0 0 0 1 0 2 4 6 1]");
    same(&mut rt, &format!("(gay.m4/mul {t} [2.0 0 0 0 0 2 0 0 0 0 2 0 0 0 0 1])"), "[2.0 0.0 0.0 0.0 0 2 0 0 0 0 2 0 1 2 3 1]");
    // T * R * S: a quarter yaw and scale 2 send [1 0 0] to [1 2 1].
    rt.load("(def m (gay.m4/compose [1 2 3] (/ clojure.math/PI 2) 2))").unwrap();
    near(&mut rt, "(+ (nth m 0) (nth m 12))", 1.0);
    near(&mut rt, "(+ (nth m 2) (nth m 14))", 1.0);
    same(&mut rt, "(gay.m4/compose [1 2 3] nil 1)", t);
    // A zero quaternion is no turn, as quat-norm makes it.
    same(&mut rt, "(gay.m4/compose [1 2 3] [0 0 0 0] 1)", t);
    // nil or a short vector is an error, as in the YS versions.
    assert!(rt.load(&format!("(gay.m4/mul nil {id})")).is_err());
    assert!(rt.load(&format!("(gay.m4/mul {id} [1 2 3])")).is_err());
    assert!(rt.load("(gay.m4/compose nil nil 1)").is_err());
    assert!(rt.load("(gay.m4/compose [1 2 3] [1 2] 1)").is_err());
    assert!(rt.load("(gay.m4/compose [1 2 3] nil nil)").is_err());
}

#[test]
fn last_index_of_from() {
    let mut rt = Runtime::new();
    same(&mut rt, "(clojure.string/last-index-of \"abcabc\" \"a\")", "3");
    same(&mut rt, "(clojure.string/last-index-of \"abcabc\" \"a\" 2)", "0");
    same(&mut rt, "(clojure.string/last-index-of \"abcabc\" \"a\" 3)", "3");
    same(&mut rt, "(clojure.string/last-index-of \"abcabc\" \"bc\" 4)", "4");
    same(&mut rt, "(clojure.string/last-index-of \"abcabc\" \"bc\" 3)", "1");
    same(&mut rt, "(clojure.string/last-index-of \"abcabc\" \"a\" 99)", "3");
    same(&mut rt, "(clojure.string/last-index-of \"abcabc\" \"b\" 0)", "nil");
    same(&mut rt, "(clojure.string/last-index-of \"abcabc\" \"a\" -1)", "nil");
    // Characters, not bytes.
    same(&mut rt, "(clojure.string/last-index-of \"茶a茶a\" \"茶\" 1)", "0");
    same(&mut rt, "(clojure.string/last-index-of \"茶a茶a\" \"a\" 2)", "1");
}

#[test]
fn split_drops_trailing_empty_strings_like_clojure() {
    let mut rt = Runtime::new();
    same(&mut rt, r#"(clojure.string/split "a\nb\n\n" #"\n")"#, r#"["a" "b"]"#);
    same(&mut rt, r#"(split "a\nb\n\n" #"\n")"#, r#"["a" "b"]"#);
    same(&mut rt, r#"(clojure.string/split "a,,b,," #",")"#, r#"["a" "" "b"]"#);
    same(&mut rt, r#"(clojure.string/split ",a" #",")"#, r#"["" "a"]"#);
    same(&mut rt, r#"(clojure.string/split ",," #",")"#, "[]");
    same(&mut rt, r#"(clojure.string/split "" #",")"#, r#"[""]"#);
    // a negative limit keeps them, a positive one caps the count
    same(&mut rt, r#"(clojure.string/split "a,b,," #"," -1)"#, r#"["a" "b" "" ""]"#);
    same(&mut rt, r#"(clojure.string/split "a,b,," #"," 0)"#, r#"["a" "b"]"#);
    same(&mut rt, r#"(clojure.string/split "a,b,c,," #"," 2)"#, r#"["a" "b,c,,"]"#);
}

#[test]
fn split_lines_drops_trailing_empty_lines_like_clojure() {
    let mut rt = Runtime::new();
    same(&mut rt, r#"(clojure.string/split-lines "a\nb\n\n")"#, r#"["a" "b"]"#);
    same(&mut rt, r#"(clojure.string/split-lines "a\r\nb\r\n")"#, r#"["a" "b"]"#);
    same(&mut rt, r#"(clojure.string/split-lines "a\n\nb")"#, r#"["a" "" "b"]"#);
    same(&mut rt, r#"(lines "a\nb\n")"#, r#"["a" "b"]"#);
}

#[test]
fn re_matches_reads_negated_classes_as_re_find_does() {
    let mut rt = Runtime::new();
    same(&mut rt, r#"(re-matches #"a([\s\S]*)b" "ax\nb")"#, r#"["ax\nb" "x\n"]"#);
    same(&mut rt, r#"(re-matches #"[\W\d]+" "1-2")"#, r#""1-2""#);
    same(&mut rt, r#"(re-matches #"[\s\S]" "ab")"#, "nil");
}
