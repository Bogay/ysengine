//! Command-line behaviour end to end: where a bundled game keeps its saves,
//! and `shot`'s exit code when the game fails. Both run on ysc.

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn tmp(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("gay-cli-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    p
}

// Only Linux reads XDG_DATA_HOME and finds no display by its environment.
#[cfg(target_os = "linux")]
#[test]
fn bundled_game_saves_in_the_user_data_folder() {
    let out = tmp("bundle");
    let made = Command::new(env!("CARGO_BIN_EXE_gay-engine"))
        .current_dir(root())
        .args(["bundle", "games/hello", "--out"])
        .arg(&out)
        .output()
        .unwrap();
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
    assert_eq!(std::fs::read_to_string(out.join("name")).unwrap().trim(), "hello");
    // A slot an older bundle wrote into its install folder.
    std::fs::create_dir_all(out.join("game/saves")).unwrap();
    std::fs::write(out.join("game/saves/main.json"), "{\"best\": 7}").unwrap();
    let data = tmp("data");
    // No display: the game stops after opening its saves, before the window.
    let run = Command::new(out.join("gay-engine"))
        .env("XDG_DATA_HOME", &data)
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("WAYLAND_SOCKET")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&run.stderr);
    let saves = data.join("hello/saves");
    assert!(err.contains(&format!("saves: {}", saves.display())), "{err}");
    assert!(err.contains("copied 1 slot(s)"), "{err}");
    assert_eq!(std::fs::read_to_string(saves.join("main.json")).unwrap(), "{\"best\": 7}");
    let _ = std::fs::remove_dir_all(&out);
    let _ = std::fs::remove_dir_all(&data);
}

#[test]
fn shot_fails_when_the_game_fails_but_keeps_the_picture() {
    let dir = tmp("broken");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ys"), "!ys-0\n\ndefn init(env):\n  no-such-function(1)\n\ndefn update(state input): state\n\ndefn view(state): vector()\n").unwrap();
    let png = dir.join("shot.png");
    let run = Command::new(env!("CARGO_BIN_EXE_gay-engine"))
        .current_dir(root())
        .arg("shot")
        .arg(&dir)
        .arg("--out")
        .arg(&png)
        .args(["--ticks", "3"])
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "shot passed on a broken game: {err}");
    assert!(err.contains("no-such-function"), "{err}");
    assert!(png.is_file(), "the picture with the error is still saved");

    // A working game still passes.
    let ok = Command::new(env!("CARGO_BIN_EXE_gay-engine"))
        .current_dir(root())
        .args(["shot", "games/hello", "--out"])
        .arg(dir.join("hello.png"))
        .args(["--ticks", "3"])
        .output()
        .unwrap();
    assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
    let _ = std::fs::remove_dir_all(&dir);
}
