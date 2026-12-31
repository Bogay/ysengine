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
//! when it is up to [`TOP_YAML_MAX`] bytes, until they are [`ALL_YAML_MAX`]
//! together. Nothing else of a file enters YS.
//!
//! The answer also has `"id"` (plugin.yaml `id:`, `<domain>/<name>`, or nil),
//! `"owner"` (that domain) and `"signed"`: nil, or `{"did" "key"}` from its
//! `.gay/signature.json`, read but not yet checked. With `"did-document"`
//! (the owner's, which the app fetched), the signature is checked against
//! it, as `gay pkg add` does: one that doesn't fit is `{"ok" false}`,
//! one that does gives `"signed" {"did" "key" "verified" true "multibase"}`.
//!
//! A game package (`gay bundle --out FILE.gay`, index `kind: game`) has no
//! plugin.yaml: its answer is `"kind" "game"` with the index's `name` and
//! `version`, and `"game"`, the index's preview (id, title, about, version,
//! engine, requires), which anyone could have edited. Its `"id"` is the
//! signature's when it is signed (the signature binds that id to these
//! files), else the preview's.
//!
//! What a registry or a shelf writes down of a package is short, or the package
//! is refused: see the `_MAX`s below.

use crate::load::{bounded_yaml, load};
use crate::load_archive::Files;
use crate::{package, plugin_manifest};
use serde_json::{json, Value as Json};

/// The biggest top-level YAML file whose data the answer carries.
pub const TOP_YAML_MAX: usize = 64 * 1024;
/// The most bytes of those files together. The ones after it are left out.
pub const ALL_YAML_MAX: usize = 256 * 1024;
/// The biggest index: 10,000 files (load_archive::MAX_FILES) with paths of ordinary length.
pub const INDEX_MAX: usize = 2 << 20;
/// The biggest plugin.yaml, signature and preview of a game.
pub const MANIFEST_MAX: usize = 64 * 1024;
/// The longest id, a domain of 253 and a name of 64 with the `/`.
const ID_MAX: usize = 318;
/// The longest `version` and `engine`.
const VERSION_MAX: usize = 64;
/// The most bytes of `requires`, as JSON.
const REQUIRES_MAX: usize = 16 * 1024;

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

/// An error when `len`, the bytes of `what`, is over `max`.
fn at_most(what: &str, len: usize, max: usize) -> Result<(), String> {
    if len > max { Err(format!("{what} is {len} bytes, and may be {max}")) } else { Ok(()) }
}

/// The answer, unless what an app writes down of it is too long.
fn short(answer: Json) -> Result<Json, String> {
    for (k, max) in [("id", ID_MAX), ("version", VERSION_MAX), ("engine", VERSION_MAX)] {
        at_most(k, answer.get(k).and_then(Json::as_str).map_or(0, str::len), max)?;
    }
    at_most("requires", answer.get("requires").map_or(0, |r| r.to_string().len()), REQUIRES_MAX)?;
    Ok(answer)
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
    at_most(package::INDEX, index.len(), INDEX_MAX)?;
    at_most(package::SIGNATURE, sig_bytes.as_ref().map_or(0, Vec::len), MANIFEST_MAX)?;
    package::check_index(&index, &files)?;
    if package::index_kind(&index).as_deref() == Some(package::GAME_KIND) {
        return read_game(&index, &files, sig_bytes.as_deref(), size, did);
    }
    let raw = files.iter().find(|(p, _)| p == plugin_manifest::FILE).ok_or_else(|| format!("the package has no {}", plugin_manifest::FILE))?;
    at_most(plugin_manifest::FILE, raw.1.len(), MANIFEST_MAX)?;
    let text = std::str::from_utf8(&raw.1).map_err(|_| format!("{}: not UTF-8 text", plugin_manifest::FILE))?;
    bounded_yaml(text).map_err(|e| format!("{}: {e}", plugin_manifest::FILE))?;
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
    let mut room = ALL_YAML_MAX;
    for (p, b) in &files {
        let top = !p.contains('/') && p != plugin_manifest::FILE && (p.ends_with(".yaml") || p.ends_with(".yml"));
        if top && b.len() <= TOP_YAML_MAX.min(room) {
            room -= b.len();
            let t = std::str::from_utf8(b).map_err(|_| format!("{p}: not UTF-8 text"))?;
            yaml.insert(p.clone(), bounded_yaml(t).map_err(|e| format!("{p}: {e}"))?);
        }
    }
    let paths: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
    short(json!({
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

/// [`read`] for a game package: the index's preview, and the signature's
/// id when there is one.
fn read_game(index: &[u8], files: &[(String, Vec<u8>)], sig: Option<&[u8]>, size: usize, did: Option<&Json>) -> Result<Json, String> {
    let text = std::str::from_utf8(index).map_err(|_| format!("{}: not UTF-8 text", package::INDEX))?;
    let ix = bounded_yaml(text).map_err(|e| format!("{}: {e}", package::INDEX))?;
    let name = ix.get("name").and_then(Json::as_str).filter(|n| package::valid_name(n)).ok_or_else(|| format!("{} needs a name", package::INDEX))?;
    let preview = ix.get("game").cloned().unwrap_or(Json::Null);
    at_most("the index's game", preview.to_string().len(), MANIFEST_MAX)?;
    let version = ix.get("version").and_then(Json::as_str).or_else(|| preview.get("version").and_then(Json::as_str));
    let hash = package::tree_hash(files);
    let (signed, signed_id, signed_version) = match sig {
        None if did.is_some() => return Err(format!("{name} is not signed (pack it with gay bundle --out FILE.gay --sign)")),
        None => (Json::Null, None, version.map(str::to_string)),
        Some(b) => {
            let crate::load::Json(v) = load::<crate::load::Json>(b).map_err(|e| format!("{}: {e}", package::SIGNATURE))?;
            let s = package::signature_from(&v)?;
            if s.hash != hash {
                return Err(format!("its signature is for files {}, not these ({hash})", s.hash));
            }
            let (_, sig_name) = package::parse_id(&s.id)?;
            if sig_name != name {
                return Err(format!("{} names {name:?}, but {} signs {sig_name:?}", package::INDEX, package::SIGNATURE));
            }
            if let Some(v) = version
                && v != s.version
            {
                return Err(format!("{} names version {v:?}, but {} signs {:?}", package::INDEX, package::SIGNATURE, s.version));
            }
            let signed = match did {
                None => json!({"did": s.did, "key": s.key}),
                Some(doc) => {
                    let mb = package::verify_signature(&s, Some(&s.id), Some(&s.version), &hash, doc)?;
                    json!({"did": s.did, "key": s.key, "verified": true, "multibase": mb})
                }
            };
            (signed, Some(s.id), Some(s.version))
        }
    };
    let id = signed_id.or_else(|| preview.get("id").and_then(Json::as_str).map(str::to_string));
    let owner = id.as_deref().and_then(|i| package::parse_id(i).ok()).map(|(d, _)| d);
    let text = |k: &str| preview.get(k).and_then(Json::as_str).map(str::to_string);
    let paths: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
    short(json!({
        "ok": true,
        "name": name,
        "version": signed_version,
        "hash": hash,
        "id": id,
        "owner": owner,
        "signed": signed,
        "kind": package::GAME_KIND,
        "game": preview,
        "description": text("about"),
        "engine": text("engine"),
        "requires": preview.get("requires").cloned().unwrap_or(json!([])),
        "files": files.len(),
        "paths": paths,
        "yaml": {},
        "size": size,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_game_index_must_match_signature() {
        use ed25519_dalek::Signer;
        let files = vec![("main.ys".to_string(), b"!ys-0\n".to_vec())];
        let hash = package::tree_hash(&files);
        let sk = ed25519_dalek::SigningKey::from_bytes(&[7u8; 32]);
        let pk = sk.verifying_key().to_bytes();
        let did = "did:web:example.org";
        let key_id = format!("{did}#gay-1");
        let msg = package::signed_message("example.org/hop", "1.0.0", &hash);
        let sig = base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, sk.sign(&msg).to_bytes());
        let sig_json = json!({"format": 1, "id": "example.org/hop", "version": "1.0.0", "hash": hash, "did": did, "key": key_id, "sig": sig}).to_string();
        let doc = package::did_document("example.org", &pk);

        // Matching name and version succeeds.
        let good = "name: hop\nversion: \"1.0.0\"\ngame: {title: Hop}\n";
        let ok = read_game(good.as_bytes(), &files, Some(sig_json.as_bytes()), 6, Some(&doc)).unwrap();
        assert_eq!(ok["version"], "1.0.0");
        assert_eq!(ok["signed"]["verified"], true);

        // Tampered name is rejected.
        let bad_name = "name: evil\nversion: \"1.0.0\"\ngame: {title: Evil}\n";
        assert!(read_game(bad_name.as_bytes(), &files, Some(sig_json.as_bytes()), 6, Some(&doc)).unwrap_err().contains("signs"));

        // Tampered version is rejected.
        let bad_ver = "name: hop\nversion: \"9.9.9\"\ngame: {title: Hop}\n";
        assert!(read_game(bad_ver.as_bytes(), &files, Some(sig_json.as_bytes()), 6, Some(&doc)).unwrap_err().contains("signs"));
    }

    #[test]
    fn what_an_app_writes_down_is_short() {
        let files = vec![("main.ys".to_string(), b"!ys-0\n".to_vec())];
        let index = |k: &str, v: &str| format!("name: hop\ngame: {{title: Hop, {k}: {v}}}\n");
        let ask = |text: &str| read_game(text.as_bytes(), &files, None, 6, None);
        for (k, max) in [("id", ID_MAX), ("version", VERSION_MAX), ("engine", VERSION_MAX)] {
            assert_eq!(ask(&index(k, &"a".repeat(max))).unwrap()[k].as_str().map(str::len), Some(max));
            assert!(ask(&index(k, &"a".repeat(max + 1))).unwrap_err().starts_with(k), "{k}");
        }
        assert!(ask(&index("requires", "[trail, 'table']")).is_ok());
        assert!(ask(&index("requires", &format!("[{}]", "a".repeat(REQUIRES_MAX)))).unwrap_err().starts_with("requires"));
        assert!(ask(&index("about", &"a".repeat(MANIFEST_MAX))).unwrap_err().contains("game"));
    }
}
