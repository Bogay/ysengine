//! The front end against upstream YS.
//!
//! `upstream.json` holds the YS inputs of YAMLScript 0.3.7's own tests
//! (`core/test/*.yaml` and its `.ys` files) and a few hundred mutants of them,
//! each with what libys 0.3.7 printed for it through
//! `crates/gay-ys-front/parity/oracle.clj` (removed after 0.3.0; commit d8922b0 has it). It was made with
//! `crates/gay-ys-front/parity/parity.py --upstream DIR --fuzz 400 --seed 3 --golden crates/gay-ys-front/tests/upstream.json`.

use std::path::{Path, PathBuf};

use gay_ys_front::{Stage, canon, read};

#[test]
fn matches_upstream() {
    let text = include_str!("upstream.json");
    let cases: Vec<serde_json::Value> = serde_json::from_str(text).unwrap();
    assert!(cases.len() > 500, "the golden file looks truncated");
    let mut bad = Vec::new();
    for case in &cases {
        let name = case["name"].as_str().unwrap();
        let src = case["src"].as_str().unwrap();
        let want = case["want"].as_str().unwrap();
        let got = canon::source(src);
        if got != want {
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

/// Every YS file in the repo (games, prelude, editor, plugins) reads.
#[test]
fn repo_files_read() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    ys_files(&root, &mut files);
    assert!(files.len() > 50, "found only {} .ys files under {}", files.len(), root.display());
    let failed: Vec<String> = files
        .iter()
        .filter_map(|f| {
            let src = std::fs::read_to_string(f).unwrap();
            read(&src).err().map(|e| format!("{}: {e}", f.display()))
        })
        .collect();
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}

#[test]
fn yaml_errors_read_like_upstream() {
    let e = read("a: [1, 2\n").unwrap_err();
    assert_eq!(e.stage, Stage::Yaml);
    assert_eq!(
        e.message,
        "go-yaml load error in parser (while parsing a flow sequence) at L1.C4-L2.C1: did not find expected ',' or ']'"
    );
    let e = read("x: \u{1}\n").unwrap_err();
    assert_eq!(
        e.message,
        "go-yaml load error in reader at <unknown position>: control characters are not allowed (value: 1)"
    );
    assert_eq!(e.mark, None);
}

#[test]
fn bom_is_skipped_only_at_the_start() {
    assert!(read("\u{feff}!ys-0\na: 1\n").is_ok());
    // go-yaml's isBOM looks at the start of its buffer, not the character at
    // hand, so a BOM starting a later line is a stray character upstream.
    let e = read("!ys-0\na: 1\n\u{feff}\nb: 2\n").unwrap_err();
    assert_eq!(
        e.message,
        "go-yaml load error in scanner (while scanning a simple key) at L3.C1-L4.C1: could not find expected ':'"
    );
}

#[test]
fn star_tokens_are_ys_aliases() {
    // go-yaml would reject `*x.y` as an alias name; YS masks the star, so it
    // parses as a plain scalar and becomes a YS alias afterwards.
    let docs = read("!ys-0\nsay: *x.y\n").unwrap();
    assert_eq!(canon::node(&docs[0].ast), r#"{:xmap [@1.0 {:expr "say"} @1.5 {:Ali "x.y"}]}"#);
}

#[test]
fn star_dollar_keeps_its_text() {
    // libys turned a `$` right after a masked `*` into `$$` or `$$$`.
    for (src, want) in [
        ("!ys-0\nf: *$x\n", r#":= "*$x""#),
        ("!ys-0\na: [*$b]\n", r#":= "*$b""#),
        ("!ys-0\na: {*$b: 1}\n", r#":= "*$b""#),
        ("*$x\n", r#":= "*$x""#),
    ] {
        let got = canon::source(src);
        assert!(got.contains(want), "{src:?}: {got}");
        assert!(!got.contains("$$"), "{src:?}: {got}");
    }
    let e = gay_ys_front::compile("!ys-0\nf: *$x\n").unwrap_err();
    assert_eq!(e.message, "Invalid reference syntax: *$x");
}

#[test]
fn marks_count_characters() {
    let docs = read("!ys-0\nsay: é\nx: y\n").unwrap();
    let scalars: Vec<_> = docs[0]
        .events
        .iter()
        .filter(|e| matches!(e.kind, gay_ys_front::EventKind::Scalar { .. }))
        .map(|e| (e.span.start.line, e.span.start.column, e.span.start.index))
        .collect();
    // Lines and columns count characters from 0; the index is a byte offset.
    assert_eq!(scalars, [(1, 0, 6), (1, 5, 11), (2, 0, 14), (2, 3, 17)]);
}
