//! `gay pkg`: get plugins from somewhere, pin them, check them.
//!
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

use gay_formats::load::load;
use gay_formats::load_archive::{safe_path, Files as ArchiveFiles};
use gay_formats::package::{self, parse_source, Entry, Files, Lock, Source, LOCK_FILE};
use gay_formats::plugin_manifest;
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const USAGE: &str = "usage:
  gay pkg add <game-dir> <source> [--name N] [--subdir DIR] [--hash sha256-...] [--force] [--registry URL]
  gay pkg update <game-dir> [NAME...] [--force] [--accept] [--fix-addresses]
  gay pkg install <game-dir>
  gay pkg verify <game-dir>
  gay pkg list <game-dir>
  gay pkg remove <game-dir> <NAME>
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

/// The most bytes an archive download may be.
const MAX_DOWNLOAD: u64 = 64 << 20;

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
            "--fix-addresses" => fix = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            s if s.starts_with("--") => bail!("pkg: unknown option {s}\n{USAGE}"),
            _ => pos.push(a),
        }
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
            add(&game, src, Opts { name, subdir, hash, force, registry })
        }
        "update" => {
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

/// An editor request `{"fs": "pkg", "op": ..}` on the folder being edited
/// (crates/gay-core/src/files.rs): "list" answers `{"packages": [...]}` (packages_json);
/// "add" (`source`, and `subdir` / `name` optionally), "update" (`name`, or
/// every package), "install" and "remove" (`name`) do what `gay pkg`
/// does and answer with the new list. They run while the editor waits, so a
/// fetch holds its frame. Nothing is replaced that was edited since it was
/// installed unless `force` is true. "pack" packs files of the game as an
/// asset pack ([`pack_assets`]) and "game" the whole game as a game package
/// ([`pack_game`]); both answer with it, not the list.
pub fn answer(game: &Path, r: &Value) -> Result<Value, String> {
    let s = |k: &str| r.get(k).and_then(Value::as_str).map(str::to_string);
    let force = r.get("force").and_then(Value::as_bool).unwrap_or(false);
    let done = match s("op").as_deref().unwrap_or("list") {
        "list" => Ok(()),
        "add" => {
            let src = s("source").ok_or("pkg add: give a source")?;
            add(game, &src, Opts { name: s("name"), subdir: s("subdir"), hash: s("hash"), force, registry: s("registry") })
        }
        "update" => {
            let accept = if r.get("accept") == Some(&Value::Bool(true)) { crate::update_asks::Accept::Yes } else { crate::update_asks::Accept::No };
            update(game, &s("name").into_iter().collect::<Vec<_>>(), force, accept)
        }
        "install" => install(game),
        "remove" => remove(game, &s("name").ok_or("pkg remove: which package?")?),
        "pack" => return pack_assets(game, r).map_err(|e| format!("{e:#}")),
        "game" => return pack_game(game, r).map_err(|e| format!("{e:#}")),
        "upload" => return upload_file(game, r).map_err(|e| format!("{e:#}")),
        other => return Err(format!("pkg: unknown op {other:?} (list, add, update, install, remove, pack, game or upload)")),
    };
    done.map_err(|e| format!("{e:#}"))?;
    Ok(serde_json::json!({"packages": packages_json(game).map_err(|e| format!("{e:#}"))?}))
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

//----------------------------------------------------------------- the files

/// The files in a folder, by `/`-separated path, leaving out `.git`.
/// Links are refused: a package is plain files.
pub fn read_tree(dir: &Path) -> Result<Files> {
    fn walk(root: &Path, dir: &Path, out: &mut Files, total: &mut u64) -> Result<()> {
        let mut entries: Vec<_> = fs::read_dir(dir).with_context(|| format!("reading {}", dir.display()))?.collect::<Result<_, _>>()?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            let ty = e.file_type()?;
            if e.file_name() == ".git" {
                continue;
            }
            let rel = p.strip_prefix(root).unwrap_or(&p).to_string_lossy().replace('\\', "/");
            if ty.is_symlink() {
                bail!("{rel} is a link; a package holds plain files only");
            } else if ty.is_dir() {
                walk(root, &p, out, total)?;
            } else if ty.is_file() {
                if !safe_path(&rel) {
                    bail!("{rel}: not a path a package may hold");
                }
                let b = fs::read(&p).with_context(|| format!("reading {}", p.display()))?;
                *total += b.len() as u64;
                if out.len() >= gay_formats::load_archive::MAX_FILES || *total > gay_formats::load_archive::MAX_TOTAL {
                    bail!("{}: too big for a package (at most {} files, {} MB)", root.display(), gay_formats::load_archive::MAX_FILES, gay_formats::load_archive::MAX_TOTAL >> 20);
                }
                out.push((rel, b));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out, &mut 0)?;
    Ok(out)
}

/// Put `files` in `plugins/<name>/`, replacing what is there. The new folder
/// is written beside the game first and moved in at the end, so a failure
/// leaves the old one.
fn write_package(game: &Path, name: &str, files: &Files) -> Result<()> {
    let plugins = game.join("plugins");
    fs::create_dir_all(&plugins)?;
    let new = game.join(format!(".pkg-{name}.new"));
    let old = game.join(format!(".pkg-{name}.old"));
    let _ = fs::remove_dir_all(&new);
    let _ = fs::remove_dir_all(&old);
    for (p, b) in files {
        if !safe_path(p) {
            bail!("{p}: not a path a package may hold");
        }
        let dest = new.join(p);
        if let Some(d) = dest.parent() {
            fs::create_dir_all(d)?;
        }
        fs::write(&dest, b).with_context(|| format!("writing {}", dest.display()))?;
    }
    fs::create_dir_all(&new)?;
    let target = plugins.join(name);
    if target.exists() {
        fs::rename(&target, &old).with_context(|| format!("moving {} aside", target.display()))?;
    }
    if let Err(e) = fs::rename(&new, &target) {
        let _ = fs::rename(&old, &target);
        return Err(e).with_context(|| format!("moving the package into {}", target.display()));
    }
    let _ = fs::remove_dir_all(&old);
    Ok(())
}

//--------------------------------------------------------------- fetching

/// A temporary folder, removed when dropped.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<TempDir> {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        // A new folder of our own: create_dir fails when the name is taken,
        // so another user can't hand us a folder (or link) they control.
        let mut last = None;
        for _ in 0..16 {
            let mut r = [0u8; 8];
            let _ = getrandom::fill(&mut r);
            let p = std::env::temp_dir().join(format!("gay-pkg-{}-{n}-{:016x}", std::process::id(), u64::from_le_bytes(r)));
            match fs::create_dir(&p) {
                Ok(()) => return Ok(TempDir(p)),
                Err(e) => last = Some(e),
            }
        }
        Err(last.map(anyhow::Error::from).unwrap_or_else(|| anyhow!("can't make a temporary folder")))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        // Only the transports a source may name, even after a redirect.
        .env("GIT_ALLOW_PROTOCOL", "https:http:ssh:file")
        .output()
        .map_err(|e| anyhow!("running git (needed for git+ sources): {e}"))?;
    if !out.status.success() {
        bail!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Fetch `rev` (or the default branch) of a git repository: its files, the
/// exact commit, and `rev` again when it is a tag (for the purl).
fn fetch_git(url: &str, rev: Option<&str>, subdir: &str) -> Result<(Files, String, Option<String>)> {
    if url.starts_with("http://") {
        check_https(url)?;
    }
    let tmp = TempDir::new()?;
    let d = &tmp.0;
    git(d, &["init", "-q"])?;
    let want = rev.unwrap_or("HEAD");
    // A shallow fetch of just that ref (or commit, which most hosts allow);
    // otherwise everything, then look the ref up.
    let (commit, tag) = match git(d, &["fetch", "-q", "--depth", "1", "--", url, want]) {
        Ok(_) => {
            // FETCH_HEAD says what the name was: "<commit>\t\ttag 'v1.2' of <url>".
            let head = fs::read_to_string(d.join(".git/FETCH_HEAD")).unwrap_or_default();
            let tag = rev.filter(|r| head.contains(&format!("\ttag '{r}' of ")));
            (git(d, &["rev-parse", "FETCH_HEAD^{commit}"])?, tag)
        }
        Err(shallow) => {
            git(d, &["fetch", "-q", "--tags", "--", url, "+refs/heads/*:refs/remotes/origin/*"])
                .map_err(|e| anyhow!("{e}\n(before that: {shallow})"))?;
            let try_ref = |r: &str| git(d, &["rev-parse", "--verify", "-q", &format!("{r}^{{commit}}")]);
            let tag = rev.filter(|r| try_ref(&format!("refs/tags/{r}")).is_ok());
            let commit = try_ref(want)
                .or_else(|_| try_ref(&format!("origin/{want}")))
                .map_err(|_| anyhow!("{url} has no branch, tag or commit {want}"))?;
            (commit, tag)
        }
    };
    // The files as committed, whatever this machine's line-ending settings,
    // so the hash is the same on every machine.
    git(d, &["-c", "advice.detachedHead=false", "-c", "core.autocrlf=false", "-c", "core.eol=lf", "checkout", "-q", &commit])?;
    Ok((read_sub(d, subdir)?, commit, tag.map(str::to_string)))
}

/// The files of `subdir` (all of `dir` for "") of a folder: only that
/// folder is read, so the rest of a big repository doesn't count against
/// the caps, and a subdir that is a link out of `dir` is refused.
fn read_sub(dir: &Path, subdir: &str) -> Result<Files> {
    let sub = subdir.trim_matches('/');
    if sub.is_empty() {
        return read_tree(dir);
    }
    if !safe_path(sub) {
        bail!("--subdir {subdir:?} should be a folder inside the source");
    }
    let mut at = dir.to_path_buf();
    for part in sub.split('/') {
        at.push(part);
        match fs::symlink_metadata(&at) {
            Ok(m) if m.file_type().is_symlink() => bail!("{sub} is a link; a package holds plain files only"),
            Ok(m) if m.is_dir() => {}
            _ => bail!("the source has no folder {sub}/"),
        }
    }
    read_tree(&at)
}

/// Is `url` allowed: https, or http only to this machine (local mirrors and tests).
pub fn check_https(url: &str) -> Result<()> {
    if url.starts_with("https://") {
        return Ok(());
    }
    // No user info: the host follows the last `@` (`http://localhost:80@evil.com` is evil.com).
    let authority = url.strip_prefix("http://").and_then(|r| r.split(['/', '?', '#']).next()).filter(|a| !a.contains('@')).unwrap_or("");
    let host = match authority.strip_prefix('[') {
        Some(r) => match r.split_once(']') {
            Some((_, rest)) if rest.is_empty() || rest.starts_with(':') => &authority[..authority.len() - rest.len()],
            _ => "",
        },
        None => authority.split(':').next().unwrap_or(""),
    };
    if matches!(host, "127.0.0.1" | "localhost" | "[::1]") {
        return Ok(());
    }
    bail!("{url}: packages download over https:// only (http:// only from this machine)")
}

/// The agent for one download of `url`: checks [`check_https`] first, so every
/// download refuses a host the rule does not allow.
pub fn agent(url: &str, timeout_secs: u64, status_as_error: bool) -> Result<ureq::Agent> {
    agent_within(url, std::time::Duration::from_secs(timeout_secs), status_as_error)
}

/// [`agent`] with a timeout that need not be whole seconds.
pub fn agent_within(url: &str, timeout: std::time::Duration, status_as_error: bool) -> Result<ureq::Agent> {
    check_https(url)?;
    Ok(ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .user_agent(format!("gay-engine/{}", gay_formats::version::VERSION))
        // An https download never follows a redirect to plain http.
        .https_only(url.starts_with("https://"))
        .http_status_as_error(status_as_error)
        .build()
        .into())
}

fn fetch_archive(url: &str) -> Result<Files> {
    let agent = agent(url, 300, true)?;
    let mut resp = agent.get(url).call().map_err(|e| anyhow!("downloading {url}: {e}"))?;
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(MAX_DOWNLOAD)
        .read_to_vec()
        .map_err(|e| anyhow!("downloading {url}: {e}"))?;
    unpack(&bytes).map_err(|e| {
        let hint = if bytes.starts_with(b"<") { " (that's a web page: for a git repository, write git+https://...)" } else { "" };
        anyhow!("{url}: {e}{hint}")
    })
}

/// The URL of the package file in a GitHub release: the release with
/// `tag`, or the newest. `GAY_GITHUB_API` names another API server (a
/// GitHub Enterprise one, or a test's); `GITHUB_TOKEN`, when set, is sent
/// along, for its higher rate limit.
fn github_asset(owner: &str, repo: &str, tag: Option<&str>) -> Result<String> {
    let api = crate::did::github_api_url();
    let api = api.trim_end_matches('/');
    let url = match tag {
        Some(t) => format!("{api}/repos/{owner}/{repo}/releases/tags/{t}"),
        None => format!("{api}/repos/{owner}/{repo}/releases/latest"),
    };
    let agent = agent(&url, 60, false)?;
    let mut req = agent.get(&url).header("Accept", "application/vnd.github+json");
    if let Ok(t) = std::env::var("GITHUB_TOKEN")
        && !t.is_empty()
    {
        req = req.header("Authorization", &format!("Bearer {t}"));
    }
    let mut resp = req.call().map_err(|e| anyhow!("{url}: {e}"))?;
    let status = resp.status().as_u16();
    let body = resp.body_mut().with_config().limit(1 << 20).read_to_vec().map_err(|e| anyhow!("{url}: {e}"))?;
    let which = tag.map(|t| format!("release {t}")).unwrap_or_else(|| "a release".into());
    match status {
        200 => {}
        404 => bail!("{owner}/{repo} has no {which} on GitHub (a private repository needs git+https:// and your own credentials)"),
        403 | 429 => bail!("GitHub said no ({status}): too many requests without a token? Set GITHUB_TOKEN, or try again later"),
        s => bail!("{url}: GitHub answered {s}"),
    }
    let gay_formats::load::Json(v) = load::<gay_formats::load::Json>(&body[..]).map_err(|e| anyhow!("{url}: {e}"))?;
    package::release_asset(&v, repo).map_err(|e| anyhow!("{owner}/{repo} {e}"))
}

/// An archive's files with its one top folder dropped. A `.gay` from a
/// newer engine (a newer `gay-package` zip comment) is refused by name.
fn unpack(bytes: &[u8]) -> Result<Files> {
    if let Some(c) = gay_formats::load_archive::zip_comment(bytes)
        && let Some(n) = c.strip_prefix("gay-package ")
        && format!("gay-package {n}") != package::GAY_COMMENT
    {
        bail!("a .gay package in format {n}, which this engine doesn't read ({}): a newer GAY Engine made it", package::GAY_COMMENT);
    }
    let files = load::<ArchiveFiles>(bytes).map_err(|e| anyhow!("{e}"))?;
    Ok(package::strip_top(files.0))
}

/// Where a `path:` source is, from the game's folder.
fn source_dir(game: &Path, path: &str) -> PathBuf {
    let p = Path::new(path);
    if p.is_absolute() { p.to_path_buf() } else { game.join(p) }
}

/// Fetch a source: its files (a subdir taken out) and what it resolved to.
/// A `.gay/` folder is never part of a package: an archive's index is
/// checked and then left out, a folder's or repository's (maybe stale) is
/// only left out.
fn fetch(game: &Path, src: &Source, subdir: &str) -> Result<(Files, String, Option<String>)> {
    fetch_all(game, src, subdir).map(|f| (f.files, f.resolved, f.tag))
}

/// What [`fetch_all`] got.
struct Fetched {
    files: Files,
    resolved: String,
    /// The git tag the source named, if it was one.
    tag: Option<String>,
    /// An archive's `.gay/signature.json`.
    signature: Option<Vec<u8>>,
}

/// [`fetch`], with the package's signature when it has one.
fn fetch_all(game: &Path, src: &Source, subdir: &str) -> Result<Fetched> {
    let at = |e: anyhow::Error| anyhow!("{}: {e}", src.text());
    let (files, resolved) = match src {
        Source::Git { url, rev } => {
            let (files, commit, tag) = fetch_git(url, rev.as_deref(), subdir).map_err(at)?;
            return Ok(Fetched { files: package::split_meta(files).0, resolved: format!("git+{url}#{commit}"), tag, signature: None });
        }
        Source::Archive { url } => (fetch_archive(url)?, url.clone()),
        Source::GitHub { owner, repo, tag } => {
            let url = github_asset(owner, repo, tag.as_deref()).map_err(at)?;
            (fetch_archive(&url)?, url)
        }
        Source::Registry { .. } => bail!("{}: a registry source resolves to a file first (pkg add does that)", src.text()),
        Source::Path { path } => {
            let d = source_dir(game, path);
            if d.is_file() {
                let bytes = fs::read(&d).with_context(|| format!("reading {}", d.display()))?;
                if bytes.len() as u64 > MAX_DOWNLOAD {
                    bail!("{}: bigger than {} MB", d.display(), MAX_DOWNLOAD >> 20);
                }
                (unpack(&bytes).map_err(|e| anyhow!("{}: {e}", d.display()))?, src.text())
            } else if d.is_dir() {
                return Ok(Fetched { files: package::split_meta(read_sub(&d, subdir).map_err(at)?).0, resolved: src.text(), tag: None, signature: None });
            } else {
                bail!("{}: no such folder or archive", d.display());
            }
        }
    };
    // read_tree (what verify hashes) leaves out .git, so an archive's must go too.
    let files = files.into_iter().filter(|(p, _)| !p.split('/').any(|c| c == ".git")).collect();
    let files = package::take_subdir(files, subdir).map_err(|e| anyhow!("{}: {e}", src.text()))?;
    let signature = files.iter().find(|(p, _)| p == package::SIGNATURE).map(|(_, b)| b.clone());
    let (files, index) = package::split_meta(files);
    if let Some(i) = index {
        if package::index_kind(&i).as_deref() == Some(package::GAME_KIND) {
            bail!("{}: a game package (gay bundle --out FILE.gay), not a plugin: a game can't be added to another", src.text());
        }
        package::check_index(&i, &files).map_err(|e| anyhow!("{}: {e}", src.text()))?;
    }
    Ok(Fetched { files, resolved, tag: None, signature })
}

/// What a resolved source fetches again: the exact commit or archive.
fn resolved_source(e: &Entry) -> Result<Source> {
    parse_source(&e.resolved).map_err(|m| anyhow!("{LOCK_FILE}: {m}"))
}

//------------------------------------------------------------ owners

/// The lock keys that say who signed a package: its owner's DID and the
/// key it signed with (multibase).
const OWNER_KEYS: &[&str] = &["owner", "key"];

/// `owner_of`'s answer as lock keys.
fn owner_extra(owner: Option<(String, String)>) -> Map<String, Value> {
    let mut m = Map::new();
    if let Some((did, key)) = owner {
        m.insert("owner".into(), did.into());
        m.insert("key".into(), key.into());
    }
    m
}

/// `extra` with the owner keys of `owner` in place of its own.
fn with_owner(extra: &Map<String, Value>, owner: Map<String, Value>) -> Map<String, Value> {
    let mut m: Map<String, Value> = extra.iter().filter(|(k, _)| !OWNER_KEYS.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
    m.extend(owner);
    m
}

/// Who signed the package `name` (its files and `.gay/signature.json`, if
/// it has one): its owner's DID and key, checked against the DID document
/// the owner's domain serves. An unsigned package is None; a signature
/// that doesn't check out is the error.
fn owner_of(name: &str, files: &Files, signature: Option<&[u8]>) -> Result<Option<(String, String)>> {
    let Some(bytes) = signature else { return Ok(None) };
    let at = |e: String| anyhow!("{name}: {e}");
    let gay_formats::load::Json(v) = load::<gay_formats::load::Json>(bytes).map_err(|e| at(format!("{}: {e}", package::SIGNATURE)))?;
    let s = package::signature_from(&v).map_err(at)?;
    let m = files.iter().find(|(p, _)| p == plugin_manifest::FILE).and_then(|(_, b)| std::str::from_utf8(b).ok()).and_then(|t| plugin_manifest::parse(name, t).ok());
    let field = |k: &str| m.as_ref().and_then(|m| m.get(k)).and_then(Value::as_str).map(str::to_string);
    let (id, version) = (field("id"), field("version"));
    let doc = did_document(&s.did)?;
    let key = package::verify_signature(&s, id.as_deref(), version.as_deref(), &package::tree_hash(files), &doc).map_err(at)?;
    println!("{name}: signed by {} ({})", s.did, s.key);
    Ok(Some((s.did, key)))
}

/// A package that was signed stays signed by the same owner: a new version
/// from someone else, or unsigned, is refused (`pkg remove` it first to
/// take another's). A new key of the same owner is a warning.
fn same_owner(name: &str, old: &Entry, new: &Entry) -> Result<()> {
    let get = |e: &Entry, k: &str| e.extra.get(k).and_then(Value::as_str).map(str::to_string);
    let Some(was) = get(old, "owner") else { return Ok(()) };
    match get(new, "owner") {
        None => bail!("{name} was signed by {was}, but this version isn't signed: it may not be theirs (`gay pkg remove {name}` first to take it anyway)"),
        Some(now) if now != was => bail!("{name} was signed by {was}, but this version by {now}: it isn't the same owner's (`gay pkg remove {name}` first to take it anyway)"),
        Some(_) => {}
    }
    if get(old, "key") != get(new, "key") {
        eprintln!("warning: {name}: {was} signs with a new key now ({}); check that they changed it", get(new, "key").unwrap_or_default());
    }
    Ok(())
}

/// The DID document of `did` (`did:web:<domain>`): `https://<domain>/.well-known/did.json`.
/// `GAY_DID_WEB` names another server to ask, as `<it>/<domain>/did.json` (tests, mirrors).
pub fn did_document(did: &str) -> Result<Value> {
    did_document_within(did, std::time::Duration::from_secs(60))
}

/// [`did_document`], given at most `timeout` (a game package update has only
/// what its request's timeout left, src/pack_delta.rs).
pub fn did_document_within(did: &str, timeout: std::time::Duration) -> Result<Value> {
    crate::did::fetch_did_document(did, timeout)
}

/// The key `domain` signs packages with: `GAY_SIGNING_KEY` (its 32-byte
/// seed, base64url), else the one `pkg key new` kept in the OS keychain.
pub(crate) fn signing_key(domain: &str) -> Result<ed25519_dalek::SigningKey> {
    use base64::Engine as _;
    let seed = match crate::did::signing_key_env() {
        Some(k) => k.trim().to_string(),
        None => {
            let keys = gay_desktop::secrets::os_keys().map_err(|e| anyhow!("no signing key: set GAY_SIGNING_KEY (the OS keychain can't be reached: {e})"))?;
            match keys.get(&key_id(domain)) {
                Ok(Some(k)) => k,
                Ok(None) => bail!("no signing key for {domain}: run `gay pkg key new {domain}` (or set GAY_SIGNING_KEY)"),
                Err(e) => bail!("the OS keychain: {e} (or set GAY_SIGNING_KEY)"),
            }
        }
    };
    let b = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(seed.trim_end_matches('=')).map_err(|_| anyhow!("the signing key is not base64url"))?;
    let b: [u8; 32] = b.try_into().map_err(|_| anyhow!("the signing key should be 32 bytes"))?;
    Ok(ed25519_dalek::SigningKey::from_bytes(&b))
}

/// The keychain entry of `domain`'s signing key.
fn key_id(domain: &str) -> String {
    format!("signing {}", package::did_of(domain))
}

/// The owner's signature on a yank of `id` `version` (`yanked` false: put
/// it back), now: the body a registry takes ([`package::yank_message`]).
fn yank_signature(domain: &str, id: &str, version: &str, yanked: bool) -> Result<Value> {
    use base64::Engine as _;
    use ed25519_dalek::Signer;
    let key = signing_key(domain)?;
    let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    let sig = key.sign(&package::yank_message(id, version, yanked, time));
    let did = package::did_of(domain);
    Ok(serde_json::json!({"yanked": yanked, "time": time, "key": format!("{did}#{}", package::KEY_FRAGMENT), "did": did, "sig": base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sig.to_bytes())}))
}

/// `pkg key new <domain>` makes a signing key and keeps it in the OS
/// keychain; `pkg key show <domain>` prints the DID document to publish.
fn key_cmd(args: &[String], force: bool) -> Result<()> {
    use base64::Engine as _;
    let (what, domain) = match args {
        [w, d] => (w.as_str(), d.as_str()),
        _ => bail!("pkg key new|show <domain>\n{USAGE}"),
    };
    plugin_manifest::parse_id(&format!("{domain}/x")).map_err(|_| anyhow!("{domain:?} is not a domain, such as bogay.dev or you.github.io"))?;
    if what == "new" {
        let keys = gay_desktop::secrets::os_keys().map_err(|e| anyhow!("the OS keychain can't be reached: {e}"))?;
        if matches!(keys.get(&key_id(domain)), Ok(Some(_))) && !force {
            bail!("{domain} has a signing key already: give --force to replace it (packages signed with the old one then need the old DID document)");
        }
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).map_err(|e| anyhow!("no randomness: {e}"))?;
        keys.set(&key_id(domain), &base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(seed)).map_err(|e| anyhow!("the OS keychain: {e}"))?;
        eprintln!("kept a new signing key for {domain} in the OS keychain; publish this as https://{domain}/.well-known/did.json:");
    } else if what != "show" {
        bail!("pkg key: new or show, not {what}\n{USAGE}");
    }
    let pk = signing_key(domain)?.verifying_key().to_bytes();
    println!("{}", serde_json::to_string_pretty(&package::did_document(domain, &pk))?);
    Ok(())
}

//-------------------------------------------------------------- the checks

/// The package's manifest, checked as the engine will, and its name.
fn manifest(files: &Files, name_hint: Option<&str>, given: Option<&str>) -> Result<(String, Option<Value>)> {
    let raw = match files.iter().find(|(p, _)| p == plugin_manifest::FILE) {
        Some((_, b)) => {
            let text = std::str::from_utf8(b).map_err(|_| anyhow!("{}: not UTF-8 text", plugin_manifest::FILE))?;
            Some(plugin_manifest::parse("(package)", text).map_err(|e| anyhow!("{e}"))?)
        }
        None => None,
    };
    let declared = raw.as_ref().and_then(|m| m.get("name")).and_then(Value::as_str).map(str::to_string);
    let name = match (given, &declared) {
        (Some(g), Some(d)) if g != d => bail!("the package calls itself {d} in its plugin.yaml, not {g}: leave out --name"),
        (Some(g), _) => g.to_string(),
        (None, Some(d)) => d.clone(),
        (None, None) => name_hint.map(str::to_string).ok_or_else(|| anyhow!("can't tell the package's name: give --name"))?,
    };
    if !package::valid_name(&name) {
        bail!("{name:?} is not a package name (letters, digits, -, _ and ., starting with a letter or digit)");
    }
    if !files.iter().any(|(p, _)| !p.contains('/') && (p.ends_with(".ys") || p == plugin_manifest::FILE)) {
        bail!("{name}: not a plugin: no .ys files or {} at its top (use --subdir for a package in a folder)", plugin_manifest::FILE);
    }
    let checked = match &raw {
        Some(v) => {
            let (m, warnings) = plugin_manifest::check(&name, v).map_err(|e| anyhow!("{e}"))?;
            for w in warnings {
                eprintln!("warning: {w}");
            }
            Some(m)
        }
        None => None,
    };
    if let Some(f) = checked.as_ref().and_then(|m| m.get("license_file")).and_then(Value::as_str)
        && !files.iter().any(|(p, _)| p == f)
    {
        bail!("{name}: its {} names license_file: {f}, but the package has no such file", plugin_manifest::FILE);
    }
    if let Some(m) = checked.as_ref().and_then(Value::as_object)
        && m.get("kind").and_then(Value::as_str) == Some(plugin_manifest::WASM)
    {
        let module = plugin_manifest::wasm_of(&name, plugin_manifest::FILE, m).map_err(|e| anyhow!("{e}"))?.module;
        if !files.iter().any(|(p, _)| *p == module) {
            bail!("{name} is kind: wasm, but the package has no {module}, its module: build it first (or name it in module:)");
        }
    }
    if checked.as_ref().and_then(|m| m["kind"].as_str()) == Some(plugin_manifest::ASSETS)
        && let Some((p, _)) = files.iter().find(|(p, _)| p.ends_with(".ys"))
    {
        bail!("{name} is kind: assets, which can't have code, but it has {p}: an asset pack holds no .ys files");
    }
    Ok((name, checked))
}

/// Whether `r`, a name a plugin requires, needs no folder: a built-in
/// plugin, a capability or a native plugin.
fn needs_no_folder(r: &str) -> bool {
    gay_core::game::builtin_names().contains(&r) || gay_core::capabilities::ALL.contains(&r) || gay_ys_host::plugins::names().contains(&r)
}

/// Fetch what the plugin `name`, just added from `src` (`subdir` in it),
/// requires that the game doesn't have (docs/plugins.md, "Dependencies"):
/// from the same source when it has a folder of that name beside this
/// one (`plugins/geom` next to `plugins/trail`), else from the game's
/// registry by its full id when it was named by one and the game names a
/// registry; else a warning. `seen` stops a loop.
fn add_deps(game: &Path, name: &str, requires: &[plugin_manifest::Required], src: &Source, subdir: &str, seen: &mut std::collections::BTreeSet<String>) -> Result<()> {
    seen.insert(name.to_string());
    for (r, _, id) in requires {
        let r = r.as_str();
        if needs_no_folder(r) || game.join("plugins").join(r).is_dir() || seen.contains(r) {
            continue;
        }
        // Beside it in the same source: a sibling of its --subdir, or of
        // the folder it came from.
        let slash = |p: &Path| p.to_string_lossy().replace('\\', "/");
        let beside = match (src, Path::new(subdir).parent()) {
            (_, Some(p)) if !subdir.is_empty() => Some((src.clone(), slash(&p.join(r)))),
            (Source::Path { path }, _) if subdir.is_empty() => Path::new(path).parent().map(|p| (Source::Path { path: slash(&p.join(r)) }, String::new())),
            _ => None,
        };
        if let Some((from, sub)) = beside
            && let Ok((files, resolved, tag)) = fetch(game, &from, &sub)
            && let Ok((got, dm)) = manifest(&files, Some(r), None)
            && got == r
            && id.as_deref().is_none_or(|id| manifest_id(dm.as_ref()) == Some(id))
        {
            let hash = package::tree_hash(&files);
            let e = Entry { source: from.text(), resolved: resolved.clone(), subdir: sub.clone(), version: None, hash, purl: None, extra: Default::default() };
            let version = put_in(game, r, &files, dm.as_ref(), e, tag.as_deref(), false)?;
            println!("added {r}{} from {resolved} (required by {name})", version.map(|v| format!(" {v}")).unwrap_or_default());
            add_deps(game, r, &raw_requires(&files), &from, &sub, seen)?;
            continue;
        }
        // A registry has packages by full id only.
        if let Some(id) = id
            && let Ok(reg) = crate::registry::choose(None, Some(game))
        {
            add_reg(game, id, "", &reg, false, None, Some(name), seen)?;
            continue;
        }
        eprintln!(
            "warning: {name} needs the plugin {}, which this game doesn't have and {} has no plugins/{r} beside it: add it with `gay pkg add`",
            id.as_deref().unwrap_or(r),
            src.text()
        );
    }
    Ok(())
}

/// What a package's plugin.yaml `requires:` lists, full ids kept.
fn raw_requires(files: &Files) -> Vec<plugin_manifest::Required> {
    files
        .iter()
        .find(|(p, _)| p == plugin_manifest::FILE)
        .and_then(|(_, b)| std::str::from_utf8(b).ok())
        .and_then(|t| plugin_manifest::parse("(package)", t).ok())
        .and_then(|m| plugin_manifest::requires_with_ids(plugin_manifest::FILE, m.get("requires")).ok())
        .unwrap_or_default()
}

/// A checked manifest's `id:`.
fn manifest_id(m: Option<&Value>) -> Option<&str> {
    m.and_then(|m| m.get("id")).and_then(Value::as_str)
}

/// Turn the plugin `name` on in the game's config: add it to the one-line
/// `requires: [...]` in main.ys (docs/plugins.md, "Turning plugins on"),
/// or say how when there is none. A folder with no main.ys (the user's
/// editor plugins) has nothing to turn on.
fn turn_on(game: &Path, name: &str) -> Result<()> {
    let main = game.join("main.ys");
    let Ok(text) = fs::read_to_string(&main) else { return Ok(()) };
    if gay_formats::plugin_manifest::requires_in_source(&text).iter().any(|n| n == name || n == gay_formats::plugin_manifest::ALL_LOCAL) {
        return Ok(());
    }
    match add_to_requires(&text, name) {
        Some(new) => {
            fs::write(&main, new).with_context(|| format!("writing {}", main.display()))?;
            println!("turned {name} on: added it to config's requires: in main.ys");
        }
        None => eprintln!("warning: {name} won't load until config() names it: add `requires: [{name}]` to config() in main.ys"),
    }
    Ok(())
}

/// `text` with `name` added to its first one-line `requires: [...]` list,
/// or None when it has none.
fn add_to_requires(text: &str, name: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len() + name.len() + 2);
    let mut done = false;
    for line in text.split_inclusive('\n') {
        if !done
            && let Some(i) = line.find("requires")
            && let Some(open) = line[i..].find('[').map(|o| i + o)
            && line[i + "requires".len()..open].chars().all(|c| matches!(c, ':' | ' ' | '"' | '\''))
            && let Some(close) = line[open..].find(']').map(|c| open + c)
        {
            let inner = line[open + 1..close].trim();
            let sep = if inner.is_empty() { "" } else { ", " };
            out.push_str(&line[..open + 1]);
            out.push_str(inner);
            out.push_str(sep);
            out.push_str(name);
            out.push_str(&line[close..]);
            done = true;
        } else {
            out.push_str(line);
        }
    }
    done.then_some(out)
}

/// Did the files in `plugins/<name>/` change since the lock was written?
fn changed(game: &Path, name: &str, e: &Entry) -> Result<Option<bool>> {
    let d = game.join("plugins").join(name);
    if !d.is_dir() {
        return Ok(None);
    }
    Ok(Some(package::tree_hash(&read_tree(&d)?) != e.hash))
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
#[allow(clippy::too_many_arguments)]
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
fn upload_file(game: &Path, r: &Value) -> Result<Value> {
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
fn pack_game(game: &Path, r: &Value) -> Result<Value> {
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
fn pack_assets(game: &Path, r: &Value) -> Result<Value> {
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
fn pack(dir: &Path, out: Option<&Path>, sign: bool, undocumented: crate::Undocumented) -> Result<()> {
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
fn undocumented_warning(name: &str, dir: &str, undoc: &[(String, usize, String)]) -> Option<String> {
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
fn pack_bytes_for_registry(dir: &Path, undocumented: crate::Undocumented) -> Result<crate::registry::Packed> {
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

/// `files` (without `.gay/`) with their `index` (YAML) and `signature`
/// as a `.gay`: one top folder `top`, files in path order, the
/// `.gay-package` zip comment and fixed timestamps, so the same files give
/// the same bytes. `pkg pack` and `gay bundle --out FILE.gay` write this.
pub fn gay_archive(top: &str, files: &Files, index: &str, signature: Option<&str>) -> Result<Vec<u8>> {
    use std::io::Write;
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    z.set_comment(package::GAY_COMMENT)?;
    let mut sorted: Vec<(&str, &[u8])> = files.iter().map(|(p, b)| (p.as_str(), b.as_slice())).collect();
    sorted.push((package::INDEX, index.as_bytes()));
    if let Some(sig) = signature {
        sorted.push((package::SIGNATURE, sig.as_bytes()));
    }
    sorted.sort_by(|a, b| a.0.cmp(b.0));
    for (p, b) in sorted {
        z.start_file(format!("{top}/{p}"), zip_options(p))?;
        z.write_all(b)?;
    }
    Ok(z.finish()?.into_inner())
}

/// [`package::index`] as the YAML `pkg pack` writes: the package's name, format,
/// hash and so on first, and the (long) file list last, so a person
/// reading `.gay/index.yaml` sees the hash without scrolling.
pub fn index_yaml(index: &Value) -> String {
    use gay_formats::yaml_out::{keys, to_yaml};
    let Some(m) = index.as_object() else { return to_yaml(index) };
    let mut out = String::new();
    for k in keys(m).into_iter().filter(|k| *k != "files") {
        match &m[k.as_str()] {
            // A map (a game package's `game:`) as a block, which every YAML reader takes.
            v @ Value::Object(_) => out.push_str(&to_yaml(&serde_json::json!({k: v}))),
            v => out.push_str(&format!("{k}: {}", to_yaml(v))),
        }
    }
    match m.get("files").and_then(Value::as_array) {
        Some(a) if !a.is_empty() => out.push_str(&to_yaml(&serde_json::json!({"files": a}))),
        _ => out.push_str("files: []\n"),
    }
    out
}

/// Files that are compressed already (images, sounds, meshes, archives)
/// are stored, so they can be read straight out of the `.gay`; the rest
/// is deflated. Timestamps are fixed, so the same files give the same bytes.
fn zip_options(path: &str) -> zip::write::SimpleFileOptions {
    const STORED: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "ogg", "mp3", "flac", "glb", "zip", "gay", "gz", "woff2"];
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    let method = if STORED.contains(&ext.as_str()) { zip::CompressionMethod::Stored } else { zip::CompressionMethod::Deflated };
    zip::write::SimpleFileOptions::default().compression_method(method).last_modified_time(zip::DateTime::default())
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
