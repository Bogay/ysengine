//! The aseprite-import editor plugin end to end on games/aseprite-demo:
//! `gay-engine edit <dir> --cmd` imports its two exports into a copy of the
//! game without the generated files, writes exactly the files the repo has,
//! changes nothing on a second import, tells a hand edit, refuses a missing
//! sheet image, and the game then runs.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

const DEMO: &str = "games/aseprite-demo";
const GENERATED: [&str; 6] = [
    "animations/hero-attack.yaml",
    "animations/hero-idle.yaml",
    "animations/hero-moonwalk.yaml",
    "animations/hero-run.yaml",
    "assets/hero.atlas.json",
    "assets/ui.atlas.json",
];

/// The demo without what the importer writes: main.ys, the exports and the
/// sheet images.
fn game(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gay-aseprite-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for sub in ["aseprite", "assets"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    for f in [
        "main.ys",
        "aseprite/hero.json",
        "aseprite/ui.json",
        "assets/hero.png",
        "assets/ui.png",
    ] {
        std::fs::copy(root().join(DEMO).join(f), dir.join(f)).unwrap();
    }
    dir
}

/// Run editor commands: whether all went well, and one reply per command.
fn cmds(dir: &Path, cmds: &str) -> (bool, Vec<Value>) {
    let out = Command::new(env!("CARGO_BIN_EXE_gay-engine"))
        .current_dir(root())
        .arg("edit")
        .arg(dir)
        .args(["--cmd", cmds])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    (
        out.status.success(),
        text.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect(),
    )
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn imports_the_demo_as_the_repo_has_it() {
    let dir = game("import");
    let (ok, r) = cmds(
        &dir,
        "[{cmd: aseprite-import, file: aseprite/hero.json}, {cmd: aseprite-import, file: aseprite/ui.json},
          {cmd: aseprite-import, file: aseprite/hero.json, dry-run: true}]",
    );
    assert!(ok, "{r:?}");
    assert_eq!(strs(&r[0]["written"]), GENERATED[..5]);
    assert_eq!(strs(&r[1]["written"]), ["assets/ui.atlas.json"]);
    assert_eq!(
        strs(&r[2]["unchanged"]),
        GENERATED[..5],
        "a second import changes nothing: {}",
        r[2]
    );
    for f in GENERATED {
        let made = std::fs::read_to_string(dir.join(f)).unwrap();
        let kept = std::fs::read_to_string(root().join(DEMO).join(f)).unwrap();
        assert_eq!(
            made, kept,
            "{f} differs from the one in {DEMO} (import the demo again)"
        );
    }

    // A hand edit is told, and replaced.
    let run = dir.join("animations/hero-run.yaml");
    std::fs::write(
        &run,
        std::fs::read_to_string(&run)
            .unwrap()
            .replace("fps: 10", "fps: 12"),
    )
    .unwrap();
    let (_, r) = cmds(&dir, "{cmd: aseprite-import, file: aseprite/hero.json}");
    assert_eq!(
        strs(&r[0]["hand-edited"]),
        ["animations/hero-run.yaml"],
        "{}",
        r[0]
    );
    assert_eq!(strs(&r[0]["written"]), ["animations/hero-run.yaml"]);
    assert!(std::fs::read_to_string(&run).unwrap().contains("fps: 10"));

    // The game runs on what was written.
    let out = Command::new(env!("CARGO_BIN_EXE_gay-engine"))
        .current_dir(root())
        .arg("shot")
        .arg(&dir)
        .arg("--out")
        .arg(dir.join("shot.png"))
        .args(["--ticks", "20"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn info_and_a_missing_sheet_image() {
    let dir = game("info");
    std::fs::remove_file(dir.join("assets/hero.png")).unwrap();
    let (ok, r) = cmds(&dir, "{cmd: aseprite-info, file: aseprite/hero.json}");
    assert!(ok, "{r:?}");
    let tags: Vec<_> = r[0]["tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| {
            (
                t["clip"].as_str().unwrap(),
                t["direction"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        tags,
        [
            ("hero-idle", "pingpong"),
            ("hero-run", "forward"),
            ("hero-moonwalk", "reverse"),
            ("hero-attack", "forward")
        ]
    );
    assert_eq!(
        strs(&r[0]["errors"]),
        [
            "the sheet image assets/hero.png is missing; export the sheet into the game's assets/ folder"
        ]
    );
    let (ok, r) = cmds(&dir, "{cmd: aseprite-import, file: aseprite/hero.json}");
    assert!(!ok);
    assert_eq!(
        r[0]["error"],
        "not imported - the sheet image assets/hero.png is missing; export the sheet into the game's assets/ folder"
    );
    assert!(!dir.join("animations").exists() && !dir.join("assets/hero.atlas.json").exists());
    let _ = std::fs::remove_dir_all(&dir);
}
