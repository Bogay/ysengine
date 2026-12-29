//! `cargo xtask licences`: every crate in every Cargo.lock of the repo has a licence that
//! deny.toml allows (cargo-deny reads them). Tests' and build scripts' crates count too, and
//! those of systems that this one isn't: the notices (build/notices.rs) list only what a
//! build ships, and this keeps out what should never come in.

use crate::steps::{Log, cmd};
use crate::util::{output, succeeds};
use std::path::Path;

const CONFIG: &str = "deny.toml";
pub const INSTALL: &str = "cargo install cargo-deny --locked";

/// Is cargo-deny there?
pub fn available() -> bool {
    succeeds("cargo", &["deny", "--version"])
}

/// The manifest beside each Cargo.lock in git.
fn manifests(files: &str) -> Vec<String> {
    files
        .lines()
        .map(Path::new)
        .filter(|f| f.file_name().is_some_and(|n| n == "Cargo.lock"))
        .map(|f| f.with_file_name("Cargo.toml").to_string_lossy().into_owned())
        .collect()
}

/// The step: one cargo-deny run for each lockfile, all of them also after one fails.
pub fn check(log: &mut Log) -> bool {
    let all = manifests(&output("git", &["ls-files"]).unwrap_or_default());
    if all.is_empty() {
        log.line("no Cargo.lock found with git ls-files");
        return false;
    }
    let mut ok = true;
    for m in &all {
        log.line(&format!("== {m}"));
        ok &= log.run(cmd(&["cargo", "deny", "--manifest-path", m, "--locked", "--config", CONFIG, "check", "licenses"]));
    }
    if !ok {
        log.line(&format!("A crate's licence isn't in {CONFIG}: use another crate, or ask before allowing it (docs/notices.md)."));
    }
    ok
}

/// `cargo xtask licences`.
pub fn run() -> Result<bool, String> {
    if !available() {
        return Err(format!("needs cargo-deny ({INSTALL})"));
    }
    let path = crate::steps::Steps::log_path("licences");
    // A log is added to; this prints one run alone.
    let _ = std::fs::remove_file(&path);
    std::fs::create_dir_all(crate::steps::LOGS).map_err(|e| format!("making {}: {e}", crate::steps::LOGS))?;
    let mut log = Log::open(&path).map_err(|e| format!("opening {}: {e}", path.display()))?;
    let ok = check(&mut log);
    print!("{}", std::fs::read_to_string(&path).unwrap_or_default());
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_manifest_of_every_lockfile() {
        assert_eq!(manifests("Cargo.lock\nCargo.toml\nfuzz/Cargo.lock\nx/NotCargo.lock\n"), ["Cargo.toml", "fuzz/Cargo.toml"]);
    }
}
