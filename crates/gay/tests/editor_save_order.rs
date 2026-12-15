//! `gay edit --cmd` saving a hand-written scene file keeps its key
//! order (top level and nested maps), and drops its comments (docs/editor.md).

use std::path::PathBuf;
use std::process::Command;

fn root() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

#[test]
fn save_keeps_key_order_of_a_hand_written_scene() {
    let dir = std::env::temp_dir().join(format!("gay-save-order-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("scenes")).unwrap();
    std::fs::write(
        dir.join("main.ys"),
        "!ys-0\ndefn init(env): hash-map(\"edit\" get(env \"edit\"))\ndefn update(s in): s\ndefn view(s): vector()\n",
    )
    .unwrap();
    let scene = "# a hand-written level\nformat: 2\nsize: [320, 180]\nentities:\n- pos: [10, 20]\n  look:\n    rect: [8, 8]\n    color: red\n  id: crate\n";
    std::fs::write(dir.join("scenes/level2.yaml"), scene).unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_gay"))
        .current_dir(root())
        .arg("edit")
        .arg(&dir)
        .args(["--cmd", "[{cmd: open, scene: level2}, {cmd: set, id: crate, path: pos, value: [30, 40]}, {cmd: save}]"])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{text}\n{}", String::from_utf8_lossy(&out.stderr));

    let saved = std::fs::read_to_string(dir.join("scenes/level2.yaml")).unwrap();
    assert_eq!(
        saved,
        "format: 2\nsize: [320, 180]\nentities:\n- pos: [30, 40]\n  look:\n    rect: [8, 8]\n    color: red\n  id: crate\n",
        "key order kept, comment dropped"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
