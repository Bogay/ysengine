//! Crash handling end to end (src/crash.rs): a bundled game that can't open
//! a window says why and leaves crash.log in the player's data folder, next
//! to its saves.

use std::path::Path;
use std::process::Command;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

// Only Linux finds no display by its environment.
#[cfg(target_os = "linux")]
#[test]
fn bundled_game_without_a_display_logs_why() {
    let out = std::env::temp_dir().join(format!("gay-crash-bundle-{}", std::process::id()));
    let data = std::env::temp_dir().join(format!("gay-crash-data-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&data);
    let _ = std::fs::remove_dir_all(&out);
    let made = Command::new(env!("CARGO_BIN_EXE_gay-engine"))
        .current_dir(root())
        .args(["bundle", "games/hello", "--out"])
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    // The bundle starts its game with no arguments; there is no display.
    let run = Command::new(out.join("gay-engine"))
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .env("RUST_BACKTRACE", "0")
        .env("XDG_DATA_HOME", &data)
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "{err}");
    assert!(err.contains("could not open a window"), "{err}");
    assert!(err.contains("crash log: "), "{err}");
    let log = std::fs::read_to_string(data.join("hello/crash.log"))
        .expect("crash.log in the data folder");
    assert!(
        !out.join("crash.log").exists(),
        "nothing is written into the bundle"
    );
    assert!(log.starts_with("GAY Engine crash log"), "{log}");
    assert!(log.contains("game:    Hello"), "{log}");
    assert!(log.contains("could not open a window"), "{log}");
    let _ = std::fs::remove_dir_all(&out);
    let _ = std::fs::remove_dir_all(&data);
}
