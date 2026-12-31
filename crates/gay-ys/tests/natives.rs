//! Every clojure.core function ysc defines in Rust, called with too few, too
//! many and wrongly typed arguments: it may return an error, never panic
//! (games, the REPL and the editor's Code tool call them with anything).

use std::panic::{AssertUnwindSafe, catch_unwind};
use gay_ys::{Runtime, value::Value};

const SAMPLES: &[&str] = &[
    "nil", "true", "0", "2", "-1", "1.5", "\"ab\"", ":k", "'s", "[1 2]", "{:a 1}", "#{1}", "'(1 2)",
    "inc", "#\"a\"", "(map inc [1])", "[]",
];
// No atom among them: swap! and reset! would put the shared sample atom
// inside itself, and printing that never ends (natives_take_atoms has one
// fresh atom per call).

// Too slow or endless with some arguments: (iterate inc 0) is fine lazily,
// but `doall` / `count` on it would never end. None of the samples is endless.
const SKIP: &[&str] = &[];

thread_local! {
    static LAST: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// `YSC_PROBE=1 cargo test -p gay-ys --test natives probe -- --nocapture`: the
/// fewest arguments each native takes without an index panic (for the
/// table in core.rs).
#[test]
fn probe() {
    if std::env::var("YSC_PROBE").is_err() {
        return;
    }
    let mut rt = Runtime::new();
    let samples: Vec<Value> = SAMPLES.iter().map(|s| rt.load(s).unwrap()).collect();
    std::panic::set_hook(Box::new(|info| LAST.with(|l| *l.borrow_mut() = info.to_string())));
    let from = std::env::var("YSC_PROBE").unwrap_or_default();
    for name in rt.core_names() {
        if name.as_str() < from.as_str() {
            continue;
        }
        eprintln!("probing {name}");
        let Ok(f) = rt.load(&name) else { continue };
        if !matches!(&f, Value::Fn(_)) {
            continue;
        }
        let mut need = 0;
        let mut other = Vec::new();
        for n in 0..=3usize {
            // every combo of n samples
            let total = samples.len().pow(n as u32);
            for k in 0..total {
                let mut args = Vec::new();
                let mut x = k;
                for _ in 0..n {
                    args.push(samples[x % samples.len()].clone());
                    x /= samples.len();
                }
                if catch_unwind(AssertUnwindSafe(|| rt.with_env(|| gay_ys::eval::call(&f, &args)))).is_err() {
                    let msg = LAST.with(|l| l.borrow().clone());
                    if msg.contains("out of bounds") || msg.contains("range end index") || msg.contains("range start index") || msg.contains("slice index") {
                        need = need.max(n + 1);
                    } else if other.len() < 3 {
                        let shown: Vec<String> = args.iter().map(gay_ys::value::pr_str).collect();
                        other.push(format!("({name} {}) => {msg}", shown.join(" ")));
                    }
                }
            }
        }
        println!("ARITY {name} {need}");
        for o in other {
            println!("OTHER {o}");
        }
    }
}

#[test]
fn natives_never_panic() {
    let mut rt = Runtime::new();
    let samples: Vec<Value> = SAMPLES.iter().map(|s| rt.load(s).unwrap()).collect();
    let names: Vec<String> = rt.core_names();
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let mut bad = Vec::new();
    let mut calls = 0;
    for name in &names {
        if SKIP.contains(&name.as_str()) {
            continue;
        }
        let Ok(f) = rt.load(&format!("(var {name})")).or_else(|_| rt.load(name)) else { continue };
        if !matches!(&f, Value::Fn(_) | Value::Var(_)) {
            continue;
        }
        let mut combos: Vec<Vec<Value>> = vec![vec![]];
        for n in 1..=3 {
            let mut next = Vec::new();
            for c in combos.iter().filter(|c| c.len() == n - 1) {
                for s in &samples {
                    let mut c = c.clone();
                    c.push(s.clone());
                    next.push(c);
                }
            }
            combos.extend(next);
        }
        // A few longer calls.
        for n in 4..=6 {
            combos.push(vec![samples[3].clone(); n]);
            combos.push(vec![samples[0].clone(); n]);
        }
        for args in combos {
            calls += 1;
            let r = catch_unwind(AssertUnwindSafe(|| rt.with_env(|| gay_ys::eval::call(&f, &args))));
            if r.is_err() {
                let shown: Vec<String> = args.iter().map(gay_ys::value::pr_str).collect();
                bad.push(format!("({name} {})", shown.join(" ")));
                break;
            }
        }
    }
    std::panic::set_hook(prev);
    assert!(calls > 200 * 18 * 18 * 18, "only {calls} calls");
    assert!(bad.is_empty(), "{} natives panic:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn natives_take_atoms() {
    let mut rt = Runtime::new();
    for src in [
        "(swap! (atom 1))",
        "(swap! (atom 1) inc 2 3)",
        "(reset! (atom 1))",
        "(deref)",
        "(let [a (atom 1)] (reset! a a) (pr-str a))",
        "(let [a (atom 1)] (reset! a [a {:k a}]) (str a))",
    ] {
        let _ = rt.load(src);
    }
    assert_eq!(
        rt.load("(let [a (atom 1)] (reset! a a) (pr-str a))").unwrap(),
        Value::str("#atom[#atom[...]]")
    );
}

/// The edge cases the fuzz fixes touch, with libys's answers.
#[test]
fn fuzz_fixes_match_libys() {
    let mut rt = Runtime::new();
    for (src, want) in [
        ("(vec (partition -1 [1 2 3]))", "[]"),
        ("(bit-shift-right -8 65)", "-4"),
        ("(unsigned-bit-shift-right -1 -1)", "1"),
        ("(mul+ \"ab\" -2)", "\"\""),
        ("(assoc-in {} [] 1)", "{nil 1}"),
        ("(update-in {} [] str)", "{nil \"\"}"),
        ("(into)", "[]"),
    ] {
        let got = rt.load(src).unwrap();
        let want = rt.load(want).unwrap();
        assert_eq!(got, want, "{src}");
    }
}

/// What the comparison with Babashka found (examples/babashka), with Clojure's answers. The first ones
/// stopped the whole program.
#[test]
fn the_smallest_whole_number_divides() {
    let mut rt = Runtime::new();
    rt.load("(def least (- -9223372036854775807 1))").unwrap();
    for (src, want) in [
        ("(quot least -1)", "least"),
        ("(rem least -1)", "0"),
        ("(mod least -1)", "0"),
        ("(abs least)", "least"),
        ("(/ least -1)", "9223372036854775808.0"),
        ("(div+ least -1)", "9223372036854775808.0"),
        ("(disj nil 1)", "nil"),
        ("[(nth nil -1) (nth nil -1 5) (apply nth [nil -1])]", "[nil 5 nil]"),
        // These counted past the largest number and round again, until the memory was gone.
        ("(range 5 least least)", "[5 (+ least 5)]"),
        ("(range 9223372036854775806 9223372036854775807 5)", "[9223372036854775806]"),
    ] {
        let got = rt.load(src).unwrap();
        let want = rt.load(want).unwrap();
        assert_eq!(got, want, "{src}");
    }
}

/// A NaN and a float divided by 0, with Clojure's answers (a test of each kind of code: natives,
/// the VM's own steps, and functions passed on).
#[test]
fn nan_and_zero_as_in_clojure() {
    let mut rt = Runtime::new();
    rt.load(
        "(def nan (clojure.math/sqrt -1))
         (defn all [a b] [(< a b) (> a b) (<= a b) (>= a b) (== a b) (= a b)])
         (defn nan? [x] (not= x x))",
    )
    .unwrap();
    for (src, want) in [
        ("(all nan 1)", "(vec (repeat 6 false))"),
        ("(all 1.5 nan)", "(vec (repeat 6 false))"),
        ("(all nan nan)", "(vec (repeat 6 false))"),
        ("(mapv (fn [f] (f 1 nan 2)) [< > <= >= ==])", "(vec (repeat 5 false))"),
        ("[(compare nan 1) (compare 1 nan) (compare [nan] [1])]", "[0 0 0]"),
        ("(mapv nan? [(max 1 nan) (max nan 1) (max 1 nan 2) (min 1 nan) (min nan 1) (min 1 nan 0)])", "(vec (repeat 6 true))"),
        ("[(max 1 2.0) (min 1 1.0) (max 1.0 1)]", "[2.0 1.0 1]"),
        ("(max-key (fn [x] (if (= x 1) nan x)) 1 5 3)", "5"),
        ("(max-key (fn [x] (if (= x 9) nan x)) 1 5 9 3)", "5"),
        ("(min-key (fn [x] (if (= x 1) nan x)) 5 1 3)", "1"),
    ] {
        let got = rt.load(src).unwrap();
        let want = rt.load(want).unwrap();
        assert_eq!(got, want, "{src}");
    }
    for f in ["quot", "rem", "mod", "/"] {
        for args in ["1.5 0.0", "1.5 0", "1 0.0", "0.0 -0.0"] {
            let e = rt.load(&format!("({f} {args})")).unwrap_err();
            assert!(e.message.contains("divide by zero"), "({f} {args}): {e}");
        }
    }
}

/// A NaN among the items, or a comparator that makes no order, loses none of them and never panics
/// (the standard library's sort does, from 21 items on).
#[test]
fn sorting_without_an_order_keeps_every_item() {
    let mut rt = Runtime::new();
    rt.load(
        "(def nan (clojure.math/sqrt -1))
         (defn item [i s] (mod (* (+ i s) (+ i 7919)) 1013))
         (defn key [i s] (if (= 0 (mod (item i s) 3)) nan (item i s)))
         (defn odd [a b] (= 0 (mod (+ (* a 31) (* b 17)) 3)))
         (defn whole? [n xs] (= (set (range n)) (set xs)))
         (defn check [n s]
           (and (= n (count (sort (map (fn [i] (key i s)) (range n)))))
                (whole? n (sort-by (fn [i] (key i s)) (range n)))
                (whole? n (sort odd (range n)))
                (whole? n (sort-by identity odd (range n)))))",
    )
    .unwrap();
    let ok = rt.load("(every? (fn [n] (every? (fn [s] (check n s)) (range 40))) [0 1 2 3 25 33 64 200])").unwrap();
    assert_eq!(ok, rt.load("true").unwrap());
    // Equal items stay in their order, with every kind of comparator.
    for by in ["", "< ", "<= ", "(fn [a b] (- a b)) ", "compare "] {
        let src = format!("(sort-by (fn [i] (quot i 10)) {by}[31 5 12 38 3 19 30 11])");
        let want = if by == "<= " { "[3 5 11 19 12 30 38 31]" } else { "[5 3 12 19 11 31 38 30]" };
        assert_eq!(rt.load(&src).unwrap(), rt.load(want).unwrap(), "{src}");
    }
}
