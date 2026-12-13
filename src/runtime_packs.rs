//! Asset packs a game loads while it runs: `{"http" "get" "url" u "as"
//! "pack" "name" n}` (src/http.rs). The response is a `.gay` asset pack
//! (`kind: assets`, so no code); once checked here its files are kept in the
//! user's data folder, by hash, and used by `pack://<n>/...` addresses like
//! an installed package's (src/packs.rs `mount`): sprites, sounds, meshes and
//! fonts load as they always do. Its YAML files come in the answer as data,
//! so a game can read a scene from it, and a replay has them too.
//!
//! Nothing here knows what a pack is for: the `cart` plugin builds
//! cartridges (docs/cartridges.md) on top.

use crate::package;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// The data folder's name for the kept packs (beside the games' saves).
#[cfg(not(test))]
const CACHE: &str = "GAY Engine packs";

/// Check an `"as" "pack"` response (src/http.rs `PACK_CHECK`): a `.gay`
/// whose files match its index, `kind: assets`, no `.ys`, and the hash the
/// game asked for. The answer: `{"ok" true "status" s "pack" name "hash" h
/// "files" [paths] "data" {path data}}`, with every `.yaml`/`.yml` file's
/// data.
pub fn check(p: crate::http::PackBytes) -> Result<(crate::http::CheckedPack, Value), String> {
    if crate::load_archive::zip_comment(&p.bytes).as_deref() != Some(package::GAY_COMMENT) {
        return Err(format!("not a .gay package (no {:?} zip comment): pack one with gay pkg pack or the editor's cartridge tool", package::GAY_COMMENT));
    }
    let files = crate::load::load::<crate::load_archive::Files>(p.bytes.as_slice()).map_err(|e| e.to_string())?.0;
    let (files, index) = package::split_meta(package::strip_top(files));
    let index = index.ok_or_else(|| format!("no {}", package::INDEX))?;
    package::check_index(&index, &files)?;
    let manifest = files.iter().find(|(f, _)| f == crate::plugin_manifest::FILE).and_then(|(_, b)| std::str::from_utf8(b).ok());
    let kind = manifest.and_then(|t| crate::plugin_manifest::parse(&p.name, t).ok()).and_then(|m| m.get("kind").and_then(Value::as_str).map(str::to_string));
    if kind.as_deref() != Some(crate::plugin_manifest::ASSETS) {
        return Err(format!("not an asset pack: its {} should say kind: assets", crate::plugin_manifest::FILE));
    }
    if let Some((f, _)) = files.iter().find(|(f, _)| f.ends_with(".ys")) {
        return Err(format!("an asset pack holds no code, but it has {f}"));
    }
    let hash = package::tree_hash(&files);
    if let Some(want) = &p.hash
        && *want != hash
    {
        return Err(format!("its hash is {hash}, not {want}"));
    }
    let mut data = Map::new();
    for (f, b) in &files {
        if f.ends_with(".yaml") || f.ends_with(".yml") {
            let text = std::str::from_utf8(b).map_err(|_| format!("{f}: not UTF-8 text"))?;
            data.insert(f.clone(), crate::scenes::parse_yaml(text).map_err(|e| format!("{f}: {e:#}"))?);
        }
    }
    let paths: Vec<&str> = files.iter().map(|(f, _)| f.as_str()).collect();
    let answer = json!({"ok": true, "status": p.status, "pack": p.name, "hash": hash, "files": paths, "data": data});
    Ok(((p.name, files, hash), answer))
}

#[cfg(test)]
static TEST_BASE: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Where the pack with this hash is kept.
fn kept(hash: &str) -> Option<PathBuf> {
    #[cfg(test)]
    let base = TEST_BASE.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
    #[cfg(not(test))]
    let base = crate::save::user_dir(CACHE)?.parent()?.to_path_buf();
    Some(base.join(package::sha256_hex(hash.as_bytes())))
}

/// Keep a checked pack's files (once per hash) and mount it for the game
/// in `game_dir`. A name the game already has a package of is refused.
pub fn mount(game_dir: &Path, (name, files, hash): &crate::http::CheckedPack) -> Result<(), String> {
    if crate::packs::mounted(game_dir, name).is_none() && crate::packs::all(&crate::platform::Native, game_dir).iter().any(|(n, _)| n == name) {
        return Err(format!("pack://{name}/ is already one of the game's packages: load the pack by another name"));
    }
    let dir = kept(hash).ok_or("no user data folder (HOME is not set)")?;
    if !dir.join(package::INDEX).is_file() {
        let tmp = dir.with_extension("part");
        let _ = std::fs::remove_dir_all(&tmp);
        for (f, b) in files {
            let at = tmp.join(f);
            if let Some(parent) = at.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("making {}: {e}", parent.display()))?;
            }
            std::fs::write(&at, b).map_err(|e| format!("writing {}: {e}", at.display()))?;
        }
        // The index last, as the mark of a whole copy.
        std::fs::create_dir_all(tmp.join(".gay")).map_err(|e| e.to_string())?;
        std::fs::write(tmp.join(package::INDEX), hash).map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::rename(&tmp, &dir).map_err(|e| format!("keeping the pack: {e}"))?;
    }
    crate::packs::mount(game_dir, name, &dir);
    Ok(())
}

/// Mount the packs that came back (live), and for answers in `input`
/// (a replay, `shot`, `movie`: nothing is fetched) the kept copy of each
/// pack they name, so the same `pack://` files draw. A pack that was never
/// kept on this machine says so once.
pub fn answer_packs(game_dir: &Path, packs: Vec<crate::http::CheckedPack>, input: &Value) {
    for p in &packs {
        if let Err(e) = mount(game_dir, p) {
            eprintln!("http: the pack {}: {e}", p.0);
        }
    }
    let Some(answers) = input.get("http").and_then(Value::as_object) else { return };
    for a in answers.values() {
        let (Some(name), Some(hash)) = (a.get("pack").and_then(Value::as_str), a.get("hash").and_then(Value::as_str)) else { continue };
        if packs.iter().any(|p| p.0 == name) {
            continue;
        }
        match kept(hash) {
            Some(dir) if dir.join(package::INDEX).is_file() => crate::packs::mount(game_dir, name, &dir),
            _ => eprintln!("http: the pack {name} ({hash}) was never loaded on this machine, so its files are missing"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gay(files: &[(&str, &[u8])], kind: &str) -> Vec<u8> {
        use std::io::Write;
        let mut fs: Vec<(String, Vec<u8>)> = files.iter().map(|(p, b)| (p.to_string(), b.to_vec())).collect();
        fs.push(("plugin.yaml".into(), format!("name: c\nversion: 1.0.0\nkind: {kind}\n").into_bytes()));
        let idx = crate::yaml_out::to_yaml(&package::index("c", Some("1.0.0"), Some(kind), &fs));
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        z.set_comment(package::GAY_COMMENT).unwrap();
        fs.push((package::INDEX.into(), idx.into_bytes()));
        for (p, b) in fs {
            z.start_file(format!("c-1.0.0/{p}"), zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(&b).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    fn bytes(b: Vec<u8>, hash: Option<&str>) -> crate::http::PackBytes {
        crate::http::PackBytes { name: "letter".into(), hash: hash.map(str::to_string), status: 200, bytes: b }
    }

    #[test]
    fn a_pack_is_checked_and_its_yaml_comes_as_data() {
        let b = gay(&[("cart.yaml", b"scene: letter\n"), ("scenes/letter.yaml", b"entities: []\n"), ("assets/hero.png", b"\x89PNG")], "assets");
        let ((name, files, hash), a) = check(bytes(b.clone(), None)).unwrap();
        assert_eq!(name, "letter");
        assert_eq!(files.len(), 4);
        assert_eq!(a["data"]["cart.yaml"], json!({"scene": "letter"}));
        assert_eq!(a["data"]["scenes/letter.yaml"], json!({"entities": []}));
        assert_eq!(a["hash"], hash);
        assert!(check(bytes(b.clone(), Some(&hash))).is_ok());
        assert!(check(bytes(b, Some("sha256-x"))).unwrap_err().contains("not sha256-x"));
        let code = gay(&[("x.ys", b"!ys-0\n")], "ys");
        assert!(check(bytes(code, None)).unwrap_err().contains("kind: assets"));
        assert!(check(bytes(b"PK not a zip".to_vec(), None)).unwrap_err().contains("not a .gay"));
    }

    #[test]
    fn a_kept_pack_mounts_and_replays_mount_it_again() {
        let home = std::env::temp_dir().join(format!("gay-runtime-packs-{}", std::process::id()));
        let game = home.join("game");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(game.join("main.ys"), "!ys-0\n").unwrap();
        *TEST_BASE.lock().unwrap() = Some(home.join("kept"));
        let b = gay(&[("assets/hero.png", b"\x89PNG")], "assets");
        let (pack, a) = check(bytes(b, None)).unwrap();
        answer_packs(&game, vec![pack], &Value::Null);
        let dir = crate::packs::mounted(&game, "letter").unwrap();
        assert_eq!(std::fs::read(dir.join("assets/hero.png")).unwrap(), b"\x89PNG");
        assert_eq!(crate::packs::asset_path(&game.join("assets"), "pack://letter/hero.png").unwrap(), dir.join("assets/hero.png"));
        // A replay: the answer alone mounts the kept copy.
        let other = home.join("other");
        answer_packs(&other, Vec::new(), &json!({"http": {"c": a}}));
        assert_eq!(crate::packs::mounted(&other, "letter"), Some(dir));
        let _ = std::fs::remove_dir_all(&home);
    }
}
