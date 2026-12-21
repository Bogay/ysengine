//! A test that needs something a machine may lack (a GPU adapter, Xvfb, ffmpeg, a built web
//! package) calls [`skip`] when it is missing, then returns. On a developer's machine that
//! prints a `SKIP ID: WHY` line and the test passes, so `cargo test` stays usable without
//! every tool. Under CI (`GAY_CI` set, as .github/workflows/ci.yml does) it fails the test
//! instead, unless scripts/ci-skips.txt lists ID: a test CI never runs must be a choice
//! written down there, not something seen only by reading a log.
//!
//! The JS tests have the same helper in web/test-skip.mjs, the shell scripts a few lines
//! of their own; `cargo xtask check` collects every SKIP line into out/check/skips.tsv.

use std::io::Write;

/// scripts/ci-skips.txt: the IDs CI may skip, one a line (`ID  why`), `#` comments.
const ALLOWED: &str = include_str!("../../../scripts/ci-skips.txt");

/// Say that this test (or a part of it) is skipped because of WHY, under the short ID that
/// scripts/ci-skips.txt would list (`gpu`, `xvfb`, `ffmpeg`, `web-pkg`, ...). Under CI it
/// panics instead, unless ID is allowed there. The caller returns (or leaves out the part)
/// after it.
pub fn skip(id: &str, why: &str) {
    // Straight to stderr, not eprintln!: the test harness keeps a passing test's printed
    // output to itself, and the line should reach the log either way.
    let _ = std::io::stderr().write_all(format!("SKIP {id}: {why}\n").as_bytes());
    if under_ci() && !allowed(id) {
        panic!("{}", ci_message(id, why));
    }
}

/// Is `GAY_CI` set (to anything but empty or `0`)?
pub fn under_ci() -> bool {
    std::env::var_os("GAY_CI").is_some_and(|v| !v.is_empty() && v != "0")
}

/// Does scripts/ci-skips.txt allow CI to skip ID?
pub fn allowed(id: &str) -> bool {
    allowed_ids(ALLOWED).any(|a| a == id)
}

/// The IDs of an allowlist: each line's first word, blank lines and `#` comments left out.
pub fn allowed_ids(text: &str) -> impl Iterator<Item = &str> {
    // `ignored N` is the #[ignore] limit (crates/xtask/src/skips.rs), not an ID.
    text.lines().filter_map(|l| l.split('#').next()?.split_whitespace().next()).filter(|id| *id != "ignored")
}

fn ci_message(id: &str, why: &str) -> String {
    format!(
        "{why}: under CI (GAY_CI) a missing prerequisite fails instead of skipping. Provide it in \
         .github/workflows/ci.yml (scripts/ci-setup.sh), or list `{id}` in scripts/ci-skips.txt \
         with why CI can't have it."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_ids_of_an_allowlist() {
        let ids: Vec<&str> = allowed_ids("# a comment\n\ngpu  lavapipe has none\n  xvfb # why\nignored 3\n").collect();
        assert_eq!(ids, ["gpu", "xvfb"]);
    }

    #[test]
    fn the_message_says_what_to_do() {
        let m = ci_message("ffmpeg", "no ffmpeg on the PATH");
        assert!(m.starts_with("no ffmpeg on the PATH: under CI"), "{m}");
        assert!(m.contains("`ffmpeg` in scripts/ci-skips.txt"), "{m}");
    }
}
