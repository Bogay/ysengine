//! The `blob` ask's `package` check: what a `.gay` (a package `gay pkg pack`
//! wrote) holds, read in the host so its bytes never enter YS. A registry
//! app (plugins/registry) checks an upload with it before keeping it.
//!
//! `{"blob" {"package" handle}}` (`package-check(handle)` in the prelude) answers `{"ok" true "name" "version"
//! "hash" "kind" "description" "engine" "requires" "files" "size"}`, or
//! `{"ok" false "error" why}`: not a `.gay`, files that don't match its
//! index, no plugin.yaml with a name and a whole version (1.2.0), or a
//! manifest `gay pkg add` would refuse.
//!
//! It also has `"paths"`, the package's files (its `.gay/` ones left out),
//! and `"yaml"`, `{path data}` of each YAML file at its top beside
//! plugin.yaml (`cart.yaml`, say: what kind of asset pack it is), read
//! when it is up to [`TOP_YAML_MAX`] bytes. Nothing else of a file enters YS.
//!
//! The answer also has `"id"` (plugin.yaml `id:`, `<domain>/<name>`, or nil),
//! `"owner"` (that domain) and `"signed"`: nil, or `{"did" "key"}` from its
//! `.gay/signature.json`, read but not yet checked. With `"did-document"`
//! (the owner's, which the app fetched), the signature is checked against
//! it, as `gay pkg add` does: one that doesn't fit is `{"ok" false}`,
//! one that does gives `"signed" {"did" "key" "verified" true "multibase"}`.

use crate::load::load;
use crate::load_archive::Files;
use crate::{package, plugin_manifest};
use serde_json::{json, Value as Json};

/// The biggest top-level YAML file whose data the answer carries.
pub const TOP_YAML_MAX: usize = 64 * 1024;

fn failed(e: impl std::fmt::Display) -> Json {
    json!({"ok": false, "error": e.to_string()})
}

/// What the `.gay` in `bytes` holds, as the ask answers; `did`: the
/// owner's DID document, to check its signature with.
pub fn check(bytes: &[u8], did: Option<&Json>) -> Json {
    match read(bytes, did) {
        Ok(v) => v,
        Err(e) => failed(e),
    }
}

fn read(bytes: &[u8], did: Option<&Json>) -> Result<Json, String> {
    if crate::load_archive::zip_comment(bytes).as_deref() != Some(package::GAY_COMMENT) {
        return Err("not a .gay package (make one with gay pkg pack)".into());
    }
    let Files(files) = load::<Files>(bytes).map_err(|e| e.to_string())?;
    let size: usize = files.iter().map(|(_, b)| b.len()).sum();
    let files = package::strip_top(files);
    let sig_bytes = files.iter().find(|(p, _)| p == package::SIGNATURE).map(|(_, b)| b.clone());
    let (files, index) = package::split_meta(files);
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
    let requires: Vec<Json> = plugin_manifest::requires_with_ids(plugin_manifest::FILE, raw.get("requires"))?
        .into_iter()
        .map(|(n, v, id)| match v {
            Some(v) => json!({"name": id.unwrap_or(n), "version": v}),
            None => json!(id.unwrap_or(n)),
        })
        .collect();
    let id = m.get("id").and_then(Json::as_str).map(str::to_string);
    let owner = id.as_deref().and_then(|i| package::parse_id(i).ok()).map(|(d, _)| d);
    let hash = package::tree_hash(&files);
    let signed = match &sig_bytes {
        None => Json::Null,
        Some(b) => {
            let crate::load::Json(v) = load::<crate::load::Json>(&b[..]).map_err(|e| format!("{}: {e}", package::SIGNATURE))?;
            let s = package::signature_from(&v)?;
            match did {
                None => json!({"did": s.did, "key": s.key}),
                Some(doc) => {
                    let mb = package::verify_signature(&s, id.as_deref(), Some(version), &hash, doc)?;
                    json!({"did": s.did, "key": s.key, "verified": true, "multibase": mb})
                }
            }
        }
    };
    if did.is_some() && sig_bytes.is_none() {
        return Err(format!("{name} is not signed (pack it with gay pkg pack --sign, or pkg publish)"));
    }
    let text = |k: &str| raw.get(k).and_then(Json::as_str).map(str::to_string);
    let mut yaml = serde_json::Map::new();
    for (p, b) in &files {
        let top = !p.contains('/') && p != plugin_manifest::FILE && (p.ends_with(".yaml") || p.ends_with(".yml"));
        if top && b.len() <= TOP_YAML_MAX {
            let t = std::str::from_utf8(b).map_err(|_| format!("{p}: not UTF-8 text"))?;
            let crate::load::Yaml(v) = load::<crate::load::Yaml>(t).map_err(|e| format!("{p}: {e}"))?;
            yaml.insert(p.clone(), v);
        }
    }
    let paths: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
    Ok(json!({
        "ok": true,
        "name": name,
        "version": version,
        "hash": hash,
        "id": id,
        "owner": owner,
        "signed": signed,
        "kind": kind,
        "description": text("description"),
        "engine": text("engine"),
        "requires": requires,
        "files": files.len(),
        "paths": paths,
        "yaml": yaml,
        "size": size,
    }))
}
