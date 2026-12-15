//! The check of an asset pack a game loads while it runs (`http` with
//! `"as" "pack"`): on the desktop src/packages/runtime_packs.rs mounts what passes,
//! in the browser web/engine/src/http.rs hands its files to the page
//! (web/engine.js). No IO here.

use crate::package;
use serde_json::{json, Map, Value};

/// A checked pack: its name, its files (no `.gay/`) and its hash (the same
/// as src/http.rs `CheckedPack`).
pub type Checked = (String, Vec<(String, Vec<u8>)>, String);

/// Check an `"as" "pack"` response (src/http.rs `PACK_CHECK`): a `.gay`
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

