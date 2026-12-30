//! Small helpers: finding programs, listing files, running a command for its output.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

/// Is PROGRAM on PATH (as `command -v` would find it)?
pub fn has(program: &str) -> bool {
    which(program).is_some()
}

pub fn which(program: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(program)).find(|p| is_executable(p))
}

#[cfg(unix)]
pub fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
pub fn is_executable(p: &Path) -> bool {
    p.is_file()
}

/// Does the command run and exit 0? Its output is thrown away.
pub fn succeeds(program: &str, args: &[&str]) -> bool {
    Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// The command's standard output, when it runs and exits 0.
pub fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// The commit TASK compares the working tree with: its one argument, or where this branch left
/// origin/main.
pub fn diff_base(task: &str, args: &[String]) -> Result<String, String> {
    match args {
        [] => output("git", &["merge-base", "origin/main", "HEAD"])
            .map(|b| b.trim().to_string())
            .ok_or_else(|| format!("{task}: no origin/main here: name the commit to compare with")),
        [b] if !b.starts_with('-') => Ok(b.clone()),
        [a, ..] => Err(format!("{task}: unknown argument: {a}")),
    }
}

/// `npm root -g`, where the e2e tests find Playwright (their NODE_PATH); empty without npm.
pub fn npm_root() -> &'static str {
    static ROOT: OnceLock<String> = OnceLock::new();
    ROOT.get_or_init(|| output("npm", &["root", "-g"]).map(|s| s.trim().to_string()).unwrap_or_default())
}

/// The folders in DIR, sorted by name (a shell glob's `DIR/*/`).
pub fn subdirs(dir: &str) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = match fs::read_dir(dir) {
        Ok(rd) => rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.is_dir()).collect(),
        Err(_) => Vec::new(),
    };
    dirs.sort();
    dirs
}

/// The files in DIR whose names end with SUFFIX, sorted (`DIR/*SUFFIX`).
pub fn files_ending(dir: &str, suffix: &str) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = match fs::read_dir(dir) {
        Ok(rd) => rd
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_file() && p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with(suffix)))
            .collect(),
        Err(_) => Vec::new(),
    };
    files.sort();
    files
}

/// Every `.rs` file under DIR, skipping `target/` folders.
pub fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n != "target") {
                rust_files(&p, out);
            }
        } else if p.extension().is_some_and(|e| e == "rs") {
            out.push(p);
        }
    }
}

/// A path with `/` separators, as git and the messages show it.
pub fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

pub fn cores() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2)
}
