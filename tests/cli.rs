//! Command-line behaviour end to end: where a bundled game keeps its saves,
//! and `shot`'s exit code when the game fails, and `movie`'s outputs. All run on ysc.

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
    let small = image::image_dimensions(dir.join("hello.png")).unwrap();

    // --scale draws the picture that many times as big.
    let big = Command::new(env!("CARGO_BIN_EXE_gay-engine"))
        .current_dir(root())
        .args(["shot", "games/hello", "--scale", "2", "--out"])
        .arg(dir.join("hello-2x.png"))
        .args(["--ticks", "3"])
        .output()
        .unwrap();
    assert!(big.status.success(), "{}", String::from_utf8_lossy(&big.stderr));
    assert_eq!(image::image_dimensions(dir.join("hello-2x.png")).unwrap(), (small.0 * 2, small.1 * 2));
    let bad = Command::new(env!("CARGO_BIN_EXE_gay-engine"))
        .current_dir(root())
        .args(["shot", "games/hello", "--scale", "0", "--out"])
        .arg(dir.join("hello-0.png"))
        .output()
        .unwrap();
    assert!(!bad.status.success() && String::from_utf8_lossy(&bad.stderr).contains("--scale must be above 0"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn movie_writes_frames_a_gif_and_a_video() {
    let dir = tmp("movie");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let movie = |out: &Path, more: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_gay-engine"))
            .current_dir(root())
            .args(["movie", "games/tumble", "--input", "games/tumble/demo.jsonl", "--out"])
            .arg(out)
            .args(more)
            .output()
            .unwrap()
    };
    // Half a second from 1 s at 10 fps: 5 frames, the game's size halved.
    let frames = dir.join("frames");
    let run = movie(&frames, &["--from", "1", "--to", "1.5", "--fps", "10", "--scale", "0.5"]);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    let mut names: Vec<_> = std::fs::read_dir(&frames).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    assert_eq!(names, ["frame-00000.png", "frame-00001.png", "frame-00002.png", "frame-00003.png", "frame-00004.png"]);
    let png = std::fs::read(frames.join("frame-00000.png")).unwrap();
    assert_eq!(&png[16..24], &[0, 0, 1, 64, 0, 0, 0, 180], "320x180 PNG header");

    // A shorter movie into the same folder leaves no old frames behind.
    let run = movie(&frames, &["--to", "0.1", "--fps", "10"]);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(std::fs::read_dir(&frames).unwrap().count(), 1);

    // A GIF into a folder that isn't there yet makes the folder.
    let gif = dir.join("new").join("a.gif");
    let run = movie(&gif, &["--to", "0.5"]);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    assert!(std::fs::read(&gif).unwrap().starts_with(b"GIF89a"));

    let png = movie(&dir.join("a.png"), &["--to", "0.5"]);
    assert!(!png.status.success());
    assert!(String::from_utf8_lossy(&png.stderr).contains("folder"));

    if Command::new("ffmpeg").arg("-version").output().is_ok() {
        let mp4 = dir.join("a.mp4");
        let run = movie(&mp4, &["--to", "0.5"]);
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        assert!(std::fs::metadata(&mp4).unwrap().len() > 0);
    } else {
        eprintln!("skipping the mp4 part: no ffmpeg on the PATH");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
