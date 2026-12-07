//! The `blob` ask's `package` check: what a `.gay` (a package `gay-engine pkg pack`
//! wrote) holds, read in the host so its bytes never enter YS. A registry
//! app (packages/registry) checks an upload with it before keeping it.
//!
//! `{"blob" {"package" handle}}` (`package-check(handle)` in the prelude) answers `{"ok" true "name" "version"
//! "hash" "kind" "description" "engine" "requires" "files" "size"}`, or
//! `{"ok" false "error" why}`: not a `.gay`, files that don't match its
//! index, no plugin.yaml with a name and a whole version (1.2.0), or a
//! manifest `gay-engine pkg add` would refuse.

use crate::load::load;
use crate::load_archive::Files;
use crate::{package, plugin_manifest};
use serde_json::{json, Value as Json};

fn failed(e: impl std::fmt::Display) -> Json {
    json!({"ok": false, "error": e.to_string()})
}

/// What the `.gay` in `bytes` holds, as the ask answers.
pub fn check(bytes: &[u8]) -> Json {
    match read(bytes) {
        Ok(v) => v,
        Err(e) => failed(e),
    }
}

fn read(bytes: &[u8]) -> Result<Json, String> {
    if crate::load_archive::zip_comment(bytes).as_deref() != Some(package::GAY_COMMENT) {
        return Err("not a .gay package (make one with gay-engine pkg pack)".into());
    }
    let Files(files) = load::<Files>(bytes).map_err(|e| e.to_string())?;
    let size: usize = files.iter().map(|(_, b)| b.len()).sum();
    let (files, index) = package::split_meta(package::strip_top(files));
    let index = index.ok_or_else(|| format!("the package has no {}", package::INDEX))?;
    package::check_index(&index, &files)?;
    let raw = files.iter().find(|(p, _)| p == plugin_manifest::FILE).ok_or_else(|| format!("the package has no {}", plugin_manifest::FILE))?;
    let text = std::str::from_utf8(&raw.1).map_err(|_| format!("{}: not UTF-8 text", plugin_manifest::FILE))?;
    let raw = plugin_manifest::parse("(package)", text)?;
    let name = raw.get("name").and_then(Json::as_str).filter(|n| package::valid_name(n)).ok_or_else(|| format!("{} needs a name (letters, digits, -, _ and .)", plugin_manifest::FILE))?;
    let version = raw.get("version").and_then(Json::as_str).unwrap_or("");
    if package::Version::parse_full(version).is_none() {
        return Err(format!("{name}: version {version:?} should be major.minor.patch, such as 1.2.0"));
    }
    let (m, _) = plugin_manifest::check(name, &raw)?;
    let kind = m.get("kind").and_then(Json::as_str).unwrap_or("ys");
    if kind == plugin_manifest::ASSETS
        && let Some((p, _)) = files.iter().find(|(p, _)| p.ends_with(".ys"))
    {
        return Err(format!("{name} is kind: assets, which can't have code, but it has {p}"));
    }
    let requires: Vec<Json> = plugin_manifest::requires_of(plugin_manifest::FILE, raw.get("requires"))?
        .into_iter()
        .map(|(n, v)| match v {
            Some(v) => json!({"name": n, "version": v}),
            None => json!(n),
        })
        .collect();
    let text = |k: &str| raw.get(k).and_then(Json::as_str).map(str::to_string);
    Ok(json!({
        "ok": true,
        "name": name,
        "version": version,
        "hash": package::tree_hash(&files),
        "kind": kind,
        "description": text("description"),
        "engine": text("engine"),
        "requires": requires,
        "files": files.len(),
        "size": size,
    }))
}
