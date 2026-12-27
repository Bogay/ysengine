//! `cargo xtask fuzz` (`just fuzz`): fuzz every kind of outside input with cargo-fuzz
//! (libFuzzer), one target per crates/gay-formats/src/load.rs InputKind, each a case in
//! crates/fuzz-cases (fuzz/README.md).
//!
//! A crash (a panic, or a case's check that failed) leaves its input in
//! `fuzz/artifacts/<target>/`. With --all it is also copied to `fuzz/regressions/<target>/` and
//! the task fails: fix the bug, then commit that file, and `cargo test -p gay-fuzz-cases`
//! keeps it fixed. Timeouts and out-of-memory reports are kept the same way. Logs go to
//! `out/fuzz/<target>.log`. Needs nightly and cargo-fuzz, installed when missing.

use crate::steps::cmd;
use crate::util::succeeds;
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Options {
    all: bool,
    jobs: usize,
    secs: String,
    names: Vec<String>,
}

enum Task {
    Seed,
    List,
    Fuzz(Options),
}

fn options(args: &[String]) -> Result<Task, String> {
    let mut o = Options { all: false, jobs: 1, secs: "60".into(), names: Vec::new() };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--seed-only" => return Ok(Task::Seed),
            "--list" => return Ok(Task::List),
            "--all" => {
                o.all = true;
                if args.get(i + 1).is_some_and(|s| is_number(s)) {
                    o.secs = args[i + 1].clone();
                    i += 1;
                }
            }
            "--jobs" => {
                let n = args.get(i + 1).ok_or("--jobs needs a number")?;
                o.jobs = n.parse().ok().filter(|&n| n > 0).ok_or_else(|| format!("--jobs needs a number, not {n}"))?;
                i += 1;
            }
            s if s.starts_with('-') => return Err(format!("fuzz: unknown option: {s}")),
            s => o.names.push(s.to_string()),
        }
        i += 1;
    }
    // One target and its seconds: `fuzz front 600`.
    if !o.all && o.names.len() >= 2 {
        if !is_number(&o.names[1]) {
            return Err(format!("fuzz TARGET [SECS]: {} is not a number of seconds", o.names[1]));
        }
        o.secs = o.names[1].clone();
        o.names.truncate(1);
    }
    Ok(Task::Fuzz(o))
}

fn is_number(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// Install nightly and cargo-fuzz when missing.
fn setup() -> Result<(), String> {
    if !succeeds("rustup", &["run", "nightly", "rustc", "--version"])
        && !run(&mut cmd(&["rustup", "toolchain", "install", "nightly", "--profile", "minimal"]))
    {
        return Err("installing nightly failed".into());
    }
    if !succeeds("cargo", &["fuzz", "--version"]) && !run(&mut cmd(&["cargo", "install", "cargo-fuzz", "--locked"])) {
        return Err("installing cargo-fuzz failed".into());
    }
    Ok(())
}

fn run(c: &mut std::process::Command) -> bool {
    c.status().is_ok_and(|s| s.success())
}

fn seed_cmd() -> std::process::Command {
    cmd(&["cargo", "run", "-q", "--release", "-p", "gay-fuzz-cases", "--example", "seed", "--"])
}

fn targets() -> Result<Vec<String>, String> {
    let mut c = seed_cmd();
    c.arg("--list");
    let out = c.output().map_err(|e| format!("listing the fuzz targets: {e}"))?;
    if !out.status.success() {
        return Err(format!("listing the fuzz targets failed: {}", String::from_utf8_lossy(&out.stderr)));
    }
    Ok(String::from_utf8_lossy(&out.stdout).lines().map(String::from).collect())
}

/// (Re)build fuzz/corpus/, for ONLY those targets when not empty.
fn seed(only: &[String]) -> bool {
    let mut c = seed_cmd();
    c.arg("fuzz/corpus").args(only);
    run(&mut c)
}

pub fn run_task(args: &[String]) -> Result<bool, String> {
    let task = options(args)?;
    setup()?;
    let o = match task {
        Task::Seed => return Ok(seed(&[])),
        Task::List => {
            targets()?.iter().for_each(|t| println!("{t}"));
            return Ok(true);
        }
        Task::Fuzz(o) => o,
    };
    let list = if o.names.is_empty() { targets()? } else { o.names.clone() };
    if !Path::new("fuzz/corpus/front").is_dir() && !seed(&[]) {
        return Err("seeding fuzz/corpus failed".into());
    }
    for t in &list {
        if !Path::new("fuzz/corpus").join(t).is_dir() && !seed(std::slice::from_ref(t)) {
            return Err(format!("seeding fuzz/corpus/{t} failed"));
        }
    }

    // Build every target first (one cargo build), so the runs only fuzz.
    let built = cmd(&["cargo", "+nightly", "fuzz", "build", "-O", "--debug-assertions", "-s", "none"])
        .current_dir("fuzz")
        .stdout(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !built {
        return Err("cargo fuzz build failed".into());
    }
    fs::create_dir_all("out/fuzz").map_err(|e| format!("making out/fuzz: {e}"))?;

    if !o.all && !o.names.is_empty() {
        let ok = fuzz_one(&list[0], &o.secs);
        let log = fs::read_to_string(format!("out/fuzz/{}.log", list[0])).unwrap_or_default();
        let lines: Vec<&str> = log.lines().collect();
        lines[lines.len().saturating_sub(20)..].iter().for_each(|l| println!("{l}"));
        return Ok(ok);
    }
    if let Ok(rd) = fs::read_dir("out/fuzz") {
        for e in rd.flatten() {
            if e.path().extension().is_some_and(|x| x == "log") {
                let _ = fs::remove_file(e.path());
            }
        }
    }
    println!("fuzzing {} targets for {}s each, {} at a time", list.len(), o.secs, o.jobs);
    let next = AtomicUsize::new(0);
    let failed = Mutex::new(false);
    std::thread::scope(|s| {
        for _ in 0..o.jobs.min(list.len()) {
            s.spawn(|| {
                while let Some(t) = list.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if !fuzz_one(t, &o.secs) {
                        *failed.lock().unwrap() = true;
                    }
                }
            });
        }
    });
    Ok(!failed.into_inner().unwrap())
}

/// Run one target for SECS; on a crash keep its input in `fuzz/regressions/<target>/`.
fn fuzz_one(t: &str, secs: &str) -> bool {
    let log_path = format!("out/fuzz/{t}.log");
    let Ok(log) = fs::File::create(&log_path) else {
        println!("FAIL  {t} (can't write {log_path})");
        return false;
    };
    let mut c = cmd(&["cargo", "+nightly", "fuzz", "run", "-O", "--debug-assertions", "-s", "none", t]);
    c.arg(format!("corpus/{t}")).arg("--").args([
        format!("-max_total_time={secs}"),
        "-timeout=10".into(),
        "-rss_limit_mb=4096".into(),
        "-max_len=65536".into(),
    ]);
    if matches!(t, "front" | "eval" | "code" | "reader") {
        c.arg("-dict=ys.dict");
    }
    c.arg("-print_final_stats=1").current_dir("fuzz").stdin(std::process::Stdio::null());
    let ok = match (log.try_clone(), log.try_clone()) {
        (Ok(out), Ok(err)) => c.stdout(out).stderr(err).status().is_ok_and(|s| s.success()),
        _ => false,
    };
    if ok {
        println!("ok    {t}");
        return true;
    }
    let text = fs::read_to_string(&log_path).unwrap_or_default();
    match crash_file(&text) {
        Some(crash) if Path::new("fuzz").join(&crash).is_file() => {
            let dir = Path::new("fuzz/regressions").join(t);
            let name = Path::new(&crash).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let _ = fs::create_dir_all(&dir);
            let _ = fs::copy(Path::new("fuzz").join(&crash), dir.join(&name));
            println!("FAIL  {t}: fuzz/regressions/{t}/{name} (log {log_path})");
        }
        _ => println!("FAIL  {t} (log {log_path})"),
    }
    // Why, in the check's own log too (out/check/fuzz.log), so a CI run
    // shows it even when the target's log isn't kept.
    why_failed(&text).iter().for_each(|l| println!("      {l}"));
    false
}

/// The lines of a failed run's log that say why: the panic and its
/// message, or libFuzzer's error (a timeout, out of memory, a leak).
/// At most 12.
fn why_failed(log: &str) -> Vec<&str> {
    let lines: Vec<&str> = log.lines().collect();
    let start = lines.iter().position(|l| l.contains("panicked at")).or_else(|| lines.iter().position(|l| l.starts_with("==") && l.contains("ERROR")));
    let Some(start) = start else { return Vec::new() };
    lines[start..].iter().take_while(|l| !l.starts_with("note: run with")).take(12).copied().collect()
}

/// The last `artifacts/<target>/(crash|timeout|oom|leak)-<hex>` libFuzzer named in its log.
fn crash_file(log: &str) -> Option<String> {
    let mut found = None;
    for (at, _) in log.match_indices("artifacts/") {
        let word: String = log[at..].chars().take_while(|c| !c.is_whitespace()).collect();
        let mut parts = word.splitn(3, '/');
        let (_, Some(target), Some(file)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let Some((kind, hex)) = file.split_once('-') else { continue };
        let hex: String = hex.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
        if !target.is_empty() && matches!(kind, "crash" | "timeout" | "oom" | "leak") && !hex.is_empty() {
            found = Some(format!("artifacts/{target}/{kind}-{hex}"));
        }
    }
    found
}

/// For `cargo xtask check --full`: are nightly and cargo-fuzz there (no install)?
pub fn available() -> bool {
    succeeds("rustup", &["run", "nightly", "rustc", "--version"]) && succeeds("cargo", &["fuzz", "--version"])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn says_why_a_run_failed() {
        let log = "INFO: Seed: 1\n\nthread '<unnamed>' panicked at crates/a.rs:3:5:\nindex out of bounds\nnote: run with `RUST_BACKTRACE=1`\n==1== ERROR: libFuzzer: deadly signal\n";
        assert_eq!(why_failed(log), ["thread '<unnamed>' panicked at crates/a.rs:3:5:", "index out of bounds"]);
        let slow = "#2 INITED\n==7== ERROR: libFuzzer: timeout after 10 seconds\nSUMMARY: libFuzzer: timeout\n";
        assert_eq!(why_failed(slow), ["==7== ERROR: libFuzzer: timeout after 10 seconds", "SUMMARY: libFuzzer: timeout"]);
        assert!(why_failed("ok\n").is_empty());
    }

    #[test]
    fn reads_options() {
        let Ok(Task::Fuzz(o)) = options(&args(&["front", "600"])) else { panic!() };
        assert_eq!((o.all, o.secs.as_str(), o.names.clone()), (false, "600", vec!["front".to_string()]));
        let Ok(Task::Fuzz(o)) = options(&args(&["--all", "30", "--jobs", "4", "lang", "fs"])) else { panic!() };
        assert_eq!((o.all, o.jobs, o.secs.as_str(), o.names.len()), (true, 4, "30", 2));
        let Ok(Task::Fuzz(o)) = options(&args(&[])) else { panic!() };
        assert_eq!((o.all, o.secs.as_str()), (false, "60"));
        assert!(matches!(options(&args(&["--list"])), Ok(Task::List)));
        assert!(options(&args(&["front", "ten"])).is_err());
        assert!(options(&args(&["--jobs", "0"])).is_err());
    }

    #[test]
    fn finds_the_crash_file() {
        let log = "==1== ERROR\nTest unit written to ./artifacts/front/crash-0a1b2c\nBase64: x\n";
        assert_eq!(crash_file(log).as_deref(), Some("artifacts/front/crash-0a1b2c"));
        assert_eq!(crash_file("Done 100 runs\n"), None);
        let two = "artifacts/eval/timeout-aa then artifacts/eval/oom-bb\n";
        assert_eq!(crash_file(two).as_deref(), Some("artifacts/eval/oom-bb"));
    }
}
