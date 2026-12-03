//! Yarn Spinner's own test scripts (tests/yarn-spinner, MIT): every script
//! compiles, and every one in ParseFailures/ is refused.

use std::path::Path;

fn compile(path: &Path) -> Result<serde_json::Value, String> {
    let text = std::fs::read_to_string(path).unwrap();
    let name = path.file_stem().unwrap().to_string_lossy().to_string();
    gay_yarn::compile(&[(name, text)]).map_err(|e| gay_yarn::report(&e))
}

fn scripts(dir: &str) -> Vec<std::path::PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/yarn-spinner")
        .join(dir);
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "yarn"))
        .collect();
    v.sort();
    v
}

/// Failure cases this implementation accepts, and why.
const ACCEPTED: &[(&str, &str)] = &[
    // A line of only spaces under an option is a blank line here: editors
    // leave trailing spaces, and refusing them helps no one.
    (
        "IncorrectIndentation-IndentedLinesFollowingOptionsMustHaveContent",
        "spaces-only lines are blank",
    ),
    // Yarn Spinner learns a function's arguments from the game registering
    // it; a YS function says nothing, and may take any number (`& more`).
    (
        "Inference-FunctionsMustHaveSameNumberOfParams",
        "game functions take any number of arguments",
    ),
];

#[test]
fn every_script_compiles() {
    let mut bad = Vec::new();
    for p in scripts("") {
        // DuplicateLineTags has no test plan: it is there to fail.
        if p.file_stem().unwrap() == "DuplicateLineTags" {
            assert!(compile(&p).is_err(), "DuplicateLineTags compiled");
            continue;
        }
        if let Err(e) = compile(&p) {
            bad.push(e);
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn every_parse_failure_is_refused() {
    let mut bad = Vec::new();
    for p in scripts("ParseFailures") {
        let name = p.file_stem().unwrap().to_string_lossy().to_string();
        let r = compile(&p);
        let accepted = ACCEPTED.iter().any(|(n, _)| *n == name);
        match (r, accepted) {
            (Ok(_), false) => bad.push(format!("{name} compiled")),
            (Err(e), true) => bad.push(format!(
                "{name} is now refused ({e}): take it out of ACCEPTED"
            )),
            (Err(e), false) => eprintln!("{name}: {e}"),
            (Ok(_), true) => {}
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
