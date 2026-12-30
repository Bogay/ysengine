//! `gay pkg`: get plugins from somewhere, pin them, check them.
//!
//! ```text
//!   gay pkg add <game-dir> <source> [--name N] [--subdir DIR] [--hash sha256-...] [--force]
//!   gay pkg update <game-dir> [NAME...] [--force] [--accept] [--fix-addresses]
//!   gay pkg install <game-dir>
//!   gay pkg verify <game-dir>
//!   gay pkg list <game-dir>
//!   gay pkg remove <game-dir> <NAME>
//!   gay pkg pack <plugin-dir> [--out FILE.gay] [--sign]
//!   gay pkg key new|show <domain> [--force]  (the signing key; show: the did.json to publish)
//!   gay pkg show <source> [--subdir DIR]
//!   gay pkg search <words> [--registry URL]
//!   gay pkg publish <plugin-dir> [--registry URL]
//!   gay pkg login <registry>         (the API token on stdin)
//!   gay pkg yank <owner>/<name>@<version> [--undo] [--registry URL]
//! ```
//!
//! `--editor` in place of the game folder works on the editor's own
//! plugins, which every `gay edit` loads ([`editor_root`]).
//!
//! A package is copied into `plugins/<name>/` and recorded in
//! `plugins.lock` (crates/gay-formats/src/package.rs): nothing is fetched while a game runs.
//! Sources are `github:owner/repo@tag` (a GitHub release's `.gay` file),
//! `reg:name@range` from a registry (src/registry.rs), `git+https://host/repo#ref`
//! (git runs, so any host and your own credentials work), an `https://`
//! `.gay`, `.zip` or `.tgz`, or a folder. No
//! package code runs while installing: there are no install or build
//! scripts.

pub(crate) use gay_formats::gay_file::{gay_archive, index_yaml};
use gay_formats::load_archive::safe_path;
use gay_formats::package::{self, parse_source, Entry, Files, Lock, Source, LOCK_FILE};
use gay_formats::plugin_manifest;
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

mod checks;
mod editor;
mod fetch;
mod owner;
mod pack;
use checks::{add_deps, changed, manifest, manifest_id, needs_no_folder, raw_requires, turn_on};
pub use editor::{answer, offers};
pub use fetch::{agent, agent_within, check_https, read_tree};
use fetch::{fetch, fetch_all, resolved_source, write_package, Fetched};
pub use owner::{did_document, did_document_within};
pub(crate) use owner::signing_key;
use owner::{key_cmd, owner_extra, owner_of, same_owner, with_owner, yank_signature, OWNER_KEYS};
pub use pack::signature_for;
use pack::{pack, pack_bytes_for_registry};

const USAGE: &str = "usage:
  gay pkg add <game-dir> <source> [--name N] [--subdir DIR] [--hash sha256-...] [--force] [--registry URL]
  gay pkg update <game-dir> [NAME...] [--force] [--accept] [--fix-addresses]
  gay pkg install <game-dir>
  gay pkg verify <game-dir>
  gay pkg list <game-dir>
  gay pkg remove <game-dir> <NAME>
  gay pkg allow --editor [NAME] [--read GLOB]... [--write GLOB]... [--none] [--reset]
                                                   (the files an editor plugin may touch; --reset: what its plugin.yaml wants)
  gay pkg pack <plugin-dir> [--out FILE.gay] [--sign] (--sign: .gay/signature.json, signed by the id:'s owner)
  gay pkg key new|show <domain> [--force]          (the did:web signing key, in the OS keychain or GAY_SIGNING_KEY;
                                                           show: the did.json to put at https://<domain>/.well-known/did.json)
  gay pkg show <source> [--subdir DIR]
  gay pkg search <words> [--registry URL]
  gay pkg publish <plugin-dir> [--registry URL]    (token: pkg login, or GAY_REGISTRY_TOKEN)
  gay pkg index <registry-dir>                     (writes a folder registry's index.json again)
  gay pkg login <registry>                         (reads the API token from standard input)
  gay pkg yank <owner>/<name>@<version> [--undo] [--registry URL]   (signed with the owner's key; --undo puts it back)
--editor in place of <game-dir>: the editor's own plugins, which every gay edit loads
sources: github:owner/repo@tag (a GitHub release's .gay file; no @tag: the newest release),
         reg:name@^1.2 from a registry (--registry, GAY_REGISTRY or plugins.yaml registry:),
         git+https://host/repo#tag-branch-or-commit, git+ssh://..., git+file://...,
         https://host/file.gay, .zip or .tgz, path:DIR, a folder or a .gay file";

/// `gay pkg`; `undocumented` is the doc-comment check `pack` and `publish` warn with.
pub fn run(mut args: impl Iterator<Item = String>, undocumented: crate::Undocumented) -> Result<()> {
    let cmd = args.next().ok_or_else(|| anyhow!("{USAGE}"))?;
    let mut pos = Vec::new();
    let mut name = None;
    let mut subdir = None;
    let mut hash = None;
    let mut force = false;
    let mut accept = crate::update_asks::Accept::Ask;
    let mut fix = false;
    let mut out = None;
    let mut editor = false;
    let mut registry = None;
    let mut sign = false;
    let mut undo = false;
    let mut files: Option<gay_formats::plugin_wants::Files> = None;
    let mut reset = false;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--registry" => registry = Some(args.next().ok_or_else(|| anyhow!("--registry needs a URL or folder"))?),
            "--editor" => editor = true,
            "--out" => out = Some(PathBuf::from(args.next().ok_or_else(|| anyhow!("--out needs a file"))?)),
            "--name" => name = Some(args.next().ok_or_else(|| anyhow!("--name needs a name"))?),
            "--subdir" => subdir = Some(args.next().ok_or_else(|| anyhow!("--subdir needs a folder"))?),
            "--hash" => hash = Some(args.next().ok_or_else(|| anyhow!("--hash needs sha256-..."))?),
            "--force" => force = true,
            "--accept" => accept = crate::update_asks::Accept::Yes,
            "--sign" => sign = true,
            "--undo" => undo = true,
            "--read" => files.get_or_insert_default().read.push(args.next().ok_or_else(|| anyhow!("--read needs a pattern, like data/**"))?),
            "--write" => files.get_or_insert_default().write.push(args.next().ok_or_else(|| anyhow!("--write needs a pattern, like assets/**"))?),
            "--none" => {
                files.get_or_insert_default();
            }
            "--reset" => reset = true,
            "--fix-addresses" => fix = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            s if s.starts_with("--") => bail!("pkg: unknown option {s}\n{USAGE}"),
            _ => pos.push(a),
        }
    }
    if cmd != "allow" && (files.is_some() || reset) {
        bail!("pkg {cmd}: --read, --write, --none and --reset are for pkg allow");
    }
    if cmd == "allow" {
        if !editor {
            bail!("pkg allow: only the editor's plugins have a list of files: give --editor\n{USAGE}");
        }
        let root = editor_root().ok_or_else(|| anyhow!("pkg --editor: no user data folder (HOME is not set)"))?;
        return crate::editor_allow::cmd(&root, &pos, files, reset);
    }
    if cmd == "pack" {
        let [dir] = &pos[..] else { bail!("pkg pack: give the plugin's folder\n{USAGE}") };
        return pack(Path::new(dir), out.as_deref(), sign, undocumented);
    }
    if cmd == "key" {
        return key_cmd(&pos, force);
    }
    if cmd == "search" {
        if pos.is_empty() {
            bail!("pkg search: give words to look for\n{USAGE}");
        }
        let reg = crate::registry::choose(registry.as_deref(), Some(Path::new(".")))?;
        return crate::registry::search_cmd(&pos, &reg);
    }
    if cmd == "index" {
        return crate::registry::index_cmd(&pos);
    }
    if cmd == "publish" {
        let [dir] = &pos[..] else { bail!("pkg publish: give the plugin's folder\n{USAGE}") };
        let reg = crate::registry::choose(registry.as_deref(), None)?;
        let packed = pack_bytes_for_registry(Path::new(dir), undocumented)?;
        let token = match &reg {
            crate::registry::Reg::Http(_) => Some(crate::registry::token(&reg)?),
            crate::registry::Reg::Folder(_) => None,
        };
        println!("{}", crate::registry::publish(&reg, &packed, token.as_deref())?);
        return Ok(());
    }
    if cmd == "yank" {
        let [what] = &pos[..] else { bail!("pkg yank: give <owner>/<name>@<version>\n{USAGE}") };
        let (id, version) = what.split_once('@').ok_or_else(|| anyhow!("pkg yank: give <owner>/<name>@<version>, such as bogay.dev/trail@1.2.0"))?;
        let (domain, _) = package::parse_id(id).map_err(|e| anyhow!("{e}"))?;
        let reg = crate::registry::choose(registry.as_deref(), None)?;
        let signed = match &reg {
            crate::registry::Reg::Http(_) => Some((crate::registry::token(&reg)?, yank_signature(&domain, id, version, !undo)?)),
            crate::registry::Reg::Folder(_) => None,
        };
        println!("{}", crate::registry::yank(&reg, id, version, !undo, signed)?);
        return Ok(());
    }
    if cmd == "login" {
        let [r] = &pos[..] else { bail!("pkg login: give the registry's URL\n{USAGE}") };
        let reg = crate::registry::Reg::parse(r)?;
        let mut line = String::new();
        std::io::stdin().read_line(&mut line)?;
        crate::registry::login(&reg, &line)?;
        println!("kept the API token for {} in the OS keychain", reg.text());
        return Ok(());
    }
    if cmd == "show" {
        let [src] = &pos[..] else { bail!("pkg show: give one source, such as a .gay file\n{USAGE}") };
        return show(src, &subdir.unwrap_or_default());
    }
    let (game, rest) = if editor {
        let root = editor_root().ok_or_else(|| anyhow!("pkg --editor: no user data folder (HOME is not set)"))?;
        fs::create_dir_all(root.join("plugins")).with_context(|| format!("making {}", root.join("plugins").display()))?;
        println!("editor plugins: {}", root.join("plugins").display());
        (root, &pos[..])
    } else {
        let game = PathBuf::from(pos.first().ok_or_else(|| anyhow!("pkg {cmd}: which game folder? (or --editor)\n{USAGE}"))?);
        if !game.join("main.ys").is_file() {
            bail!("{}: not a game folder (no main.ys)", game.display());
        }
        (game, &pos[1..])
    };
    match cmd.as_str() {
        "add" => {
            let [src] = rest else { bail!("pkg add: give one source\n{USAGE}") };
            if editor && let Some(o) = editor::Official::get()?.named(src) {
                if name.is_some() || subdir.is_some() || hash.is_some() || registry.is_some() {
                    bail!("pkg add --editor {src}: an official plugin takes no --name, --subdir, --hash or --registry; give its source for those");
                }
                return o.install(&game, force);
            }
            add(&game, src, Opts { name, subdir, hash, force, registry })
        }
        "update" => {
            if editor {
                editor::Official::get()?.update(&game, rest, force)?;
            }
            update(&game, rest, force, accept)?;
            if fix {
                fix_addresses(&game, rest)?;
            }
            Ok(())
        }
        "install" => install(&game),
        "verify" => verify(&game),
        "list" => list(&game),
        "remove" => {
            let [n] = rest else { bail!("pkg remove: give one package name\n{USAGE}") };
            remove(&game, n)
        }
        other => bail!("pkg: unknown command {other}\n{USAGE}"),
    }
}

/// The editor's own folder in the user's data folder (`<data>/GAY Engine
/// editor`, beside its saves): `plugins/` there holds editor plugins that
/// every `gay edit` loads, with their `plugins.lock`.
pub fn editor_root() -> Option<PathBuf> {
    gay_core::save::user_dir(EDITOR_DATA)?.parent().map(Path::to_path_buf)
}

/// The name of the editor's data folder (src/app/ `editor_saves`).
pub const EDITOR_DATA: &str = "GAY Engine editor";

/// The game's packages and plugins as data, for the editor's Packages tool:
/// each one's name, version, description, licence, where it came from and
/// its state: "ok", "changed" (edited since it was installed), "missing"
/// (in the lock, no folder) or "local" (a folder pkg didn't install).
pub fn packages_json(game: &Path) -> Result<Value> {
    let lock = read_lock(game)?;
    let mut names: Vec<String> = match fs::read_dir(game.join("plugins")) {
        Ok(rd) => rd.filter_map(|e| e.ok()).filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
        Err(_) => vec![],
    };
    names.extend(lock.packages.keys().filter(|k| !names.contains(k)).cloned().collect::<Vec<_>>());
    names.sort();
    let mut out = Vec::new();
    for name in names {
        let m = fs::read_to_string(game.join("plugins").join(&name).join(plugin_manifest::FILE))
            .ok()
            .and_then(|t| plugin_manifest::parse(&name, &t).ok());
        let field = |k: &str| m.as_ref().and_then(|m| m.get(k)).and_then(Value::as_str).map(str::to_string);
        let mut v = serde_json::json!({
            "name": name,
            "version": field("version"),
            "description": field("description"),
            "license": field("license"),
            "license_file": field("license_file"),
        });
        match lock.packages.get(&name) {
            None => v["state"] = "local".into(),
            Some(e) => {
                v["state"] = match changed(game, &name, e)? {
                    None => "missing",
                    Some(true) => "changed",
                    Some(false) => "ok",
                }
                .into();
                v["source"] = e.source.clone().into();
                v["resolved"] = e.resolved.clone().into();
                if v["version"].is_null() {
                    v["version"] = e.version.clone().into();
                }
            }
        }
        out.push(v);
    }
    Ok(Value::Array(out))
}

struct Opts {
    name: Option<String>,
    subdir: Option<String>,
    hash: Option<String>,
    force: bool,
    /// --registry, for a `reg:` source.
    registry: Option<String>,
}

//------------------------------------------------------------------ the lock

fn read_lock(game: &Path) -> Result<Lock> {
    match fs::read_to_string(game.join(LOCK_FILE)) {
        Ok(t) => package::parse_lock(&t).map_err(|e| anyhow!("{e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Lock::default()),
        Err(e) => Err(e).with_context(|| format!("reading {LOCK_FILE}")),
    }
}

fn write_lock(game: &Path, lock: &Lock) -> Result<()> {
    let p = game.join(LOCK_FILE);
    if lock.packages.is_empty() {
        return match fs::remove_file(&p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        };
    }
    fs::write(&p, lock.text()).with_context(|| format!("writing {}", p.display()))
}

//------------------------------------------------------------- the commands

fn add(game: &Path, src_text: &str, o: Opts) -> Result<()> {
    let mut src = parse_source(src_text).map_err(|e| anyhow!("{e}"))?;
    if let Source::Registry { name: id, range } = &src {
        let name = package::short_name(id);
        if o.subdir.is_some() || o.name.as_ref().is_some_and(|n| n != name) {
            bail!("{src_text}: a registry package has its own name and no --subdir");
        }
        let reg = crate::registry::choose(o.registry.as_deref(), Some(game))?;
        let mut seen = std::collections::BTreeSet::new();
        add_reg(game, id, range, &reg, o.force, o.hash.as_deref(), None, &mut seen)?;
        return turn_on(game, name);
    }
    // A folder given from here: write it in the lock from the game's folder.
    if let Source::Path { path } = &src {
        let abs = fs::canonicalize(path).with_context(|| format!("{path}: no such folder"))?;
        let game_abs = fs::canonicalize(game)?;
        if abs.starts_with(game_abs.join("plugins")) {
            bail!("{path} is already in this game's plugins/ folder");
        }
        src = Source::Path { path: relative(&game_abs, &abs) };
    }
    let subdir = o.subdir.unwrap_or_default().trim_matches('/').to_string();
    if !subdir.is_empty() && !safe_path(&subdir) {
        bail!("--subdir {subdir:?} should be a folder inside the source, such as plugins/trail");
    }
    let Fetched { files, resolved, tag, signature } = fetch_all(game, &src, &subdir)?;
    let (name, m) = manifest(&files, package::name_from_source(&src).as_deref(), o.name.as_deref())?;
    let owner = owner_of(&name, &files, signature.as_deref())?;
    let hash = package::tree_hash(&files);
    if let Some(want) = &o.hash
        && *want != hash
    {
        bail!("{name}: the files' hash is {hash}, not {want}: the source changed, or it isn't the package you meant");
    }
    let version = put_in(game, &name, &files, m.as_ref(), Entry { source: src.text(), resolved: resolved.clone(), subdir, version: None, hash, purl: None, extra: owner_extra(owner) }, tag.as_deref(), o.force)?;
    println!("added {name}{} from {resolved}", version.map(|v| format!(" {v}")).unwrap_or_default());
    let subdir = read_lock(game)?.packages.get(&name).map(|e| e.subdir.clone()).unwrap_or_default();
    add_deps(game, &name, &raw_requires(&files), &src, &subdir, &mut Default::default())?;
    turn_on(game, &name)
}

/// Write a fetched package into `plugins/<name>/` and its entry (version
/// from the manifest; `extra` kept from an old entry when it has none) into
/// the lock, with its purl (`tag`: the git tag it came from, if one). A
/// folder `pkg` didn't put there, or changed since, needs `force`. The
/// version.
fn put_in(game: &Path, name: &str, files: &Files, m: Option<&Value>, mut e: Entry, tag: Option<&str>, force: bool) -> Result<Option<String>> {
    let mut lock = read_lock(game)?;
    let target = game.join("plugins").join(name);
    if target.exists() && !force {
        match lock.packages.get(name) {
            None => bail!("plugins/{name} is already there and not from `pkg`: remove it, or give --force to replace it"),
            Some(old) if changed(game, name, old)? == Some(true) => {
                bail!("plugins/{name} was changed since it was installed: give --force to replace your changes")
            }
            Some(_) => {}
        }
    }
    if let Some(old) = lock.packages.get(name) {
        same_owner(name, old, &e)?;
    }
    crate::update_asks::tell(name, &crate::update_asks::asks(name, crate::update_asks::installed(game, name).as_ref(), m));
    write_package(game, name, files)?;
    e.version = m.and_then(|m| m.get("version")).and_then(Value::as_str).map(str::to_string);
    if let Some(old) = lock.packages.get(name) {
        for (k, v) in old.extra.iter().filter(|(k, _)| !OWNER_KEYS.contains(&k.as_str())) {
            e.extra.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    e.purl = Some(package::purl(name, &e, tag));
    let version = e.version.clone();
    lock.packages.insert(name.to_string(), e);
    write_lock(game, &lock)?;
    Ok(version)
}

/// What [`fetch_published`] gives: files, manifest, where it resolved to,
/// and the lock keys of who signed it.
type FromRegistry = (Files, Option<Value>, String, Map<String, Value>);

/// The files of `p`, a version of the package `id` from the registry,
/// checked against the hash the registry lists (and `want`, --hash) and
/// signed by `id`'s owner: its files, manifest, where it resolved to and
/// its owner.
fn fetch_published(game: &Path, reg: &crate::registry::Reg, id: &str, p: &package::Published, want: Option<&str>) -> Result<FromRegistry> {
    let name = package::short_name(id);
    let src = crate::registry::file_source(reg, p)?;
    let Fetched { files, resolved, signature, .. } = fetch_all(game, &src, "")?;
    let hash = package::tree_hash(&files);
    if hash != p.hash {
        bail!("{name} {}: {resolved} gives files with hash {hash}, but the registry lists {}: it changed after it was published", p.version, p.hash);
    }
    if let Some(w) = want
        && w != hash
    {
        bail!("{name} {}: the files' hash is {hash}, not {w}", p.version);
    }
    let (got, m) = manifest(&files, Some(name), None)?;
    if got != name || manifest_id(m.as_ref()) != Some(id) {
        bail!("{id} {}: the package calls itself {} in its plugin.yaml", p.version, manifest_id(m.as_ref()).unwrap_or(&got));
    }
    if signature.is_none() {
        bail!("{id} {}: not signed, but a registry package is signed by its owner: the registry should not have it", p.version);
    }
    let owner = owner_extra(owner_of(name, &files, signature.as_deref())?);
    Ok((files, m, resolved, owner))
}

/// `pkg add reg:owner/name@range`: the newest version that fits from
/// `reg`, into `plugins/<name>/`, then what it requires that the game
/// doesn't have, from the same registry. `by` names the package that
/// required it; `seen` stops a loop.
#[allow(clippy::too_many_arguments, reason = "it calls itself with what only the first call leaves out")]
fn add_reg(game: &Path, id: &str, range: &str, reg: &crate::registry::Reg, force: bool, hash: Option<&str>, by: Option<&str>, seen: &mut std::collections::BTreeSet<String>) -> Result<()> {
    let name = package::short_name(id);
    if !seen.insert(id.to_string()) {
        return Ok(());
    }
    seen.insert(name.to_string());
    let r = package::Range::parse(range).map_err(|e| anyhow!("{id}: {e}"))?;
    let index = crate::registry::index(reg, id)?;
    let p = index.pick(&r).map_err(|e| anyhow!("{e}"))?;
    let (files, m, resolved, mut extra) = fetch_published(game, reg, id, p, hash)?;
    let source = Source::Registry { name: id.to_string(), range: range.to_string() }.text();
    extra.insert("registry".into(), Value::String(reg.text()));
    let e = Entry { source, resolved: resolved.clone(), subdir: String::new(), version: None, hash: p.hash.clone(), purl: None, extra };
    put_in(game, name, &files, m.as_ref(), e, None, force)?;
    let why = by.map(|b| format!(" (required by {b})")).unwrap_or_default();
    println!("added {name} {} from {}{why}", p.version, reg.text());
    add_requires(game, name, p, reg, seen)
}

/// What `p` requires: each plugin the game doesn't have comes from the
/// registry by its full id (the oldest version it names, or newer); one it
/// has is left alone, with a warning when it is older than needed. One
/// version per name: the game has one `plugins/<name>/`. A name without
/// an owner is a built-in plugin or a capability.
fn add_requires(game: &Path, name: &str, p: &package::Published, reg: &crate::registry::Reg, seen: &mut std::collections::BTreeSet<String>) -> Result<()> {
    for (id, min) in &p.requires {
        let r = package::short_name(id);
        if game.join("plugins").join(r).is_dir() {
            let have = read_lock(game)?.packages.get(r).and_then(|e| e.version.clone());
            if let (Some(min), Some(have)) = (min, &have)
                && package::Version::parse(have) < package::Version::parse(min)
            {
                eprintln!("warning: {name} needs {r} {min} or newer, but this game has {r} {have}: `gay pkg update {r}`");
            }
            continue;
        }
        if !id.contains('/') {
            if !needs_no_folder(r) {
                eprintln!("warning: {name} needs {r}, which isn't a built-in plugin: add it with `gay pkg add`");
            }
            continue;
        }
        let range = min.as_ref().map(|v| format!(">={v}")).unwrap_or_default();
        add_reg(game, id, &range, reg, false, None, Some(name), seen)?;
    }
    Ok(())
}

fn update(game: &Path, names: &[String], force: bool, accept: crate::update_asks::Accept) -> Result<()> {
    let mut lock = read_lock(game)?;
    if lock.packages.is_empty() {
        println!("no packages in {LOCK_FILE}");
        return Ok(());
    }
    for n in names {
        if !lock.packages.contains_key(n) {
            bail!("{n} is not in {LOCK_FILE}");
        }
    }
    let todo: Vec<String> = if names.is_empty() { lock.packages.keys().cloned().collect() } else { names.to_vec() };
    // An update that isn't accepted is skipped; the rest still update.
    let mut refused = Vec::new();
    for name in todo {
        let e = lock.packages[&name].clone();
        if changed(game, &name, &e)? == Some(true) && !force {
            bail!("plugins/{name} was changed since it was installed: give --force to replace your changes");
        }
        let src = parse_source(&e.source).map_err(|m| anyhow!("{LOCK_FILE}: {m}"))?;
        if let Source::Registry { name: id, range } = &src {
            let reg_text = e.extra.get("registry").and_then(Value::as_str).ok_or_else(|| anyhow!("{LOCK_FILE}: {name} is from a registry but has no registry:"))?;
            let reg = crate::registry::Reg::parse(reg_text)?;
            let r = package::Range::parse(range).map_err(|m| anyhow!("{name}: {m}"))?;
            let index = crate::registry::index(&reg, id)?;
            let p = index.pick(&r).map_err(|m| anyhow!("{m}"))?;
            if p.hash == e.hash && game.join("plugins").join(&name).is_dir() {
                println!("{name}: up to date ({})", p.version);
                continue;
            }
            let (files, m, resolved, owner) = fetch_published(game, &reg, id, p, None)?;
            let new = Entry { resolved, version: None, hash: p.hash.clone(), extra: with_owner(&e.extra, owner), ..e.clone() };
            same_owner(&name, &e, &new)?;
            let asks = crate::update_asks::asks(&name, crate::update_asks::installed(game, &name).as_ref(), m.as_ref());
            if let Err(no) = crate::update_asks::confirm(&name, &p.version.to_string(), &asks, accept) {
                refused.push(format!("{no:#}"));
                continue;
            }
            write_package(game, &name, &files)?;
            let version = m.as_ref().and_then(|m| m.get("version")).and_then(Value::as_str).map(str::to_string);
            println!("updated {name}{} -> {} ({})", e.version.as_ref().map(|v| format!(" {v}")).unwrap_or_default(), p.version, new.resolved);
            let mut e = Entry { version, ..new };
            e.purl = Some(package::purl(&name, &e, None));
            lock.packages.insert(name.clone(), e);
            write_lock(game, &lock)?;
            let mut seen = lock.packages.keys().cloned().collect();
            add_requires(game, &name, p, &reg, &mut seen)?;
            lock = read_lock(game)?;
            continue;
        }
        let Fetched { files, resolved, tag, signature } = fetch_all(game, &src, &e.subdir)?;
        let (got, m) = manifest(&files, Some(&name), None)?;
        if got != name {
            bail!("{name}: the new version calls itself {got} in its plugin.yaml");
        }
        let hash = package::tree_hash(&files);
        if hash == e.hash && game.join("plugins").join(&name).is_dir() {
            println!("{name}: up to date ({resolved})");
            continue;
        }
        let owner = owner_extra(owner_of(&name, &files, signature.as_deref())?);
        same_owner(&name, &e, &Entry { extra: with_owner(&e.extra, owner.clone()), ..e.clone() })?;
        let version = m.as_ref().and_then(|m| m.get("version")).and_then(Value::as_str).map(str::to_string);
        let asks = crate::update_asks::asks(&name, crate::update_asks::installed(game, &name).as_ref(), m.as_ref());
        if let Err(no) = crate::update_asks::confirm(&name, version.as_deref().unwrap_or(&resolved), &asks, accept) {
            refused.push(format!("{no:#}"));
            continue;
        }
        write_package(game, &name, &files)?;
        println!(
            "updated {name}{} -> {}{}",
            e.version.as_ref().map(|v| format!(" {v}")).unwrap_or_default(),
            version.as_deref().unwrap_or("?"),
            format_args!(" ({resolved})")
        );
        let subdir = e.subdir.clone();
        let extra = with_owner(&e.extra, owner);
        let mut e = Entry { resolved, version, hash, extra, ..e };
        e.purl = Some(package::purl(&name, &e, tag.as_deref()));
        lock.packages.insert(name.clone(), e);
        write_lock(game, &lock)?;
        let mut seen = lock.packages.keys().filter(|k| **k != name).cloned().collect();
        add_deps(game, &name, &raw_requires(&files), &src, &subdir, &mut seen)?;
        lock = read_lock(game)?;
    }
    if !refused.is_empty() {
        bail!("{}", refused.join("\n"));
    }
    Ok(())
}

fn install(game: &Path) -> Result<()> {
    let lock = read_lock(game)?;
    let mut n = 0;
    for (name, e) in &lock.packages {
        if game.join("plugins").join(name).is_dir() {
            continue;
        }
        let (files, ..) = fetch(game, &resolved_source(e)?, &e.subdir)?;
        let hash = package::tree_hash(&files);
        if hash != e.hash {
            bail!("{name}: {} gives files with hash {hash}, but {LOCK_FILE} says {}: it changed since it was locked", e.resolved, e.hash);
        }
        write_package(game, name, &files)?;
        println!("installed {name} from {}", e.resolved);
        n += 1;
    }
    if n == 0 {
        println!("every package in {LOCK_FILE} is installed");
    }
    Ok(())
}

fn verify(game: &Path) -> Result<()> {
    let lock = read_lock(game)?;
    let mut bad = Vec::new();
    for (name, e) in &lock.packages {
        match changed(game, name, e)? {
            None => bad.push(format!("{name}: plugins/{name} is missing (`gay pkg install` gets it)")),
            Some(true) => bad.push(format!("{name}: plugins/{name} was changed since it was installed")),
            Some(false) => println!("ok {name}"),
        }
    }
    for w in internal_uses(game) {
        eprintln!("warning: {w}");
    }
    if !bad.is_empty() {
        bail!("{}", bad.join("\n"));
    }
    Ok(())
}

/// Warnings for the game's own files (main.ys, src/, its data folders)
/// naming a package's internal files (crates/gay-formats/src/pack_exports.rs).
fn internal_uses(game: &Path) -> Vec<String> {
    let mut manifests = Vec::new();
    for e in fs::read_dir(game.join("plugins")).into_iter().flatten().flatten() {
        if let Ok(t) = fs::read_to_string(e.path().join(plugin_manifest::FILE)) {
            manifests.push((e.file_name().to_string_lossy().into_owned(), t));
        }
    }
    let exports = gay_core::game::package_exports(&manifests);
    if exports.is_empty() {
        return vec![];
    }
    gay_formats::pack_exports::warnings(&own_files(game), &exports)
}

/// The game's own code and data that name addresses, as (path from the
/// game folder, text): main.ys, then the .ys and .yaml files in src/ and the
/// data folders, not its packages'.
fn own_files(game: &Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    let mut add = |rel: String| {
        if let Ok(t) = fs::read_to_string(game.join(&rel)) {
            files.push((rel, t));
        }
    };
    add("main.ys".into());
    for dir in ["src", "scenes", "prefabs", "animations", "tilesets", "particles", "vfx"] {
        let mut names: Vec<String> = fs::read_dir(game.join(dir)).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        for n in names.into_iter().filter(|n| [".ys", ".yaml", ".yml"].iter().any(|x| n.ends_with(x))) {
            add(format!("{dir}/{n}"));
        }
    }
    files
}

/// `pkg update --fix-addresses`: the game's own files (own_files) name each
/// moved file of the packages (`names`, or every installed one) by its new
/// address, from the `renamed:` in the package's plugin.yaml as it is now.
/// Each changed line is printed as a diff before the file is written.
fn fix_addresses(game: &Path, names: &[String]) -> Result<()> {
    let mut packs: Vec<String> = if names.is_empty() {
        fs::read_dir(game.join("plugins")).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect()
    } else {
        names.to_vec()
    };
    packs.sort();
    let mut moves: Vec<(String, Vec<(String, String)>)> = Vec::new();
    for p in packs {
        let file = format!("plugins/{p}/{}", plugin_manifest::FILE);
        let Ok(text) = fs::read_to_string(game.join(&file)) else { continue };
        let v = plugin_manifest::parse(&p, &text).map_err(|e| anyhow!(e))?;
        let r = plugin_manifest::renamed_of(&file, v.get("renamed")).map_err(|e| anyhow!(e))?;
        if !r.is_empty() {
            moves.push((p, r));
        }
    }
    let root = game.canonicalize().with_context(|| format!("reading {}", game.display()))?;
    let mut n = 0;
    for (rel, old) in own_files(game) {
        let new = moves.iter().fold(old.clone(), |t, (p, r)| gay_formats::pack_exports::fix_addresses(&t, p, r).unwrap_or(t));
        if new == old {
            continue;
        }
        // A link to a file outside the game (a shared src/, say) is not the game's to rewrite.
        if !game.join(&rel).canonicalize().is_ok_and(|f| f.starts_with(&root)) {
            println!("skipped {rel}: it is outside the game folder (a link); its moved addresses are left as they are");
            continue;
        }
        println!("--- {rel}\n+++ {rel}");
        for (k, (a, b)) in old.lines().zip(new.lines()).enumerate().filter(|(_, (a, b))| a != b) {
            println!("@@ line {} @@\n-{a}\n+{b}", k + 1);
        }
        fs::write(game.join(&rel), &new).with_context(|| format!("writing {rel}"))?;
        n += 1;
    }
    match n {
        0 => println!("no moved addresses in the game's files"),
        1 => println!("rewrote 1 file"),
        _ => println!("rewrote {n} files"),
    }
    Ok(())
}

fn list(game: &Path) -> Result<()> {
    let lock = read_lock(game)?;
    let mut names: Vec<String> = match fs::read_dir(game.join("plugins")) {
        Ok(rd) => rd.filter_map(|e| e.ok()).filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
        Err(_) => vec![],
    };
    names.extend(lock.packages.keys().filter(|k| !names.contains(k)).cloned().collect::<Vec<_>>());
    names.sort();
    if names.is_empty() {
        println!("no plugins");
    }
    // Why each loads: config's requires: or the plugins that require it.
    let r = gay_core::game::resolved_plugins(&gay_core::platform::Native, game);
    let why = |name: &str| match r.by.iter().find(|(p, _)| p == name) {
        None => "  (off: not in requires:)".to_string(),
        Some((_, by)) if by.iter().all(|b| b == plugin_manifest::BY_GAME) => String::new(),
        Some((_, by)) => format!("  (required by {})", by.join(", ")),
    };
    for name in names {
        let Some(e) = lock.packages.get(&name) else {
            println!("{name}  (local plugin, not from pkg){}", why(&name));
            continue;
        };
        let state = match changed(game, &name, e)? {
            None => " [missing]",
            Some(true) => " [changed]",
            Some(false) => "",
        };
        println!("{name} {}  {}{state}{}", e.version.as_deref().unwrap_or("-"), e.resolved, why(&name));
    }
    Ok(())
}

fn remove(game: &Path, name: &str) -> Result<()> {
    let mut lock = read_lock(game)?;
    if !lock.packages.contains_key(name) {
        bail!("{name} is not in {LOCK_FILE} (a plugin you added by hand is just its folder: delete plugins/{name})");
    }
    // Another plugin that needs it?
    if let Ok(rd) = fs::read_dir(game.join("plugins")) {
        for d in rd.filter_map(|e| e.ok()) {
            let other = d.file_name().to_string_lossy().into_owned();
            if other == name {
                continue;
            }
            let Ok(text) = fs::read_to_string(d.path().join(plugin_manifest::FILE)) else { continue };
            let Ok(v) = plugin_manifest::parse(&other, &text) else { continue };
            if let Ok((m, _)) = plugin_manifest::check(&other, &v)
                && m["requires"].as_array().into_iter().flatten().any(|r| r.as_str() == Some(name))
            {
                bail!("{other} needs {name}: remove {other} first");
            }
        }
    }
    let d = game.join("plugins").join(name);
    if d.exists() {
        fs::remove_dir_all(&d).with_context(|| format!("removing {}", d.display()))?;
    }
    lock.packages.remove(name);
    write_lock(game, &lock)?;
    println!("removed {name}");
    Ok(())
}

/// Show what a package holds without installing it: its manifest, licence,
/// hash and files. Any source `add` takes works; a folder or file is found
/// from here.
fn show(src_text: &str, subdir: &str) -> Result<()> {
    let src = parse_source(src_text).map_err(|e| anyhow!("{e}"))?;
    let here = Path::new(".");
    let gay = match &src {
        Source::Path { path } if Path::new(path).is_file() => {
            let bytes = fs::read(path).with_context(|| format!("reading {path}"))?;
            gay_formats::load_archive::zip_comment(&bytes).is_some_and(|c| c == package::GAY_COMMENT)
        }
        _ => false,
    };
    let (raw, resolved, _) = fetch(here, &src, subdir)?;
    let (name, m) = manifest(&raw, package::name_from_source(&src).as_deref(), None)?;
    let s = |k: &str| m.as_ref().and_then(|m| m.get(k)).and_then(Value::as_str).map(str::to_string);
    print!("{name}");
    if let Some(v) = s("version") {
        print!(" {v}");
    }
    println!(", kind: {}, license: {}", s("kind").unwrap_or_else(|| "ys".into()), s("license").unwrap_or_else(|| "not given".into()));
    if let Some(d) = s("description") {
        println!("  {d}");
    }
    println!("  from {resolved}{}", if gay { " (a .gay package)" } else { "" });
    if let Some(r) = s("repository") {
        println!("  repository {r}");
    }
    if let Some(f) = s("license_file") {
        println!("  licence text in {f}");
    }
    let total: usize = raw.iter().map(|(_, b)| b.len()).sum();
    println!("  hash {}", package::tree_hash(&raw));
    println!("  {} files, {}:", raw.len(), size(total));
    let mut sorted: Vec<&(String, Vec<u8>)> = raw.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let w = sorted.iter().map(|(p, _)| p.len()).max().unwrap_or(0);
    for (p, b) in sorted {
        println!("    {p:w$}  {}", size(b.len()));
    }
    if m.is_none() {
        eprintln!("warning: {name} has no {}", plugin_manifest::FILE);
    }
    Ok(())
}

/// A size for people: 812 B, 3.4 KB, 12.0 MB.
fn size(n: usize) -> String {
    match n {
        n if n < 1024 => format!("{n} B"),
        n if n < 1 << 20 => format!("{:.1} KB", n as f64 / 1024.0),
        n => format!("{:.1} MB", n as f64 / (1 << 20) as f64),
    }
}

/// `to` written from `from` (both absolute): `../shared/trail`.
fn relative(from: &Path, to: &Path) -> String {
    let a: Vec<_> = from.components().collect();
    let b: Vec<_> = to.components().collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    if common == 0 {
        return to.to_string_lossy().into_owned();
    }
    let mut parts: Vec<String> = vec!["..".into(); a.len() - common];
    parts.extend(b[common..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned()));
    if parts.is_empty() { ".".into() } else { parts.join("/") }
}

#[cfg(test)]
pub(crate) mod tests;
