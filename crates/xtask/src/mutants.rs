//! `cargo xtask mutants` (`just mutants`): mutation testing with cargo-mutants on the core
//! crates, as a report. Each mutant is a small change to the code (`<` to `<=`, a match
//! arm deleted, a function returning a default); one the tests still pass with is
//! "missed": code no test checks.
//!
//! The nightly run (.github/workflows/mutants.yml) tests only the lines changed in the
//! last day (`--in-diff`), with the crates' own tests. `--weekly` adds all of gay-physics
//! and one twentieth of gay-ys (a different twentieth each week). `--engine N` runs up
//! to N of the diff's missed mutants again against gay-engine's tests (the prelude and
//! game tests reach much of gay-ys; about 4 minutes a mutant). Every run's mutants.out is
//! in `out/mutants/<run>/`, and out/mutants/summary.md lists what was missed. It fails only
//! when cargo-mutants itself can't run (a missed mutant is a finding, not a failure).

use crate::steps::cmd;
use crate::util::succeeds;
use std::fmt::Write as _;
use std::fs;
use std::process::Command;

const CRATES: [&str; 2] = ["gay-ys", "gay-physics"];
const SHARDS: u64 = 20;
const OUT: &str = "out/mutants";

#[derive(Debug, PartialEq)]
struct Options {
    base: Option<String>,
    since: String,
    weekly: bool,
    engine: usize,
    jobs: String,
}

fn options(args: &[String]) -> Result<Options, String> {
    let mut o = Options { base: None, since: "24 hours ago".into(), weekly: false, engine: 0, jobs: "2".into() };
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().cloned().ok_or(format!("{a} needs a value"));
        match a.as_str() {
            "--base" => o.base = Some(value()?),
            "--since" => o.since = value()?,
            "--weekly" => o.weekly = true,
            "--engine" => o.engine = value()?.parse().map_err(|_| "--engine takes a number")?,
            "--jobs" => o.jobs = value()?,
            other => return Err(format!("mutants: unknown option {other} (cargo xtask help)")),
        }
    }
    Ok(o)
}

/// The shard of gay-ys for this week: weeks since 1970, mod SHARDS.
fn this_week_shard() -> u64 {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    secs / 86_400 / 7 % SHARDS
}

/// A cargo-mutants regex that matches exactly this mutant's name.
fn exact(name: &str) -> String {
    let mut re = String::from("^");
    for c in name.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            re.push('\\');
        }
        re.push(c);
    }
    re.push('$');
    re
}

/// Run cargo mutants with ARGS into out/mutants/NAME; false when it couldn't run (exit
/// codes 0, 2 and 3 are all caught, some missed, some timed out).
fn mutants(name: &str, args: &[&str], jobs: &str) -> bool {
    let mut c: Command = cmd(&["cargo", "mutants", "--no-shuffle", "-j", jobs, "--output"]);
    c.arg(format!("{OUT}/{name}")).args(args);
    println!("mutants: {name}: {c:?}");
    c.status().is_ok_and(|s| matches!(s.code(), Some(0 | 2 | 3)))
}

fn lines(name: &str, kind: &str) -> Vec<String> {
    let text = fs::read_to_string(format!("{OUT}/{name}/mutants.out/{kind}.txt")).unwrap_or_default();
    text.lines().filter(|l| !l.trim().is_empty()).map(String::from).collect()
}

fn summarize(md: &mut String, name: &str, what: &str) {
    let [caught, missed, timeout, unviable] = ["caught", "missed", "timeout", "unviable"].map(|k| lines(name, k));
    let _ = writeln!(md, "### {name} ({what})\n");
    let _ = writeln!(md, "{} caught, {} missed, {} timed out, {} unviable\n", caught.len(), missed.len(), timeout.len(), unviable.len());
    for m in missed.iter().take(100) {
        let _ = writeln!(md, "- `{m}`");
    }
    if missed.len() > 100 {
        let _ = writeln!(md, "- and {} more (mutants.out/missed.txt)", missed.len() - 100);
    }
    md.push('\n');
}

pub fn run_task(args: &[String]) -> Result<bool, String> {
    let o = options(args)?;
    if !succeeds("cargo", &["mutants", "--version"]) && !cmd(&["cargo", "install", "cargo-mutants", "--locked"]).status().is_ok_and(|s| s.success()) {
        return Err("installing cargo-mutants failed".into());
    }
    let _ = fs::remove_dir_all(OUT);
    fs::create_dir_all(OUT).map_err(|e| format!("{OUT}: {e}"))?;
    let base = match &o.base {
        Some(b) => b.clone(),
        None => crate::util::output("git", &["rev-list", "-1", &format!("--before={}", o.since), "HEAD"])
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .ok_or(format!("no commit before {:?}", o.since))?,
    };
    let diff = crate::util::output("git", &["diff", &format!("{base}...HEAD"), "--", "crates"]).ok_or("git diff failed")?;
    let diff_path = format!("{OUT}/changes.diff");
    fs::write(&diff_path, &diff).map_err(|e| format!("{diff_path}: {e}"))?;

    let mut ok = true;
    let mut runs = Vec::new();
    let pkgs: Vec<&str> = CRATES.iter().flat_map(|c| ["-p", c]).collect();
    if diff.trim().is_empty() {
        println!("mutants: no changes in crates/ since {base}");
    } else {
        let mut a = pkgs.clone();
        a.extend(["--in-diff", &diff_path]);
        ok &= mutants("diff", &a, &o.jobs);
        runs.push(("diff", "changed lines, crate tests".to_string()));
        let missed = lines("diff", "missed");
        if o.engine > 0 && !missed.is_empty() {
            let mut a = pkgs.clone();
            a.extend(["--test-package", "gay-engine", "--profile", "release", "--baseline", "skip", "--timeout", "1200"]);
            let res: Vec<String> = missed.iter().take(o.engine).map(|m| exact(m)).collect();
            for re in &res {
                a.extend(["-F", re]);
            }
            ok &= mutants("diff-engine", &a, "1");
            runs.push(("diff-engine", format!("the first {} missed, gay-engine's tests", o.engine)));
        }
    }
    if o.weekly {
        ok &= mutants("gay-physics", &["-p", "gay-physics"], &o.jobs);
        let shard = format!("{}/{SHARDS}", this_week_shard());
        ok &= mutants("gay-ys-shard", &["-p", "gay-ys", "--shard", &shard, "--sharding", "round-robin"], &o.jobs);
        runs.push(("gay-physics", "every mutant".to_string()));
        runs.push(("gay-ys-shard", format!("shard {shard}")));
    }

    let mut md = format!("## Mutation testing (changes since {base})\n\n");
    if runs.is_empty() {
        md.push_str("No Rust changes in crates/ and no weekly run.\n");
    }
    for (name, what) in &runs {
        summarize(&mut md, name, what);
    }
    fs::write(format!("{OUT}/summary.md"), &md).map_err(|e| format!("{OUT}/summary.md: {e}"))?;
    print!("{md}");
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn reads_options() {
        let o = options(&args(&["--weekly", "--engine", "5", "--since", "2 days ago", "--jobs", "3"])).unwrap();
        assert_eq!(o, Options { base: None, since: "2 days ago".into(), weekly: true, engine: 5, jobs: "3".into() });
        assert_eq!(options(&args(&["--base", "main"])).unwrap().base.as_deref(), Some("main"));
        assert!(options(&args(&["--engine"])).is_err());
        assert!(options(&args(&["--engine", "x"])).is_err());
        assert!(options(&args(&["--nope"])).is_err());
    }

    #[test]
    fn exact_regexes_escape_the_name() {
        assert_eq!(exact("a.rs:1:2: replace + with * in f"), r"^a\.rs:1:2: replace \+ with \* in f$");
        assert_eq!(exact("x -> Option<(u8, u8)>"), r"^x \-> Option<\(u8, u8\)>$");
    }

    #[test]
    fn shards_stay_in_range() {
        assert!(this_week_shard() < SHARDS);
    }
}
