//! The `temp-files` step of `cargo xtask check`: the Rust tests run with a temporary folder of
//! their own ([`start`]), and fail the step when they leave something in it. Tests write under
//! `gay_test_tmp::dir()` (crates/gay-test-tmp), which is removed when the test program ends.

use crate::steps::Log;
use std::path::{Path, PathBuf};

/// What the engine keeps in the temporary folder on purpose, by how its name starts: the
/// built-in editor, unpacked once for each version (crates/gay/src/app/editor.rs).
const KEPT: &[&str] = &["gay-engine-editor-"];

/// An empty folder for the tests' TMPDIR. In the system's temporary folder, not under out/:
/// a socket's path in it has to stay short.
pub fn start() -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("gay-check-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Is nothing left in DIR but what is kept on purpose? Names the rest in the log, and
/// removes DIR.
pub fn check(dir: &Path, log: &mut Log) -> bool {
    let left = left_in(dir);
    for name in &left {
        log.line(&format!("FAIL the Rust tests left {name} in the temporary folder: write it under gay_test_tmp::dir() (crates/gay-test-tmp)"));
    }
    if let Err(e) = std::fs::remove_dir_all(dir) {
        log.line(&format!("removing {}: {e}", dir.display()));
    }
    left.is_empty()
}

fn left_in(dir: &Path) -> Vec<String> {
    let mut left: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| !KEPT.iter().any(|k| n.starts_with(k)))
        .collect();
    left.sort();
    left
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_what_is_left_but_not_what_is_kept() {
        let dir = gay_test_tmp::dir().join("left");
        for d in ["gay-engine-editor-0123", "gay-tests-7", "a-save"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        assert_eq!(left_in(&dir), ["a-save", "gay-tests-7"]);
    }
}
