//! `gay test <game-dir>`: run `<game-dir>/tests/*.ys` headlessly.
//!
//! Each test file is plain YS evaluated after the game's `main.ys` and the
//! prelude, so it can call the game's functions directly. The assertions
//! (crates/gay-core/src/test-assert.ys) and game helpers (`src/test-game.ys`) are loaded
//! first. A file ends with `=>: check(...)`, which returns its failures.

use crate::coverage::Called;
use gay_core::game::{Game, TEST_ASSERT};
use gay_core::save::Saves;
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const TEST_GAME: &str = include_str!("test-game.ys");

thread_local! {
    /// The game folder and size of the test file running on this thread,
    /// for `engine-test-picks`.
    static TESTING: std::cell::RefCell<Option<(PathBuf, (u32, u32))>> = const { std::cell::RefCell::new(None) };
}

/// `engine-test-picks(view picks)` (`test-picks` in src/test-game.ys): the
/// answers the engine would give pick effects `picks` against `view`, as a
/// run without a GPU gives them, with mesh picks read from the game's
/// `assets/`. An error outside `gay test`.
fn test_picks(a: &[gay_ys_host::gay_ys::value::Value]) -> gay_ys_host::gay_ys::eval::R<gay_ys_host::gay_ys::value::Value> {
    use gay_ys_host::gay_ys::value::{from_json, to_json};
    let Some((dir, logical)) = TESTING.with(|t| t.borrow().clone()) else {
        return gay_ys_host::gay_ys::eval::err("engine-test-picks works only in gay test");
    };
    let view = to_json(&a[0]);
    let picks: Vec<Value> = match to_json(a.get(1).unwrap_or(&gay_ys_host::gay_ys::value::Value::Nil)) {
        Value::Array(p) => p,
        Value::Null => Vec::new(),
        other => vec![other],
    };
    let items: &[Value] = view.as_array().map_or(&[], |v| v);
    let mut meshes = gay_render::draw::MeshFiles::of_dir(&dir);
    let answer = gay_render::draw::pick_view_with(&mut meshes, items.iter(), 1.0, logical, &picks, &gay_render::draw::Hosted::new());
    Ok(from_json(&answer))
}

/// `engine-test-steps(value)` (`test-steps` in src/test-game.ys): the steps counted so far, once
/// everything lazy in VALUE is worked out, as the engine works out a view to draw it.
fn test_steps(a: &[gay_ys_host::gay_ys::value::Value]) -> gay_ys_host::gay_ys::eval::R<gay_ys_host::gay_ys::value::Value> {
    gay_ys_host::gay_ys::value::to_json(&a[0]);
    Ok(gay_ys_host::gay_ys::value::Value::Int(gay_ys_host::gay_ys::eval::steps() as i64))
}

/// The outcome of one test file: the failure messages (empty when it passed).
pub struct FileResult {
    pub name: String,
    pub failures: Vec<String>,
}

/// The `tests/*.ys` files of a game, sorted, optionally only the one called
/// FILTER, or without such a one those whose name contains it.
pub fn test_files(dir: &Path, filter: Option<&str>) -> Result<Vec<PathBuf>> {
    let tests = dir.join("tests");
    if !tests.is_dir() {
        bail!("no tests/ folder in {}", dir.display());
    }
    let entries = std::fs::read_dir(&tests).with_context(|| format!("reading {}", tests.display()))?;
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "ys")).collect();
    if let Some(f) = filter {
        let whole = files.iter().any(|p| file_name(p) == f);
        files.retain(|p| if whole { file_name(p) == f } else { file_name(p).contains(f) });
    }
    files.sort();
    Ok(files)
}

fn file_name(p: &Path) -> String {
    p.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// Run one test file against a freshly loaded game. Every call into a
/// `kind: wasm` plugin runs twice, and a different second answer fails the
/// file: plugin functions must not keep state between calls (#489).
/// Every `defkernel` call is checked against its plain function.
pub fn run_file(dir: &Path, file: &Path) -> Result<FileResult> {
    run_file_counting(dir, file, FILE_LIMIT_MS, None)
}

/// `run_file`, stopping the file as an endless loop after LIMIT ms and adding the functions it
/// calls to CALLED when there is one.
pub fn run_file_counting(dir: &Path, file: &Path, limit: f64, called: Option<&mut Called>) -> Result<FileResult> {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            gay_ys_host::check_calls(self.0);
        }
    }
    let _restore = Restore(gay_ys_host::check_calls(true));
    let name = file.strip_prefix(dir).unwrap_or(file).display().to_string();
    let body = std::fs::read_to_string(file).with_context(|| format!("reading {}", file.display()))?;
    let fail = |msg: String| Ok(FileResult { name: name.clone(), failures: vec![msg] });

    if called.is_some() {
        gay_ys_host::probe::arm(gay_ys_host::probe::Plan::MarkFunctions);
    }
    // A fresh game per file, so a file that redefines a game function does
    // not change what the next file sees. Saves start empty for determinism.
    let mut game = Game::open(dir, 1, Saves::default())?;
    if let Some(e) = &game.error {
        return fail(format!("could not load the game: {e}"));
    }
    // No window asks for what this init() sent to the GPU, and a test starts the game itself
    // (test-init): kept, the meshes of a large game would count against its `memory-limit`.
    drop(game.take_init_meshes());
    struct Unset;
    impl Drop for Unset {
        fn drop(&mut self) {
            TESTING.with(|t| *t.borrow_mut() = None);
            crate::testphys::reset();
        }
    }
    TESTING.with(|t| *t.borrow_mut() = Some((dir.to_path_buf(), (game.config.width, game.config.height))));
    game.define_native("clojure.core/engine-test-picks", test_picks, 2);
    game.define_native("clojure.core/engine-test-steps", test_steps, 1);
    // The game's physics world (#353): src/testphys.rs.
    crate::testphys::reset();
    game.define_native("clojure.core/engine-test-physics-start", crate::testphys::start, 2);
    game.define_native("clojure.core/engine-test-physics-step", crate::testphys::step, 2);
    game.define_native("clojure.core/engine-test-physics-done", crate::testphys::done, 2);
    game.define_native("clojure.core/engine-test-physics-copy", crate::testphys::copy, 2);
    let _unset = Unset;
    let rate = game.config.tick_rate;
    let dt = if rate == 0 { 0.0 } else { 1.0 / rate as f64 };
    let prefix = format!("!ys-0\nengine-test-dt =: {}\n{TEST_ASSERT}\n{TEST_GAME}\n", json!(dt));
    // The helpers and the test file load as files of their own, so an error
    // place names the file it is in: the game's functions keep their own
    // places (mapped to src/ files below) and the test file's lines are its
    // own.
    // What ran while the game loaded is no test's work (`--coverage`, `gay mutate`).
    gay_ys_host::probe::take_reached();
    let result = match game.eval_named(HELPERS, &prefix) {
        Ok(_) => {
            // A file without a `!ys` header gets one, a line above its own.
            let text = body.trim_start_matches('\u{feff}');
            let headerless = gay_core::game::strip_header(text).len() == text.len();
            let src = if headerless { format!("!ys-0\n{text}") } else { text.to_string() };
            game.eval_named_within(&name, &src, limit).map_err(|e| {
                let msg = place_ysc_error(&game, &e.0);
                if headerless { unshift_lines(&msg, &name) } else { msg }
            })
        }
        Err(e) => Err(format!("test helpers: {e}")),
    };
    if let Some(called) = called {
        called.collect(&game);
    }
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

/// How long one test file may run before it stops as an endless loop. A file
/// plays a game through many updates, so it gets more than a game's load does:
/// the editor's longest take 10 s alone and over 20 s on a busy machine.
pub const FILE_LIMIT_MS: f64 = 60_000.0;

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
            if let Ok(n) = digits.parse::<i64>() {
                out.push_str(&(n - 1).max(1).to_string());
                rest = &rest[digits.len()..];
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

/// Set for each `gay test` that `--jobs` starts: the one that started it lints the game.
pub const PART_ENV: &str = "GAY_TEST_PART";

/// How `gay test` runs a game's files.
pub struct Options {
    /// `--coverage`: also list the functions no file calls.
    pub coverage: bool,
    /// `--jobs`: the files that run at once.
    pub jobs: usize,
    /// `--limit`, in ms: how long a file may run.
    pub limit: f64,
}

impl Default for Options {
    fn default() -> Self {
        Options { coverage: false, jobs: 1, limit: FILE_LIMIT_MS }
    }
}

/// Run every test file and print a report. Returns true if all passed.
pub fn run(dir: &Path, filter: Option<&str>, locale: Option<&[String]>, o: &Options) -> Result<bool> {
    let files = test_files(dir, filter)?;
    if files.is_empty() {
        match filter {
            Some(f) => bail!("no tests/*.ys files in {} match {f:?}", dir.display()),
            None => bail!("no tests/*.ys files in {}", dir.display()),
        }
    }
    let mut called = Called::default();
    let failed = if o.jobs > 1 && files.len() > 1 {
        if o.coverage {
            bail!("--coverage runs the files one at a time: leave out --jobs");
        }
        run_apart(dir, &files, locale, o)?
    } else {
        let mut failed = 0;
        for f in &files {
            failed += usize::from(!run_and_print(dir, f, o, &mut called)?);
        }
        failed
    };
    println!("{} passed, {failed} failed", files.len() - failed);
    if o.coverage {
        print!("{}", called.report());
    }
    Ok(failed == 0)
}

/// Run one file here and print how it went. Returns true if it passed.
fn run_and_print(dir: &Path, file: &Path, o: &Options, called: &mut Called) -> Result<bool> {
    let r = run_file_counting(dir, file, o.limit, o.coverage.then_some(called))?;
    if r.failures.is_empty() {
        println!("ok    {}", r.name);
        return Ok(true);
    }
    println!("FAIL  {}", r.name);
    for m in &r.failures {
        println!("      {m}");
    }
    for w in replaced_names(dir, &r.name) {
        println!("      note: {w}");
    }
    Ok(false)
}

/// Run each file in a `gay test` of its own, `o.jobs` at once, and print what they say as they
/// end. Processes, not threads, because the memory limit is a process's: files that share one
/// would stop each other. Returns how many failed.
fn run_apart(dir: &Path, files: &[PathBuf], locale: Option<&[String]>, o: &Options) -> Result<usize> {
    let gay = std::env::current_exe().context("finding this gay")?;
    let next = AtomicUsize::new(0);
    let failed = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..o.jobs.min(files.len()) {
            s.spawn(|| {
                while let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let mut cmd = Command::new(&gay);
                    cmd.arg("test").arg(dir).arg(file_name(file)).arg("--limit").arg((o.limit / 1000.0).to_string());
                    cmd.env(PART_ENV, "1");
                    if let Some(l) = locale {
                        cmd.arg("--locale").arg(l.join(","));
                    }
                    let name = file.strip_prefix(dir).unwrap_or(file).display().to_string();
                    let (ok, said) = match cmd.output() {
                        Ok(out) => (out.status.success(), told(&name, &out)),
                        Err(e) => (false, format!("FAIL  {name}\n      {e}\n")),
                    };
                    failed.fetch_add(usize::from(!ok), Ordering::Relaxed);
                    print!("{said}");
                }
            });
        }
    });
    Ok(failed.into_inner())
}

/// What the `gay test` of one file said, without its count at the end. Its error output goes to
/// ours, but for one that ended without a word on the file (a crash, a game that can't be read):
/// that gets a FAIL line with it.
fn told(name: &str, out: &std::process::Output) -> String {
    let text = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = text.lines().filter(|l| !matches!(*l, "1 passed, 0 failed" | "0 passed, 1 failed")).collect();
    let err = String::from_utf8_lossy(&out.stderr);
    if !lines.is_empty() {
        // What the file printed with `say`.
        eprint!("{err}");
        return format!("{}\n", lines.join("\n"));
    }
    let why: String = err.lines().map(|l| format!("      {l}\n")).collect();
    format!("FAIL  {name}\n      it stopped with {}\n{why}", out.status)
}

/// The names test file NAME defines over ones still called (lint's
/// `test-shadow`), a likely cause when it fails: after `ge =: 3` every `>=` is wrong.
fn replaced_names(dir: &Path, name: &str) -> Vec<String> {
    let req = json!({"fs": "code", "op": "lint", "only": ["main.ys"], "overrides": {"test-shadow": "warning"}});
    let Ok(a) = gay_core::files::code_answer(dir, &req, None) else { return Vec::new() };
    a["problems"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["rule"] == "test-shadow" && p["file"] == name)
        .map(|p| format!("{name}:{}: {}", p["line"], p["msg"].as_str().unwrap_or_default()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every game's tests, the editor's and the sketch's pass (each test
    /// file gets its own runtime instance). The only run of them in
    /// `cargo xtask check`.
    #[test]
    fn all_game_tests_pass() {
        let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
        let mut dirs: Vec<_> = std::fs::read_dir(root.join("examples/games")).unwrap().map(|e| e.unwrap().path()).collect();
        dirs.push(root.join("editor"));
        dirs.push(root.join("apps/sketch"));
        dirs.sort();
        let files: Vec<(PathBuf, PathBuf)> = dirs
            .iter()
            .filter(|d| d.join("tests").is_dir())
            .flat_map(|d| test_files(d, None).unwrap().into_iter().map(move |f| (d.clone(), f)))
            .collect();
        let ran = files.len();
        // The files run on several threads (each file has its own game and
        // runtime, and the test state is per thread): one at a time, this
        // test alone took about two minutes of `cargo test`.
        let next = std::sync::atomic::AtomicUsize::new(0);
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
        let mut failures: Vec<String> = std::thread::scope(|s| {
            let workers: Vec<_> = (0..threads)
                .map(|_| {
                    s.spawn(|| {
                        let mut failures = Vec::new();
                        while let Some((dir, f)) = files.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                            let r = run_file(dir, f).unwrap();
                            failures.extend(r.failures.iter().map(|m| format!("{}/{}: {m}", dir.display(), r.name)));
                        }
                        failures
                    })
                })
                .collect();
            workers.into_iter().flat_map(|w| w.join().unwrap()).collect()
        });
        failures.sort();
        assert!(ran >= 14, "only {ran} test files ran");
        assert!(failures.is_empty(), "game test failures:\n{}", failures.join("\n"));
    }

    /// `test-steps` counts the same work the same way each time, with what is lazy in it, and
    /// `expect-steps` fails over its budget.
    #[test]
    fn steps_are_counted_and_held_to_a_budget() {
        let dir = gay_test_tmp::dir().join(format!("gay-steps-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        std::fs::write(dir.join("main.ys"), "!ys-0\ndefn init(env): hash-map('n' 0)\ndefn update(s in): s\ndefn view(s): map(\\(hash-map('text' str(_) 'x' _ 'y' 0)) range(s.n))\n").unwrap();
        let file = dir.join("tests/a.ys");
        std::fs::write(
            &file,
            "!ys-0\nframe =: \\(test-steps(fn([] test-frame(hash-map('n' _) {}))))\nfew =: frame(10)\nmany =: frame(200000)\n=>: check(\n  expect('the same again' frame(10) few)\n  expect('each call counts, lazy or not' ((many - few) >= 199990) true)\n  expect-steps('under' \\(inc(1)) 5)\n  expect-steps('over' \\(mapv(\\(_ + 1) range(100))) 5))\n",
        )
        .unwrap();
        let r = run_file(&dir, &file).unwrap();
        assert_eq!(r.failures.len(), 1, "{:?}", r.failures);
        assert!(r.failures[0].starts_with("over -- took ") && r.failures[0].ends_with(" steps, want at most 5"), "{:?}", r.failures);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A failing check and a YS error are both reported, with the error's
    /// line number counted in the test file.
    #[test]
    fn failures_and_errors_are_reported() {
        let tmp = gay_test_tmp::dir().join(format!("gay-engine-test-{}", std::process::id()));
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

    /// test-picks answers mesh picks from assets/ and point picks by shape,
    /// as a run without a GPU does.
    #[test]
    fn test_picks_answer_mesh_and_point_picks() {
        let tmp = gay_test_tmp::dir().join(format!("gay-engine-test-picks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("tests")).unwrap();
        std::fs::create_dir_all(tmp.join("assets")).unwrap();
        std::fs::write(tmp.join("assets/arm.glb"), gay_render::mesh::rig::rigged()).unwrap();
        std::fs::write(
            tmp.join("main.ys"),
            r#"!ys-0
defn init(env): hash-map()
defn update(s in):
  fx: s {"pick" "mesh" "mesh" "arm" "tag" "arm" "joints" ["node-1"] "anim" "lift" "time" 2 "loop" false} {"pick" [15 15] "tag" "at"}
defn view(s): -[{"rect" [10 10 20 20] "id" "box"}]
"#,
        )
        .unwrap();
        std::fs::write(
            tmp.join("tests/picks.ys"),
            r#"!ys-0
r =: test-update(test-init(1) {})
p =: test-picks(r.0 r.1)
miss =: test-picks(r.0 [{"pick" "mesh" "mesh" "nope" "tag" "n"}])
=>: check(
  expect("clips" get-in(p ["arm" "anims"]) {"bend" 1.0 "lift" 2.0})
  expect("nodes" get-in(p ["arm" "nodes"]) ["node-0" "node-1" "node-2"])
  expect("joint" vec(take(3 drop(12 get-in(p ["arm" "joints" "node-1"])))) [0.0 3.0 0.0])
  expect("point" get(p "at") ["box"])
  expect("missing" contains?(get(miss "n") "error") true))
"#,
        )
        .unwrap();
        let r = run_file(&tmp, &tmp.join("tests/picks.ys")).unwrap();
        assert_eq!(r.failures, Vec::<String>::new());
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
        let tmp = gay_test_tmp::dir().join(format!("gay-engine-test-places-{}", std::process::id()));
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
        let run = |f: &str| run_file(&tmp, &tmp.join(f)).unwrap();
        let (a, c, s) = (run("tests/a.ys"), run("tests/c.ys"), run("tests/s.ys"));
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

#[cfg(test)]
mod wasm_tests {
    use super::*;

    /// A `kind: wasm` plugin function that keeps state between calls fails
    /// the game's tests by name; a pure one passes.
    #[test]
    fn stateful_wasm_plugins_fail_tests() {
        let tmp = gay_test_tmp::dir().join(format!("gay-engine-test-wasm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(tmp.join("tests")).unwrap();
        std::fs::create_dir_all(tmp.join("plugins/tally")).unwrap();
        let wasm = wat::parse_str(
            r#"(module (memory (export "memory") 1) (global $n (mut i64) (i64.const 0))
                 (func (export "double") (param i64) (result i64) (i64.mul (local.get 0) (i64.const 2)))
                 (func (export "next") (result i64) (global.set $n (i64.add (global.get $n) (i64.const 1))) (global.get $n)))"#,
        )
        .unwrap();
        std::fs::write(tmp.join("plugins/tally/tally.wasm"), wasm).unwrap();
        std::fs::write(tmp.join("plugins/tally/plugin.yaml"), "kind: wasm\nfunctions: [double, next]\n").unwrap();
        std::fs::write(tmp.join("main.ys"), "!ys-0\ndefn config():: {requires: [tally]}\ndefn init(env): -{}\ndefn update(s in): s\ndefn view(s): -[]\n").unwrap();
        std::fs::write(tmp.join("tests/pure.ys"), "=>: check(expect(\"double\" tally/double(21) 42))\n").unwrap();
        std::fs::write(tmp.join("tests/state.ys"), "=>: check(expect(\"next\" tally/next() 1))\n").unwrap();
        let pure = run_file(&tmp, &tmp.join("tests/pure.ys")).unwrap();
        assert!(pure.failures.is_empty(), "{:?}", pure.failures);
        let state = run_file(&tmp, &tmp.join("tests/state.ys")).unwrap();
        assert_eq!(state.failures.len(), 1);
        assert!(state.failures[0].contains("tally/next gave 1 and then 2"), "{:?}", state.failures);
        // Only while a test runs.
        assert!(!gay_ys_host::check_calls(false));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn a_failed_file_names_what_it_replaces() {
        let tmp = gay_test_tmp::dir().join(format!("gay-test-replaced-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("tests")).unwrap();
        std::fs::write(tmp.join("main.ys"), "!ys-0\ndefn init(env): 1\ndefn big?(x): x >= 3\ndefn seen(x): big?(x)\ndefn view(s): vector()\n").unwrap();
        std::fs::write(tmp.join("tests/a.ys"), "!ys-0\n\nge =: 3\nfine =: 1\nbig? =: 2\n# shadow-ok\nseen =: 2\nlast =: 3\n=>: check(expect(\"big\" (4 >= last) true))\n").unwrap();
        let w = replaced_names(&tmp, "tests/a.ys");
        assert_eq!(w, [
            "tests/a.ys:3: ge replaces clojure.core's in this file, which `>=` calls",
            "tests/a.ys:5: big? replaces the game's (main.ys:3) for the game's code too while this file runs",
        ]);
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
