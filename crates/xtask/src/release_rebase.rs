//! `cargo xtask release-rebase` (`just release-rebase`): bring release/vX.Y.Z up to date with
//! main when its pull request is behind or conflicts. The branch holds one commit,
//! "Release X.Y.Z"; this makes it again on top of main and leaves the branch for a
//! force-push. CHANGELOG.md is redone here, not by git: the release's section stays as the
//! release commit has it, and the entries main added since stay under `## Unreleased`. Any
//! other file git can't apply is left for you, with the commands to finish.
//!
//! Rebasing doesn't move the release: Release: publish tags the commit Release: prepare
//! checked, which it keeps on checked/vX.Y.Z, not the branch's commit.

use crate::release_edits as edits;
use crate::util::{output, succeeds};
use std::fs;
use std::process::Command;

pub fn run(args: &[String]) -> Result<bool, String> {
    if !args.is_empty() {
        return Err("release-rebase takes no arguments: run it on release/vX.Y.Z (cargo xtask help)".into());
    }
    let git = |a: &[&str]| output("git", a).map(|s| s.trim().to_string());
    let run = |a: &[&str]| Command::new("git").args(a).status().is_ok_and(|s| s.success());
    let branch = git(&["symbolic-ref", "--short", "HEAD"]).unwrap_or_default();
    let toml = fs::read_to_string("crates/gay/Cargo.toml").map_err(|e| format!("reading crates/gay/Cargo.toml: {e}"))?;
    let version = edits::cargo_package(&toml).ok_or("crates/gay/Cargo.toml has no package version")?.1;
    if branch != format!("release/v{version}") {
        return Err(format!("run this on release/v{version} (crates/gay/Cargo.toml says {version}), not on '{branch}'"));
    }
    if git(&["status", "--porcelain", "--untracked-files=no"]).is_none_or(|s| !s.is_empty()) {
        return Err("commit or stash your changes first".into());
    }
    println!("== fetching main");
    if !run(&["fetch", "origin", "main"]) {
        return Err("git fetch origin main failed".into());
    }
    if succeeds("git", &["merge-base", "--is-ancestor", "origin/main", "HEAD"]) {
        println!("{branch} is already on top of main.");
        return Ok(true);
    }
    let subject = format!("Release {version}");
    let own = git(&["log", "--format=%s", "HEAD", "--not", "origin/main"]).unwrap_or_default();
    if own.lines().ne([subject.as_str()]) {
        eprintln!("release-rebase: {branch} should hold one commit, '{subject}'; it has:\n{own}");
        return Ok(false);
    }
    let release = git(&["rev-parse", "HEAD"]).ok_or("git rev-parse HEAD failed")?;
    let show = |rev: &str| git(&["show", &format!("{rev}:CHANGELOG.md")]).map(|s| s + "\n");
    let (base_log, ours, main) = (
        show("HEAD^").ok_or("can't read CHANGELOG.md before the release commit")?,
        show("HEAD").ok_or("can't read the release commit's CHANGELOG.md")?,
        show("origin/main").ok_or("can't read main's CHANGELOG.md")?,
    );
    let (log, added) = edits::merge_changelog(&base_log, &ours, &main, &version)?;

    println!("== making '{subject}' again on top of main");
    if !run(&["checkout", "-q", "--detach", "origin/main"]) {
        return Err("git checkout origin/main failed".into());
    }
    // Fails on a conflict; the files are sorted out below either way.
    let _ = Command::new("git").args(["cherry-pick", "--no-commit", &release]).status();
    fs::write("CHANGELOG.md", &log).map_err(|e| format!("writing CHANGELOG.md: {e}"))?;
    if !run(&["add", "CHANGELOG.md"]) {
        return Err("git add CHANGELOG.md failed".into());
    }
    if !added.is_empty() {
        println!("CHANGELOG.md: kept under Unreleased, as main added them after the release commit:");
        for e in &added {
            println!("  {}", e.lines().next().unwrap_or_default());
        }
    }
    let finish = format!("git commit -C {release} && git checkout -B {branch}");
    let conflicts = git(&["diff", "--name-only", "--diff-filter=U"]).unwrap_or_default();
    if !conflicts.is_empty() {
        eprintln!(
            "release-rebase: git could not apply these files; fix them, `git add` them and run\n  {finish}\n\
             (or `git cherry-pick --abort && git checkout {branch}` to leave the branch as it was):\n{conflicts}"
        );
        return Ok(false);
    }
    if !run(&["commit", "-q", "-C", &release]) || !run(&["checkout", "-q", "-B", &branch]) {
        return Err(format!("finishing failed; the commands were: {finish}"));
    }
    println!();
    println!("Done. Read it (git show HEAD), then push it over the old one:");
    println!("  git push --force-with-lease=refs/heads/{branch}:{release} origin {branch}");
    Ok(true)
}
