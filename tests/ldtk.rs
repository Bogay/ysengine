//! The ldtk-import editor plugin end to end, on LDtk's own sample projects
//! (tests/ldtk/, trimmed; see its README): `gay-engine edit <dir> --cmd`
//! imports each one, a second import changes nothing, and a game spawns and
//! draws every scene it made. Tileset images are made up here (only their
//! size matters). They run on the default runtime, ysc.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

/// A game folder with tests/ldtk/<name>.ldtk (and its level files) in ldtk/,
/// and a placeholder PNG in assets/ for each tileset image.
fn game(name: &str, tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("gay-ldtk-{}-{name}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("ldtk")).unwrap();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    let src = root().join("tests/ldtk");
    std::fs::copy(
        src.join(format!("{name}.ldtk")),
        dir.join(format!("ldtk/{name}.ldtk")),
    )
    .unwrap();
    if src.join(name).is_dir() {
        std::fs::create_dir_all(dir.join("ldtk").join(name)).unwrap();
        for e in std::fs::read_dir(src.join(name)).unwrap().flatten() {
            std::fs::copy(e.path(), dir.join("ldtk").join(name).join(e.file_name())).unwrap();
        }
    }
    let project: Value =
        serde_json::from_str(&std::fs::read_to_string(src.join(format!("{name}.ldtk"))).unwrap())
            .unwrap();
    for ts in project["defs"]["tilesets"].as_array().unwrap() {
        if let Some(rel) = ts["relPath"].as_str() {
            let file = rel.rsplit('/').next().unwrap();
            let (w, h) = (
                ts["pxWid"].as_u64().unwrap() as u32,
                ts["pxHei"].as_u64().unwrap() as u32,
            );
            image::RgbaImage::from_fn(w, h, |x, y| {
                image::Rgba([(x * 7) as u8, (y * 5) as u8, 128, 255])
            })
            .save(dir.join("assets").join(file))
            .unwrap();
        }
    }
    // Spawns every scene and draws them.
    let main = r#"!ys-0
defn init(env):
  s0 =: hash-map("scenes" get(env "scenes") "prefabs" get(env "prefabs") "tilesets" get(env "tilesets"))
  =>: reduce(fn([s n] first(engine-split(scene-spawn(s scene-file(s n))))) s0 sort(keys(get(env "scenes"))))
defn update(s in): s
defn view(s): scene-draw(s)
"#;
    std::fs::write(dir.join("main.ys"), main).unwrap();
    dir
}

/// Run editor commands; one reply per command.
fn cmds(dir: &Path, cmds: &str) -> Vec<Value> {
    let out = Command::new(env!("CARGO_BIN_EXE_gay-engine"))
        .current_dir(root())
        .arg("edit")
        .arg(dir)
        .args(["--cmd", cmds])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    text.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect()
}

/// Import, import again (nothing changes), then spawn and draw it all:
/// the scene files made, and the entities spawned.
fn import(name: &str) -> (Vec<String>, Value) {
    let dir = game(name, "import");
    let file = format!("ldtk/{name}.ldtk");
    let r = cmds(
        &dir,
        &format!(
            "[{{cmd: ldtk-import, file: {file}}}, {{cmd: ldtk-import, file: {file}, dry-run: true}}]"
        ),
    );
    assert_eq!(r[0]["ok"], true, "{}", r[0]);
    let written = strs(&r[0]["written"]);
    assert_eq!(
        strs(&r[1]["unchanged"]),
        written,
        "a second import changes nothing: {}",
        r[1]
    );
    assert!(
        r[1]["new"].as_array().unwrap().is_empty()
            && r[1]["changed"].as_array().unwrap().is_empty(),
        "{}",
        r[1]
    );
    for f in &written {
        let text = std::fs::read_to_string(dir.join(f)).unwrap();
        assert!(
            text.starts_with(&format!("# Generated from {file} by ldtk-import")),
            "{f}: {text}"
        );
    }
    let out = Command::new(env!("CARGO_BIN_EXE_gay-engine"))
        .current_dir(root())
        .arg("shot")
        .arg(&dir)
        .arg("--out")
        .arg(dir.join("shot.png"))
        .args(["--ticks", "1", "--state"])
        .arg(dir.join("state.json"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{err}");
    let state: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("state.json")).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    (written, state["entities"].clone())
}

#[test]
fn imports_ldtk_sample_projects() {
    // GridVania, auto-layers with flips, stacked and offset tiles, refs.
    let (files, ents) = import("topdown");
    assert_eq!(
        files,
        [
            "scenes/World_Level_0.yaml",
            "scenes/World_Level_1.yaml",
            "scenes/World_Level_2.yaml",
            "tilesets/ldtk-topdown.yaml"
        ]
    );
    assert_eq!(ents.as_object().unwrap().len(), 21);
    assert_eq!(
        ents["Button-8da3da"]["props"]["targets"],
        serde_json::json!(["SecretWall-778bba"])
    );
    // Every field type, an 8 px IntGrid, entity refs in a ring.
    let (files, ents) = import("api");
    assert_eq!(files, ["scenes/Everything.yaml", "tilesets/ldtk-api.yaml"]);
    assert_eq!(
        ents["EntityRefTest-d08b12"]["props"]["target"],
        "EntityRefTest-d0e233"
    );
    assert_eq!(
        ents["EntityFieldsTest-a3030e"]["props"]["Point"],
        serde_json::json!([72, 280])
    );
    // Levels in .ldtkl files of their own.
    let (files, _) = import("separate");
    assert_eq!(
        files,
        [
            "scenes/World_Level_0.yaml",
            "scenes/World_Level_1.yaml",
            "scenes/World_Level_2.yaml",
            "tilesets/ldtk-separate.yaml"
        ]
    );
    // Multi-Worlds: scenes named <world>-<level>.
    let (files, _) = import("worlds");
    assert_eq!(
        files,
        [
            "scenes/Caves-World_Level_2.yaml",
            "scenes/Overworld-World_Level_0.yaml",
            "scenes/Overworld-World_Level_1.yaml",
            "tilesets/ldtk-worlds.yaml"
        ]
    );
}

#[test]
fn info_init_and_a_missing_image() {
    let dir = game("topdown", "info");
    std::fs::remove_file(dir.join("assets/TopDown_by_deepnight.png")).unwrap();
    let r = cmds(
        &dir,
        "[{cmd: ldtk-info, file: ldtk/topdown.ldtk}, {cmd: ldtk-init, file: ldtk/topdown.ldtk}]",
    );
    assert_eq!(r[0]["layout"], "GridVania");
    assert_eq!(
        r[0]["unmapped"]["intgrid"],
        serde_json::json!({"Collisions": ["walls"]})
    );
    assert_eq!(r[1]["written"], serde_json::json!(["ldtk/import.yaml"]));
    let init = std::fs::read_to_string(dir.join("ldtk/import.yaml")).unwrap();
    assert!(init.contains("entities:\n  Player: {}\n"), "{init}");
    // The import fails, naming the image, and writes nothing.
    let out = Command::new(env!("CARGO_BIN_EXE_gay-engine"))
        .current_dir(root())
        .arg("edit")
        .arg(&dir)
        .args(["--cmd", "{cmd: ldtk-import, file: ldtk/topdown.ldtk}"])
        .output()
        .unwrap();
    let reply: Value =
        serde_json::from_str(String::from_utf8_lossy(&out.stdout).lines().next().unwrap()).unwrap();
    assert!(!out.status.success());
    assert_eq!(
        reply["error"],
        "not imported - tileset TopDown_by_deepnight uses assets/TopDown_by_deepnight.png, which is missing"
    );
    assert!(!dir.join("scenes").exists());
    let _ = std::fs::remove_dir_all(&dir);
}
