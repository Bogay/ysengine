//! Running the steps of `cargo xtask check`: each one's output goes to out/check/NAME.log,
//! one line per step on the terminal, and NAME, ok/FAIL/skip and seconds to
//! out/check/timings.tsv (the release workflow puts that table on the run's summary page).

use std::borrow::BorrowMut;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

pub const LOGS: &str = "out/check";

pub struct Steps {
    results: Vec<String>,
    pub failed: bool,
}

/// A step's log file: commands run with their output appended to it, and notes written in
/// between (`== name` before each part of a step that runs several commands).
pub struct Log {
    file: File,
}

impl Log {
    pub fn open(path: &Path) -> std::io::Result<Log> {
        Ok(Log { file: OpenOptions::new().create(true).append(true).open(path)? })
    }

    pub fn line(&mut self, text: &str) {
        let _ = writeln!(self.file, "{text}");
    }

    /// Run CMD with its stdout and stderr in the log; true when it exits 0.
    pub fn run(&mut self, mut cmd: impl BorrowMut<Command>) -> bool {
        let cmd = cmd.borrow_mut();
        let (Ok(out), Ok(err)) = (self.file.try_clone(), self.file.try_clone()) else { return false };
        match cmd.stdin(Stdio::null()).stdout(out).stderr(err).status() {
            Ok(s) => s.success(),
            Err(e) => {
                self.line(&format!("can't run {:?}: {e}", cmd.get_program()));
                false
            }
        }
    }

    /// Run CMD with its stdout thrown away (`>/dev/null`) and its stderr in the log.
    pub fn run_quiet(&mut self, mut cmd: impl BorrowMut<Command>) -> bool {
        let cmd = cmd.borrow_mut();
        let Ok(err) = self.file.try_clone() else { return false };
        match cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(err).status() {
            Ok(s) => s.success(),
            Err(e) => {
                self.line(&format!("can't run {:?}: {e}", cmd.get_program()));
                false
            }
        }
    }
}

/// A command from its words, as a shell line would give them.
pub fn cmd(words: &[&str]) -> Command {
    let mut c = Command::new(words[0]);
    c.args(&words[1..]);
    c
}

impl Steps {
    /// Start afresh: out/check/ emptied.
    pub fn new() -> std::io::Result<Steps> {
        let _ = fs::remove_dir_all(LOGS);
        fs::create_dir_all(LOGS)?;
        Ok(Steps { results: Vec::new(), failed: false })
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
        print!("{name:<24} ");
        let _ = std::io::stdout().flush();
        let log_path = Self::log_path(name);
        let start = Instant::now();
        let ok = match Log::open(&log_path) {
            Ok(mut log) => body(&mut log),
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
            println!("FAIL  {secs:>4}s  (see {})", log_path.display());
            self.timing(name, "FAIL", &secs.to_string());
            print_failure(&log_path);
            self.results.push(format!("FAIL  {name}"));
            self.failed = true;
        }
    }

    pub fn skip(&mut self, name: &str, why: &str) {
        println!("{name:<24} skip  ({why})");
        self.timing(name, "skip", "");
        self.results.push(format!("skip  {name}: {why}"));
    }

    fn timing(&self, name: &str, result: &str, secs: &str) {
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(Path::new(LOGS).join("timings.tsv")) {
            let _ = writeln!(f, "{name}\t{result}\t{secs}");
        }
    }

    pub fn summary(&self) {
        println!();
        println!("summary:");
        for r in &self.results {
            println!("  {r}");
        }
    }
}

/// The checks that failed (a long log's tail may not show them), then the log's last 20
/// lines. Cargo names a failing test as `test NAME ... FAILED`, says where it panicked and
/// starts a compile error with `error[E`; a test binary that crashed (a signal, a stack
/// overflow) shows as `process didn't exit successfully`. The game tests, the e2e scripts and
/// crate-tests start a failure's line with `FAIL `. CI colours cargo's output
/// (CARGO_TERM_COLOR), so the lines are matched without their colour codes.
fn print_failure(log: &Path) {
    let lines: Vec<String> = match File::open(log) {
        Ok(f) => BufReader::new(f).lines().map_while(Result::ok).map(|l| plain(&l)).collect(),
        Err(_) => return,
    };
    let failing = lines.iter().filter(|l| {
        l.trim_start().starts_with("FAIL ")
            || (l.starts_with("test ") && l.ends_with(" FAILED"))
            || l.contains("panicked at")
            || l.contains("error[E")
            || l.contains("process didn't exit successfully")
    });
    for l in failing.take(10) {
        println!("    {}", l.trim_start());
    }
    for l in &lines[lines.len().saturating_sub(20)..] {
        println!("    {l}");
    }
}

/// LINE without ANSI colour codes (`ESC [ ... letter`).
fn plain(line: &str) -> String {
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
    #[test]
    fn plain_drops_colour_codes() {
        assert_eq!(super::plain("test a ... \u{1b}[31mFAILED\u{1b}[0m"), "test a ... FAILED");
        assert_eq!(super::plain("\u{1b}[1m\u{1b}[91merror\u{1b}[0m: 1 target failed:"), "error: 1 target failed:");
    }
}
