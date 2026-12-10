//! The Clojure this crate compiles runs on ysc, the engine's YS runtime, and
//! the blocks' source lines give ysc a line map that points at YS lines.

use gay_ys_front::compile_blocks;

/// Join the blocks one per line, as `Runtime::load_mapped` wants them: every
/// Clojure line of a block maps to the YS line its document starts on.
fn load(rt: &mut gay_ys::Runtime, file: &str, src: &str) -> Result<gay_ys::value::Value, gay_ys::Error> {
    let blocks = compile_blocks(src).expect("compiles");
    let mut clj = String::new();
    let mut lines = Vec::new();
    for b in &blocks {
        for _ in b.code.split('\n') {
            lines.push((file.to_string(), b.line + 1));
        }
        clj.push_str(&b.code);
        clj.push('\n');
    }
    rt.load_mapped(file, &clj, &lines)
}

#[test]
fn compiled_code_runs() {
    let mut rt = gay_ys::Runtime::new();
    let v = load(&mut rt, "add.ys", "!ys-0\ndefn add(a b=1): a + b\n=>: add(41)\n").unwrap();
    assert_eq!(gay_ys::value::pr_str(&v), "42");
    let v = load(&mut rt, "data.ys", "!ys-0\nnums =: range(1 5)\n--- !data\ntotal:: reduce(+ nums)\nnames: [a, b]\n")
        .unwrap();
    assert_eq!(gay_ys::value::pr_str(&v), r#"{"total" 10, "names" ["a" "b"]}"#);
}

/// A plugin's names can live under its own namespace: `defn hex/step(x)`
/// defines `hex/step` (GAY Engine's extension: upstream YS takes only
/// plain names after `defn`), and `hex/size =: 3` a value.
#[test]
fn slash_names_define_and_call() {
    let mut rt = gay_ys::Runtime::new();
    let v = load(
        &mut rt,
        "hx.ys",
        "!ys-0\nhx/size =: 3\ndefn hx/twice(x): x * 2\ndefn- hx/quad(x): hx/twice(hx/twice(x))\n=>: hx/quad(hx/size)\n",
    )
    .unwrap();
    assert_eq!(gay_ys::value::pr_str(&v), "12");
}

#[test]
fn errors_point_at_the_ys_document() {
    let mut rt = gay_ys::Runtime::new();
    let e = load(&mut rt, "bad.ys", "!ys-0\nx =: 1\n--- !code\n\nno-such-fn: x\n").unwrap_err();
    assert!(e.at.iter().any(|l| l.file == "bad.ys" && l.line == 3), "{e}");
}
