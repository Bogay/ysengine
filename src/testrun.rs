//! `gay-engine test <game-dir>`: run `<game-dir>/tests/*.ys` headlessly.
//!
//! Each test file is plain YS evaluated after the game's `main.ys` and the
//! prelude, so it can call the game's functions directly. The assertions
//! (`src/test-assert.ys`) and game helpers (`src/test-game.ys`) are loaded
//! first. A file ends with `=>: check(...)`, which returns its failures.

use crate::game::{fix_lines, Game, TEST_ASSERT};
use crate::save::Saves;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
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
    let entries = std::fs::read_dir(&tests).with_context(|| format!("reading {}", tests.display()))?;
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "ys"))
        .filter(|p| filter.is_none_or(|f| p.file_name().is_some_and(|n| n.to_string_lossy().contains(f))))
        .collect();
    files.sort();
    Ok(files)
}

/// Run one test file against a freshly loaded game.
pub fn run_file(dir: &Path, file: &Path) -> Result<FileResult> {
    let name = file.strip_prefix(dir).unwrap_or(file).display().to_string();
    let body = std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    let fail = |msg: String| Ok(FileResult { name: name.clone(), failures: vec![msg] });

    // A fresh game per file, so a file that redefines a game function does
    // not change what the next file sees. Saves start empty for determinism.
    let game = Game::open(dir, 1, Saves::default())?;
    if let Some(e) = &game.error {
        return fail(format!("could not load the game: {e}"));
    }
    let rate = game.config.tick_rate;
    let dt = if rate == 0 { 0.0 } else { 1.0 / rate as f64 };
    let prefix = format!("!ys-0\nengine-test-dt =: {}\n{TEST_ASSERT}\n{TEST_GAME}\n", json!(dt));
    let result = if game.is_ysc() {
        // The helpers and the test file load as files of their own, so an
        // error place names the file it is in: the game's functions keep
        // their own places (mapped to src/ files below) and the test file's
        // lines are its own.
        match game.eval_named(HELPERS, &prefix) {
            Ok(_) => {
                // A file without a `!ys` header gets one, a line above its own.
                let text = body.trim_start_matches('\u{feff}');
                let headerless = crate::game::strip_header(text).len() == text.len();
                let src = if headerless { format!("!ys-0\n{text}") } else { text.to_string() };
                game.eval_named(&name, &src).map_err(|e| {
                    let msg = place_ysc_error(&game, &e.0);
                    if headerless { unshift_lines(&msg, &name) } else { msg }
                })
            }
            Err(e) => Err(format!("test helpers: {e}")),
        }
    } else {
        let offset = prefix.lines().count() as i64 + 1;
        // A blank line stands in for a stripped `!ys` header, so the shifted
        // line numbers in errors match the test file's lines.
        let rest = crate::game::strip_header(&body);
        let blank = if rest.len() < body.len() { "\n" } else { "" };
        let src = format!("{prefix}{blank}{rest}\n");
        game.eval(&src).map_err(|e| place_libys_error(&name, &body, offset, &e.0))
    };
    Ok(FileResult {
        name: name.clone(),
        failures: match result {
            Ok(Value::Array(a)) => {
                a.iter().map(|m| m.as_str().map(str::to_string).unwrap_or_else(|| m.to_string())).collect()
            }
            Ok(other) => vec![format!("expected the file to end with =>: check(...), got {other}")],
            Err(msg) => {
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

/// The name the test helpers load under (ysc's error places name it).
const HELPERS: &str = "test-helpers";

/// A ysc error from a test: places in the game's functions become its
/// `src/` files and lines (with the quoted line), places in the test file
/// already name it, and the helpers' own places are left out, so the report
/// leads with the innermost frame in a file the author wrote.
fn place_ysc_error(game: &Game, msg: &str) -> String {
    let fixed = game.fix_sites(msg);
    let tag = format!("{HELPERS}:");
    let mut out: Vec<String> = Vec::new();
    let mut in_header = false;
    for (i, line) in fixed.split('\n').enumerate() {
        if i == 0 && line.starts_with(&tag) {
            // The error is in a helper itself: no place, just the message.
            out.push(line.split_once(": ").map_or(line, |(_, m)| m).to_string());
            in_header = true;
            continue;
        }
        if in_header && is_snippet(line) {
            continue;
        }
        in_header = false;
        let mut line = line.to_string();
        while let Some(a) = line.find(&format!(" ({tag}")) {
            match line[a..].find(')') {
                Some(b) => line.replace_range(a..a + b + 1, ""),
                None => break,
            }
        }
        out.push(line);
    }
    out.join("\n")
}

/// A quoted source line or its caret line: `  12 | text`, `     | ^`.
fn is_snippet(line: &str) -> bool {
    line.strip_prefix("  ")
        .is_some_and(|l| l.trim_start_matches(|c: char| c.is_ascii_digit() || c == ' ').starts_with("| "))
}

/// Undo the header line added above a test file: lines named `<name>:N` and
/// the quoted line under such a place count from the file's own first line.
fn unshift_lines(msg: &str, name: &str) -> String {
    let tag = format!("{name}:");
    let shift = |s: &str| -> String {
        let mut out = String::new();
        let mut rest = s;
        while let Some(i) = rest.find(&tag) {
            out.push_str(&rest[..i + tag.len()]);
            rest = &rest[i + tag.len()..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            match digits.parse::<i64>() {
                Ok(n) => {
                    out.push_str(&(n - 1).max(1).to_string());
                    rest = &rest[digits.len()..];
                }
                Err(_) => {}
            }
        }
        out.push_str(rest);
        out
    };
    let mut out = Vec::new();
    let mut widths: Option<(usize, usize)> = None;
    let mut after_place = false;
    for line in msg.split('\n') {
        let follows = std::mem::take(&mut after_place);
        if follows && is_snippet(line) {
            let l = &line[2..];
            let digits: String = l.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let (Ok(n), Some(text)) = (digits.parse::<i64>(), l[digits.len()..].strip_prefix(" | ")) {
                let new = (n - 1).max(1).to_string();
                widths = Some((digits.len(), new.len()));
                out.push(format!("  {new} | {text}"));
                continue;
            }
        }
        if let Some((old, new)) = widths.take()
            && let Some(text) = line.strip_prefix(&format!("  {} | ", " ".repeat(old)))
        {
            out.push(format!("  {} | {text}", " ".repeat(new)));
            continue;
        }
        after_place = line.starts_with(&tag);
        out.push(shift(line));
    }
    out.join("\n")
}

/// libys's error from the joined helpers and test file: its line numbers
/// are in the joined text; count them in the test file.
fn place_libys_error(name: &str, body: &str, offset: i64, err: &str) -> String {
    // Runtime errors carry a stack of generated-source positions
    // that do not help here; keep the message itself.
    let msg = err.split("\n\nGLJ Stack").next().unwrap_or(err).trim_end();
    let normalized = msg.replace("ys-eval:", "ys:");
    let test_map = crate::game::SourceMap(vec![(name.to_string(), offset, body.lines().count() as i64 + 1, 0)]);
    if normalized.starts_with("ys:") || normalized.contains(" (ys:") {
        test_map.fix(&normalized)
    } else {
        fix_lines(msg, offset).trim_start_matches("main.ys: ").to_string()
    }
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
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
        assert!(failures.is_empty(), "game test failures:\n{}", failures.join("\n"));
    }

    /// Every game's tests and the editor's pass on ysc, the engine's own
    /// runtime (no libys needed, and each test file gets its own instance).
    #[test]
    fn all_game_tests_pass_on_ysc() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut dirs: Vec<_> = std::fs::read_dir(root.join("games")).unwrap().map(|e| e.unwrap().path()).collect();
        dirs.push(root.join("editor"));
        dirs.sort();
        let mut failures = Vec::new();
        let mut ran = 0;
        crate::ys::with_runtime(crate::ys::Runtime::Ysc, || {
            for dir in dirs.iter().filter(|d| d.join("tests").is_dir()) {
                for f in test_files(dir, None).unwrap() {
                    let r = run_file(dir, &f).unwrap();
                    ran += 1;
                    failures.extend(r.failures.iter().map(|m| format!("{}/{}: {m}", dir.display(), r.name)));
                }
            }
        });
        assert!(ran >= 14, "only {ran} test files ran");
        assert!(failures.is_empty(), "game test failures on ysc:\n{}", failures.join("\n"));
    }

    /// A failing check and a YS error are both reported, with the error's
    /// line number counted in the test file.
    #[test]
    fn failures_and_errors_are_reported() {
        let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
        let tmp = std::env::temp_dir().join(format!("gay-engine-test-{}-{label}", std::process::id()));
        std::fs::create_dir_all(tmp.join("tests")).unwrap();
        // update calls into src/, so test-step reaches the game through the helpers.
        std::fs::write(
            tmp.join("main.ys"),
            "!ys-0\ndefn init(env): -{\"k\" 1}\ndefn update(s in): -[via(s.k) []]\ndefn view(s): -[]\n",
        )
        .unwrap();
        std::fs::write(tmp.join("tests/a.ys"), "=>: check(expect(\"one\" 1 2) expect(\"two\" 2 2))\n").unwrap();
        std::fs::write(tmp.join("tests/b.ys"), "!ys-0\n\nx =: 1\n  y: [\n").unwrap();
        let a = run_file(&tmp, &tmp.join("tests/a.ys")).unwrap();
        assert_eq!(a.failures, vec!["one -- got 1, want 2".to_string()]);
        let b = run_file(&tmp, &tmp.join("tests/b.ys")).unwrap();
        assert_eq!(b.failures.len(), 1);
        assert!(b.failures[0].contains("L4") || b.failures[0].contains(":4:"), "{:?}", b.failures);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}

#[cfg(test)]
mod place_tests {
    use super::*;

    /// An error in a game function called from a test, and in the test's own
    /// code, leads with the file and line of the innermost frame (not a place
    /// in the generated program or the test helpers), on ysc.
    #[test]
    fn errors_lead_with_the_game_or_test_file_on_ysc() {
        let tmp = std::env::temp_dir().join(format!("gay-engine-test-places-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("tests")).unwrap();
        std::fs::create_dir_all(tmp.join("src")).unwrap();
        // update calls into src/, so test-step reaches the game through the helpers.
        std::fs::write(
            tmp.join("main.ys"),
            "!ys-0\ndefn init(env): -{\"k\" 1}\ndefn update(s in): -[via(s.k) []]\ndefn view(s): -[]\n",
        )
        .unwrap();
        std::fs::write(
            tmp.join("src/10-a.ys"),
            "!ys-0\n\n# a\ndefn pick(k):\n  if((k < 2) (if((k == 0) 1 5)) c0)\ndefn via(k): pick(k)\n",
        )
        .unwrap();
        std::fs::write(tmp.join("tests/a.ys"), "!ys-0\n\n# t\nx =: via(1)\n=>: check(expect(\"x\" x 1))\n").unwrap();
        std::fs::write(tmp.join("tests/c.ys"), "!ys-0\n\nz =: inc(nil)\n=>: check(expect(\"z\" z 1))\n").unwrap();
        // No `!ys` header (and a BOM): its lines still count from the file's first line.
        std::fs::write(tmp.join("tests/s.ys"), "\u{feff}s0 =: test-init(1)\ns1 =: test-step(s0 {})\n=>: check(expect(\"s\" 1 1))\n")
            .unwrap();
        let (a, c, s) = crate::ys::with_runtime(crate::ys::Runtime::Ysc, || {
            let run = |f: &str| run_file(&tmp, &tmp.join(f)).unwrap();
            (run("tests/a.ys"), run("tests/c.ys"), run("tests/s.ys"))
        });
        let _ = std::fs::remove_dir_all(&tmp);
        let a = &a.failures[0];
        assert!(a.starts_with("src/10-a.ys:5:3: "), "{a}");
        assert!(a.contains("  5 |   if((k < 2)"), "{a}");
        assert!(a.contains("in via, calling pick (src/10-a.ys:6:"), "{a}");
        assert!(a.contains("calling via (tests/a.ys:4:6)"), "{a}");
        assert!(!a.contains("main.ys"), "{a}");
        let c = &c.failures[0];
        assert!(c.starts_with("tests/c.ys:3:6: "), "{c}");
        assert!(c.contains("  3 | z =: inc(nil)"), "{c}");
        // #421: through test-step, the helpers' frames carry no place and the
        // report leads with the game's line.
        let s = &s.failures[0];
        assert!(s.starts_with("src/10-a.ys:5:3: "), "{s}");
        assert!(s.contains("  5 |   if((k < 2)"), "{s}");
        assert!(s.contains("in update, calling via (main.ys:3:"), "{s}");
        assert!(s.contains("calling test-step (tests/s.ys:2:"), "{s}");
        assert!(!s.contains("test-helpers"), "{s}");
    }
}
