//! Crash handling end to end (src/crash.rs): a bundled game that can't open
//! a window says why and leaves crash.log next to its binary. Skipped
//! without libys (./lib, see scripts/get-libys.sh).

use std::path::Path;
use std::process::Command;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn have_libys() -> bool {
    std::fs::read_dir(root().join("lib"))
        .map(|d| d.flatten().any(|e| e.file_name().to_string_lossy().starts_with("libys")))
        .unwrap_or(false)
}

// Only Linux finds no display by its environment.
#[cfg(target_os = "linux")]
#[test]
fn bundled_game_without_a_display_logs_why() {
    if !have_libys() {
        eprintln!("libys not found; skipping");
        return;
    }
    let out = std::env::temp_dir().join(format!("gay-crash-bundle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&out);
    let made = Command::new(env!("CARGO_BIN_EXE_gay-engine"))
        .current_dir(root())
        .args(["bundle", "games/hello", "--out"])
        .arg(&out)
        .output()
        .unwrap();
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    // The bundle starts its game with no arguments; there is no display.
    let run = Command::new(out.join("gay-engine"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .env("RUST_BACKTRACE", "0")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "{err}");
    assert!(err.contains("could not open a window"), "{err}");
    assert!(err.contains("crash log: "), "{err}");
    let log = std::fs::read_to_string(out.join("crash.log")).expect("crash.log next to the binary");
    assert!(log.starts_with("GAY Engine crash log"), "{log}");
    assert!(log.contains("game:    Hello"), "{log}");
    assert!(log.contains("could not open a window"), "{log}");
    let _ = std::fs::remove_dir_all(&out);
}
