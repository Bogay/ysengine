//! Where tests write their files: [`dir`] instead of `std::env::temp_dir()`. It is one folder
//! per test program, `gay-tests-PID` in the system's temporary folder, and it goes away with
//! everything in it when the program ends, whether its tests passed or failed. So a test makes
//! what it needs under it (`gay_test_tmp::dir().join("saves")`) and need not remove it, and
//! servers and threads a test leaves running keep their files until the end.
//!
//! A program that is killed or aborts can't clean up: the next one that asks for its folder
//! removes those older than a day. `cargo xtask check` fails when the Rust tests leave
//! anything else behind (crates/xtask/src/temp_files.rs).

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

const PREFIX: &str = "gay-tests-";
const OLD: Duration = Duration::from_secs(24 * 60 * 60);

static DIR: OnceLock<PathBuf> = OnceLock::new();

unsafe extern "C" {
    /// The C library's: `call` runs when the program returns from main or calls
    /// `std::process::exit`, as the test harness does after a failed test.
    safe fn atexit(call: extern "C" fn()) -> std::ffi::c_int;
}

/// This test program's own temporary folder, made on the first call.
pub fn dir() -> PathBuf {
    DIR.get_or_init(|| {
        let temp = std::env::temp_dir();
        remove_old(&temp, OLD);
        let dir = temp.join(format!("{PREFIX}{}", std::process::id()));
        // A killed program may have had this pid.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display()));
        assert_eq!(atexit(remove), 0, "atexit");
        dir
    })
    .clone()
}

extern "C" fn remove() {
    let Some(dir) = DIR.get() else { return };
    // Again if a thread still running wrote a file in between.
    for _ in 0..5 {
        if std::fs::remove_dir_all(dir).is_ok() || !dir.exists() {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Remove the test folders in TEMP that nothing was added to for AGE.
fn remove_old(temp: &Path, age: Duration) {
    for e in std::fs::read_dir(temp).into_iter().flatten().flatten() {
        let ours = e.file_name().to_str().and_then(|n| n.strip_prefix(PREFIX)).is_some_and(|pid| pid.parse::<u32>().is_ok());
        // DirEntry's metadata doesn't follow links: a link of that name is left alone.
        let old = |m: std::fs::Metadata| m.is_dir() && m.modified().is_ok_and(|t| t.elapsed().is_ok_and(|d| d >= age));
        if ours && e.metadata().is_ok_and(old) {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// Runs itself again in a program of its own, told by FAIL to leave a file and fail.
    #[test]
    fn removed_when_a_test_fails() {
        const FAIL: &str = "GAY_TEST_TMP_FAIL";
        if std::env::var_os(FAIL).is_some() {
            std::fs::write(dir().join("left.txt"), "x").unwrap();
            println!("wrote {}", dir().display());
            panic!("on purpose");
        }
        let out = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "tests::removed_when_a_test_fails", "--nocapture"])
            .env(FAIL, "1")
            .env("TMPDIR", dir())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        let left = Path::new(text.lines().find_map(|l| l.split("wrote ").nth(1)).expect(&text));
        assert!(!out.status.success() && !left.exists(), "{text}");
    }

    #[test]
    fn removes_only_old_test_folders() {
        let temp = dir().join("temp");
        for d in ["gay-tests-1", "gay-tests-x", "gay-engine-editor-1"] {
            std::fs::create_dir_all(temp.join(d).join("in")).unwrap();
        }
        remove_old(&temp, OLD);
        assert!(temp.join("gay-tests-1").exists(), "a new one may still be in use");
        remove_old(&temp, Duration::ZERO);
        assert!(!temp.join("gay-tests-1").exists());
        assert!(temp.join("gay-tests-x").exists() && temp.join("gay-engine-editor-1").exists());
    }
}
