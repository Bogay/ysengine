//! `cargo xtask release <patch|minor|major|X.Y.Z> [options]` (`just release`): prepare a
//! release on the current branch. Run the full checks, turn changelog.d/'s entries and
//! CHANGELOG's Unreleased section into the new version, bump every version number, build the engine and the browser REPL
//! bundle, and commit. It never tags or pushes: you read the commit, push it and open its
//! pull request (the commands are printed at the end); merging that pull request publishes
//! (.github/workflows/release-publish.yml). The release workflow runs it
//! with --skip-checks and the checks beside it, in jobs of their own.

use crate::release_edits as edits;
use crate::steps::cmd;
use crate::util::output;
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::process::Command;
use std::time::Instant;

const TIMINGS: &str = "out/release/timings.tsv";

struct Options {
    target: String,
    dry: bool,
    plan_only: bool,
    checks: bool,
    build: bool,
    commit: bool,
    dirty: bool,
    date: String,
}

fn options(args: &[String]) -> Result<Options, String> {
    let mut o = Options {
        target: String::new(),
        dry: false,
        plan_only: false,
        checks: true,
        build: true,
        commit: true,
        dirty: false,
        date: String::new(),
    };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--dry-run" => o.dry = true,
            "--plan-only" => o.plan_only = true,
            "--skip-checks" => o.checks = false,
            "--no-build" => o.build = false,
            "--no-commit" => o.commit = false,
            "--allow-dirty" => o.dirty = true,
            "--date" => o.date = it.next().ok_or("--date needs YYYY-MM-DD")?.clone(),
            s if s.starts_with('-') => return Err(format!("release: unknown option: {s}")),
            s if !o.target.is_empty() => return Err(format!("release: one version only (got {} and {s})", o.target)),
            s => o.target = s.to_string(),
        }
    }
    if o.target.is_empty() {
        return Err("release needs a version: patch, minor, major or X.Y.Z (cargo xtask help)".into());
    }
    if o.date.is_empty() {
        o.date = output("date", &["+%Y-%m-%d"]).ok_or("can't read today's date")?.trim().to_string();
    }
    let d = o.date.as_bytes();
    let date_ok = d.len() == 10
        && d.iter().enumerate().all(|(i, b)| if i == 4 || i == 7 { *b == b'-' } else { b.is_ascii_digit() });
    if !date_ok {
        return Err(format!("--date must be YYYY-MM-DD, not {}", o.date));
    }
    Ok(o)
}

/// The edits, by path: the new text of every file that changes, and the files that go
/// (changelog.d/'s entries, now in CHANGELOG.md).
struct Edits {
    files: BTreeMap<String, String>,
    removed: Vec<String>,
    packages: Vec<String>,
    notes: Vec<String>,
}

fn read(path: &str) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("reading {path}: {e}"))
}

fn git_files(patterns: &[&str]) -> Result<Vec<String>, String> {
    let mut args = vec!["ls-files"];
    args.extend_from_slice(patterns);
    Ok(output("git", &args).ok_or("git ls-files failed")?.lines().map(String::from).collect())
}

fn plan(old: &str, new: &str, date: &str) -> Result<Edits, String> {
    let mut e = Edits { files: BTreeMap::new(), removed: Vec::new(), packages: Vec::new(), notes: Vec::new() };
    let fragments = crate::changelog_d::read_all()?;
    let log = edits::changelog(&read("CHANGELOG.md")?, new, date, &crate::changelog_d::render(&fragments))?;
    e.removed = fragments.into_iter().map(|f| f.path).collect();
    let mut edit = |path: &str, text: String| -> Result<(), String> {
        if read(path)? != text {
            e.files.insert(path.to_string(), text);
        }
        Ok(())
    };
    edit("CHANGELOG.md", log)?;

    // Every in-repo Cargo package (all share the engine's version) at the old version.
    let mut packages = Vec::new();
    for path in git_files(&["*Cargo.toml", "Cargo.toml"])? {
        let text = read(&path)?;
        let Some((name, version, range)) = edits::cargo_package(&text) else { continue };
        if version != old {
            // fuzz/ is 0.0.0 on purpose
            if version != "0.0.0" {
                e.notes.push(format!("note: {path} is at {version}, not {old}; left alone"));
            }
            continue;
        }
        packages.push(name);
        edit(&path, format!("{}version = \"{new}\"{}", &text[..range.start], &text[range.end..]))?;
    }
    // Their entries in every Cargo.lock (the browser takes its version from web/engine's).
    for path in git_files(&["*Cargo.lock", "Cargo.lock"])? {
        edit(&path, edits::cargo_lock(&read(&path)?, &packages, old, new))?;
    }
    // The built-in plugins and the built-in editor name the engine's release line (a Rust
    // test checks the plugins; the editor's, or `gay edit` warns about the editor itself, #646).
    let line = new.rsplit_once('.').map_or(new, |(l, _)| l);
    for path in git_files(&["plugins/*/plugin.yaml", "editor/plugins/*/plugin.yaml"])? {
        edit(&path, edits::engine_line(&read(&path)?, "", line, false))?;
    }
    edit("editor/main.ys", edits::engine_line(&read("editor/main.ys")?, "  ", line, true))?;
    // Config keys added since the last release arrive in this one.
    let keys = "crates/gay-formats/src/config_keys.rs";
    edit(keys, edits::config_keys(&read(keys)?, new))?;

    e.packages = packages;
    Ok(e)
}

pub fn run(args: &[String]) -> Result<bool, String> {
    let o = options(args)?;
    let cargo = read("crates/gay/Cargo.toml")?;
    let current = cargo
        .lines()
        .find_map(|l| l.strip_prefix("version = \"")?.strip_suffix('"'))
        .and_then(edits::parse_version)
        .ok_or("no version in crates/gay/Cargo.toml")?;
    let new_v = edits::next_version(current, &o.target)?;
    let (old, new) = (edits::show(current), edits::show(new_v));
    println!("release: {old} -> {new} ({}){}", o.date, if o.dry { ", dry run" } else { "" });
    let _ = fs::create_dir_all("out/release");
    fs::write(TIMINGS, "").map_err(|e| format!("writing {TIMINGS}: {e}"))?;

    // --- preconditions: a bad CHANGELOG stops here, before an hour of checks.
    plan(&old, &new, &o.date)?;
    let mut problems = Vec::new();
    if !o.dirty && !output("git", &["status", "--porcelain", "--untracked-files=no"]).unwrap_or_default().is_empty() {
        problems.push("the working tree has uncommitted changes (commit them, or pass --allow-dirty)".to_string());
    }
    if crate::util::succeeds("git", &["rev-parse", "-q", "--verify", &format!("refs/tags/v{new}")]) {
        problems.push(format!("tag v{new} already exists"));
    } else if output("timeout", &["20", "git", "ls-remote", "--tags", "origin", &format!("v{new}")])
        .is_some_and(|t| !t.trim().is_empty())
    {
        problems.push(format!("tag v{new} already exists on origin"));
    }
    if !problems.is_empty() {
        for p in &problems {
            eprintln!("release: {p}");
        }
        if !o.dry {
            return Ok(false);
        }
        eprintln!("(dry run: carrying on to show the plan)");
    }

    if o.plan_only {
        println!("release {new} can be prepared");
        return Ok(true);
    }

    // --- 1. checks
    say("1/4 checks: scripts/build-web.sh, cargo xtask check --full --crate-tests");
    if o.dry {
        println!("would run scripts/build-web.sh and cargo xtask check --full --crate-tests");
    } else if !o.checks {
        println!("skipped (--skip-checks)");
    } else {
        // The browser steps of the check (web-e2e, net-physics) skip without the wasm packages.
        // build-web.sh reads each wasm crate's own target/, so not a shared CARGO_TARGET_DIR.
        if !timed("build-web", || run_cmd(cmd(&["scripts/build-web.sh"]).env_remove("CARGO_TARGET_DIR"))) {
            return fail("scripts/build-web.sh failed; nothing was changed");
        }
        if !timed("check", || crate::check::run(&["--full".to_string(), "--crate-tests".to_string()]).unwrap_or(false)) {
            return fail("checks failed (logs in out/check/); nothing was changed");
        }
    }

    // --- 2. changelog and version numbers (planned again: the checks may have taken an hour)
    say("2/4 CHANGELOG and version numbers");
    let plan = plan(&old, &new, &o.date)?;
    for n in &plan.notes {
        println!("{n}");
    }
    let mut changed: Vec<String> = plan.files.keys().cloned().collect();
    for (path, text) in &plan.files {
        if o.dry {
            let lines = edits::short_diff(path, &read(path)?, text);
            // A Cargo.lock diff is one line per package; the CHANGELOG one shows only its heading.
            lines.iter().take(40).for_each(|l| println!("{l}"));
            if lines.len() > 40 {
                println!("... ({} more diff lines)", lines.len() - 40);
            }
        } else {
            fs::write(path, text).map_err(|e| format!("writing {path}: {e}"))?;
            println!("updated {path}");
        }
    }
    for path in &plan.removed {
        if o.dry {
            println!("would delete {path} (in CHANGELOG.md now)");
        } else {
            fs::remove_file(path).map_err(|e| format!("deleting {path}: {e}"))?;
            println!("deleted {path}");
        }
        changed.push(path.clone());
    }
    println!(
        "{} files {}; packages: {}",
        plan.files.len() + plan.removed.len(),
        if o.dry { "would change" } else { "changed" },
        plan.packages.join(", ")
    );
    // From here a failure leaves the edits in the working tree, and a rerun would bump from
    // the new version, so it says how to start over.
    let start_over = |why: &str, changed: &[String]| -> Result<bool, String> {
        eprintln!("release: {why}");
        eprintln!("release: stopped with the edits in the working tree; to start over:");
        eprintln!("  git checkout -- {}", changed.join(" "));
        Ok(false)
    };

    // --- 3. build
    say("3/4 build: engine, version test, browser REPL bundle (out/artifact/)");
    if o.dry {
        println!(
            "would run: just notices; cargo build --release --locked; cargo test --locked --bin gay version::; web/build-artifact.sh"
        );
    } else if !o.build {
        println!("skipped (--no-build)");
    } else {
        // The third-party notices every build and bundle ships (build/notices.rs): regenerate
        // them, and put them in the release commit when the dependencies changed.
        let stamp = output("date", &["+%s%N"]).unwrap_or_default();
        if !timed("notices", || {
            run_cmd(cmd(&["cargo", "check", "--quiet", "--locked"]).env("GAY_NOTICES_REGEN", stamp.trim()))
        }) {
            return start_over("regenerating notices.yaml failed", &changed);
        }
        for file in ["notices.yaml", "crates/gay-server/THIRD_PARTY_NOTICES.txt"] {
            if !crate::util::succeeds("git", &["diff", "--quiet", "--", file]) {
                changed.push(file.into());
            }
        }
        if !timed("build", || run_cmd(&mut cmd(&["cargo", "build", "--release", "--locked"]))) {
            return start_over("cargo build failed", &changed);
        }
        // The version constants agree (crates/gay-formats/src/version.rs checks web/engine's
        // crate and the prelude).
        if !timed("version-test", || run_cmd(&mut cmd(&["cargo", "test", "--locked", "--bin", "gay", "-q", "version::"]))) {
            return start_over("the version test failed", &changed);
        }
        let target = std::env::var("CARGO_TARGET_DIR").unwrap_or_else(|_| "target".into());
        let got = output(&format!("{target}/release/gay"), &["--version"]).unwrap_or_default();
        if !got.contains(&new) {
            return start_over(&format!("gay --version says '{}', not {new}", got.trim()), &changed);
        }
        println!("{}", got.trim());
        if !timed("repl-bundle", || run_cmd(cmd(&["web/build-artifact.sh"]).env_remove("CARGO_TARGET_DIR"))) {
            return start_over("web/build-artifact.sh failed", &changed);
        }
    }

    // --- 4. commit
    say("4/4 commit");
    if o.dry {
        println!("would commit the files above as \"Release {new}\"");
    } else if !o.commit {
        println!("skipped (--no-commit); changed: {}", changed.join(" "));
    } else {
        let mut c = cmd(&["git", "commit", "-q", "-m", &format!("Release {new}"), "--"]);
        c.args(&changed);
        if !run_cmd(&mut c) {
            return start_over("git commit failed", &changed);
        }
        let _ = run_cmd(&mut cmd(&["git", "log", "--oneline", "-1"]));
    }

    let times = fs::read_to_string(TIMINGS).unwrap_or_default();
    if !times.is_empty() {
        println!();
        println!("step times (seconds; the check's own steps are in out/check/timings.tsv):");
        for row in times.lines() {
            let f: Vec<&str> = row.split('\t').collect();
            if let [name, result, secs] = f[..] {
                println!("  {name:<14} {result:<4} {secs:>6}");
            }
        }
    }
    println!();
    println!("Next, by hand (this never tags or pushes):");
    println!("  git push origin HEAD:release/v{new} HEAD:checked/v{new}");
    println!("  # open the pull request \"Release {new}\" from release/v{new} into main and merge it:");
    println!("  # the Release: publish workflow then tags this commit v{new} and makes the GitHub Release;");
    println!("  # if the pull request falls behind main, run cargo xtask release-rebase on the branch");
    if o.build && !o.dry {
        println!("The browser REPL bundle is in out/artifact/.");
    }
    Ok(true)
}

fn say(what: &str) {
    println!("\n== {what}");
}

fn fail(why: &str) -> Result<bool, String> {
    eprintln!("release: {why}");
    Ok(false)
}

/// Run a command with its output on the terminal; true when it exits 0.
fn run_cmd(c: &mut Command) -> bool {
    c.status().is_ok_and(|s| s.success())
}

/// Run BODY and add NAME, ok/FAIL and its seconds to out/release/timings.tsv, printed as a
/// table at the end (the release workflow also puts it on the run's summary page).
fn timed(name: &str, body: impl FnOnce() -> bool) -> bool {
    let start = Instant::now();
    let ok = body();
    if let Ok(mut f) = OpenOptions::new().append(true).create(true).open(TIMINGS) {
        let _ = writeln!(f, "{name}\t{}\t{}", if ok { "ok" } else { "FAIL" }, start.elapsed().as_secs());
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_options() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let o = options(&args(&["minor", "--dry-run", "--date", "2026-12-20", "--no-build"])).unwrap();
        assert_eq!((o.target.as_str(), o.dry, o.build, o.date.as_str()), ("minor", true, false, "2026-12-20"));
        assert!(options(&args(&["minor", "patch"])).is_err());
        assert!(options(&args(&["minor", "--date", "20-12-2026"])).is_err());
        assert!(options(&args(&["--dry-run"])).is_err());
        assert!(options(&args(&["minor", "--nope"])).is_err());
    }
}
