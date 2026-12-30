//! YS to Clojure text against upstream YS.
//!
//! `compile.json` holds the YS inputs of YAMLScript 0.3.7's own tests
//! (`core/test/*.yaml` and its `.ys` files) and a few hundred mutants of them,
//! each with what libys 0.3.7's `yamlscript.compiler/compile` returned for it
//! (or `ERROR message`). It was made with
//! `crates/gay-ys-front/parity/parity.py --compile --upstream DIR --fuzz 400 --seed 3 --golden crates/gay-ys-front/tests/compile.json`
//! (removed after 0.3.0; commit d8922b0 has it).

use std::path::{Path, PathBuf};

use regex::Regex;
use gay_ys_front::{Stage, compile, compile_blocks};

/// Gensyms carry a global counter upstream; number them by first use.
fn normalize(text: &str) -> String {
    let re = Regex::new(r"\b((?:container|value|condition|values)__)[0-9]+").unwrap();
    let mut seen: Vec<String> = Vec::new();
    re.replace_all(text, |c: &regex::Captures| {
        let n = match seen.iter().position(|s| s == &c[0]) {
            Some(n) => n,
            None => {
                seen.push(c[0].to_string());
                seen.len() - 1
            }
        };
        format!("{}{n}", &c[1])
    })
    .into_owned()
}

fn compiled(src: &str) -> String {
    match compile(src) {
        Ok(code) => code,
        Err(e) => format!("ERROR {}", e.message),
    }
}

#[test]
fn matches_upstream() {
    let cases: Vec<serde_json::Value> = serde_json::from_str(include_str!("compile.json")).unwrap();
    assert!(cases.len() > 500, "the golden file looks truncated");
    let mut bad = Vec::new();
    for case in &cases {
        let (name, src, want) =
            (case["name"].as_str().unwrap(), case["src"].as_str().unwrap(), case["want"].as_str().unwrap());
        let got = compiled(src);
        if normalize(&got) != normalize(want) {
            bad.push(format!("{name}\n  want: {want}\n  got:  {got}"));
        }
    }
    assert!(bad.is_empty(), "{} of {} cases differ:\n{}", bad.len(), cases.len(), bad.join("\n"));
}

fn ys_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            // fuzz/corpus holds fuzzer-made inputs (gitignored), not repo files.
            let corpus = name == "corpus" && dir.ends_with("fuzz");
            if !name.starts_with('.') && !corpus && !matches!(&*name, "target" | "out" | "lib" | "node_modules" | "pkg")
            {
                ys_files(&path, out);
            }
        } else if name.ends_with(".ys") {
            out.push(path);
        }
    }
}

/// Every YS file in the repo (games, prelude, editor, plugins) compiles.
#[test]
fn repo_files_compile() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    ys_files(&root, &mut files);
    assert!(files.len() > 50, "found only {} .ys files under {}", files.len(), root.display());
    let failed: Vec<String> = files
        .iter()
        .filter_map(|f| {
            let src = std::fs::read_to_string(f).unwrap();
            compile(&src).err().map(|e| format!("{}: {e}", f.display()))
        })
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn pong_starts_with_its_declares() {
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/games/pong/main.ys")).unwrap();
    let code = compile(&src).unwrap();
    // More than 8 names: Glojure's hash-map order, not source order.
    assert!(code.starts_with(
        "(declare center-line bounce pressed? serve point ai-paddle space? from-lobby? step-ball center-ball \
         move-paddles paddles hud in-lobby)(def W 800)"
    ));
    assert!(code.ends_with(")))))))"));
}

#[test]
fn blocks_carry_their_source_line() {
    // As upstream's observer reports them: the 0-based line of a document's
    // first event.
    let blocks = compile_blocks("!ys-0\na =: 1\n--- !code\n\nsay: a\n").unwrap();
    let got: Vec<(&str, u32)> = blocks.iter().map(|b| (b.code.as_str(), b.line)).collect();
    assert_eq!(got, [("(+++ (def a 1))", 0), ("(+++ (say a))", 2)]);
}

#[test]
fn later_stage_errors_say_which() {
    let e = compile("!ys-0\nfoo: bar(\n").unwrap_err();
    assert_eq!(e.stage, Stage::Build);
    let e = compile("!ys-0\nrequire: foo\n").unwrap_err();
    assert_eq!(e.stage, Stage::Transform);
}

/// Broken input that libys rejects inside Glojure (`symbol`, `str/replace` on
/// nil) must not compile here either. Messages checked against libys 0.3.7.
#[test]
fn rejects_what_glojure_rejects() {
    for (src, want) in [
        ("!ys-0\nh::pick =: 1\n", "ERROR invalid symbol: h::pick"),
        ("!ys-0\na::rray =: !vec:\n- 1\n", "ERROR invalid symbol: a::rray"),
        ("!ys-0\ndefn foo(@a b=1 *c): nil\n", "ERROR no conversion to symbol"),
        ("!ys-0\ndefn foo:\n  ? (): 0\n  (a): a\n", "ERROR cannot call clojure.string function on nil"),
    ] {
        assert_eq!(compiled(src), want, "{src}");
    }
}

/// `defasks f(x): BODY` compiles to what `defn f(x):` with an `asks:` block does.
#[test]
fn defasks_is_defn_with_an_asks_block() {
    for (short, long) in [
        ("defasks f(a):\n  x =: g(a)\n  =>: x + 1\n", "defn f(a):\n  asks:\n    x =: g(a)\n    =>: x + 1\n"),
        ("defasks f(a): g(a)\n", "defn f(a):\n  asks: g(a)\n"),
        ("defasks- f():\n  say: 1\n  say: 2\n", "defn- f():\n  asks:\n    say: 1\n    say: 2\n"),
        ("defasks p/f(a b=2 & c):\n  g: a b c\n", "defn p/f(a b=2 & c):\n  asks:\n    g: a b c\n"),
        ("defasks f(a):\n  if a:\n    g: a\n    h: a\n", "defn f(a):\n  asks:\n    if a:\n      g: a\n      h: a\n"),
        ("defasks f:\n  (a): g(a)\n  (a b):\n    x =: g(a)\n    =>: x + b\n", "defn f:\n  (a):\n    asks: g(a)\n  (a b):\n    asks:\n      x =: g(a)\n      =>: x + b\n"),
        ("defasks f(a):\n  :: Says f.\n  g: a\n", "defn f(a):\n  :: Says f.\n  asks:\n    g: a\n"),
        // Called before its line: declared, as a defn is.
        ("defn main(): f(1)\ndefasks f(a): g(a)\n", "defn main(): f(1)\ndefn f(a):\n  asks: g(a)\n"),
        ("defasks main():\n  g: 1\n", "defn main():\n  asks:\n    g: 1\n"),
    ] {
        let got = compiled(&format!("!ys-0\n{short}"));
        assert!(!got.starts_with("ERROR"), "{short}: {got}");
        assert_eq!(got, compiled(&format!("!ys-0\n{long}")), "{short}");
    }
}

/// `defkernel f(x): BODY` is the `defn` with `{:kernel true}` for its attributes.
#[test]
fn defkernel_is_a_marked_defn() {
    for (kernel, plain, name) in [
        ("defkernel f(a): a + 1\n", "defn f(a): a + 1\n", "defn f"),
        ("defkernel- f(a b=2):\n  x =: a * b\n  =>: x + 1\n", "defn- f(a b=2):\n  x =: a * b\n  =>: x + 1\n", "defn- f"),
        ("defkernel p/f:\n  (a): p/f(a 1)\n  (a b): a + b\n", "defn p/f:\n  (a): p/f(a 1)\n  (a b): a + b\n", "defn p/f"),
    ] {
        let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let got = words(&compiled(&format!("!ys-0\n{kernel}")));
        assert!(got.contains(&format!("{name} {{:kernel true}}")), "{kernel}: {got}");
        assert_eq!(got.replace(" {:kernel true}", ""), words(&compiled(&format!("!ys-0\n{plain}"))), "{kernel}");
    }
}

#[test]
fn compile_blocks_mapped_preserves_code_and_records_spans() {
    let src = "!ys-0\ndefn step(x):\n  x + 1\n=>: step(2)\n";
    let plain = compile_blocks(src).unwrap();
    let mapped = gay_ys_front::compile_blocks_mapped(src).unwrap();
    assert_eq!(mapped.len(), plain.len());
    assert_eq!(mapped[0].code, plain[0].code);
    assert_eq!(mapped[0].line, plain[0].line);
    // `x + 1` is on 0-based line 2, column 2.
    assert!(mapped[0].spans.iter().any(|(_, sp)| sp.start.line == 2 && sp.start.column == 2), "{:?}", mapped[0].spans);
}

#[test]
fn later_stage_errors_carry_marks() {
    let e = compile("!ys-0\nfoo: bar(\n").unwrap_err();
    assert_eq!(e.stage, Stage::Build);
    assert!(e.mark.is_some(), "{e:?}");
    let e = compile("!ys-0\nh::pick =: 1\n").unwrap_err();
    assert_eq!(e.stage, Stage::Print);
    assert_eq!(e.mark.map(|m| m.line), Some(1), "{e:?}");
}
