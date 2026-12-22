//! The check of an asset pack a game loads while it runs (`http` with
//! `"as" "pack"`): on the desktop crates/gay-packages/src/runtime_packs.rs mounts what passes,
//! in the browser web/engine/src/http.rs hands its files to the page
//! (web/engine.js). No IO here.

use crate::package;
use serde_json::{json, Map, Value};

/// A checked pack: its name, its files (no `.gay/`) and its hash (the same
/// as crates/gay-http `CheckedPack`).
pub type Checked = (String, Vec<(String, Vec<u8>)>, String);

/// Check an `"as" "pack"` response (crates/gay-http `HttpHooks::pack_check`): a `.gay`
/// whose files match its index, `kind: assets`, no `.ys`, and the hash the
/// game asked for. The answer: `{"ok" true "status" s "pack" name "hash" h
/// "files" [paths] "data" {path data}}`, with every `.yaml`/`.yml` file's
/// data.
pub fn check(name: String, want_hash: Option<String>, status: u16, bytes: Vec<u8>) -> Result<(Checked, Value), String> {
    if crate::load_archive::zip_comment(&bytes).as_deref() != Some(package::GAY_COMMENT) {
        return Err(format!("not a .gay package (no {:?} zip comment): pack one with gay pkg pack or the editor's cartridge tool", package::GAY_COMMENT));
    }
    let files = crate::load::load::<crate::load_archive::Files>(bytes.as_slice()).map_err(|e| e.to_string())?.0;
    let (files, index) = package::split_meta(package::strip_top(files));
    let index = index.ok_or_else(|| format!("no {}", package::INDEX))?;
    package::check_index(&index, &files)?;
    let manifest = files.iter().find(|(f, _)| f == crate::plugin_manifest::FILE).and_then(|(_, b)| std::str::from_utf8(b).ok());
    let kind = manifest.and_then(|t| crate::plugin_manifest::parse(&name, t).ok()).and_then(|m| m.get("kind").and_then(Value::as_str).map(str::to_string));
    if kind.as_deref() != Some(crate::plugin_manifest::ASSETS) {
        return Err(format!("not an asset pack: its {} should say kind: assets", crate::plugin_manifest::FILE));
    }
    if let Some((f, _)) = files.iter().find(|(f, _)| f.ends_with(".ys")) {
        return Err(format!("an asset pack holds no code, but it has {f}"));
    }
    let hash = package::tree_hash(&files);
    if let Some(want) = &want_hash
        && *want != hash
    {
        return Err(format!("its hash is {hash}, not {want}"));
    }
    let mut data = Map::new();
    for (f, b) in &files {
        if f.ends_with(".yaml") || f.ends_with(".yml") {
            let text = std::str::from_utf8(b).map_err(|_| format!("{f}: not UTF-8 text"))?;
            data.insert(f.clone(), crate::load::load::<crate::load::Yaml>(text).map(|y| y.0).map_err(|e| format!("{f}: {e:#}"))?);
        }
    }
    let paths: Vec<&str> = files.iter().map(|(f, _)| f.as_str()).collect();
    let answer = json!({"ok": true, "status": status, "pack": name, "hash": hash, "files": paths, "data": data});
    Ok(((name, files, hash), answer))
}


/// A checked game package (`"as" "pack" "game" true`) in memory, as the
/// browser keeps one (web/engine/src/http.rs): its files (no `.gay/`), its
/// hash, its `.gay/signature.json` if it has one, and the game's answer
/// without the signature's verdict yet (see [`verdict`]).
#[allow(dead_code)] // the browser's (the desktop streams to disk)
#[derive(Debug)]
pub struct Game {
    pub files: Vec<(String, Vec<u8>)>,
    pub hash: String,
    pub signature: Option<Vec<u8>>,
    pub answer: Value,
}

/// Check a game package's response: a `.gay` whose index says `kind:
/// game`, whose files match it, with the hash the game asked for. The
/// desktop checks the same as it streams one to disk
/// (crates/gay-packages/src/runtime_packs.rs keep_game).
#[allow(dead_code)] // the browser's
pub fn check_game(name: String, want_hash: Option<String>, status: u16, bytes: Vec<u8>) -> Result<Game, String> {
    if crate::load_archive::zip_comment(&bytes).as_deref() != Some(package::GAY_COMMENT) {
        return Err(format!("not a .gay package (no {:?} zip comment): pack one with gay bundle --out FILE.gay", package::GAY_COMMENT));
    }
    let size = bytes.len();
    let files = crate::load::load::<crate::load_archive::Files>(bytes.as_slice()).map_err(|e| e.to_string())?.0;
    check_game_files(name, want_hash, status, size, package::strip_top(files))
}

/// [`check_game`] for a package already unpacked: its files with the top
/// folder dropped, `.gay/` ones included (an update that fetched only what
/// changed has them this way, web/engine/src/delta.rs), and the package's
/// size in bytes.
#[allow(dead_code)] // the browser's
pub fn check_game_files(name: String, want_hash: Option<String>, status: u16, size: usize, files: Vec<(String, Vec<u8>)>) -> Result<Game, String> {
    if let Some((p, _)) = files.iter().find(|(p, _)| package::meta_lookalike(p)) {
        return Err(format!("{p}: a game package may not have a file that is {}/ to a disk that ignores case", package::META_DIR));
    }
    let signature = files.iter().find(|(p, _)| p == package::SIGNATURE).map(|(_, b)| b.clone());
    let (files, index) = package::split_meta(files);
    let index = index.ok_or_else(|| format!("no {}", package::INDEX))?;
    if package::index_kind(&index).as_deref() != Some(package::GAME_KIND) {
        return Err(format!("not a game package: its {} should say kind: game (a plugin or asset pack loads without \"game\" true)", package::INDEX));
    }
    package::check_index(&index, &files)?;
    let hash = package::tree_hash(&files);
    if let Some(want) = &want_hash
        && *want != hash
    {
        return Err(format!("its hash is {hash}, not {want}"));
    }
    let text = std::str::from_utf8(&index).map_err(|_| format!("{}: not UTF-8 text", package::INDEX))?;
    let preview = crate::load::load::<crate::load::Yaml>(text).map_err(|e| format!("{}: {e}", package::INDEX))?.0.get("game").cloned().unwrap_or(Value::Null);
    let answer = json!({"ok": true, "status": status, "pack": name, "hash": hash, "size": size, "files": files.len(), "game": preview});
    Ok(Game { files, hash, signature, answer })
}

/// A game package's `.gay/signature.json` (`bytes`) read: the signature,
/// or the verdict when it can't be read.
pub fn read_signature(bytes: &[u8]) -> Result<package::Signature, Value> {
    crate::load::load::<crate::load::Json>(bytes)
        .map_err(|e| format!("{}: {e}", package::SIGNATURE))
        .and_then(|v| package::signature_from(&v.0))
        .map_err(|why| json!({"verified": false, "why": why}))
}

/// The engine's verdict on a game package's signature `s` for files with
/// `hash`, given its owner's DID document (or why it couldn't be had):
/// `{"verified" true "did" .. "id" .. "version" .. "key" ..}` or
/// `{"verified" false "why" ..}`.
pub fn verdict(s: &package::Signature, hash: &str, doc: Result<Value, String>) -> Value {
    let claimed = |why: String| json!({"verified": false, "why": why, "did": s.did, "id": s.id, "version": s.version});
    let doc = match doc {
        Ok(d) => d,
        Err(why) => return claimed(why),
    };
    match package::verify_signature(s, Some(&s.id), Some(&s.version), hash, &doc) {
        Ok(key) => json!({"verified": true, "did": s.did, "id": s.id, "version": s.version, "key": key}),
        Err(why) => claimed(why),
    }
}

/// Where a `did:web:<domain>` signer's DID document is:
/// `https://<domain>/.well-known/did.json`.
pub fn did_url(did: &str) -> Result<String, String> {
    let domain = did.strip_prefix("did:web:").ok_or_else(|| format!("{did}: only did:web owners are checked"))?;
    crate::plugin_manifest::parse_id(&format!("{domain}/x")).map_err(|_| format!("{did}: not a did:web of a domain"))?;
    let d = domain.trim_end_matches('.').to_ascii_lowercase();
    let private = ["localhost", "local", "internal", "intranet", "lan", "home", "corp", "home.arpa", "localdomain"];
    if d.parse::<std::net::IpAddr>().is_ok() || !d.contains('.') || private.iter().any(|p| d == *p || d.ends_with(&format!(".{p}"))) {
        return Err(format!("{did}: not a public domain"));
    }
    Ok(format!("https://{domain}/.well-known/did.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn did_url_accepts_only_public_domains() {
        assert_eq!(did_url("did:web:example.org").unwrap(), "https://example.org/.well-known/did.json");
        for bad in ["did:web:127.0.0.1", "did:web:169.254.169.254", "did:web:localhost", "did:web:foo.local", "did:web:api.internal", "did:web:intranet"] {
            assert!(did_url(bad).is_err(), "{bad}");
        }
    }
}
