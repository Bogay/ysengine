//! The core operators compiled in place (`Expr::Prim`: `a + b`, `a < b`,
//! `f.x` ...) must answer exactly as their natives do, errors included.
//! Each case runs `(op a b)` (the in-place path) and `(apply op [a b])`
//! (a call of the native) and compares the printed answers.

const OPS: [&str; 22] = [
    "+", "add", "add+", "-", "sub", "sub+", "*", "mul", "mul+", "div", "div+", "<", "lt", ">", "gt", "<=", "le",
    ">=", "ge", "get+", "/", "max",
];

const VALUES: [&str; 22] = [
    "0",
    "1",
    "-7",
    "3",
    "9223372036854775807",
    "-9223372036854775808",
    "0.0",
    "-0.0",
    "1.5",
    "-2.25",
    "1e308",
    "(clojure.math/sqrt -1)",
    "(* 1e308 10)",
    "nil",
    "\"3\"",
    "\"ab\"",
    "true",
    "[1 2]",
    "{\"x\" 1, :y 2}",
    "{'x 5, \"x\" 6, :x 7}",
    "'x",
    "'y",
];

fn answer(rt: &mut gay_ys::Runtime, code: &str) -> String {
    match rt.load(code) {
        Ok(v) => {
            // Ints and floats print alike for whole numbers; keep the type.
            let ty = match &v {
                gay_ys::value::Value::Int(_) => "int",
                gay_ys::value::Value::Float(f) if f.is_sign_negative() => "float-",
                gay_ys::value::Value::Float(_) => "float",
                _ => "other",
            };
            format!("{ty} {}", gay_ys::value::pr_str(&v))
        }
        // The message, without the position (the three forms differ there).
        Err(e) => {
            let msg = e.message.lines().next().unwrap_or("");
            let msg = msg.rsplit_once(": ").map_or(msg, |(_, m)| m);
            format!("error {msg}")
        }
    }
}

#[test]
fn operators_in_place_answer_as_their_natives() {
    let mut rt = gay_ys::Runtime::new();
    let mut bad = Vec::new();
    let mut n = 0;
    for op in OPS {
        for a in VALUES {
            for b in VALUES {
                // A string times a huge count asks for that much memory.
                if op == "mul+" && (a.starts_with('"') || b.starts_with('"')) {
                    continue;
                }
                let fast = answer(&mut rt, &format!("(let [a {a} b {b}] ({op} a b))"));
                let fast_const = answer(&mut rt, &format!("({op} {a} {b})"));
                let native = answer(&mut rt, &format!("(apply {op} [{a} {b}])"));
                n += 1;
                if fast != native || fast_const != native {
                    bad.push(format!("({op} {a} {b}): in place {fast} / {fast_const}, native {native}"));
                }
            }
        }
    }
    assert!(n > 9_000);
    assert!(bad.is_empty(), "{} of {n} differ:\n{}", bad.len(), bad.join("\n"));
}

/// A game's own `+` (or `get+`) is called, not core's.
#[test]
fn a_game_redefining_an_operator_is_called() {
    let mut rt = gay_ys::Runtime::new();
    rt.load("(defn + [a b] (str a \"+\" b))").unwrap();
    rt.load("(defn get+ [m k] :mine)").unwrap();
    assert_eq!(answer(&mut rt, "(+ 1 2)"), "other \"1+2\"");
    assert_eq!(answer(&mut rt, "(get+ {\"x\" 1} 'x)"), "other :mine");
}

/// The cases where a fast path could most easily drift from the native.
#[test]
fn edge_cases() {
    let mut rt = gay_ys::Runtime::new();
    for (code, want) in [
        ("(let [a -0.0] (+ a -0.0))", "float 0.0"),
        ("(let [a -0.0] (add+ a -0.0))", "float- 0.0"),
        ("(let [a 7] (div a 2))", "float 3.5"),
        ("(let [a 8] (div a 2))", "int 4"),
        ("(let [a 1.5] (div a 0))", "error divide by zero"),
        ("(let [a 9223372036854775807] (+ a 1))", "error integer overflow"),
        ("(let [a (clojure.math/sqrt -1)] (< a 1))", "other true"),
        ("(let [f {\"x\" 1, :x 2}] (get+ f 'x))", "int 1"),
        ("(let [f {:x 2, 'x 3}] (get+ f 'x))", "int 3"),
        ("(let [f {:y 2}] (get+ f 'x))", "other nil"),
        ("(let [a \"3\"] (add+ 1 a))", "int 4"),
    ] {
        assert_eq!(answer(&mut rt, code), want, "{code}");
    }
}

/// `hash-map` and `%` with constant keys are built without key lookups
/// (`Expr::MapOf`); they must make the same map as the native, in the same
/// order, and leave the native to cases with repeated or computed keys.
#[test]
fn map_literals_with_constant_keys_answer_as_the_native() {
    let mut rt = gay_ys::Runtime::new();
    for (args, vals) in [
        ("\"x\" a \"y\" b", "1 2.5"),
        (":k a 1 b", "\"s\" nil"),
        ("\"x\" a \"x\" b", "1 2"),
        ("\"x\" a :x b 'x a", "[1] {}"),
        ("(str \"x\") a \"y\" b", "1 2"),
        ("\"a\" a \"b\" b \"c\" a \"d\" b \"e\" a", "0 -0.0"),
    ] {
        for f in ["hash-map", "%"] {
            let fast = answer(&mut rt, &format!("(let [[a b] [{vals}]] ({f} {args}))"));
            let native = answer(&mut rt, &format!("(let [[a b] [{vals}]] (apply {f} [{args}]))"));
            assert_eq!(fast, native, "({f} {args}) with {vals}");
            let keys = answer(&mut rt, &format!("(let [[a b] [{vals}]] (vec (keys ({f} {args}))))"));
            let keys_native = answer(&mut rt, &format!("(let [[a b] [{vals}]] (vec (keys (apply {f} [{args}]))))"));
            assert_eq!(keys, keys_native, "keys of ({f} {args})");
        }
    }
    // A big one (past a small map's 32 keys) goes to the native.
    let pairs: Vec<String> = (0..40).map(|i| format!("\"k{i}\" {i}")).collect();
    let big = answer(&mut rt, &format!("(count (hash-map {}))", pairs.join(" ")));
    assert_eq!(big, "int 40");
}
