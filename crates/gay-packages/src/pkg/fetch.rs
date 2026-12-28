//! Getting a package's files from its source (git, an archive, a GitHub release or a folder),
//! reading them and writing them into `plugins/`.

use anyhow::{anyhow, bail, Context, Result};
use gay_formats::load::load;
use gay_formats::load_archive::{safe_path, Files as ArchiveFiles};
use gay_formats::package::{self, parse_source, Entry, Files, Source, LOCK_FILE};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The most bytes an archive download may be.
const MAX_DOWNLOAD: u64 = 64 << 20;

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
pub(super) fn write_package(game: &Path, name: &str, files: &Files) -> Result<()> {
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
pub(super) struct TempDir(pub(super) PathBuf);

impl TempDir {
    pub(super) fn new() -> Result<TempDir> {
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
pub(super) fn fetch(game: &Path, src: &Source, subdir: &str) -> Result<(Files, String, Option<String>)> {
    fetch_all(game, src, subdir).map(|f| (f.files, f.resolved, f.tag))
}

/// What [`fetch_all`] got.
pub(super) struct Fetched {
    pub(super) files: Files,
    pub(super) resolved: String,
    /// The git tag the source named, if it was one.
    pub(super) tag: Option<String>,
    /// An archive's `.gay/signature.json`.
    pub(super) signature: Option<Vec<u8>>,
}

/// [`fetch`], with the package's signature when it has one.
pub(super) fn fetch_all(game: &Path, src: &Source, subdir: &str) -> Result<Fetched> {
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
pub(super) fn resolved_source(e: &Entry) -> Result<Source> {
    parse_source(&e.resolved).map_err(|m| anyhow!("{LOCK_FILE}: {m}"))
}
