//! Making `.gay` packages from a plugin's folder or a game's files, and uploading a file.

use super::checks::manifest;
use super::fetch::read_tree;
use super::owner::signing_key;
use anyhow::{anyhow, bail, Context, Result};
use gay_formats::gay_file::{gay_archive, index_yaml};
use gay_formats::load_archive::safe_path;
use gay_formats::package::{self, Files};
use gay_formats::plugin_manifest;
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

/// The biggest file `{"op" "upload"}` sends.
const MAX_UPLOAD: u64 = 32 << 20;

/// `{"fs" "pkg" "op" "upload"}` (the editor only): POST a file of the game
/// folder to a server, with the API token kept for that server (`gay pkg
/// login <server>`, or `GAY_REGISTRY_TOKEN`) as `Authorization: Bearer`.
/// Keys: `file` (a path in the game folder), `server` (its top URL: https,
/// or http to this machine) and `path` (where on it, from `/`, a query
/// allowed). Answers `{"uploaded" {"status" n "ok" bool "body" data}}`, the
/// body as JSON when it is, else as text. The token never enters YS.
/// Nothing here knows what is sent: the cartridge plugin publishes with it.
pub(super) fn upload_file(game: &Path, r: &Value) -> Result<Value> {
    let s = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_string);
    let file = s("file").ok_or_else(|| anyhow!("upload: give file, a path in the game folder"))?;
    if !safe_path(&file) || file.starts_with(".gay/") {
        bail!("upload: file {file:?} isn't a path in the game folder");
    }
    let server = s("server").ok_or_else(|| anyhow!("upload: give server, the server's top URL"))?;
    let reg = crate::registry::Reg::parse(&server)?;
    let crate::registry::Reg::Http(base) = &reg else { bail!("upload: server {server:?} is not an http(s) URL") };
    let path = s("path").unwrap_or_else(|| "/".into());
    if !path.starts_with('/') || path.starts_with("//") || path.chars().any(|c| c.is_whitespace() || c.is_control()) {
        bail!("upload: path {path:?} should start with one / (such as /api/carts)");
    }
    let at = game.join(&file);
    let size = fs::metadata(&at).with_context(|| format!("upload: reading {file}"))?.len();
    if size > MAX_UPLOAD {
        bail!("upload: {file} is {} MB, more than {} MB", size >> 20, MAX_UPLOAD >> 20);
    }
    let bytes = fs::read(&at).with_context(|| format!("upload: reading {file}"))?;
    let token = crate::registry::upload_token(&reg)?;
    let (status, body) = crate::registry::upload(&format!("{base}{path}"), &token, &bytes)?;
    Ok(serde_json::json!({"uploaded": {"status": status, "ok": (200..300).contains(&status), "body": body}}))
}

/// The editor's `{"fs" "pkg" "op" "game"}`: the whole game as a game package,
/// as `gay bundle <game> --out FILE.gay` packs it (bundle.ignore applied), to
/// `out` (a `.gay` path in the game folder; the package leaves itself out).
/// Answers `{"packed" {"path" "name" "version" "files" "size" "hash"}}`. It
/// never signs: an editor plugin may be anyone's, and a signature says the
/// author vouches for the bytes, so signing stays `gay bundle --sign`.
pub(super) fn pack_game(game: &Path, r: &Value) -> Result<Value> {
    let out = r.get("out").and_then(Value::as_str).ok_or_else(|| anyhow!("game: give out, a .gay path in the game folder"))?;
    if !safe_path(out) || !out.ends_with(".gay") || out.starts_with(".gay/") {
        bail!("game: out must be a .gay path inside the game folder, not {out:?}");
    }
    let name = game.canonicalize().ok().and_then(|g| g.file_name().and_then(|n| n.to_str()).map(str::to_string)).unwrap_or_else(|| "game".into());
    let p = crate::bundle::game_package(game, &game.join(out), &name, false)?;
    Ok(serde_json::json!({"packed": {"path": out, "name": p.name, "version": p.version, "files": p.files, "size": p.size, "hash": p.hash}}))
}

/// The editor's `{"fs" "pkg" "op" "pack"}`: some of the game's files as an
/// asset pack (`kind: assets`, so no code), written into the game folder.
/// It knows nothing of what the files are for: the editor's cartridge
/// plugin (editor/plugins/cartridge) chooses them and its `cart.yaml`.
///
/// Keys: `name` (a package name), `version` (default 1.0.0),
/// `description`, `files` (game-relative paths, kept as they are), `add`
/// (`{path text}`: more files, written from text), `out` (a `.gay` path in
/// the game folder). Answers `{"packed" {"path" "name" "version" "files"
/// "size" "hash"}}`.
pub(super) fn pack_assets(game: &Path, r: &Value) -> Result<Value> {
    let s = |k: &str| r.get(k).and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty());
    let name = s("name").ok_or_else(|| anyhow!("pack: give the package's name"))?;
    if !package::valid_name(name) {
        bail!("pack: {name:?} is not a package name (letters, digits, -, _ and ., starting with a letter or digit)");
    }
    let version = s("version").unwrap_or("1.0.0");
    let out = s("out").ok_or_else(|| anyhow!("pack: give out, a .gay path in the game folder"))?;
    if !safe_path(out) || !out.ends_with(".gay") {
        bail!("pack: out must be a .gay path inside the game folder, not {out:?}");
    }
    let mut files: Files = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for p in r.get("files").and_then(Value::as_array).into_iter().flatten() {
        let p = p.as_str().ok_or_else(|| anyhow!("pack: files holds paths, not {p}"))?;
        if !safe_path(p) || p == plugin_manifest::FILE || p.starts_with(".gay/") {
            bail!("pack: {p:?} can't be packed (a path inside the game folder, not {} or .gay/)", plugin_manifest::FILE);
        }
        if seen.insert(p.to_string()) {
            let b = fs::read(game.join(p)).with_context(|| format!("pack: reading {p}"))?;
            files.push((p.to_string(), b));
        }
    }
    for (p, t) in r.get("add").and_then(Value::as_object).into_iter().flatten() {
        let t = t.as_str().ok_or_else(|| anyhow!("pack: add maps a path to its text"))?;
        if !safe_path(p) || p == plugin_manifest::FILE || p.starts_with(".gay/") || !seen.insert(p.clone()) {
            bail!("pack: can't add {p:?} (a new path, not {} or .gay/)", plugin_manifest::FILE);
        }
        files.push((p.clone(), t.as_bytes().to_vec()));
    }
    let q = |v: &str| gay_formats::yaml_out::to_yaml(&Value::String(v.to_string()));
    let mut manifest = format!("name: {name}\nversion: {}kind: {}\n", q(version), plugin_manifest::ASSETS);
    if let Some(d) = s("description") {
        manifest.push_str(&format!("description: {}", q(d)));
    }
    files.push((plugin_manifest::FILE.to_string(), manifest.into_bytes()));
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let count = files.len() - 1;
    let p = pack_files(files, Some(name), false)?;
    let at = game.join(out);
    if let Some(dir) = at.parent() {
        fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    }
    fs::write(&at, &p.bytes).with_context(|| format!("writing {out}"))?;
    Ok(serde_json::json!({"packed": {"path": out, "name": p.name, "version": p.version, "files": count, "size": p.bytes.len(), "hash": p.hash}}))
}

/// Pack a plugin's folder into a `.gay` file (a zip of `<name>-<version>/`
/// and its files) for others to `pkg add`. Checks the manifest first, as
/// `add` will.
pub(super) fn pack(dir: &Path, out: Option<&Path>, sign: bool, undocumented: crate::Undocumented) -> Result<()> {
    let p = pack_bytes(dir, sign)?;
    let top = format!("{}-{}", p.name, p.version);
    let top = if p.version.is_empty() { p.name.clone() } else { top };
    let out = out.map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from(format!("{top}.gay")));
    fs::write(&out, &p.bytes).with_context(|| format!("writing {}", out.display()))?;
    let v = if p.version.is_empty() { String::new() } else { format!(" {}", p.version) };
    println!("packed {}{v} into {} ({} files, hash {})", p.name, out.display(), p.files, p.hash);
    if p.no_manifest {
        eprintln!("warning: {} has no {}: add one with name and version so others can tell versions apart", p.name, plugin_manifest::FILE);
    }
    warn_undocumented(dir, &p.name, undocumented);
    Ok(())
}

/// A warning, not an error, when public definitions of the plugin in `dir`
/// have no doc comment: `gay doc` shows them with none (docs/doc-comments.md).
fn warn_undocumented(dir: &Path, name: &str, undocumented: crate::Undocumented) {
    let Ok(undoc) = undocumented(dir) else { return };
    if let Some(text) = undocumented_warning(name, &dir.display().to_string(), &undoc) {
        eprintln!("{text}");
    }
}

/// The warning for `undoc` ((file, line, name)), naming the first few.
pub(super) fn undocumented_warning(name: &str, dir: &str, undoc: &[(String, usize, String)]) -> Option<String> {
    if undoc.is_empty() {
        return None;
    }
    let names: Vec<&str> = undoc.iter().take(3).map(|(_, _, n)| n.as_str()).collect();
    let more = if undoc.len() > 3 { format!(" and {} more", undoc.len() - 3) } else { String::new() };
    let count = if undoc.len() == 1 { "1 public definition has".to_string() } else { format!("{} public definitions have", undoc.len()) };
    let dir = if dir.contains([' ', '\'', '"']) { format!("{dir:?}") } else { dir.to_string() };
    Some(format!(
        "warning: {name}: {count} no docs ({}{more}): `gay doc {dir} --no-prelude --missing` lists them (docs/doc-comments.md)",
        names.join(", ")
    ))
}

/// What `pkg pack` makes of a plugin folder, in memory.
struct PackedDir {
    name: String,
    /// "" without one.
    version: String,
    hash: String,
    bytes: Vec<u8>,
    files: usize,
    no_manifest: bool,
    requires: Vec<(String, Option<String>)>,
    engine: Option<String>,
    description: Option<String>,
    opens: Vec<String>,
}

/// `pkg publish`: pack the folder; the registry wants a name and a whole
/// version (1.2.0).
pub(super) fn pack_bytes_for_registry(dir: &Path, undocumented: crate::Undocumented) -> Result<crate::registry::Packed> {
    // A registry takes packages by full id, signed by their owner.
    let id = fs::read_to_string(dir.join(plugin_manifest::FILE))
        .ok()
        .and_then(|t| plugin_manifest::parse("(package)", &t).ok())
        .and_then(|m| m.get("id").and_then(Value::as_str).map(str::to_string));
    let Some(id) = id else {
        bail!("{}: publishing needs id: <your domain>/<name> in its {} (docs/plugins.md, \"Owners and signatures\")", dir.display(), plugin_manifest::FILE);
    };
    let p = pack_bytes(dir, true)?;
    if package::Version::parse_full(&p.version).is_none() {
        bail!("{}: version {:?} should be major.minor.patch, such as 1.2.0, to publish", p.name, p.version);
    }
    unprefixed_names(dir, &p.name)?;
    warn_undocumented(dir, &p.name, undocumented);
    Ok(crate::registry::Packed { name: id, version: p.version, hash: p.hash, bytes: p.bytes, requires: p.requires, engine: p.engine, description: p.description, opens: p.opens })
}

/// A published plugin's public names all take its prefix (docs/plugins.md,
/// "Names"; the lint's `plugin-prefix`, a warning in a game's own
/// plugins): the first that doesn't is the error.
fn unprefixed_names(dir: &Path, name: &str) -> Result<()> {
    let manifest = fs::read_to_string(dir.join(plugin_manifest::FILE)).unwrap_or_default();
    let v = plugin_manifest::parse(name, &manifest).map_err(|e| anyhow!("{e}"))?;
    let ok = plugin_manifest::prefix_of(plugin_manifest::FILE, name, v.get("prefix")).map_err(|e| anyhow!("{e}"))?;
    let mut files: Vec<PathBuf> = fs::read_dir(dir)?.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "ys")).collect();
    files.sort();
    for f in files {
        let text = fs::read_to_string(&f)?;
        for (line, _, n) in gay_ys_host::code::public_names(&text) {
            let low = n.to_ascii_lowercase();
            if !ok.iter().any(|p| low.starts_with(&format!("{p}/")) || low.starts_with(&format!("{p}-"))) {
                bail!(
                    "{}:{line}: {n} is public but doesn't start with {}/: every plugin shares one namespace, so a published one's public names take its prefix (rename it, make it private with defn-, or set prefix: in {})",
                    f.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default(),
                    ok[0],
                    plugin_manifest::FILE
                );
            }
        }
    }
    Ok(())
}

/// `.gay/signature.json` for the package `name` (manifest `m`): its id,
/// version and files' hash, signed with the owner's key.
pub fn signature_for(name: &str, m: Option<&Value>, version: Option<&str>, hash: &str) -> Result<String> {
    use ed25519_dalek::Signer;
    let id = m.and_then(|m| m.get("id")).and_then(Value::as_str).ok_or_else(|| anyhow!("{name}: signing needs id: <domain>/{name} in its {}", plugin_manifest::FILE))?;
    let version = version.ok_or_else(|| anyhow!("{name}: signing needs a version in its {}", plugin_manifest::FILE))?;
    let (domain, _) = plugin_manifest::parse_id(id).map_err(|e| anyhow!("{e}"))?;
    let key = signing_key(&domain)?;
    let did = package::did_of(&domain);
    let sig = key.sign(&package::signed_message(id, version, hash)).to_bytes().to_vec();
    let s = package::Signature { id: id.to_string(), version: version.to_string(), hash: hash.to_string(), key: format!("{did}#{}", package::KEY_FRAGMENT), did, sig };
    Ok(s.text())
}

/// The folder `dir` as a `.gay`; `sign`: with `.gay/signature.json`,
/// signed with its owner's key (plugin.yaml `id:` names the owner).
fn pack_bytes(dir: &Path, sign: bool) -> Result<PackedDir> {
    if !dir.is_dir() {
        bail!("{}: no such folder", dir.display());
    }
    // An old index in the folder is not packed: a new one is written.
    let (files, _) = package::split_meta(read_tree(dir)?);
    let hint = fs::canonicalize(dir).ok().and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned()));
    pack_files(files, hint.as_deref(), sign)
}

/// `files` (a package's, without `.gay/`) as a `.gay`, checked as
/// [`pack_bytes`] checks a folder; `hint`: its name when its manifest has
/// none.
fn pack_files(files: Files, hint: Option<&str>, sign: bool) -> Result<PackedDir> {
    let (name, m) = manifest(&files, hint, None)?;
    let version = m.as_ref().and_then(|m| m.get("version")).and_then(Value::as_str).map(str::to_string);
    let top = match &version {
        Some(v) => format!("{name}-{v}"),
        None => name.clone(),
    };
    if !top.chars().all(|c| c.is_ascii_alphanumeric() || "-_.+".contains(c)) {
        bail!("{name}: version {:?} can't be part of a file name: use letters, digits, . - and _", version.unwrap_or_default());
    }
    let kind = m.as_ref().and_then(|m| m["kind"].as_str());
    let index = index_yaml(&package::index(&name, version.as_deref(), kind, &files));
    let signature = if sign { signature_for(&name, m.as_ref(), version.as_deref(), &package::tree_hash(&files))? } else { String::new() };
    let bytes = gay_archive(&top, &files, &index, sign.then_some(signature.as_str()))?;
    // What requires gives with versions (the checked manifest keeps only names).
    let raw = files.iter().find(|(p, _)| p == plugin_manifest::FILE).and_then(|(_, b)| std::str::from_utf8(b).ok()).and_then(|t| plugin_manifest::parse("(package)", t).ok());
    let requires = match &raw {
        Some(r) => plugin_manifest::requires_with_ids(plugin_manifest::FILE, r.get("requires")).map_err(|e| anyhow!("{e}"))?.into_iter().map(|(n, v, id)| (id.unwrap_or(n), v)).collect(),
        None => Vec::new(),
    };
    let text = |k: &str| raw.as_ref().and_then(|r| r.get(k)).and_then(Value::as_str).map(str::to_string);
    Ok(PackedDir {
        hash: package::tree_hash(&files),
        files: files.len(),
        no_manifest: m.is_none(),
        engine: text("engine"),
        description: text("description"),
        opens: plugin_manifest::opens_of(plugin_manifest::FILE, raw.as_ref().and_then(|r| r.get("opens"))).map_err(|e| anyhow!("{e}"))?,
        name,
        version: version.unwrap_or_default(),
        bytes,
        requires,
    })
}
