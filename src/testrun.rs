//! `gay-engine test <game-dir>`: run `<game-dir>/tests/*.ys` headlessly.
//!
//! Each test file is plain YS evaluated after the game's `main.ys` and the
//! prelude, so it can call the game's functions directly. The assertions
//! (`src/test-assert.ys`) and game helpers (`src/test-game.ys`) are loaded
//! first. A file ends with `=>: check(...)`, which returns its failures.

use crate::game::{Game, TEST_ASSERT, fix_lines};
use crate::save::Saves;
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub const TEST_GAME: &str = include_str!("test-game.ys");

/// The outcome of one test file: the failure messages (empty when it passed).
pub struct FileResult {
    pub name: String,
    pub failures: Vec<String>,
}

/// The `tests/*.ys` files of a game, sorted, optionally filtered by a
/// substring of the file name.
pub fn test_files(dir: &Path, filter: Option<&str>) -> Result<Vec<PathBuf>> {
    let tests = dir.join("tests");
    if !tests.is_dir() {
        bail!("no tests/ folder in {}", dir.display());
    }
    let entries =
        std::fs::read_dir(&tests).with_context(|| format!("reading {}", tests.display()))?;
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "ys"))
        .filter(|p| {
            filter.is_none_or(|f| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().contains(f))
            })
        })
        .collect();
    files.sort();
    Ok(files)
}

/// Run one test file against a freshly loaded game.
pub fn run_file(dir: &Path, file: &Path) -> Result<FileResult> {
    let name = file.strip_prefix(dir).unwrap_or(file).display().to_string();
    let body =
        std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    let fail = |msg: String| {
        Ok(FileResult {
            name: name.clone(),
            failures: vec![msg],
        })
    };

    // A fresh game per file, so a file that redefines a game function does
    // not change what the next file sees. Saves start empty for determinism.
    let game = Game::open(dir, 1, Saves::default())?;
    if let Some(e) = &game.error {
        return fail(format!("could not load the game: {e}"));
    }
    let rate = game.config.tick_rate;
    let dt = if rate == 0 { 0.0 } else { 1.0 / rate as f64 };
    let prefix = format!(
        "!ys-0\nengine-test-dt =: {}\n{TEST_ASSERT}\n{TEST_GAME}\n",
        json!(dt)
    );
    // A blank line stands in for a stripped `!ys` header, so the shifted
    // line numbers in errors match the test file's lines.
    let rest = crate::game::strip_header(&body);
    let blank = if rest.len() < body.len() { "\n" } else { "" };
    let offset = prefix.lines().count() as i64 + 1;
    let src = format!("{prefix}{blank}{rest}\n");
    Ok(FileResult {
        name: name.clone(),
        failures: match game.eval(&src) {
            Ok(Value::Array(a)) => a
                .iter()
                .map(|m| {
                    m.as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| m.to_string())
                })
                .collect(),
            Ok(other) => vec![format!(
                "expected the file to end with =>: check(...), got {other}"
            )],
            Err(e) => {
                // Runtime errors carry a stack of generated-source positions
                // that do not help here; keep the message itself.
                let msg = e.0.split("\n\nGLJ Stack").next().unwrap_or(&e.0).trim_end();
                let normalized = msg.replace("ys-eval:", "ys:");
                let test_map = crate::game::SourceMap(vec![(
                    name.clone(),
                    offset,
                    body.lines().count() as i64 + 1,
                    0,
                )]);
                let msg = if normalized.starts_with("ys:") || normalized.contains(" (ys:") {
                    test_map.fix(&normalized)
                } else {
                    fix_lines(msg, offset)
                        .trim_start_matches("main.ys: ")
                        .to_string()
                };
                if msg.starts_with("Cannot encode") {
                    // The last value was a definition or a function, not check(...).
                    vec![format!("{msg} (does the file end with =>: check(...)?)")]
                } else {
                    vec![msg]
                }
            }
        },
    })
}

/// Run every test file and print a report. Returns true if all passed.
pub fn run(dir: &Path, filter: Option<&str>) -> Result<bool> {
    let files = test_files(dir, filter)?;
    if files.is_empty() {
        match filter {
            Some(f) => bail!("no tests/*.ys files in {} match {f:?}", dir.display()),
            None => bail!("no tests/*.ys files in {}", dir.display()),
        }
    }
    let mut failed = 0;
    for f in &files {
        let r = run_file(dir, f)?;
        if r.failures.is_empty() {
            println!("ok    {}", r.name);
        } else {
            failed += 1;
            println!("FAIL  {}", r.name);
            for m in &r.failures {
                println!("      {m}");
            }
        }
    }
    println!("{} passed, {failed} failed", files.len() - failed);
    Ok(failed == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sample games' own tests pass (skipped when libys is absent).
    #[test]
    fn sample_game_tests_pass() {
        let _guard = crate::ys::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if crate::ys::Ys::open().is_err() {
            eprintln!("libys not found; skipping");
            return;
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut failures = Vec::new();
        for game in ["games/snake", "games/pong"] {
            let dir = root.join(game);
            for f in test_files(&dir, None).unwrap() {
                let r = run_file(&dir, &f).unwrap();
                failures.extend(r.failures.iter().map(|m| format!("{game}/{}: {m}", r.name)));
            }
        }
        assert!(
            failures.is_empty(),
            "game test failures:\n{}",
            failures.join("\n")
        );
    }

    /// Every game's tests and the editor's pass on ysc, the engine's own
    /// runtime (no libys needed, and each test file gets its own instance).
    #[test]
    fn all_game_tests_pass_on_ysc() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut dirs: Vec<_> = std::fs::read_dir(root.join("games"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        dirs.push(root.join("editor"));
        dirs.sort();
        let mut failures = Vec::new();
        let mut ran = 0;
        crate::ys::with_runtime(crate::ys::Runtime::Ysc, || {
            for dir in dirs.iter().filter(|d| d.join("tests").is_dir()) {
                for f in test_files(dir, None).unwrap() {
                    let r = run_file(dir, &f).unwrap();
                    ran += 1;
                    failures.extend(
                        r.failures
                            .iter()
                            .map(|m| format!("{}/{}: {m}", dir.display(), r.name)),
                    );
                }
            }
        });
        assert!(ran >= 14, "only {ran} test files ran");
        assert!(
            failures.is_empty(),
            "game test failures on ysc:\n{}",
            failures.join("\n")
        );
    }

    /// A failing check and a YS error are both reported, with the error's
    /// line number counted in the test file.
    #[test]
    fn failures_and_errors_are_reported() {
        let _guard = crate::ys::TEST_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if crate::ys::Ys::open().is_err() {
            eprintln!("libys not found; skipping");
            return;
        }
        failures_and_errors("libys");
    }

    #[test]
    fn failures_and_errors_are_reported_on_ysc() {
        crate::ys::with_runtime(crate::ys::Runtime::Ysc, || failures_and_errors("ysc"));
    }

    fn failures_and_errors(label: &str) {
        let tmp =
            std::env::temp_dir().join(format!("gay-engine-test-{}-{label}", std::process::id()));
        std::fs::create_dir_all(tmp.join("tests")).unwrap();
        let main = Path::new(env!("CARGO_MANIFEST_DIR")).join("games/snake/main.ys");
        std::fs::copy(main, tmp.join("main.ys")).unwrap();
        std::fs::write(
            tmp.join("tests/a.ys"),
            "=>: check(expect(\"one\" 1 2) expect(\"two\" 2 2))\n",
        )
        .unwrap();
        std::fs::write(tmp.join("tests/b.ys"), "!ys-0\n\nx =: 1\n  y: [\n").unwrap();
        let a = run_file(&tmp, &tmp.join("tests/a.ys")).unwrap();
        assert_eq!(a.failures, vec!["one -- got 1, want 2".to_string()]);
        let b = run_file(&tmp, &tmp.join("tests/b.ys")).unwrap();
        assert_eq!(b.failures.len(), 1);
        assert!(
            b.failures[0].contains("L4") || b.failures[0].contains(":4:"),
            "{:?}",
            b.failures
        );
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
