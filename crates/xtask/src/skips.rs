//! What `cargo xtask check` skipped, and CI's rule about it. A test or step that misses a
//! prerequisite (no GPU adapter, web/engine/pkg not built, no wrangler) prints
//! `SKIP ID: why` (crates/gay-test-skip, web/test-skip.mjs, the shell scripts, and
//! [`crate::steps::Steps::skip`] for a whole step). Under CI (`GAY_CI` set, as
//! .github/workflows/ci.yml does) a skip fails unless scripts/ci-skips.txt lists its ID, so
//! nothing goes untested there without a line saying why.
//!
//! The `skips` step, last, reads every step's log for those lines and writes them to
//! out/check/skips.tsv (ID, step, why; CI puts it on the run's summary page). It also
//! counts the `#[ignore]`d Rust tests cargo reports in rust-tests, against the `ignored N`
//! line of the list: more than that fails anywhere, so a test can't be ignored quietly.

use crate::steps::{LOGS, Log};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub const LIST: &str = "scripts/ci-skips.txt";

/// Is `GAY_CI` set (to anything but empty or `0`)?
pub fn under_ci() -> bool {
    std::env::var_os("GAY_CI").is_some_and(|v| !v.is_empty() && v != "0")
}

/// The allowed IDs of a list: each line's first word, blank lines and `#` comments left out.
fn allowed_ids(text: &str) -> impl Iterator<Item = &str> {
    // `ignored N` is the #[ignore] limit, not an ID.
    text.lines().filter_map(|l| l.split('#').next()?.split_whitespace().next()).filter(|id| *id != "ignored")
}

fn list() -> String {
    fs::read_to_string(LIST).unwrap_or_default()
}

/// May CI skip ID (scripts/ci-skips.txt lists it)?
pub fn allowed(id: &str) -> bool {
    allowed_ids(&list()).any(|a| a == id)
}

/// May this skip pass here: anywhere but under CI, and under CI when ID is listed.
pub fn may_skip(id: &str) -> bool {
    !under_ci() || allowed(id)
}

/// The `ignored N` line of the list: the most #[ignore]d tests rust-tests may report.
fn ignored_limit(text: &str) -> Option<u64> {
    text.lines().find_map(|l| {
        let mut w = l.split('#').next()?.split_whitespace();
        (w.next()? == "ignored").then_some(())?;
        w.next()?.parse().ok()
    })
}

/// The `SKIP ID: why` in LINE, wherever it starts (a test's line can follow cargo's
/// `test name ... ` on the same line).
fn skip_in(line: &str) -> Option<(&str, &str)> {
    let rest = &line[line.find("SKIP ")? + 5..];
    let (id, why) = rest.split_once(": ")?;
    let ok = !id.is_empty() && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == ':');
    ok.then_some((id, why.trim()))
}

/// The #[ignore]d tests in a cargo test log, doctests left out: the sum of each test
/// binary's `test result: ... N ignored`, not counting those after a `Doc-tests` heading
/// (a doc example marked `ignore` is not a test someone switched off).
fn ignored_tests(log: &str) -> Option<u64> {
    let mut doc = false;
    let mut total = None;
    for l in log.lines() {
        let l = l.trim();
        if l.starts_with("Doc-tests ") {
            doc = true;
        } else if l.starts_with("Running ") {
            doc = false;
        } else if let Some(r) = l.strip_prefix("test result: ").filter(|_| !doc) {
            *total.get_or_insert(0) += r.split("; ").find_map(|p| p.strip_suffix(" ignored")?.parse::<u64>().ok()).unwrap_or(0);
        }
    }
    // None: no test binary reported (the build failed), so nothing to compare.
    total
}

/// The `skips` step (see the top).
pub fn report(log: &mut Log) -> bool {
    let list = list();
    let allowed: Vec<&str> = allowed_ids(&list).collect();
    // (id, why) -> the steps whose logs say it.
    let mut seen: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    let mut logs: Vec<_> = fs::read_dir(LOGS).into_iter().flatten().filter_map(|e| e.ok()).map(|e| e.path()).collect();
    logs.sort();
    for path in logs {
        let Some(step) = path.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(".log")) else { continue };
        if step == "skips" {
            continue;
        }
        let text = String::from_utf8_lossy(&fs::read(&path).unwrap_or_default()).into_owned();
        for l in text.lines().map(crate::steps::plain) {
            if let Some((id, why)) = skip_in(&l) {
                let steps = seen.entry((id.to_string(), why.to_string())).or_default();
                if !steps.iter().any(|s| s == step) {
                    steps.push(step.to_string());
                }
            }
        }
    }
    let mut tsv = String::new();
    let mut ok = true;
    for ((id, why), steps) in &seen {
        tsv.push_str(&format!("{id}\t{}\t{why}\n", steps.join(" ")));
        let listed = allowed.contains(&id.as_str());
        log.line(&format!("SKIP {id}: {why} [{}]{}", steps.join(" "), if listed { " (listed)" } else { "" }));
        if under_ci() && !listed {
            log.line(&format!("FAIL {id} was skipped under CI and {LIST} doesn't list it"));
            ok = false;
        }
    }
    let _ = fs::write(Path::new(LOGS).join("skips.tsv"), tsv);
    if seen.is_empty() {
        log.line("nothing skipped");
    }

    if let Ok(rust) = fs::read(Path::new(LOGS).join("rust-tests.log")) {
        let rust: String = String::from_utf8_lossy(&rust).lines().map(|l| crate::steps::plain(l) + "\n").collect();
        match (ignored_tests(&rust), ignored_limit(&list)) {
            (None, _) => log.line("rust-tests reported no test results, so the #[ignore]d tests weren't counted"),
            (Some(n), Some(max)) if n > max => {
                log.line(&format!("FAIL rust-tests reported {n} #[ignore]d tests, more than the {max} of `ignored` in {LIST}: run the new one, or raise the number there and say why in the pull request"));
                ok = false;
            }
            (Some(n), Some(max)) if n < max => log.line(&format!("{n} #[ignore]d tests, fewer than the {max} {LIST} allows: lower its `ignored` line")),
            (Some(n), Some(_)) => log.line(&format!("{n} #[ignore]d tests")),
            (Some(_), None) => {
                log.line(&format!("FAIL {LIST} has no `ignored N` line"));
                ok = false;
            }
        }
    }
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_skip_lines() {
        assert_eq!(skip_in("SKIP gpu: no GPU adapter"), Some(("gpu", "no GPU adapter")));
        assert_eq!(skip_in("test a::b ... SKIP web-pkg: not built"), Some(("web-pkg", "not built")));
        assert_eq!(skip_in("SKIP step:fuzz: needs nightly"), Some(("step:fuzz", "needs nightly")));
        assert_eq!(skip_in("nothing to SKIP here"), None);
        assert_eq!(skip_in("SKIP Not An Id: x"), None);
    }

    #[test]
    fn reads_the_list() {
        let text = "# what CI may skip\n\nstep:game-tests  why\ngpu-timestamps # lavapipe\nignored 7  # the most\n";
        assert_eq!(allowed_ids(text).collect::<Vec<_>>(), ["step:game-tests", "gpu-timestamps"]);
        assert_eq!(ignored_limit(text), Some(7));
        assert_eq!(ignored_limit("gpu\n"), None);
    }

    #[test]
    fn counts_ignored_tests_but_not_doctests() {
        let log = "     Running unittests src/lib.rs (target/x)\n\
                   test result: ok. 10 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out\n\
                   \x20  Doc-tests gay\n\
                   test result: ok. 3 passed; 0 failed; 5 ignored; 0 measured; 0 filtered out\n\
                   \x20    Running tests/cli.rs (target/y)\n\
                   test result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out\n";
        assert_eq!(ignored_tests(log), Some(3));
        assert_eq!(ignored_tests("error[E0425]: cannot find value\n"), None);
    }
}
