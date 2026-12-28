//! Running the steps of `cargo xtask check`: each one's output goes to out/check/NAME.log,
//! one line per step on the terminal, and NAME, ok/FAIL/skip and seconds to
//! out/check/timings.tsv (CI puts that table on the run's summary page).
//!
//! Every command a step runs has a time limit ([`limit`]): one that runs past it is stopped
//! with everything it started, and the step fails, so a hung test costs minutes and the
//! steps after it still run (a hang used to hold a release prepare to the job's 4-hour
//! limit). A failed step never stops the run: the summary at the end names every one.

use crate::parts::{Part, parts_of};
use std::borrow::BorrowMut;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub const LOGS: &str = "out/check";

/// How long one command of the step NAME may run. The slowest seen on a GitHub runner
/// (2026-12-20, 4 cores, warm cache) are the build at 5 min, rust-tests at 12 min (its build
/// included), one crate of crate-tests at about 5 min and web-render at 7 min; the limits
/// leave room for a cold cache. CHECK_LIMIT_SCALE (a number, default 1) stretches them all
/// for a slower machine.
pub fn limit(name: &str) -> Duration {
    let minutes: u64 = match name {
        "build" | "build-server" | "rust-tests" | "core-wasm" | "docs" | "clippy" | "ysc-clippy" | "parse-guard" => 45,
        "fuzz" => 60,
        "web-render" => 30,
        // Per crate, and per app or e2e script for server-apps (its first command builds gay-server).
        "crate-tests" | "crate-check" | "server-apps" | "relay-conformance" => 20,
        _ => 15,
    };
    let scale: f64 = std::env::var("CHECK_LIMIT_SCALE").ok().and_then(|s| s.parse().ok()).filter(|s: &f64| *s > 0.0).unwrap_or(1.0);
    Duration::from_secs_f64(minutes as f64 * 60.0 * scale)
}

pub struct Steps {
    /// The parts of the check this run does; a step of another part is left out.
    parts: Vec<Part>,
    results: Vec<String>,
    /// The steps that failed, in order, each with why when it ran out of time.
    pub failures: Vec<String>,
}

/// A step's log file: commands run with their output appended to it, and notes written in
/// between (`== name` before each part of a step that runs several commands).
pub struct Log {
    file: File,
    /// Each command's time limit.
    limit: Duration,
    /// Set when a command ran out of time (the step's summary line says so).
    pub timed_out: bool,
    /// The commands run with `run_timed`: name, whether it passed, seconds.
    timed: Vec<(String, bool, u64)>,
}

impl Log {
    /// A log whose commands get the default limit (`limit("")`).
    pub fn open(path: &Path) -> std::io::Result<Log> {
        Ok(Log { file: OpenOptions::new().create(true).append(true).open(path)?, limit: limit(""), timed_out: false, timed: Vec::new() })
    }

    pub fn line(&mut self, text: &str) {
        let _ = writeln!(self.file, "{text}");
    }

    /// Run CMD with its stdout and stderr in the log; true when it exits 0.
    pub fn run(&mut self, mut cmd: impl BorrowMut<Command>) -> bool {
        let cmd = cmd.borrow_mut();
        let (Ok(out), Ok(err)) = (self.file.try_clone(), self.file.try_clone()) else { return false };
        cmd.stdin(Stdio::null()).stdout(out).stderr(err);
        self.wait(cmd)
    }

    /// `run`, with a row of its own in timings.tsv: `STEP NAME`.
    pub fn run_timed(&mut self, name: &str, cmd: impl BorrowMut<Command>) -> bool {
        let start = Instant::now();
        let ok = self.run(cmd);
        self.timed.push((name.to_string(), ok, start.elapsed().as_secs()));
        ok
    }

    /// Run CMD with its stdout thrown away (`>/dev/null`) and its stderr in the log.
    pub fn run_quiet(&mut self, mut cmd: impl BorrowMut<Command>) -> bool {
        let cmd = cmd.borrow_mut();
        let Ok(err) = self.file.try_clone() else { return false };
        cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(err);
        self.wait(cmd)
    }

    /// Start CMD and wait for it, at most the log's limit: past that it is stopped, with
    /// every process it started, and the log says so on a `FAIL ` line.
    fn wait(&mut self, cmd: &mut Command) -> bool {
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                self.line(&format!("can't run {:?}: {e}", cmd.get_program()));
                return false;
            }
        };
        let deadline = Instant::now() + self.limit;
        loop {
            match child.try_wait() {
                Ok(Some(status)) => return status.success(),
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(100)),
                Ok(None) => break,
                Err(e) => {
                    // Not a time-out: stop it all the same, but don't call it one.
                    self.line(&format!("waiting for {:?}: {e}", cmd.get_program()));
                    stop_tree(&mut child);
                    return false;
                }
            }
        }
        stop_tree(&mut child);
        self.timed_out = true;
        self.line(&format!("FAIL timed out after {}: {}", minutes(self.limit), shown(cmd)));
        false
    }
}

/// A duration as the summary shows a limit: whole minutes, or seconds under one.
fn minutes(d: Duration) -> String {
    if d.as_secs() >= 60 { format!("{} min", d.as_secs() / 60) } else { format!("{} s", d.as_secs()) }
}

/// CMD as a shell line would show it.
fn shown(cmd: &Command) -> String {
    let mut words = vec![cmd.get_program().to_string_lossy().into_owned()];
    words.extend(cmd.get_args().map(|a| a.to_string_lossy().into_owned()));
    words.join(" ")
}

/// Stop CHILD and every process under it (cargo's test binary, node's browser and
/// servers): TERM first, then KILL for any still there a few seconds later. The tree is
/// read from /proc, so the commands keep xtask's process group and Ctrl-C still reaches
/// them; elsewhere only CHILD itself is killed.
fn stop_tree(child: &mut std::process::Child) {
    let tree = descendants(child.id());
    let signal = |sig: &str, pids: &[u32]| {
        if !pids.is_empty() {
            let _ = Command::new("kill")
                .arg(sig)
                .args(pids.iter().map(u32::to_string))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    };
    let mut all = vec![child.id()];
    all.extend(&tree);
    signal("-TERM", &all);
    for _ in 0..50 {
        if matches!(child.try_wait(), Ok(Some(_))) && tree.iter().all(|&p| !alive(p)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    signal("-KILL", &tree);
    let _ = child.kill();
    let _ = child.wait();
}

/// Is process PID still running (there, and not a zombie waiting for its parent)?
fn alive(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat")).ok().is_some_and(|stat| {
        stat.rfind(')').and_then(|i| stat[i + 1..].split_whitespace().next()).is_some_and(|state| state != "Z" && state != "X")
    })
}

/// Every process under PID (children, theirs, ...), from each /proc/N/stat's parent field;
/// empty where there is no /proc.
fn descendants(pid: u32) -> Vec<u32> {
    let mut parents: Vec<(u32, u32)> = Vec::new();
    if let Ok(rd) = fs::read_dir("/proc") {
        for e in rd.filter_map(|e| e.ok()) {
            let Some(p) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
            if let Some(ppid) = fs::read_to_string(e.path().join("stat")).ok().as_deref().and_then(parent_of) {
                parents.push((p, ppid));
            }
        }
    }
    let mut found = vec![pid];
    let mut i = 0;
    while i < found.len() {
        let p = found[i];
        found.extend(parents.iter().filter(|(_, pp)| *pp == p).map(|(c, _)| *c));
        i += 1;
    }
    found.remove(0);
    found
}

/// The parent pid in a /proc/N/stat line: `pid (comm) state ppid ...`, where comm may hold
/// spaces and parentheses, so the fields are counted after its last `)`.
fn parent_of(stat: &str) -> Option<u32> {
    stat[stat.rfind(')')? + 1..].split_whitespace().nth(1)?.parse().ok()
}

/// A command from its words, as a shell line would give them.
pub fn cmd(words: &[&str]) -> Command {
    let mut c = Command::new(words[0]);
    c.args(&words[1..]);
    c
}

impl Steps {
    /// Start afresh: out/check/ emptied. Only the steps of PARTS will run.
    pub fn new(parts: &[Part]) -> std::io::Result<Steps> {
        let _ = fs::remove_dir_all(LOGS);
        fs::create_dir_all(LOGS)?;
        Ok(Steps { parts: parts.to_vec(), results: Vec::new(), failures: Vec::new() })
    }

    /// Is the step NAME in this run's parts?
    pub fn takes(&self, name: &str) -> bool {
        parts_of(name).iter().any(|p| self.parts.contains(p))
    }

    pub fn log_path(name: &str) -> PathBuf {
        Path::new(LOGS).join(format!("{name}.log"))
    }

    /// A step that is one command.
    pub fn run(&mut self, name: &str, command: impl BorrowMut<Command>) {
        self.step(name, |log| log.run(command));
    }

    /// A step made of several commands or checks: BODY writes to the log and says whether
    /// it passed.
    pub fn step(&mut self, name: &str, body: impl FnOnce(&mut Log) -> bool) {
        if !self.takes(name) {
            return;
        }
        print!("{name:<24} ");
        let _ = std::io::stdout().flush();
        let log_path = Self::log_path(name);
        let start = Instant::now();
        let mut timed_out = false;
        let mut timed = Vec::new();
        let ok = match Log::open(&log_path) {
            Ok(mut log) => {
                log.limit = limit(name);
                let ok = body(&mut log);
                timed_out = log.timed_out;
                timed = log.timed;
                ok
            }
            Err(e) => {
                println!("(can't write {}: {e})", log_path.display());
                false
            }
        };
        let secs = start.elapsed().as_secs();
        if ok {
            println!("ok    {secs:>4}s");
            self.timing(name, "ok", &secs.to_string());
            self.results.push(format!("ok    {name}"));
        } else {
            let why = if timed_out { format!(" (timed out: over {} for one command)", minutes(limit(name))) } else { String::new() };
            println!("FAIL  {secs:>4}s  (see {}){why}", log_path.display());
            self.timing(name, "FAIL", &secs.to_string());
            print_failure(&log_path);
            self.results.push(format!("FAIL  {name}{why}"));
            self.failures.push(format!("{name}{why}"));
        }
        for (part, ok, secs) in timed {
            self.timing(&format!("{name} {part}"), if ok { "ok" } else { "FAIL" }, &secs.to_string());
        }
    }

    /// A step that can't run here because WHY (a missing tool or build). Its log says
    /// `SKIP step:NAME: WHY` for the skips report; under CI (GAY_CI) it fails instead,
    /// unless scripts/ci-skips.txt lists `step:NAME` (crate::skips).
    pub fn skip(&mut self, name: &str, why: &str) {
        if !self.takes(name) {
            return;
        }
        let id = format!("step:{name}");
        if let Ok(mut log) = Log::open(&Self::log_path(name)) {
            log.line(&format!("SKIP {id}: {why}"));
        }
        if !crate::skips::may_skip(&id) {
            println!("{name:<24} FAIL  (skipped under CI: {why})");
            self.timing(name, "FAIL", "");
            let why = format!(" (skipped under CI: {why}; provide it in scripts/ci-setup.sh, or list {id} in {})", crate::skips::LIST);
            self.results.push(format!("FAIL  {name}{why}"));
            self.failures.push(format!("{name}{why}"));
            return;
        }
        println!("{name:<24} skip  ({why})");
        self.timing(name, "skip", "");
        self.results.push(format!("skip  {name}: {why}"));
    }

    fn timing(&self, name: &str, result: &str, secs: &str) {
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(Path::new(LOGS).join("timings.tsv")) {
            let _ = writeln!(f, "{name}\t{result}\t{secs}");
        }
    }

    /// Every step's result, then the failed ones again on their own (each one's log is
    /// out/check/NAME.log).
    pub fn summary(&self) {
        println!();
        println!("summary:");
        for r in &self.results {
            println!("  {r}");
        }
        println!();
        if self.failures.is_empty() {
            println!("every step that ran passed");
        } else {
            println!("{} step(s) failed:", self.failures.len());
            for f in &self.failures {
                println!("  {f}");
            }
        }
    }
}

/// The checks that failed (a long log's tail may not show them), then the log's last 20
/// lines. Cargo names a failing test as `test NAME ... FAILED`, says where it panicked and
/// starts a compile error with `error[E`; a test binary that crashed (a signal, a stack
/// overflow) shows as `process didn't exit successfully`. The game tests, the e2e scripts and
/// crate-tests or crate-check start a failure's line with `FAIL `. CI colours cargo's output
/// (CARGO_TERM_COLOR), so the lines are matched without their colour codes.
fn print_failure(log: &Path) {
    let lines: Vec<String> = match File::open(log) {
        Ok(f) => BufReader::new(f).lines().map_while(Result::ok).map(|l| plain(&l)).collect(),
        Err(_) => return,
    };
    for l in failing_lines(&lines).take(10) {
        println!("    {}", l.trim_start());
        if let Some(left) = crashed_binary(l).and_then(|b| tests_of(b).map(|all| unfinished(&lines, b, &all))) {
            println!("    it crashed while these ran, or before they did: {}", left.join(", "));
        }
    }
    for l in &lines[lines.len().saturating_sub(20)..] {
        println!("    {l}");
    }
}

/// The test binary a signal stopped, from cargo's line about it:
/// "process didn't exit successfully: `PATH ARGS` (signal: 11, SIGSEGV: ..)".
fn crashed_binary(line: &str) -> Option<&str> {
    let (_, rest) = line.split_once("process didn't exit successfully: `")?;
    let (command, why) = rest.split_once('`')?;
    if why.contains("(signal: ") { command.split_whitespace().next() } else { None }
}

/// Every test of the binary, in the order it starts them.
fn tests_of(binary: &str) -> Option<Vec<String>> {
    let out = Command::new(binary).arg("--list").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    Some(text.lines().filter_map(|l| l.strip_suffix(": test")).map(str::to_string).collect())
}

/// The first of the binary's tests (ALL, in order) that the log has no result for. A test
/// is named in the log only once it is over, so the one that crashed is among them: tests
/// start in order, a few at a time.
fn unfinished(lines: &[String], binary: &str, all: &[String]) -> Vec<String> {
    let running = |l: &String| l.trim_start().starts_with("Running ");
    let start = lines.iter().position(|l| running(l) && binary.ends_with(path_in(l))).map_or(0, |i| i + 1);
    let end = lines[start..].iter().position(running).map_or(lines.len(), |i| start + i);
    // With one thread the name comes first, and cargo's error ends up behind the crashed one's.
    let over = |l: &String| l.starts_with("test ") && !l.contains(" ... error: ");
    let done: std::collections::HashSet<&str> = lines[start..end]
        .iter()
        .filter(|l| over(l))
        .filter_map(|l| l.strip_prefix("test ")?.split_once(" ...").map(|(name, _)| name))
        .collect();
    all.iter().filter(|t| !done.contains(t.as_str())).take(12).cloned().collect()
}

/// The path in cargo's `Running unittests src/main.rs (PATH)`.
fn path_in(line: &str) -> &str {
    line.rsplit_once('(').map_or("?", |(_, p)| p.trim_end_matches(')'))
}

/// The lines of a step's log that say what failed.
fn failing_lines(lines: &[String]) -> impl Iterator<Item = &String> {
    // A panic says where on its own line and why on the next (`panicked at FILE:1:2:`).
    let after_panic = move |i: usize| i > 0 && lines[i - 1].contains("panicked at") && lines[i - 1].ends_with(':');
    lines.iter().enumerate().filter(move |(i, l)| {
        after_panic(*i)
            || l.trim_start().starts_with("FAIL ")
            || (l.starts_with("test ") && l.ends_with(" FAILED"))
            || l.contains("panicked at")
            || l.contains("error[E")
            || l.contains("process didn't exit successfully")
    }).map(|(_, l)| l)
}

/// LINE without ANSI colour codes (`ESC [ ... letter`).
pub fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_parent_from_proc_stat() {
        assert_eq!(parent_of("1234 (cargo) S 1200 1234 ..."), Some(1200));
        assert_eq!(parent_of("77 (a (b) c) R 5 77 0"), Some(5));
        assert_eq!(parent_of("garbage"), None);
    }

    #[test]
    fn limits_name_the_slow_steps() {
        assert!(limit("rust-tests") > limit("web-edit"));
        assert_eq!(limit("anything-else"), Duration::from_secs(15 * 60));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_command_past_its_limit_is_stopped_with_its_children() {
        let dir = std::env::temp_dir().join(format!("xtask-limit-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("hang.log");
        let mut log = Log::open(&path).unwrap();
        log.limit = Duration::from_millis(500);
        let start = Instant::now();
        // The shell's child sleep would keep running if only the shell were killed.
        let ok = log.run(cmd(&["sh", "-c", "sleep 60 & echo $! > child.pid; wait"]).current_dir(&dir));
        assert!(!ok);
        assert!(log.timed_out);
        assert!(start.elapsed() < Duration::from_secs(10));
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("FAIL timed out after 0 s: sh -c"), "{text}");
        let pid: u32 = fs::read_to_string(dir.join("child.pid")).unwrap().trim().parse().unwrap();
        assert!(!alive(pid), "the shell's sleep {pid} still runs");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_quick_command_passes_within_its_limit() {
        let path = std::env::temp_dir().join(format!("xtask-quick-{}.log", std::process::id()));
        let mut log = Log::open(&path).unwrap();
        assert!(log.run(cmd(&["true"])));
        assert!(!log.run(cmd(&["false"])));
        assert!(!log.timed_out);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn a_failure_shows_a_panic_with_its_message() {
        let log = ["ok    csv", "FAIL  particles: x", "thread 'a' panicked at b.rs:9:9:", "the check passed, then it threw", "ok    yarn"];
        let lines = log.map(String::from);
        assert_eq!(failing_lines(&lines).collect::<Vec<_>>(), log[1..4].iter().collect::<Vec<_>>());
    }

    #[test]
    fn a_crash_names_the_tests_that_had_no_result() {
        let line = "  process didn't exit successfully: `/w/target/checked/deps/gay-1 --quiet` (signal: 11, SIGSEGV: invalid memory reference)";
        assert_eq!(crashed_binary(line), Some("/w/target/checked/deps/gay-1"));
        assert_eq!(crashed_binary("process didn't exit successfully: `/w/gay-1` (exit status: 101)"), None);
        let log = [
            "     Running unittests src/lib.rs (target/checked/deps/other-2)",
            "test b ... ok",
            "     Running unittests src/main.rs (target/checked/deps/gay-1)",
            "test a ... ok",
            "test d ... ignored",
            "     Running tests/x.rs (target/checked/deps/x-3)",
            "test c ... ok",
        ]
        .map(String::from);
        let all = ["a", "b", "c", "d"].map(String::from);
        assert_eq!(unfinished(&log, "/w/target/checked/deps/gay-1", &all), ["b", "c"]);
        let one_thread = ["test a ... ok", "test b ... error: test failed, to rerun pass `--lib`"].map(String::from);
        assert_eq!(unfinished(&one_thread, "/w/gay-1", &all), ["b", "c", "d"]);
    }

    #[test]
    fn plain_drops_colour_codes() {
        assert_eq!(super::plain("test a ... \u{1b}[31mFAILED\u{1b}[0m"), "test a ... FAILED");
        assert_eq!(super::plain("\u{1b}[1m\u{1b}[91merror\u{1b}[0m: 1 target failed:"), "error: 1 target failed:");
    }
}
