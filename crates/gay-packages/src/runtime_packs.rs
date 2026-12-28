//! Asset packs a game loads while it runs: `{"http" "get" "url" u "as"
//! "pack" "name" n}` (crates/gay-http). The response is a `.gay` asset pack
//! (`kind: assets`, so no code); once checked here its files are kept in the
//! user's data folder, by hash, and used by `pack://<n>/...` addresses like
//! an installed package's (crates/gay-core/src/packs.rs `mount`): sprites, sounds, meshes and
//! fonts load as they always do. Its YAML files come in the answer as data,
//! so a game can read a scene from it, and a replay has them too.
//!
//! Nothing here knows what a pack is for: the `cart` plugin builds
//! cartridges (docs/cartridges.md) on top.
//!
//! A whole game package (`gay bundle --out FILE.gay`, asked for with
//! `"game" true`) is kept the same way, but it can be big: [`keep_game`]
//! writes the download to disk and unpacks it from there, a file at a
//! time, and the answer carries no YAML. Its signature is verified here
//! (the owner's DID document fetched once, on the request's thread) and
//! the verdict kept beside it and given in the answer, so a replay has it.
//! `{"pack-forget" hash}` removes a kept pack ([`forget`]).

use gay_formats::package;
use serde_json::Value;
#[cfg(test)]
use serde_json::json;
use std::path::{Path, PathBuf};

/// The data folder's name for the kept packs (beside the games' saves).
#[cfg(not(test))]
const CACHE: &str = "GAY Engine packs";

/// What the desktop binary brings to http: its pack checks and the player's
/// picked files. Handed to `gay_desktop::os::Desktop::with_hooks`, so each game gets them
/// from its platform.
pub fn http_hooks() -> gay_http::HttpHooks {
    gay_http::HttpHooks { pack_check: Some(check), game_pack: Some(keep_game), game_kept: Some(kept_answer), game_delta: Some(super::pack_delta::keep_game_delta), picked: Some(gay_desktop::file_dialogs::picked), pick: Some(gay_desktop::file_dialogs::pick), release: Some(super::release::check) }
}

/// Check an `"as" "pack"` response (crates/gay-http `HttpHooks::pack_check`): see
/// crates/gay-core/src/pack_check.rs, which the browser's engine module uses too.
pub fn check(p: gay_http::PackBytes) -> Result<(gay_http::CheckedPack, Value), String> {
    gay_core::pack_check::check(p.name, p.hash, p.status, p.bytes)
}

#[cfg(test)]
static TEST_BASE: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// The folder the packs are kept in.
pub fn base() -> Option<PathBuf> {
    #[cfg(test)]
    return TEST_BASE.lock().unwrap_or_else(|e| e.into_inner()).clone();
    #[cfg(not(test))]
    return Some(gay_core::save::user_dir(CACHE)?.parent()?.to_path_buf());
}

/// Is `dir` a pack the engine keeps (downloaded, checked, its verdict
/// written by [`keep_game`]), not a folder anyone could have written?
pub fn is_kept(dir: &Path) -> bool {
    let (Some(base), Ok(dir)) = (base(), std::fs::canonicalize(dir)) else { return false };
    std::fs::canonicalize(base).is_ok_and(|b| dir.parent() == Some(b.as_path()))
}

/// Where the pack with this hash is kept.
pub(super) fn kept(hash: &str) -> Option<PathBuf> {
    Some(base()?.join(package::sha256_hex(hash.as_bytes())))
}

/// The folder of the game package with this hash, if one is kept here
/// (with the engine's verdict on its signature).
pub fn kept_game(hash: &str) -> Option<PathBuf> {
    kept(hash).filter(|d| d.join(package::INDEX).is_file() && d.join(VERDICT).is_file())
}

/// The most bytes of a game package's index or signature read.
pub(super) const MAX_META: u64 = 1 << 20;
/// Where a kept game package's signature verdict is (beside its index).
pub const VERDICT: &str = ".gay/verdict.json";

/// Keep a game package (crates/gay-http `HttpHooks::game_pack`): write the response to
/// disk, unpack it, check it is a whole game whose files match its index
/// (and the hash the game asked for), verify its signature, keep it by
/// hash, and give the game's answer: `{"ok" true "status" s "pack" name
/// "hash" h "size" bytes "files" n "game" preview "signature" verdict
/// "delta" false "fetched" bytes}`.
/// The preview is the index's `game:` (untrusted: anyone can edit it);
/// the verdict is `{"verified" true "did" .. "id" .. "version" .. "key"
/// ..}` or `{"verified" false "why" ..}`.
pub fn keep_game(body: &mut dyn std::io::Read, ask: &gay_http::PackAsk, status: u16) -> Value {
    match keep_game_at(body, ask, status) {
        Ok(v) => v,
        Err(e) => serde_json::json!({"ok": false, "status": status, "error": format!("http: the game package: {e}")}),
    }
}

/// Removes what it names when dropped (a download's leftovers).
pub(super) struct Leftovers(pub Vec<PathBuf>);

impl Drop for Leftovers {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = std::fs::remove_file(p);
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

fn keep_game_at(body: &mut dyn std::io::Read, ask: &gay_http::PackAsk, status: u16) -> Result<Value, String> {
    use std::io::Write;
    use std::sync::atomic::Ordering::Relaxed;
    let base = base().ok_or("no user data folder (HOME is not set)")?;
    std::fs::create_dir_all(&base).map_err(|e| format!("making {}: {e}", base.display()))?;
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let stamp = format!("{}-{}", std::process::id(), N.fetch_add(1, Relaxed));
    let (download, unpack) = (base.join(format!("download-{stamp}.part")), base.join(format!("unpack-{stamp}.part")));
    let _leftovers = Leftovers(vec![download.clone(), unpack.clone()]);
    // The download, to disk, counted as it comes.
    let mut size = 0u64;
    {
        let mut f = std::io::BufWriter::new(std::fs::File::create(&download).map_err(|e| format!("writing {}: {e}", download.display()))?);
        let mut buf = vec![0u8; 64 << 10];
        loop {
            let n = body.read(&mut buf).map_err(|e| format!("reading the response: {e}"))?;
            if n == 0 {
                break;
            }
            f.write_all(&buf[..n]).map_err(|e| format!("writing {}: {e}", download.display()))?;
            size += n as u64;
            ask.progress.0.0.store(size, Relaxed);
        }
        f.flush().map_err(|e| format!("writing {}: {e}", download.display()))?;
    }
    // Unpacked a file at a time.
    let file = std::fs::File::open(&download).map_err(|e| e.to_string())?;
    let mut paths = Vec::new();
    let comment = gay_formats::load_archive::zip_each(std::io::BufReader::new(file), gay_formats::load_archive::MAX_GAME_TOTAL, |p, r| {
        let at = unpack.join(p);
        if let Some(parent) = at.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("making {}: {e}", parent.display()))?;
        }
        let mut out = std::fs::File::create(&at).map_err(|e| format!("writing {}: {e}", at.display()))?;
        std::io::copy(r, &mut out).map_err(|e| e.to_string())?;
        paths.push(p.to_string());
        Ok(())
    })
    .map_err(|e| e.to_string())?;
    if comment != package::GAY_COMMENT {
        return Err(format!("not a .gay package (no {:?} zip comment): pack one with gay bundle --out FILE.gay", package::GAY_COMMENT));
    }
    // The top folder (`name-version/`), as package::strip_top drops it.
    let top = |p: &str| p.split_once('/').map(|(t, _)| t.to_string());
    let root = match paths.first().and_then(|p| top(p)) {
        Some(t) if paths.iter().all(|p| top(p).as_deref() == Some(t.as_str())) => {
            for p in &mut paths {
                *p = p[t.len() + 1..].to_string();
            }
            unpack.join(t)
        }
        _ => unpack.clone(),
    };
    let meta = |p: &str| -> Result<Option<Vec<u8>>, String> {
        let at = root.join(p);
        match std::fs::metadata(&at) {
            Err(_) => Ok(None),
            Ok(m) if m.len() > MAX_META => Err(format!("{p} is more than {} KB", MAX_META >> 10)),
            Ok(_) => std::fs::read(&at).map(Some).map_err(|e| format!("{p}: {e}")),
        }
    };
    let index = meta(package::INDEX)?.ok_or_else(|| format!("no {}", package::INDEX))?;
    if package::index_kind(&index).as_deref() != Some(package::GAME_KIND) {
        return Err(format!("not a game package: its {} should say kind: game (a plugin or asset pack loads without \"game\" true)", package::INDEX));
    }
    let text = std::str::from_utf8(&index).map_err(|_| format!("{}: not UTF-8 text", package::INDEX))?;
    let index = gay_formats::load::load::<gay_formats::load::Yaml>(text).map_err(|e| format!("{}: {e}", package::INDEX))?.0;
    match index.get("format").and_then(Value::as_u64) {
        Some(f) if f > package::INDEX_FORMAT => return Err(format!("{}: format {f} is newer than this engine reads", package::INDEX)),
        Some(_) => {}
        None => return Err(format!("{}: no format: number", package::INDEX)),
    }
    if let Some(p) = paths.iter().find(|p| package::meta_lookalike(p)) {
        return Err(format!("{p}: a game package may not have a file that is {}/ to a disk that ignores case", package::META_DIR));
    }
    paths.retain(|p| !p.starts_with(&format!("{}/", package::META_DIR)));
    let hash = tree_hash_on_disk(&root, &paths)?;
    if index.get("hash").and_then(Value::as_str) != Some(hash.as_str()) {
        return Err(format!("its files don't match its {} (hash {hash})", package::INDEX));
    }
    if let Some(want) = &ask.hash
        && *want != hash
    {
        return Err(format!("its hash is {hash}, not {want}"));
    }
    let verdict = match meta(package::SIGNATURE)? {
        None => serde_json::json!({"verified": false, "why": "unsigned"}),
        Some(b) => verify(&b, &hash),
    };
    keep_unpacked(&root, &paths, &hash, &verdict)?;
    Ok(serde_json::json!({
        "ok": true, "status": status, "pack": ask.name, "hash": hash, "size": size, "files": paths.len(),
        "game": index.get("game").cloned().unwrap_or(Value::Null), "signature": verdict,
        "delta": false, "fetched": size,
    }))
}

/// Keep a checked game package by its hash: the verdict, then the folder
/// `root` in place (over a kept copy whose files changed since). Shared with
/// an update's rebuild (src/pack_delta.rs).
pub(super) fn keep_unpacked(root: &Path, paths: &[String], hash: &str, verdict: &Value) -> Result<(), String> {
    let dir = kept(hash).ok_or("no user data folder (HOME is not set)")?;
    let verdict = gay_formats::yaml_out::to_json(verdict);
    if dir.join(package::INDEX).is_file() && tree_hash_on_disk(&dir, paths).as_deref() == Ok(hash) {
        write_new(&dir.join(VERDICT), verdict.as_bytes()).map_err(|e| format!("keeping the verdict: {e}"))?;
    } else {
        write_new(&root.join(VERDICT), verdict.as_bytes()).map_err(|e| format!("keeping the verdict: {e}"))?;
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::rename(root, &dir).map_err(|e| format!("keeping the package: {e}"))?;
    }
    Ok(())
}

/// Write `bytes` to `at` as a new file: written beside it, then renamed over
/// it, so a write never goes through a link that `at` is (a reused file of
/// another copy, src/pack_delta.rs).
pub(super) fn write_new(at: &Path, bytes: &[u8]) -> std::io::Result<()> {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let name = at.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = at.with_file_name(format!("{name}.{}-{}.new", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, at).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// A game package with the hash it asks for, kept here already (crates/gay-http
/// `HttpHooks::game_kept`): answered from the kept copy, with no download, once its
/// files are checked against its hash again. Its signature verdict is the
/// one kept when it was downloaded (verifying again would fetch the DID
/// document). The answer is the download's, with `"kept" true` and no
/// `size`. None when nothing is kept for that hash (or the copy is
/// damaged), and the request goes out as usual.
pub fn kept_answer(ask: &gay_http::PackAsk) -> Option<Value> {
    let hash = ask.hash.as_deref()?;
    let dir = kept_game(hash)?;
    let text = std::fs::read_to_string(dir.join(package::INDEX)).ok()?;
    let index = gay_formats::load::load::<gay_formats::load::Yaml>(&text).ok()?.0;
    if package::index_kind(text.as_bytes()).as_deref() != Some(package::GAME_KIND) {
        return None;
    }
    let paths: Vec<String> = index.get("files")?.as_array()?.iter().filter_map(|f| f.get("path")?.as_str().map(str::to_string)).collect();
    if tree_hash_on_disk(&dir, &paths).ok()? != hash {
        gay_formats::note!("http: the kept copy of {hash} doesn't match its hash: downloading it again");
        return None;
    }
    let verdict = gay_formats::load::load::<gay_formats::load::Yaml>(&std::fs::read_to_string(dir.join(VERDICT)).ok()?).ok()?.0;
    Some(serde_json::json!({
        "ok": true, "status": 200, "pack": ask.name, "hash": hash, "files": paths.len(), "kept": true, "delta": false, "fetched": 0,
        "game": index.get("game").cloned().unwrap_or(Value::Null), "signature": verdict,
    }))
}

/// package::tree_hash of files on disk, read one at a time.
pub(super) fn tree_hash_on_disk(root: &Path, paths: &[String]) -> Result<String, String> {
    use base64::Engine as _;
    use sha2::{Digest, Sha256};
    let mut sorted: Vec<&String> = paths.iter().collect();
    sorted.sort();
    let mut h = Sha256::new();
    for p in sorted {
        let at = root.join(p);
        let mut f = std::fs::File::open(&at).map_err(|e| format!("{p}: {e}"))?;
        let len = f.metadata().map_err(|e| format!("{p}: {e}"))?.len();
        h.update(p.as_bytes());
        h.update([0]);
        h.update(len.to_le_bytes());
        std::io::copy(&mut f, &mut h).map_err(|e| format!("{p}: {e}"))?;
    }
    Ok(format!("sha256-{}", base64::engine::general_purpose::STANDARD.encode(h.finalize())))
}

/// The verdict on a game package's `.gay/signature.json` (`bytes`) for
/// files with `hash`: it must sign that hash, and its owner's DID document
/// (fetched now) must list the key it was made with.
pub(super) fn verify(bytes: &[u8], hash: &str) -> Value {
    verify_within(bytes, hash, std::time::Duration::from_secs(60))
}

/// [`verify`], fetching the DID document in at most `timeout`.
pub(super) fn verify_within(bytes: &[u8], hash: &str, timeout: std::time::Duration) -> Value {
    match gay_core::pack_check::read_signature(bytes) {
        Ok(s) => gay_core::pack_check::verdict(&s, hash, crate::pkg::did_document_within(&s.did, timeout).map_err(|e| format!("{e:#}"))),
        Err(v) => v,
    }
}

/// The DID document of a signer (src/pkg/owner.rs: `GAY_DID_WEB` names another
/// server to ask, as in tests).
#[cfg(test)]
fn did_document(did: &str) -> Result<Value, String> {
    crate::pkg::did_document(did).map_err(|e| format!("{e:#}"))
}

/// `{"pack-forget" hash}`: stop using the kept pack with this hash in the
/// game in `game_dir`, and remove it from disk unless another game running
/// here still uses it.
pub fn forget(game_dir: &Path, e: &Value) {
    let Some(hash) = e.get("pack-forget").and_then(Value::as_str).filter(|h| h.starts_with("sha256-")) else {
        gay_formats::note!("pack-forget wants a kept pack's hash (sha256-...), not {}", e["pack-forget"]);
        return;
    };
    let Some(dir) = kept(hash) else { return };
    let others = gay_core::packs::unmount_dir(game_dir, &dir);
    if others > 0 {
        gay_formats::note_out!("[pack-forget] {hash}: kept, {others} other game(s) here still use it");
    } else if dir.is_dir() {
        match std::fs::remove_dir_all(&dir) {
            Ok(()) => gay_formats::note_out!("[pack-forget] {hash}: removed"),
            Err(err) => gay_formats::note!("pack-forget {hash}: {err}"),
        }
    }
}

/// Keep a checked pack's files (once per hash) and mount it for the game
/// in `game_dir`. A name the game already has a package of is refused.
pub fn mount(game_dir: &Path, (name, files, hash): &gay_http::CheckedPack) -> Result<(), String> {
    if gay_core::packs::mounted(game_dir, name).is_none() && gay_core::packs::all(&gay_core::platform::Native, game_dir).iter().any(|(n, _)| n == name) {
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
    gay_core::packs::mount(game_dir, name, &dir);
    Ok(())
}

/// Mount the packs that came back (live), and for answers in `input`
/// (a replay, `shot`, `movie`: nothing is fetched) the kept copy of each
/// pack they name, so the same `pack://` files draw. A pack that was never
/// kept on this machine says so once.
pub fn answer_packs(game_dir: &Path, packs: Vec<gay_http::CheckedPack>, input: &Value) {
    for p in &packs {
        if let Err(e) = mount(game_dir, p) {
            gay_formats::note!("http: the pack {}: {e}", p.0);
        }
    }
    let Some(answers) = input.get("http").and_then(Value::as_object) else { return };
    for a in answers.values() {
        let (Some(name), Some(hash)) = (a.get("pack").and_then(Value::as_str), a.get("hash").and_then(Value::as_str)) else { continue };
        if packs.iter().any(|p| p.0 == name) {
            continue;
        }
        match kept(hash) {
            Some(dir) if dir.join(package::INDEX).is_file() => gay_core::packs::mount(game_dir, name, &dir),
            _ => gay_formats::note!("http: the pack {name} ({hash}) was never loaded on this machine, so its files are missing"),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn gay(files: &[(&str, &[u8])], kind: &str) -> Vec<u8> {
        use std::io::Write;
        let mut fs: Vec<(String, Vec<u8>)> = files.iter().map(|(p, b)| (p.to_string(), b.to_vec())).collect();
        fs.push(("plugin.yaml".into(), format!("name: c\nversion: 1.0.0\nkind: {kind}\n").into_bytes()));
        let idx = gay_formats::yaml_out::to_yaml(&package::index("c", Some("1.0.0"), Some(kind), &fs));
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        z.set_comment(package::GAY_COMMENT).unwrap();
        fs.push((package::INDEX.into(), idx.into_bytes()));
        for (p, b) in fs {
            z.start_file(format!("c-1.0.0/{p}"), zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(&b).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    fn bytes(b: Vec<u8>, hash: Option<&str>) -> gay_http::PackBytes {
        gay_http::PackBytes { name: "letter".into(), hash: hash.map(str::to_string), status: 200, bytes: b }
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

    /// The kept packs' folder for this test run (one for all tests, which
    /// keep packs of their own hashes), and a fresh folder `name` beside it.
    /// The tests share the kept packs' folder, and one checks it has no
    /// downloads left over: they take turns.
    pub static TURNS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    pub fn home(name: &str) -> (PathBuf, PathBuf) {
        let home = gay_test_tmp::dir().join(format!("gay-runtime-packs-{}", std::process::id()));
        TEST_BASE.lock().unwrap().get_or_insert_with(|| home.join("kept"));
        let dir = home.join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        (home, dir)
    }

    /// A game package of these files, as gay bundle writes it, signed by
    /// `signature` (given the hash).
    pub fn game_gay(files: &[(&str, &[u8])], signature: Option<&dyn Fn(&str) -> String>) -> (Vec<u8>, String) {
        let fs: Vec<(String, Vec<u8>)> = files.iter().map(|(p, b)| (p.to_string(), b.to_vec())).collect();
        let mut idx = package::index("farm", Some("1.2.0"), Some(package::GAME_KIND), &fs);
        idx["game"] = json!({"id": "example.org/farm", "title": "Farm"});
        let hash = package::tree_hash(&fs);
        let sig = signature.map(|f| f(&hash));
        (crate::pkg::gay_archive("farm-1.2.0", &fs, &crate::pkg::index_yaml(&idx), sig.as_deref()).unwrap(), hash)
    }

    pub fn ask(hash: Option<&str>) -> gay_http::PackAsk {
        gay_http::PackAsk { name: "farm".into(), hash: hash.map(str::to_string), game: true, from: None, progress: Default::default() }
    }

    #[test]
    fn a_game_package_is_kept_from_disk_with_its_verdict() {
        let _turn = TURNS.lock().unwrap_or_else(|e| e.into_inner());
        let (_, _) = home("x");
        let main: &[u8] = b"!ys-0\ndefn config(): {}\n";
        let (b, hash) = game_gay(&[("main.ys", main), ("assets/cover.png", b"\x89PNG")], None);
        let a = ask(None);
        let v = keep_game(&mut b.as_slice(), &a, 200);
        assert_eq!(v["ok"], true, "{v}");
        assert_eq!((v["pack"].as_str(), v["hash"].as_str(), v["files"].as_u64()), (Some("farm"), Some(hash.as_str()), Some(2)));
        assert_eq!(v["size"], b.len() as u64);
        assert_eq!(a.progress.get().0, b.len() as u64);
        assert_eq!(v["game"]["title"], "Farm");
        assert_eq!(v["signature"], json!({"verified": false, "why": "unsigned"}));
        assert!(v.get("data").is_none(), "no YAML data for a game");
        let dir = kept(&hash).unwrap();
        assert_eq!(std::fs::read(dir.join("main.ys")).unwrap(), main);
        assert!(dir.join(package::INDEX).is_file() && dir.join(VERDICT).is_file());
        assert!(is_kept(&dir) && !is_kept(&base().unwrap()) && !is_kept(&std::env::temp_dir()));
        // Asked for by its hash again: answered from the kept copy.
        let k = kept_answer(&ask(Some(&hash))).unwrap();
        assert_eq!((k["ok"].as_bool(), k["kept"].as_bool(), k["files"].as_u64()), (Some(true), Some(true), Some(2)), "{k}");
        assert_eq!((k["signature"].clone(), k["game"]["title"].as_str()), (v["signature"].clone(), Some("Farm")));
        assert!(kept_answer(&ask(None)).is_none() && kept_answer(&ask(Some("sha256-other"))).is_none());
        // A kept file changed: downloaded again.
        std::fs::write(dir.join("main.ys"), b"!ys-0\n# changed\n").unwrap();
        assert!(kept_answer(&ask(Some(&hash))).is_none());
        // Again: the same folder, nothing left over.
        assert_eq!(keep_game(&mut b.as_slice(), &a, 200)["ok"], true);
        assert!(kept_answer(&ask(Some(&hash))).is_some(), "the download put it right");
        let left: Vec<_> = std::fs::read_dir(base().unwrap()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().ends_with(".part")).collect();
        assert!(left.is_empty(), "{left:?}");
        // Pinned to another hash, an asset pack, a plain zip: refused.
        let e = keep_game(&mut b.as_slice(), &ask(Some("sha256-x")), 200);
        assert!(e["error"].as_str().unwrap().contains("not sha256-x"), "{e}");
        let assets = gay(&[("assets/a.png", b"x")], "assets");
        let e = keep_game(&mut assets.as_slice(), &a, 200);
        assert!(e["error"].as_str().unwrap().contains("kind: game"), "{e}");
        let e = keep_game(&mut &b"PK nope"[..], &a, 200);
        assert_eq!(e["ok"], false, "{e}");
        // A file changed after packing: its index no longer matches.
        let fs = vec![("main.ys".to_string(), b"!ys-0\n# changed\n".to_vec())];
        let mut idx = package::index("farm", Some("1.2.0"), Some(package::GAME_KIND), &fs);
        idx["hash"] = json!("sha256-before");
        let bad = crate::pkg::gay_archive("farm-1.2.0", &fs, &crate::pkg::index_yaml(&idx), None).unwrap();
        let e = keep_game(&mut bad.as_slice(), &a, 200);
        assert!(e["error"].as_str().unwrap().contains("don't match"), "{e}");
    }

    #[test]
    fn a_signed_game_package_is_verified_by_the_engine() {
        let _turn = TURNS.lock().unwrap_or_else(|e| e.into_inner());
        let (_, _) = home("y");
        crate::pkg::tests::signing();
        let sign = |id: &'static str| move |hash: &str| crate::pkg::signature_for("farm", Some(&json!({"id": id})), Some("1.2.0"), hash).unwrap();
        let (b, _) = game_gay(&[("main.ys", b"!ys-0\n# signed\n")], Some(&sign("example.org/farm")));
        let v = keep_game(&mut b.as_slice(), &ask(None), 200);
        assert_eq!(v["signature"]["verified"], true, "{v}");
        assert_eq!((v["signature"]["did"].as_str(), v["signature"]["id"].as_str(), v["signature"]["version"].as_str()), (Some("did:web:example.org"), Some("example.org/farm"), Some("1.2.0")));
        // The DID document lists another key: not verified, and says who it claimed to be.
        let (b, _) = game_gay(&[("main.ys", b"!ys-0\n# wrong key\n")], Some(&sign("wrongkey.example/farm")));
        let v = keep_game(&mut b.as_slice(), &ask(None), 200);
        assert_eq!(v["ok"], true, "{v}");
        assert_eq!((v["signature"]["verified"].as_bool(), v["signature"]["did"].as_str()), (Some(false), Some("did:web:wrongkey.example")), "{v}");
        // A signature for other files.
        let other = sign("example.org/farm")("sha256-other");
        let (b, _) = game_gay(&[("main.ys", b"!ys-0\n# other\n")], Some(&|_: &str| other.clone()));
        let v = keep_game(&mut b.as_slice(), &ask(None), 200);
        assert_eq!(v["signature"]["verified"], false, "{v}");
    }

    #[test]
    fn the_browsers_check_in_memory_agrees_with_the_desktops() {
        let _turn = TURNS.lock().unwrap_or_else(|e| e.into_inner());
        let (_, _) = home("z");
        crate::pkg::tests::signing();
        let sign = |hash: &str| crate::pkg::signature_for("farm", Some(&json!({"id": "example.org/farm"})), Some("1.2.0"), hash).unwrap();
        let (b, hash) = game_gay(&[("main.ys", b"!ys-0\n# in memory\n"), ("assets/a.png", b"\x89PNG")], Some(&sign));
        let disk = keep_game(&mut b.as_slice(), &ask(None), 200);
        let g = gay_core::pack_check::check_game("farm".into(), Some(hash.clone()), 200, b.clone()).unwrap();
        let mut mem = g.answer.clone();
        let s = gay_core::pack_check::read_signature(g.signature.as_deref().unwrap()).unwrap();
        mem["signature"] = gay_core::pack_check::verdict(&s, &g.hash, did_document(&s.did));
        // A whole download, as web/game-packs.js load() says it.
        mem["delta"] = json!(false);
        mem["fetched"] = mem["size"].clone();
        assert_eq!(mem, disk);
        assert_eq!(g.files.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), ["assets/a.png", "main.ys"]);
        assert_eq!(gay_core::pack_check::did_url(&s.did).unwrap(), "https://example.org/.well-known/did.json");
        assert_eq!(gay_core::pack_check::verdict(&s, &g.hash, Err("offline".into()))["why"], "offline");
        // The same refusals.
        assert!(gay_core::pack_check::check_game("farm".into(), Some("sha256-x".into()), 200, b).unwrap_err().contains("not sha256-x"));
        let assets = gay(&[("assets/a.png", b"x")], "assets");
        assert!(gay_core::pack_check::check_game("farm".into(), None, 200, assets).unwrap_err().contains("kind: game"));
        assert!(gay_core::pack_check::read_signature(b"{}").unwrap_err()["why"].as_str().unwrap().contains("format"));
    }

    #[test]
    fn a_forgotten_pack_goes_once_no_game_uses_it() {
        let _turn = TURNS.lock().unwrap_or_else(|e| e.into_inner());
        let (home, game) = home("forget");
        let other = home.join("forget-other");
        let (b, hash) = game_gay(&[("main.ys", b"!ys-0\n# forget\n")], None);
        let a = keep_game(&mut b.as_slice(), &ask(None), 200);
        let dir = kept(&hash).unwrap();
        answer_packs(&game, Vec::new(), &json!({"http": {"farm": a}}));
        answer_packs(&other, Vec::new(), &json!({"http": {"farm": a}}));
        assert_eq!(gay_core::packs::mounted(&game, "farm"), Some(dir.clone()));
        forget(&game, &json!({"pack-forget": hash}));
        assert!(gay_core::packs::mounted(&game, "farm").is_none());
        assert!(dir.is_dir(), "the other game still uses it");
        forget(&other, &json!({"pack-forget": hash}));
        assert!(!dir.exists());
    }

    #[test]
    fn a_kept_pack_mounts_and_replays_mount_it_again() {
        let _turn = TURNS.lock().unwrap_or_else(|e| e.into_inner());
        let (home, game) = home("game");
        std::fs::write(game.join("main.ys"), "!ys-0\n").unwrap();
        let b = gay(&[("assets/hero.png", b"\x89PNG")], "assets");
        let (pack, a) = check(bytes(b, None)).unwrap();
        answer_packs(&game, vec![pack], &Value::Null);
        let dir = gay_core::packs::mounted(&game, "letter").unwrap();
        assert_eq!(std::fs::read(dir.join("assets/hero.png")).unwrap(), b"\x89PNG");
        assert_eq!(gay_core::packs::asset_path(&game.join("assets"), "pack://letter/hero.png").unwrap(), dir.join("assets/hero.png"));
        // A replay: the answer alone mounts the kept copy.
        let other = home.join("other");
        answer_packs(&other, Vec::new(), &json!({"http": {"c": a}}));
        assert_eq!(gay_core::packs::mounted(&other, "letter"), Some(dir));
    }
}
