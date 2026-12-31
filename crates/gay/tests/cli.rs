//! Command-line behaviour end to end: where a bundled game keeps its saves,
//! and `shot`'s exit code when the game fails, and `movie`'s outputs. All run on ysc.

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn tmp(name: &str) -> PathBuf {
    let p = gay_test_tmp::dir().join(format!("gay-cli-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    p
}

// Only Linux reads XDG_DATA_HOME and finds no display by its environment.
#[cfg(target_os = "linux")]
#[test]
fn bundled_game_saves_in_the_user_data_folder() {
    let out = tmp("bundle");
    let made = Command::new(env!("CARGO_BIN_EXE_gay"))
        .current_dir(root())
        .args(["bundle", "examples/games/hello", "--out"])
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
    let run = Command::new(out.join("gay"))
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
    let run = Command::new(env!("CARGO_BIN_EXE_gay"))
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
    let ok = Command::new(env!("CARGO_BIN_EXE_gay"))
        .current_dir(root())
        .args(["shot", "examples/games/hello", "--out"])
        .arg(dir.join("hello.png"))
        .args(["--ticks", "3"])
        .output()
        .unwrap();
    assert!(ok.status.success(), "{}", String::from_utf8_lossy(&ok.stderr));
    let small = image::image_dimensions(dir.join("hello.png")).unwrap();

    // --scale draws the picture that many times as big.
    let big = Command::new(env!("CARGO_BIN_EXE_gay"))
        .current_dir(root())
        .args(["shot", "examples/games/hello", "--scale", "2", "--out"])
        .arg(dir.join("hello-2x.png"))
        .args(["--ticks", "3"])
        .output()
        .unwrap();
    assert!(big.status.success(), "{}", String::from_utf8_lossy(&big.stderr));
    assert_eq!(image::image_dimensions(dir.join("hello-2x.png")).unwrap(), (small.0 * 2, small.1 * 2));
    let bad = Command::new(env!("CARGO_BIN_EXE_gay"))
        .current_dir(root())
        .args(["shot", "examples/games/hello", "--scale", "0", "--out"])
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
        Command::new(env!("CARGO_BIN_EXE_gay"))
            .current_dir(root())
            .args(["movie", "examples/games/tumble", "--input", "examples/games/tumble/demo.jsonl", "--out"])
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

    // --scale 2 draws at twice the size, as a window that big would: not
    // every 2x2 block is one stretched pixel.
    let sharp = dir.join("sharp");
    let run = movie(&sharp, &["--from", "1", "--to", "1.05", "--fps", "10", "--scale", "2"]);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    let img = image::open(sharp.join("frame-00000.png")).unwrap().to_rgba8();
    assert_eq!(img.dimensions(), (1280, 720));
    let blocky = (0..360).all(|y| (0..640).all(|x| {
        let p = img.get_pixel(2 * x, 2 * y);
        [(1, 0), (0, 1), (1, 1)].iter().all(|(dx, dy)| img.get_pixel(2 * x + dx, 2 * y + dy) == p)
    }));
    assert!(!blocky, "--scale 2 stretched the picture instead of drawing it at that size");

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
        gay_test_skip::skip("ffmpeg", "no ffmpeg on the PATH (the mp4 part)");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn movie_mixes_the_sound_in() {
    let dir = tmp("movie-sound");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Pong serves (a "serve" sound) when space is pressed on update 30.
    let mut rec = String::from("{\"format\": 1, \"seed\": 7}\n");
    for i in 0..60 {
        rec += if i == 29 { "{\"dt\": 0.016666666666666666, \"keys\": {\"space\": true}, \"pressed\": {\"space\": true}}\n" } else { "{\"dt\": 0.016666666666666666}\n" };
    }
    std::fs::write(dir.join("serve.jsonl"), rec).unwrap();
    let movie = |out: &Path, more: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_gay"))
            .current_dir(root())
            .args(["movie", "examples/games/pong", "--input"])
            .arg(dir.join("serve.jsonl"))
            .arg("--out")
            .arg(out)
            .args(more)
            .output()
            .unwrap()
    };
    // From 0.25 s: the serve, played at 0.5 s of game time, sounds 0.25 s into audio.wav.
    let frames = dir.join("frames");
    let run = movie(&frames, &["--from", "0.25"]);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    assert!(String::from_utf8_lossy(&run.stdout).contains("sound in audio.wav"));
    let wav = std::fs::read(frames.join("audio.wav")).unwrap();
    assert_eq!(&wav[..4], b"RIFF");
    let samples: Vec<i16> = wav[44..].chunks(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    // The movie's length (46 frames: 0.25 s to 1 s, both ends shown, at 60 fps) of 48 kHz stereo.
    assert!(String::from_utf8_lossy(&run.stdout).contains("(46 frames"));
    assert_eq!(samples.len(), 46 * 800 * 2);
    let first = samples.iter().position(|s| *s != 0).expect("the serve is heard") / 2;
    // (The sound file itself may open with a zero sample or two.)
    assert!((12_000..12_010).contains(&first), "the serve starts on its frame, not at {first}");

    // Muted: no audio.wav.
    let run = movie(&frames, &["--mute"]);
    assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
    assert!(!frames.join("audio.wav").exists());

    if Command::new("ffprobe").arg("-version").output().is_ok() {
        let mp4 = dir.join("a.mp4");
        let run = movie(&mp4, &[]);
        assert!(run.status.success(), "{}", String::from_utf8_lossy(&run.stderr));
        let probe = Command::new("ffprobe")
            .args(["-v", "error", "-show_entries", "stream=codec_type", "-of", "csv=p=0"])
            .arg(&mp4)
            .output()
            .unwrap();
        let kinds = String::from_utf8_lossy(&probe.stdout);
        assert!(kinds.contains("video") && kinds.contains("audio"), "{kinds}");
        // The side files are gone.
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3, "serve.jsonl, frames, a.mp4");
    } else {
        gay_test_skip::skip("ffmpeg", "no ffmpeg on the PATH (the mp4 part)");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// `gay server` hands its arguments and the exit code through to the gay-server program.
#[cfg(unix)]
#[test]
fn server_passes_arguments_and_exit_code_through() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmp("server");
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("fake-server");
    std::fs::write(&fake, "#!/bin/sh\nfor a in \"$@\"; do echo \"arg:$a\"; done\nexit 7\n").unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_gay"))
        .env("GAY_SERVER", &fake)
        .args(["server", "dev", "--runtime", "x", "my app"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "arg:dev\narg:--runtime\narg:x\narg:my app\n");
    // Nothing found: exit 2 and the message.
    let none = Command::new(env!("CARGO_BIN_EXE_gay"))
        .env_remove("GAY_SERVER")
        .env("PATH", &dir)
        .args(["server", "--help"])
        .output()
        .unwrap();
    // A gay-server next to the test binary's gay would be found, so only check that case when absent.
    let beside = Path::new(env!("CARGO_BIN_EXE_gay")).with_file_name("gay-server").exists();
    if !beside {
        assert_eq!(none.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&none.stderr).contains("GAY_SERVER"));
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `test --jobs` runs each file in a process of its own: a failure and a file over `--limit` are
/// reported with their reasons and counted, and a whole file name picks that file alone.
#[test]
fn test_files_run_side_by_side() {
    let dir = tmp("jobs");
    std::fs::create_dir_all(dir.join("tests")).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    write("main.ys", "!ys-0\ndefn init(env): hash-map()\ndefn update(s in): s\ndefn view(s): vector()\n");
    write("tests/ship.ys", "say: 'aboard'\n=>: check(expect('one' 1 1))\n");
    write("tests/troops-ship.ys", "=>: check(expect('two' 1 2))\n");
    write("tests/walk.ys", "=>: check(expect('three' 3 3))\n");
    let gay = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_gay")).arg("test").arg(&dir).args(args).output().unwrap();
        let mut lines: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect();
        lines.sort();
        (out.status.success(), lines.join("\n"), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let (ok, said, err) = gay(&["--jobs", "3"]);
    assert!(!ok && err.contains("aboard"), "{err}");
    assert_eq!(said, "      two -- got 1, want 2\n2 passed, 1 failed\nFAIL  tests/troops-ship.ys\nok    tests/ship.ys\nok    tests/walk.ys");
    assert_eq!(gay(&["ship.ys"]).1, "1 passed, 0 failed\nok    tests/ship.ys");
    write("tests/walk.ys", "=>: check(expect('ends' (loop [n 0] (if (n < 0) n (recur (n + 1)))) 3))\n");
    let (ok, said, _) = gay(&["--jobs", "2", "--limit", "0.5"]);
    assert!(!ok && said.contains("1 passed, 2 failed") && said.contains("FAIL  tests/walk.ys"), "{said}");
    // A game that can't be read fails each of its files, with why.
    write("main.ys", "!ys-0\ndefn init(env\n");
    let (ok, said, _) = gay(&["--jobs", "2"]);
    assert!(!ok && said.contains("0 passed, 3 failed"), "{said}");
    for wrong in [&["--jobs", "0"][..], &["--limit", "-1"], &["--jobs", "2", "--coverage"]] {
        assert!(!gay(wrong).2.is_empty(), "{wrong:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
