use super::*;
use crate::Notices as _;
use crate::test_notices::TestNotices;

/// A test's file or folder in the temp folder, removed when dropped, passed or failed:
/// a desktop bundle holds a copy of the test binary (about 1 GB), and each run has its own pid.
struct Tmp(PathBuf);

impl std::ops::Deref for Tmp {
    type Target = Path;
    fn deref(&self) -> &Path { &self.0 }
}

impl AsRef<Path> for Tmp {
    fn as_ref(&self) -> &Path { &self.0 }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
        let _ = fs::remove_file(&self.0);
    }
}

fn tmp(name: &str) -> Tmp {
    let p = std::env::temp_dir().join(format!("gay-bundle-{}-{name}", std::process::id()));
    drop(Tmp(p.clone())); // what a killed run left
    Tmp(p)
}

fn sample_game(tag: &str) -> Tmp {
    let g = tmp(&format!("{tag}-game"));
    fs::create_dir_all(g.join("assets/sub")).unwrap();
    fs::create_dir_all(g.join("data")).unwrap();
    fs::create_dir_all(g.join("saves")).unwrap();
    // Its plugin loads only because config requires it.
    fs::write(g.join("main.ys"), "!ys-0\ndefn config():: {requires: [trail]}\n").unwrap();
    fs::create_dir_all(g.join("src")).unwrap();
    fs::write(g.join("src/util.ys"), "!ys-0\n").unwrap();
    fs::create_dir_all(g.join("plugins/trail")).unwrap();
    fs::write(g.join("plugins/trail/05-trail.ys"), "!ys-0\n").unwrap();
    fs::write(g.join("plugins/trail/plugin.yaml"), "version: \"1.0\"\n").unwrap();
    fs::write(g.join("assets/sub/a.png"), [1, 2, 3]).unwrap();
    fs::write(g.join("data/level.json"), r#"{"n": 1}"#).unwrap();
    fs::create_dir_all(g.join("scenes")).unwrap();
    fs::write(g.join("scenes/start.yaml"), "entities:\n- id: hero\n  pos: [1, 2]\n").unwrap();
    fs::write(g.join("input.yaml"), "format: 1\nactions:\n  jump: [space, pad-a]\n").unwrap();
    fs::write(g.join("saves/main.json"), "{}").unwrap();
    fs::create_dir_all(g.join("user")).unwrap();
    fs::write(g.join("user/notes.txt"), "mine").unwrap();
    fs::write(g.join(".hidden"), "x").unwrap();
    g
}

fn args(v: &[&str]) -> impl Iterator<Item = String> + use<> {
    v.iter().map(|s| s.to_string()).collect::<Vec<_>>().into_iter()
}

#[test]
fn web_export_to_folder() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let g = sample_game("web");
    fs::create_dir_all(g.join("decks")).unwrap();
    fs::write(g.join("decks/talk.md"), "# Hi\n").unwrap();
    fs::write(g.join("data/ferries.yaml"), "- a\n").unwrap();
    fs::create_dir_all(g.join("tests")).unwrap();
    fs::write(g.join("tests/t.ys"), "!ys-0\n").unwrap();
    let out = tmp("web");
    let made = run(args(&[g.to_str().unwrap(), "--web", "--out", out.to_str().unwrap()]), &TestNotices);
    // Every web export needs the engine's module, which draws it.
    if find_engine_pkg().is_none() {
        let e = made.unwrap_err().to_string();
        assert!(e.contains("web/engine/pkg is not built") && e.contains("scripts/build-web.sh"), "{e}");
        gay_test_skip::skip("web-pkg", &format!("web/engine/pkg not built (scripts/build-web.sh; looked in {:?}): the rest", search_dirs()));
        return;
    }
    made.unwrap();
    for f in ["index.html", "frame.html", "frame.js", "sandbox.js", "windows.js", "play.js", "engine.js", "engine/pkg/gay_engine_web_bg.wasm", "net.js", "vendor/js-yaml.mjs", "audio.js", "gpu.js", "src/prelude.ys", "src/driver.ys",
              "game/main.ys", "game/src/util.ys", "game/plugins/trail/05-trail.ys", "game/sources.json", "game/assets/sub/a.png", "game/data.json", "_headers"] {
        assert!(out.join(f).is_file(), "missing {f}");
    }
    assert!(!out.join("ys-gz.wasm").exists() && !out.join("src/prelude.clj").exists());
    let names: Vec<String> = serde_json::from_str(&fs::read_to_string(out.join("game/sources.json")).unwrap()).unwrap();
    assert_eq!(names, ["plugins/trail/05-trail.ys", "src/util.ys", "plugins/trail/plugin.yaml"]);
    assert!(out.join("game/plugins/trail/plugin.yaml").is_file());
    assert!(!out.join("game/saves").exists());
    let data: serde_json::Value = serde_json::from_str(&fs::read_to_string(out.join("game/data.json")).unwrap()).unwrap();
    assert_eq!(data["level"]["n"], 1);
    let scenes: serde_json::Value = serde_json::from_str(&fs::read_to_string(out.join("game/scenes.json")).unwrap()).unwrap();
    assert_eq!(scenes["scenes"]["start"]["entities"][0]["id"], "hero");
    assert_eq!(scenes["prefabs"], serde_json::json!({}));
    assert_eq!(scenes["input"]["actions"]["jump"], serde_json::json!(["space", "pad-a"]));
    // The rest of the game folder ships as it is, listed with sizes in
    // files.json for the page's in-memory folder (#495, #508, #466):
    // not saves/, user/, tests/ or dotfiles.
    let files: serde_json::Value = serde_json::from_str(&fs::read_to_string(out.join("game/files.json")).unwrap()).unwrap();
    let listed: Vec<&str> = files.as_array().unwrap().iter().map(|f| f[0].as_str().unwrap()).collect();
    assert_eq!(
        listed,
        ["assets/sub/a.png", "data/ferries.yaml", "data/level.json", "decks/talk.md", "input.yaml", "main.ys", "plugins/trail/05-trail.ys",
         "plugins/trail/plugin.yaml", "scenes/start.yaml", "src/util.ys"]
    );
    assert_eq!(files[3], serde_json::json!(["decks/talk.md", 5]));
    assert_eq!(fs::read_to_string(out.join("game/decks/talk.md")).unwrap(), "# Hi\n");
    assert!(out.join("game/data/ferries.yaml").is_file() && out.join("game/scenes/start.yaml").is_file());
    assert!(!out.join("game/tests").exists() && !out.join("game/user").exists() && !out.join("game/.hidden").exists());
    let html = fs::read_to_string(out.join("index.html")).unwrap();
    assert!(html.contains(r#"<meta name="ysweb-game" content="game/">"#));
    assert!(!html.contains("ysweb-wasm") && !html.contains("ysweb-runtime"), "{html}");
    // A second bundle into the same, now non-empty, folder is refused.
    assert!(run(args(&[g.to_str().unwrap(), "--web", "--out", out.to_str().unwrap()]), &TestNotices).is_err());
}

/// The games a game opens from its own folder (host-open) have the lists a page reads a game by, and
/// the built-in plugins they require.
#[test]
fn web_export_lists_the_games_inside() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let g = sample_game("web-hosted");
    let put = |f: &str, text: &str| {
        fs::create_dir_all(g.join(f).parent().unwrap()).unwrap();
        fs::write(g.join(f), text).unwrap();
    };
    put("booths/pong/main.ys", "!ys-0\ndefn config(): {'requires' ['hex']}\ndefn update(s in): s\ndefn view(s): []\n");
    put("booths/pong/src/ball.ys", "!ys-0\nBALL =: 1\n");
    put("booths/pong/data/level.json", r#"{"n": 7}"#);
    put("booths/pong/scenes/court.yaml", "entities:\n- {id: net}\n");
    put("booths/pong/assets/a.png", "png");
    put("booths/broken/main.ys", "!ys-0\n");
    put("booths/broken/scenes/x.yaml", "entities: [");
    put("tests/fixture/main.ys", "!ys-0\n");
    assert_eq!(games_inside(&g).unwrap(), ["booths/broken", "booths/pong"]);
    if find_engine_pkg().is_none() {
        gay_test_skip::skip("web-pkg", "web/engine/pkg not built (scripts/build-web.sh): the export of a game with games inside");
        return;
    }
    let out = tmp("web-hosted");
    run(args(&[g.to_str().unwrap(), "--web", "--out", out.to_str().unwrap()]), &TestNotices).unwrap();
    let json = |f: &str| -> serde_json::Value { serde_json::from_str(&fs::read_to_string(out.join("game").join(f)).unwrap()).unwrap() };
    let sources = json("booths/pong/sources.json");
    let sources: Vec<&str> = sources.as_array().unwrap().iter().map(|s| s.as_str().unwrap()).collect();
    assert!(sources.contains(&"src/ball.ys") && sources.contains(&"plugins/hex/plugin.yaml"), "{sources:?}");
    for f in sources {
        assert!(out.join("game/booths/pong").join(f).is_file(), "missing {f}");
    }
    assert_eq!(json("booths/pong/data.json")["level"]["n"], 7);
    assert_eq!(json("booths/pong/scenes.json")["scenes"]["court"]["entities"][0]["id"], "net");
    let names = |v: serde_json::Value| -> Vec<String> { v.as_array().unwrap().iter().map(|f| f[0].as_str().unwrap().to_string()).collect() };
    assert_eq!(names(json("booths/pong/files.json")), ["assets/a.png", "data/level.json", "main.ys", "scenes/court.yaml", "src/ball.ys"]);
    // The game around it still has their files, and none of the lists.
    let all = names(json("files.json"));
    assert!(all.contains(&"booths/pong/main.ys".to_string()) && !all.iter().any(|f| f.ends_with("sources.json")), "{all:?}");
    // One that doesn't read as a game goes along as files.
    assert!(out.join("game/booths/broken/main.ys").is_file() && !out.join("game/booths/broken/sources.json").exists());
    // Each file is written once, which a zip insists on.
    let zipped = tmp("web-hosted-zip").with_extension("zip");
    run(args(&[g.to_str().unwrap(), "--web", "--out", zipped.to_str().unwrap()]), &TestNotices).unwrap();
}

/// Where a desktop bundle made by this binary keeps the game: beside
/// the binary, or in a macOS app's Contents/Resources.
fn data_dir(g: &Path) -> String {
    if Os::this() == Os::Mac { format!("{}.app/Contents/Resources/", game_name(g)) } else { String::new() }
}

/// Where it keeps the binary.
fn code_dir(g: &Path) -> String {
    if Os::this() == Os::Mac { format!("{}.app/Contents/MacOS/", game_name(g)) } else { String::new() }
}

#[test]
fn mac_apps_keep_the_game_in_resources() {
    let base = tmp("resources-of");
    assert_eq!(resources_of(&base.join("Farm.app/Contents/MacOS")), Some(base.join("Farm.app/Contents/Resources")));
    assert_eq!(resources_of(&base.join("farm")), None);
    assert_eq!(resources_of(&base.join("MacOS")), None);
    assert_eq!(sh("Farm.app/x"), "Farm.app/x");
    assert_eq!(sh("-foo.app"), "./-foo.app");
    assert_eq!(sh("Space Farm's.app"), "'Space Farm'\\''s.app'");
    let plist = info_plist("gay", "dev.example.farm", "Farm\u{1}<b>");
    assert!(plist.contains("<string>Farm &lt;b&gt;</string>") && plist.contains("<string>11.0</string>"), "{plist}");
}

#[test]
fn bundles_run_on_ysc() {
    // Desktop: the binary alone (ysc is in it), no lib/ and no runtime file.
    let g = sample_game("ysc-desktop");
    let out = tmp("ysc-desktop-out");
    run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap()]), &TestNotices).unwrap();
    assert!(out.join(data_dir(&g)).join("game/main.ys").is_file());
    assert!(!out.join("lib").exists() && !out.join("runtime").exists());
    assert!(!fs::read_to_string(out.join("README.txt")).unwrap().contains("libys"));
    // Both notices files, from the same data.
    assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.txt")).unwrap(), TestNotices.desktop(None).0);
    assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.yaml")).unwrap(), TestNotices.desktop(None).1);
    assert!(fs::read_to_string(out.join("sbom.cdx.json")).unwrap().contains("\"bomFormat\": \"CycloneDX\""));
    drop(out);
    // Web: the engine's module (ysc in it) and no ys.wasm, when it is built.
    if find_engine_pkg().is_none() {
        gay_test_skip::skip("web-pkg", &format!("web/engine/pkg not built (scripts/build-web.sh; looked in {:?}): the web half", search_dirs()));
        return;
    }
    let out = tmp("ysc-web-out");
    run(args(&[g.to_str().unwrap(), "--web", "--out", out.to_str().unwrap()]), &TestNotices).unwrap();
    assert!(out.join("engine/pkg/gay_engine_web_bg.wasm").is_file());
    assert!(out.join("wasm.js").is_file());
    assert!(!out.join("ys-gz.wasm").exists() && !out.join("src/prelude.clj").exists());
    assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.txt")).unwrap(), TestNotices.web().0);
    assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.yaml")).unwrap(), TestNotices.web().1);
    assert!(fs::read_to_string(out.join("sbom.cdx.json")).unwrap().contains("wasm-bindgen"));
    let html = fs::read_to_string(out.join("index.html")).unwrap();
    assert!(!html.contains("ysweb-wasm") && !html.contains("ysweb-runtime"), "{html}");
}

#[test]
fn what_a_game_uses() {
    let g = sample_game("uses");
    let scenes = |g: &Path| gay_core::scenes::Scenes::read(&gay_core::platform::Native, g).unwrap();
    assert_eq!(Uses::of(&g, &scenes(&g)).unwrap(), Uses::default());
    // Comments and longer names don't count.
    fs::write(g.join("main.ys"), "!YS-v0\n# phys-world and \"physics\"\ndefn my-phys-x(): 1 # phys-world\n").unwrap();
    assert_eq!(Uses::of(&g, &scenes(&g)).unwrap(), Uses::default());
    // Shaders need nothing optional: the engine's module draws them.
    fs::write(g.join("src/fx.ys"), "!YS-v0\ndefshader glow(uv color): color\n").unwrap();
    assert_eq!(Uses::of(&g, &scenes(&g)).unwrap(), Uses::default());
    fs::write(g.join("main.ys"), "!YS-v0\ndefn init(): phys-world({})\n").unwrap();
    assert!(Uses::of(&g, &scenes(&g)).unwrap().physics);
    fs::write(g.join("main.ys"), "!YS-v0\ndefn push(): hash-map(\"physics\" \"push\")\n").unwrap();
    assert!(Uses::of(&g, &scenes(&g)).unwrap().physics);
    // A scene entity with a body is physics too (scene-load adds it).
    fs::write(g.join("main.ys"), "!YS-v0\n").unwrap();
    // Removing a prefab's body (format 2) is no body.
    fs::create_dir_all(g.join("scenes")).unwrap();
    fs::write(g.join("scenes/nobody.yaml"), "format: 2\nentities:\n- {id: a, body: {$delete: true}}\n").unwrap();
    assert_eq!(Uses::of(&g, &scenes(&g)).unwrap(), Uses::default());
    fs::create_dir_all(g.join("prefabs")).unwrap();
    fs::write(g.join("prefabs/ball.yaml"), "body: {shape: ball}\n").unwrap();
    assert!(Uses::of(&g, &scenes(&g)).unwrap().physics);
    // The real games.
    let root = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")).join("examples/games");
    for (game, physics) in [("glow", false), ("tumble", true), ("dominoes", true), ("pong", false)] {
        let d = root.join(game);
        assert_eq!(Uses::of(&d, &scenes(&d)).unwrap(), Uses { physics }, "{game}");
    }
}

#[test]
fn missing_packages_refuse_the_web_export() {
    let physics = Uses { physics: true };
    let e = check_packages("g", &physics, false, false).unwrap_err().to_string();
    assert!(e.contains("physics") && e.contains("scripts/build-web.sh"), "{e}");
    assert!(check_packages("g", &physics, true, false).is_ok());
    assert!(check_packages("g", &physics, false, true).is_ok());
    assert!(check_packages("g", &Uses::default(), false, false).is_ok());
}

#[test]
fn out_inside_the_game_folder() {
    for (tag, out) in [("in-dir", "dist"), ("in-zip", "dist.zip")] {
        let g = sample_game(tag);
        let out = g.join(out);
        run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap()]), &TestNotices).unwrap();
        if out.is_dir() {
            assert!(out.join(data_dir(&g)).join("game/main.ys").is_file() && !out.join(data_dir(&g)).join("game/dist").exists());
        } else {
            let z = zip::ZipArchive::new(fs::File::open(&out).unwrap()).unwrap();
            let names: Vec<String> = z.file_names().map(|n| n.unwrap().into_owned()).collect();
            assert!(!names.iter().any(|n| n.ends_with("dist.zip")), "{names:?}");
        }
    }
}

#[test]
fn libys_flags_say_it_is_gone() {
    for flag in ["--libys", "--wasm"] {
        let e = parse(args(&["g", "--out", "o", flag, "f"])).err().unwrap().to_string();
        assert!(e.contains("removed in gay-engine 0.3.0"), "{e}");
    }
}

/// The files of a `.gay` as `pkg` reads them: (files, index, signature).
fn read_gay(path: &Path) -> (gay_formats::package::Files, serde_json::Value, Option<serde_json::Value>) {
    let bytes = fs::read(path).unwrap();
    assert_eq!(gay_formats::load_archive::zip_comment(&bytes).as_deref(), Some(gay_formats::package::GAY_COMMENT));
    let files = gay_formats::package::strip_top(gay_formats::load::load::<gay_formats::load_archive::Files>(bytes.as_slice()).unwrap().0);
    let sig = files.iter().find(|(p, _)| p == gay_formats::package::SIGNATURE).map(|(_, b)| gay_formats::load::trusted_json(std::str::from_utf8(b).unwrap()).unwrap());
    let (files, index) = gay_formats::package::split_meta(files);
    let index = index.unwrap();
    gay_formats::package::check_index(&index, &files).unwrap();
    (files, gay_formats::load::load::<gay_formats::load::Yaml>(std::str::from_utf8(&index).unwrap()).unwrap().0, sig)
}

/// `--out FILE.gay`: the game alone (no engine, no saves, user/ or
/// dotfiles, bundle.ignore applied), `kind: game` and a preview of its
/// config in the index, the same bytes each time; `--sign` signs it
/// with its id's key; `pkg add` refuses it.
#[test]
fn game_packages() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let g = sample_game("gay");
    fs::write(g.join("main.ys"), "!ys-0\ndefn config()::\n  title: Farm\n  about: Grow things.\n  package: {id: bogay.dev/farm, version: \"1.2.0\"}\n  requires: [trail]\n  http: {hosts: [api.example.com], servers: {hall: \"http://localhost:8787\"}}\n  online: {relay: wss://relay.example.org}\n").unwrap();
    fs::write(g.join(IGNORE_FILE), "data/\n").unwrap();
    let out = tmp("farm.gay");
    run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap()]), &TestNotices).unwrap();
    let (files, index, sig) = read_gay(&out);
    let paths: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
    assert!(paths.contains(&"main.ys") && paths.contains(&"plugins/trail/plugin.yaml") && paths.contains(&"assets/sub/a.png"), "{paths:?}");
    assert!(!paths.iter().any(|p| p.starts_with("saves/") || p.starts_with("user/") || p.starts_with("data/") || p.starts_with('.') || *p == IGNORE_FILE), "{paths:?}");
    assert_eq!(index["kind"], "game");
    assert_eq!((index["name"].as_str(), index["version"].as_str()), (Some("farm"), Some("1.2.0")));
    assert_eq!(index["game"], serde_json::json!({"id": "bogay.dev/farm", "title": "Farm", "about": "Grow things.", "version": "1.2.0", "requires": ["trail"],
        "wants": {"http": ["api.example.com", "localhost:8787"], "net": true}}));
    assert!(sig.is_none());
    let first = fs::read(&out).unwrap();
    fs::remove_file(&out).unwrap();
    run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap()]), &TestNotices).unwrap();
    assert_eq!(fs::read(&out).unwrap(), first, "the same game gives the same bytes");

    let pk = crate::pkg::tests::signing();
    let signed = tmp("farm-signed.gay");
    run(args(&[g.to_str().unwrap(), "--out", signed.to_str().unwrap(), "--sign"]), &TestNotices).unwrap();
    let (files, _, sig) = read_gay(&signed);
    let s = gay_formats::package::signature_from(&sig.unwrap()).unwrap();
    let doc = gay_formats::package::did_document("bogay.dev", &pk);
    gay_formats::package::verify_signature(&s, Some("bogay.dev/farm"), Some("1.2.0"), &gay_formats::package::tree_hash(&files), &doc).unwrap();

    let e = crate::pkg::tests::run(args(&["add", g.to_str().unwrap(), out.to_str().unwrap()])).unwrap_err().to_string();
    assert!(e.contains("a game package"), "{e}");

    // No id: packed, but it can't be signed.
    fs::write(g.join("main.ys"), "!ys-0\ndefn config():: {title: Farm}\n").unwrap();
    let e = run(args(&[g.to_str().unwrap(), "--out", tmp("noid.gay").to_str().unwrap(), "--sign"]), &TestNotices).unwrap_err().to_string();
    assert!(e.contains("--sign needs the game's id"), "{e}");
}

#[test]
fn game_package_flags() {
    let e = parse(args(&["g", "--out", "g.gay", "--web"])).err().unwrap().to_string();
    assert!(e.contains("game package"), "{e}");
    let e = parse(args(&["g", "--out", "g.zip", "--sign"])).err().unwrap().to_string();
    assert!(e.contains("--sign is for game packages"), "{e}");
    assert!(parse(args(&["g", "--out", "g.GAY", "--sign"])).unwrap().sign);
}

#[test]
fn engine_flag_is_for_desktop_bundles() {
    let o = parse(args(&["g", "--out", "o", "--engine", "bin/gay-engine"])).unwrap();
    assert_eq!(o.engine.as_deref(), Some(Path::new("bin/gay-engine")));
    let e = parse(args(&["g", "--web", "--out", "o", "--engine", "x"])).err().unwrap().to_string();
    assert!(e.contains("--engine is for desktop bundles"), "{e}");
}

#[test]
fn engine_system_from_its_first_bytes() {
    assert_eq!(Os::of(b"\x7fELF\x02\x01\x01"), Some(Os::Linux));
    assert_eq!(Os::of(b"MZ\x90\x00"), Some(Os::Windows));
    assert_eq!(Os::of(&[0xcf, 0xfa, 0xed, 0xfe, 7]), Some(Os::Mac));
    assert_eq!(Os::of(&[0xca, 0xfe, 0xba, 0xbe, 0]), Some(Os::Mac));
    assert_eq!(Os::of(b"#!/bin/sh\n"), None);
    assert_eq!(Os::of(b""), None);
}

#[test]
fn glibc_needed_is_the_newest_version_named() {
    let elf = b"\x7fELF..GLIBC_2.2.5\0GLIBC_2.34\0GLIBC_2.39\0GLIBC_2.17\0GLIBC_PRIVATE\0GLIBC_2.x\0";
    assert_eq!(glibc_needed(elf), Some((2, 39)));
    assert_eq!(glibc_needed(b"\x7fELF static, no glibc"), None);
    // Text that only starts like a version is not one.
    assert_eq!(glibc_needed(b"GLIBC_2.31abc GLIBC_2.28\0"), Some((2, 28)));
}

#[test]
fn engine_version_must_match() {
    let p = Path::new("other/gay-engine");
    let mine = env!("CARGO_PKG_VERSION");
    check_version(&format!("gay-engine {mine} (abc1234) (scene/prefab format 2)\n"), p).unwrap();
    let e = check_version("gay-engine 0.0.1 (abc)\n", p).unwrap_err().to_string();
    assert!(e.contains("is gay-engine 0.0.1") && e.contains(mine), "{e}");
    let e = check_version("ls (GNU coreutils) 9.4\n", p).unwrap_err().to_string();
    assert!(e.contains("is not gay-engine"), "{e}");
}

#[test]
fn engine_that_is_not_a_program_is_refused_before_any_output() {
    let g = sample_game("notexe");
    let fake = tmp("fake-engine");
    fs::write(&fake, "#!/bin/sh\necho gay-engine 9.9.9\n").unwrap();
    let out = tmp("notexe-out");
    let e = run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap(), "--engine", fake.to_str().unwrap()]), &TestNotices)
        .unwrap_err()
        .to_string();
    assert!(e.contains("is not a program"), "{e}");
    assert!(!out.exists());
}

/// `--engine` ships the given binary under its own name, and the README's
/// saves folder is for the system that binary runs on.
#[test]
fn desktop_bundle_with_another_engine() {
    let g = sample_game("engine");
    let dir = tmp("engine-bin");
    fs::create_dir_all(&dir).unwrap();
    // An ELF that does not start (the test binary would not answer --version):
    // it is shipped with a note, as another system's engine is.
    let other = dir.join("deck-engine");
    fs::write(&other, b"\x7fELF\x02\x01\x01 not really GLIBC_2.31\0").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&other, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let engine = Engine::given(&other).unwrap();
    assert_eq!(engine.os, Os::Linux);
    assert!(engine.notes().iter().any(|n| n.contains("needs glibc 2.31")), "{:?}", engine.notes());
    assert!(!engine.notes().iter().any(|n| n.contains("newer than the release")), "{:?}", engine.notes());
    let out = tmp("engine-out");
    run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap(), "--engine", other.to_str().unwrap()]), &TestNotices).unwrap();
    assert_eq!(fs::read(out.join("deck-engine")).unwrap(), fs::read(&other).unwrap());
    let readme = fs::read_to_string(out.join("README.txt")).unwrap();
    assert!(readme.contains("Start deck-engine"), "{readme}");
    let mine = std::env::current_exe().unwrap().file_name().unwrap().to_owned();
    assert!(!out.join(&mine).exists());

    // A Windows engine (only its first bytes matter here: it does not run
    // on this system, so it is taken with a note).
    #[cfg(unix)]
    {
        let win = dir.join("gay.exe");
        fs::write(&win, b"MZ\x90\x00not really").unwrap();
        let engine = Engine::given(&win).unwrap();
        assert_eq!(engine.os, Os::Windows);
        assert!(engine.notes().iter().any(|n| n.contains("its version was not checked")), "{:?}", engine.notes());
        let out = tmp("engine-out-win");
        run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap(), "--engine", win.to_str().unwrap()]), &TestNotices).unwrap();
        let readme = fs::read_to_string(out.join("README.txt")).unwrap();
        assert!(readme.contains("%APPDATA%") && readme.contains("Start gay.exe"), "{readme}");
        // Its notices are Windows's, not this binary's.
        assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.txt")).unwrap(), TestNotices.desktop(Some("windows")).0);
        assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.yaml")).unwrap(), TestNotices.desktop(Some("windows")).1);
        // And so is its SBOM: the same target and crates.
        let bom: serde_json::Value = serde_json::from_str(&fs::read_to_string(out.join("sbom.cdx.json")).unwrap()).unwrap();
        let engine = &bom["components"][0];
        assert_eq!(engine["properties"][0], serde_json::json!({"name": "gay:target", "value": "x86_64-pc-windows-msvc"}));
        let names: Vec<&str> = engine["components"].as_array().unwrap().iter().filter_map(|c| c["name"].as_str()).collect();
        assert!(names.contains(&"windows-sys") && !names.contains(&"zbus"), "{names:?}");

        // A macOS engine: an app bundle named after the game, with the
        // game's app-id and title in its Info.plist and the game beside
        // the program inside it.
        let mac = dir.join("gay");
        fs::write(&mac, [0xcf, 0xfa, 0xed, 0xfe, 0, 0]).unwrap();
        let g = tmp("engine-mac-game");
        fs::create_dir_all(&g).unwrap();
        fs::write(g.join("main.ys"), "!ys-0\ndefn config():: {title: \"Farm & Co\", package: {app-id: dev.example.farm}}\n").unwrap();
        let out = tmp("engine-out-mac");
        run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap(), "--engine", mac.to_str().unwrap()]), &TestNotices).unwrap();
        let app = out.join(format!("{}.app/Contents", g.file_name().unwrap().to_str().unwrap()));
        assert_eq!(fs::read(app.join("MacOS/gay")).unwrap(), fs::read(&mac).unwrap());
        assert_eq!(fs::read_dir(app.join("MacOS")).unwrap().count(), 1, "only code in Contents/MacOS");
        assert!(app.join("Resources/game/main.ys").is_file());
        assert_eq!(fs::read_to_string(app.join("Resources/name")).unwrap(), format!("{}\n", g.file_name().unwrap().to_str().unwrap()));
        let plist = fs::read_to_string(app.join("Info.plist")).unwrap();
        for want in ["<key>CFBundleIdentifier</key>\n\t<string>dev.example.farm</string>", "<string>Farm &amp; Co</string>", "<key>CFBundleExecutable</key>\n\t<string>gay</string>", "<true/>"] {
            assert!(plist.contains(want), "{want} in {plist}");
        }
        assert!(out.join("README.txt").is_file() && out.join("LICENSE.txt").is_file() && !out.join("gay").exists());
        assert_eq!(fs::read_to_string(out.join("THIRD_PARTY_NOTICES.txt")).unwrap(), TestNotices.desktop(Some("macos")).0);
        let bom: serde_json::Value = serde_json::from_str(&fs::read_to_string(out.join("sbom.cdx.json")).unwrap()).unwrap();
        assert_eq!(bom["components"][0]["properties"][0]["value"], "aarch64-apple-darwin");
        let names: Vec<&str> = bom["components"][0]["components"].as_array().unwrap().iter().filter_map(|c| c["name"].as_str()).collect();
        assert!(names.contains(&"objc2") && !names.contains(&"zbus"), "{names:?}");
        let readme = fs::read_to_string(out.join("README.txt")).unwrap();
        assert!(readme.contains(&format!("Open {}.app", g.file_name().unwrap().to_str().unwrap())) && readme.contains("Application Support"), "{readme}");
    }
}

#[test]
fn desktop_bundle_to_zip() {
    let g = sample_game("zip");
    let out = tmp("bundle.zip.zip");
    run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap()]), &TestNotices).unwrap();
    let mut z = zip::ZipArchive::new(fs::File::open(&out).unwrap()).unwrap();
    let top = out.file_stem().unwrap().to_str().unwrap();
    let names: Vec<String> = z.file_names().map(|n| n.unwrap().into_owned()).collect();
    let (d, c) = (data_dir(&g), code_dir(&g));
    for n in [&format!("{top}/{d}game/main.ys"), &format!("{top}/{d}game/assets/sub/a.png"),
              &format!("{top}/{d}game/data/level.json"), &format!("{top}/{d}game/input.yaml"), &format!("{top}/README.txt")] {
        assert!(names.iter().any(|x| x == n), "missing {n} in {names:?}");
    }
    assert!(!names.iter().any(|n| n.contains("/lib/") || n.ends_with("/runtime")), "{names:?}");
    assert!(!names.iter().any(|n| n.contains("/saves/") || n.contains("/user/") || n.contains(".hidden")), "{names:?}");
    let exe = std::env::current_exe().unwrap();
    let exe_entry = format!("{top}/{c}{}", exe.file_name().unwrap().to_str().unwrap());
    assert_eq!(z.by_name(&exe_entry).unwrap().unix_mode().map(|m| m & 0o777), Some(0o755));
}

/// Every module a shipped file imports by a relative path ships too
/// (frames.js was left out once, and every web export stopped at
/// "loading…"). Not the wasm packages, nor remote.js (remote/web.rs adds it), nor
/// load-lint.js (an export doesn't lint).
#[test]
fn web_files_ship_what_they_import() {
    let shipped: Vec<&str> = WEB_FILES.iter().map(|(n, _)| *n).collect();
    for (file, text) in WEB_FILES {
        for quote in ['\'', '"'] {
            for pat in [format!("from {quote}./"), format!("import({quote}./")] {
                for (i, _) in text.match_indices(&pat) {
                    let rest = &text[i + pat.len()..];
                    let Some(end) = rest.find(quote) else { continue };
                    let dep = &rest[..end];
                    if dep.contains("/pkg/") || dep == "remote.js" || dep == "load-lint.js" { continue }
                    assert!(shipped.contains(&dep), "{file} imports ./{dep}, which WEB_FILES doesn't ship");
                }
            }
        }
    }
}

#[test]
fn ignore_matches_like_gitignore() {
    let ig = Ignore::parse("# c\ntests/\n/demos\n*.aseprite\nassets/gen/**\n!keep.aseprite\nsrc/*/old\n");
    let m = |p: &str, d: bool| ig.matches(Path::new(p), d).is_some();
    assert!(m("tests", true) && !m("tests", false) && m("sub/tests", true));
    assert!(m("demos", true) && !m("sub/demos", true));
    assert!(m("a/b.aseprite", false) && !m("keep.aseprite", false) && !m("b.png", false));
    assert!(m("assets/gen/x.obj", false) && m("assets/gen/deep/x.obj", false) && !m("assets/gen", true));
    assert!(m("src/a/old", true) && !m("src/old", true) && !m("src/a/b/old", true));
    assert_eq!(ig.matches(Path::new("tests"), true), Some(0));
    assert!(Ignore::default().matches(Path::new("tests"), true).is_none());
}

#[test]
fn ignore_edge_cases_like_gitignore() {
    let m = |rules: &str, p: &str, d: bool| Ignore::parse(rules).matches(Path::new(p), d).is_some();
    // Negation: the last matching line wins, either way.
    assert!(!m("*.ys\n!keep.ys", "src/keep.ys", false) && m("*.ys\n!keep.ys", "src/a.ys", false));
    assert!(m("*.ys\n!keep.ys\nkeep.ys", "keep.ys", false));
    assert!(!m("!tests/", "tests", true));
    // Anchors: a leading or middle slash ties it to the game folder.
    assert!(m("/notes.md", "notes.md", false) && !m("/notes.md", "docs/notes.md", false));
    assert!(m("notes.md", "docs/notes.md", false));
    assert!(m("docs/raw", "docs/raw", true) && !m("docs/raw", "x/docs/raw", true));
    // `**`: leading (any depth), middle (zero or more folders), trailing (inside only).
    assert!(m("**/raw", "raw", true) && m("**/raw", "a/b/raw", false));
    assert!(m("a/**/b", "a/b", false) && m("a/**/b", "a/x/y/b", false) && !m("a/**/b", "x/a/b", false));
    assert!(m("a/**", "a/x", false) && !m("a/**", "a", true));
    // `*` never crosses a slash.
    assert!(m("src/*.ys", "src/a.ys", false) && !m("src/*.ys", "src/sub/a.ys", false));
    // Trailing slash: folders only; without one, either.
    assert!(!m("build/", "build", false) && m("build", "build", false) && m("build", "build", true));
    // Classes and `?`.
    assert!(m("v[0-9].png", "v3.png", false) && !m("v[!0-9].png", "v3.png", false) && m("?.txt", "a.txt", false));
    // Escapes: `\#`, `\!`, `\*`, and a kept trailing space.
    assert!(m("\\#notes", "#notes", false) && m("\\!wow", "!wow", false));
    assert!(m("a\\*b", "a*b", false) && !m("a\\*b", "axb", false));
    assert!(m("odd\\ ", "odd ", false) && !m("odd\\ ", "odd", false) && m("plain   ", "plain", false));
    // Comments, blank lines and CRLF.
    assert!(Ignore::parse("# tests/\n\n   \n").rules.is_empty());
    assert!(m("tests/\r\n", "tests", true));
}

#[test]
fn web_export_honours_bundle_ignore() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if find_engine_pkg().is_none() {
        gay_test_skip::skip("web-pkg", &format!("web/engine/pkg not built (scripts/build-web.sh; looked in {:?})", search_dirs()));
        return;
    }
    let g = sample_game("ignore-web");
    fs::write(g.join("src/debug.ys"), "!ys-0\n").unwrap();
    fs::write(g.join("data/secret.json"), r#"{"n": 2}"#).unwrap();
    fs::write(g.join("assets/sub/big.psd"), "x").unwrap();
    fs::create_dir_all(g.join("tests")).unwrap();
    fs::write(g.join("tests/a.ys"), "x").unwrap();
    fs::write(g.join(IGNORE_FILE), "tests/\nsrc/debug.ys\ndata/secret.json\n*.psd\n").unwrap();
    let out = tmp("ignore-web-out");
    run(args(&[g.to_str().unwrap(), "--web", "--out", out.to_str().unwrap()]), &TestNotices).unwrap();
    let names = gay_formats::load::trusted_json(&fs::read_to_string(out.join("game/sources.json")).unwrap()).unwrap();
    assert!(names.as_array().unwrap().contains(&"src/util.ys".into()) && !names.to_string().contains("debug"), "{names}");
    assert!(!out.join("game/src/debug.ys").exists() && !out.join("game/assets/sub/big.psd").exists());
    assert!(out.join("game/assets/sub/a.png").is_file());
    let data = gay_formats::load::trusted_json(&fs::read_to_string(out.join("game/data.json")).unwrap()).unwrap();
    assert_eq!(data["level"]["n"], 1);
    assert!(data.get("secret").is_none(), "{data}");
    let files = fs::read_to_string(out.join("game/files.json")).unwrap();
    assert!(files.contains("src/util.ys") && !["debug", "secret", "psd", "tests/"].iter().any(|n| files.contains(n)), "{files}");
}

#[test]
fn ignoring_main_ys_is_an_error() {
    let g = sample_game("ignore-main");
    fs::write(g.join(IGNORE_FILE), "*.ys\n").unwrap();
    let e = run(args(&[g.to_str().unwrap(), "--out", tmp("ignore-main-out").to_str().unwrap()]), &TestNotices).unwrap_err();
    assert!(e.to_string().contains("main.ys"), "{e}");
}

#[test]
fn ignore_leaves_files_out_and_counts_them() {
    let g = sample_game("ignore");
    fs::create_dir_all(g.join("tests/deep")).unwrap();
    fs::write(g.join("tests/a.ys"), "x").unwrap();
    fs::write(g.join("tests/deep/b.ys"), "x").unwrap();
    fs::write(g.join("assets/sub/big.psd"), "x").unwrap();
    fs::write(g.join(IGNORE_FILE), "tests/\n*.psd\nnothing-here\n").unwrap();
    let out = tmp("ignore-out");
    let mut ig = Ignore::load(&g);
    let mut sink = Sink::open(&out).unwrap();
    copy_tree(&g, "game", &mut sink, &|rel| rel != Path::new(IGNORE_FILE), Some((&mut ig, Path::new("")))).unwrap();
    assert!(out.join("game/main.ys").is_file() && out.join("game/assets/sub/a.png").is_file());
    assert!(!out.join("game/tests").exists() && !out.join("game/assets/sub/big.psd").exists());
    assert!(!out.join("game").join(IGNORE_FILE).exists());
    assert_eq!(ig.counts, [2, 1, 0]);
    let summary = ig.summary();
    assert_eq!(summary[0], "  bundle.ignore: tests/ removed 2 files");
    assert!(summary[1].ends_with("*.psd removed 1 file"), "{}", summary[1]);
    assert!(summary[2].ends_with("removed 0 files"));
}

#[test]
fn desktop_bundle_honours_bundle_ignore() {
    let g = sample_game("ignore-desktop");
    fs::create_dir_all(g.join("tests")).unwrap();
    fs::write(g.join("tests/a.ys"), "x").unwrap();
    fs::write(g.join(IGNORE_FILE), "tests/\n").unwrap();
    let out = tmp("ignore-desktop-out");
    run(args(&[g.to_str().unwrap(), "--out", out.to_str().unwrap()]), &TestNotices).unwrap();
    let d = out.join(data_dir(&g));
    assert!(d.join("game/main.ys").is_file() && !d.join("game/tests").exists());
}
