//! Packages: plugins that `gay pkg` fetched from somewhere, and the
//! `plugins.lock` file that says where from (docs/plugins.md, "Packages").
//!
//! A package is a plugin folder, `plugins/<name>/`, copied into the game
//! (vendored), so the engine never fetches anything while a game runs: the
//! browser, bundles, replays and online play see plain plugin folders. The
//! lock records, per package, the source that was asked for, what it resolved
//! to (an exact git commit or archive URL), and a hash of the files as
//! installed. The hash is over the unpacked files, never over the download,
//! so the same package from git, an archive mirror or (later) an npm or OCI
//! registry has the same hash.
//!
//! Sources are URLs whose scheme picks how to fetch them ([`Source`]):
//! `git+https:` (`git+ssh:`, `git+file:`) with `#ref`, `https:` for a `.gay`
//! (a zip, what `gay pkg pack` writes), `.zip` or `.tgz`, and `path:`
//! for a local folder or archive. `npm:` and `oci://` are kept
//! for later: this engine names them and says it can't fetch them yet, and
//! a scheme it doesn't know at all needs a newer engine.
//!
//! This file has no IO (crates/gay-packages/src/pkg/fetch.rs does the fetching and the files), and
//! depends on load.rs and load_archive.rs only (crates/fuzz-cases has the
//! `package-lock` fuzz case).

use base64::Engine as _;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

/// The lock file's name, next to the game's `main.ys`.
pub const LOCK_FILE: &str = "plugins.lock";

/// The newest lock format this engine reads and writes.
pub const LOCK_FORMAT: u64 = 2;

/// Where a package comes from.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    /// A git repository (`git+https://host/repo#ref`; the URL without `git+`)
    /// and the branch, tag or commit to take (None: the default branch).
    Git { url: String, rev: Option<String> },
    /// A `.gay` (a zip), `.zip` or `.tgz` archive at an `https:` URL.
    Archive { url: String },
    /// A folder or archive file on this machine, as written (relative to
    /// the game's folder).
    Path { path: String },
    /// A package by its full id from a registry (`reg:bogay.dev/trail@^1.2`;
    /// unscoped names are the built-in plugins'): the newest
    /// version that fits `range` ("" for any). Which registry is not part of
    /// the source: `--registry`, `GAY_REGISTRY` or the game's plugins.yaml
    /// says, and the lock keeps it beside the entry.
    Registry { name: String, range: String },
    /// A GitHub release's package file (`github:someone/gay-trail@v1.2`):
    /// the `.gay` (or `.zip`, `.tgz`) asset of the release with that tag,
    /// or of the newest release (`tag` None, `@latest` or nothing). It
    /// resolves to the asset's https URL, an [`Source::Archive`].
    GitHub { owner: String, repo: String, tag: Option<String> },
}

/// Read a source as written in the lock or given to `pkg add`. A bare path
/// (`../shared/trail`, `/abs/dir`) is a `path:` source.
pub fn parse_source(s: &str) -> Result<Source, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("an empty package source".into());
    }
    if let Some(rest) = s.strip_prefix("git+") {
        let (url, rev) = match rest.split_once('#') {
            Some((u, r)) => (u, (!r.is_empty()).then(|| r.to_string())),
            None => (rest, None),
        };
        let ok = ["https://", "http://", "ssh://", "file://"].iter().any(|p| url.starts_with(p));
        if !ok || url.len() <= "file://".len() {
            return Err(format!("{s}: a git source is git+https://, git+ssh:// or git+file:// and the repository's URL"));
        }
        if rev.as_deref().is_some_and(|r| r.starts_with('-') || r.contains(char::is_whitespace)) {
            return Err(format!("{s}: the part after # should be a branch, tag or commit"));
        }
        return Ok(Source::Git { url: url.to_string(), rev });
    }
    if s.starts_with("https://") || s.starts_with("http://") {
        return Ok(Source::Archive { url: s.to_string() });
    }
    if let Some(r) = s.strip_prefix("reg:") {
        let (name, range) = r.split_once('@').unwrap_or((r, ""));
        if parse_id(name).is_err() {
            return Err(format!("{s}: a registry source is reg:<owner>/<name> or reg:<owner>/<name>@<range>, such as reg:bogay.dev/trail@^1.2 (names without an owner are the built-in plugins')"));
        }
        Range::parse(range).map_err(|e| format!("{s}: {e}"))?;
        return Ok(Source::Registry { name: name.to_string(), range: range.trim().to_string() });
    }
    if let Some(r) = s.strip_prefix("github:") {
        let (path, tag) = match r.split_once('@') {
            Some((p, t)) => (p, (!t.is_empty() && t != "latest").then(|| t.to_string())),
            None => (r, None),
        };
        let ok = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && p != "." && p != "..";
        let tag_ok = tag.as_deref().is_none_or(|t| !t.starts_with('-') && !t.contains(|c: char| c.is_whitespace() || "/?#%".contains(c)));
        return match path.split_once('/') {
            Some((o, repo)) if ok(o) && ok(repo) && tag_ok => Ok(Source::GitHub { owner: o.to_string(), repo: repo.to_string(), tag }),
            _ => Err(format!("{s}: a GitHub release source is github:<owner>/<repo>@<tag>, such as github:someone/gay-trail@v1.2 (no @tag: the newest release)")),
        };
    }
    if let Some(p) = s.strip_prefix("path:") {
        if p.is_empty() {
            return Err("path: needs a folder".into());
        }
        return Ok(Source::Path { path: p.to_string() });
    }
    for (scheme, what) in [("npm:", "npm registry"), ("oci://", "OCI registry")] {
        if s.starts_with(scheme) {
            return Err(format!(
                "{s}: GAY Engine {} can't fetch packages from an {what} yet: use git+https://, an https:// .zip or .tgz, or a folder",
                crate::version::VERSION
            ));
        }
    }
    if let Some((scheme, _)) = s.split_once(':')
        && scheme.len() > 1
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    {
        return Err(format!(
            "{s}: GAY Engine {} doesn't know the source {scheme}: (it knows github:, reg:, git+https:, https:, path:); a newer engine may",
            crate::version::VERSION
        ));
    }
    Ok(Source::Path { path: s.to_string() })
}

impl Source {
    /// The source as the lock writes it.
    pub fn text(&self) -> String {
        match self {
            Source::Git { url, rev: Some(r) } => format!("git+{url}#{r}"),
            Source::Git { url, rev: None } => format!("git+{url}"),
            Source::Archive { url } => url.clone(),
            Source::Path { path } => format!("path:{path}"),
            Source::Registry { name, range } if range.is_empty() => format!("reg:{name}"),
            Source::Registry { name, range } => format!("reg:{name}@{range}"),
            Source::GitHub { owner, repo, tag: Some(t) } => format!("github:{owner}/{repo}@{t}"),
            Source::GitHub { owner, repo, tag: None } => format!("github:{owner}/{repo}"),
        }
    }
}

/// The download URL of the package file in a GitHub release (the API's
/// answer, `{assets: [{name, browser_download_url}]}`): its one `.gay`
/// asset, or else its one `.zip`, `.tgz` or `.tar.gz`. With several, the
/// one named after `want` (`trail-1.2.gay` for `trail`), else an error
/// that lists them.
pub fn release_asset(release: &Value, want: &str) -> Result<String, String> {
    let assets: Vec<(&str, &str)> = release["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| Some((a["name"].as_str()?, a["browser_download_url"].as_str()?)))
        .filter(|(_, u)| u.starts_with("https://") || u.starts_with("http://"))
        .collect();
    let tag = release["tag_name"].as_str().unwrap_or("the release");
    for exts in [&[".gay"][..], &[".zip", ".tgz", ".tar.gz"]] {
        let found: Vec<&(&str, &str)> = assets.iter().filter(|(n, _)| exts.iter().any(|e| n.ends_with(e))).collect();
        match found.as_slice() {
            [] => continue,
            [(_, u)] => return Ok(u.to_string()),
            many => {
                let named: Vec<&&(&str, &str)> =
                    many.iter().filter(|(n, u)| name_from_source(&Source::Archive { url: u.to_string() }).as_deref() == Some(want) || *n == want).collect();
                if let [(_, u)] = named.as_slice() {
                    return Ok(u.to_string());
                }
                let names: Vec<&str> = many.iter().map(|(n, _)| *n).collect();
                return Err(format!("{tag} has several package files ({}): add the one you want by its URL", names.join(", ")));
            }
        }
    }
    Err(format!("{tag} has no .gay (or .zip, .tgz) file: its author can make one with `gay pkg pack` and attach it to the release"))
}

/// Is `name` a name a package's folder may have: letters, digits, `-`, `_`
/// and `.`, starting with a letter or digit.
pub fn valid_name(name: &str) -> bool {
    let mut c = name.chars();
    c.next().is_some_and(|f| f.is_ascii_alphanumeric())
        && c.all(|ch| ch.is_ascii_alphanumeric() || "-_.".contains(ch))
        && name.len() <= 64
}

/// A name for a package from where it comes from, when its manifest has
/// none: the last part of the URL or path, without `.git`, the archive's
/// extension or a trailing `-1.2.0` / `-v1.2`.
pub fn name_from_source(src: &Source) -> Option<String> {
    let s = match src {
        Source::Registry { name, .. } => return Some(short_name(name).to_string()),
        Source::GitHub { repo, .. } => repo.as_str(),
        Source::Git { url, .. } => url.as_str(),
        Source::Archive { url } => url.split(['?', '#']).next().unwrap_or(url),
        Source::Path { path } => path.as_str(),
    };
    let last = s.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next()?;
    let mut n = last.strip_suffix(".git").unwrap_or(last);
    let mut archive = matches!(src, Source::Archive { .. });
    for ext in [".gay", ".zip", ".tgz", ".tar.gz"] {
        if let Some(stem) = n.strip_suffix(ext) {
            n = stem;
            archive = true;
        }
    }
    if archive
        && let Some((head, tail)) = n.rsplit_once('-')
        && tail.trim_start_matches('v').starts_with(|c: char| c.is_ascii_digit())
    {
        n = head;
    }
    valid_name(n).then(|| n.to_string())
}

//------------------------------------------------------------- versions

/// A package version in a registry: `major.minor.patch`, maybe with a
/// pre-release (`1.2.0-beta.1`). `1.2` reads as 1.2.0, `1` as 1.0.0. A pre-release sorts
/// before its release; two pre-releases sort as text.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// Sorts before any pre-release text: a release is newer.
    release: bool,
    pub pre: String,
}

impl Version {
    pub fn parse(v: &str) -> Option<Version> {
        let v = v.trim();
        let v = v.strip_prefix('v').unwrap_or(v);
        let (nums, pre) = match v.split_once('-') {
            Some((n, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '.') => (n, p),
            Some(_) => return None,
            None => (v, ""),
        };
        let mut it = nums.split('.');
        let num = |p: Option<&str>| -> Option<u64> {
            let p = p?;
            // No leading zeros or signs: "01" is not a version part.
            if p.is_empty() || p.len() > 1 && p.starts_with('0') || !p.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            p.parse().ok()
        };
        let major = num(it.next())?;
        let minor = match it.next() {
            Some(p) => num(Some(p))?,
            None => 0,
        };
        let patch = match it.next() {
            Some(p) => num(Some(p))?,
            None => 0,
        };
        if it.next().is_some() {
            return None;
        }
        Some(Version { major, minor, patch, release: pre.is_empty(), pre: pre.to_string() })
    }

    /// Exactly `major.minor.patch[-pre]`, as a registry keeps versions.
    pub fn parse_full(v: &str) -> Option<Version> {
        let p = Version::parse(v)?;
        (p.to_string() == v).then_some(p)
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if !self.pre.is_empty() {
            write!(f, "-{}", self.pre)?;
        }
        Ok(())
    }
}

/// Which versions a `reg:` source takes (Cargo's caret and tilde): `^1.2`
/// is 1.2.0 up to 2.0.0, `^0.2` 0.2.x, `^0.0.3` only 0.0.3, `~1.2` 1.2.x,
/// `>=1.2` that or newer, `1.2.3` or `=1.2.3` exactly that (`1.2` any
/// 1.2.x, `1` any 1.x), and nothing (or `*`) any. A pre-release is only taken when the range names it
/// exactly.
#[derive(Debug, Clone, PartialEq)]
pub enum Range {
    Any,
    /// Below the first, at least the second.
    Between(Version, Version),
    AtLeast(Version),
    Exact(Version),
}

impl Range {
    pub fn parse(r: &str) -> Result<Range, String> {
        let r = r.trim();
        if r.is_empty() || r == "*" {
            return Ok(Range::Any);
        }
        let bad = || format!("{r:?} is not a version range: use ^1.2, ~1.2.3, >=1.2, 1.2.3 or nothing for any");
        let (op, v) = [">=", "^", "~", "="].iter().find_map(|op| r.strip_prefix(op).map(|v| (*op, v))).unwrap_or(("", r));
        let v = v.trim();
        let parts = v.split('-').next().unwrap_or("").split('.').count();
        let low = Version::parse(v).ok_or_else(bad)?;
        let below = |major: u64, minor: u64| Version { major, minor, patch: 0, release: true, pre: String::new() };
        Ok(match op {
            ">=" => Range::AtLeast(low),
            _ if parts > 3 || !low.pre.is_empty() && parts < 3 => return Err(bad()),
            "^" if low.major > 0 || parts == 1 => Range::Between(below(low.major + 1, 0), low),
            "^" if low.minor > 0 || parts == 2 => Range::Between(below(0, low.minor + 1), low),
            "^" => Range::Exact(low),
            "~" | "" | "=" if parts == 1 => Range::Between(below(low.major + 1, 0), low),
            "~" | "" | "=" if parts == 2 || op == "~" => Range::Between(below(low.major, low.minor + 1), low),
            _ => Range::Exact(low),
        })
    }

    pub fn matches(&self, v: &Version) -> bool {
        match self {
            Range::Exact(e) => v == e,
            _ if !v.pre.is_empty() => false,
            Range::Any => true,
            Range::AtLeast(lo) => v >= lo,
            Range::Between(hi, lo) => v >= lo && v < hi,
        }
    }
}

//------------------------------------------------------------- registries

/// One version of a package in a registry's index.
#[derive(Debug, Clone, PartialEq)]
pub struct Published {
    pub version: Version,
    /// Where its `.gay` is: a URL, or a path from the registry's top.
    pub file: String,
    /// [`tree_hash`] of its files.
    pub hash: String,
    /// The plugins it requires: name (a full id when it gave one), and the
    /// oldest version it needs.
    pub requires: Vec<(String, Option<String>)>,
    /// The GAY Engine it needs (its plugin.yaml `engine`).
    pub engine: Option<String>,
    /// The files it is for, as their names' ends (its plugin.yaml `opens`).
    pub opens: Vec<String>,
    /// Taken back by its owner: never picked for a new add, but a lock
    /// that names it still installs it.
    pub yanked: bool,
}

/// A registry's `index/<name>.json`: `{"name" "description"? "versions"
/// [{"version" "file" "hash" "requires"? "engine"? "opens"? "yanked"?}]}`.
#[derive(Debug, Clone, PartialEq)]
pub struct RegIndex {
    pub name: String,
    pub description: Option<String>,
    pub versions: Vec<Published>,
}

/// Check a registry index (InputKind::Registry, read with load::Json).
pub fn reg_index_from(v: &Value) -> Result<RegIndex, String> {
    let m = v.as_object().ok_or("a registry index should be a map with name and versions")?;
    let name = m.get("name").and_then(Value::as_str).filter(|n| parse_id(n).is_ok()).ok_or("a registry index needs the package's full name (owner/name)")?.to_string();
    let description = m.get("description").and_then(Value::as_str).map(str::to_string);
    let mut versions = Vec::new();
    for e in m.get("versions").and_then(Value::as_array).ok_or_else(|| format!("{name}: the index has no versions list"))? {
        let at = |k: &str| format!("{name}: a version's {k} is missing or wrong");
        let text = |k: &str| e.get(k).and_then(Value::as_str);
        let version = text("version").and_then(Version::parse_full).ok_or_else(|| at("version"))?;
        let file = text("file").filter(|f| !f.is_empty()).ok_or_else(|| at("file"))?.to_string();
        let hash = text("hash").filter(|h| h.starts_with("sha256-")).ok_or_else(|| at("hash"))?.to_string();
        let requires = crate::plugin_manifest::requires_with_ids(&format!("{name} {version}"), e.get("requires"))?.into_iter().map(|(n, v, id)| (id.unwrap_or(n), v)).collect();
        let engine = text("engine").map(str::to_string);
        let yanked = e.get("yanked").and_then(Value::as_bool).unwrap_or(false);
        let opens = crate::plugin_manifest::opens_of(&format!("{name} {version}"), e.get("opens"))?;
        versions.push(Published { version, file, hash, requires, engine, opens, yanked });
    }
    Ok(RegIndex { name, description, versions })
}

/// A package in a registry's `index.json`: its newest version.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    /// Its full id, `<owner>/<name>`.
    pub name: String,
    pub version: Version,
    pub description: String,
    /// [`tree_hash`] of that version's files.
    pub hash: String,
    /// The files it is for, as their names' ends.
    pub opens: Vec<String>,
}

/// Check a registry's `index.json`, the list of its packages (read with
/// load::Json): `{"packages" [{"name" "version" "hash" "description"?
/// "opens"?}]}`.
pub fn reg_list_from(v: &Value) -> Result<Vec<Listed>, String> {
    let list = v.get("packages").and_then(Value::as_array).ok_or("a registry's index.json needs a packages list")?;
    let mut out = Vec::with_capacity(list.len());
    for e in list {
        let text = |k: &str| e.get(k).and_then(Value::as_str);
        let name = text("name").filter(|n| parse_id(n).is_ok()).ok_or("a package in index.json needs its full name (owner/name)")?.to_string();
        let version = text("version").and_then(Version::parse_full).ok_or_else(|| format!("{name}: its version in index.json is missing or wrong"))?;
        let hash = text("hash").filter(|h| h.starts_with("sha256-")).ok_or_else(|| format!("{name}: its hash in index.json is missing or wrong"))?.to_string();
        let opens = crate::plugin_manifest::opens_of(&name, e.get("opens"))?;
        out.push(Listed { name, version, description: text("description").unwrap_or_default().to_string(), hash, opens });
    }
    Ok(out)
}

/// `list` as an `index.json` ([`reg_list_from`]).
pub fn reg_list_json(list: &[Listed]) -> Value {
    let packages: Vec<Value> = list
        .iter()
        .map(|p| {
            let mut m = json!({"name": p.name, "version": p.version.to_string(), "description": p.description, "hash": p.hash});
            if let (Some(m), false) = (m.as_object_mut(), p.opens.is_empty()) {
                m.insert("opens".into(), json!(p.opens));
            }
            m
        })
        .collect();
    json!({ "packages": packages })
}

impl RegIndex {
    /// The package as `index.json` lists it: its newest version that isn't
    /// yanked, or None. A pre-release only when there is no other, since a
    /// range doesn't take one either ([`Range::matches`]).
    pub fn listed(&self) -> Option<Listed> {
        let p = self.versions.iter().filter(|p| !p.yanked).max_by_key(|p| (p.version.release, &p.version))?;
        Some(Listed { name: self.name.clone(), version: p.version.clone(), description: self.description.clone().unwrap_or_default(), hash: p.hash.clone(), opens: p.opens.clone() })
    }

    /// The newest version that fits `range`, isn't yanked and runs on this
    /// engine, or why there is none.
    pub fn pick(&self, range: &Range) -> Result<&Published, String> {
        let fits: Vec<&Published> = self.versions.iter().filter(|p| range.matches(&p.version) && !p.yanked).collect();
        let runs = |p: &&&Published| crate::version::check_engine_for(p.engine.as_ref().map(|e| json!(e)).as_ref(), "", "").is_ok();
        if let Some(p) = fits.iter().filter(runs).max_by(|a, b| a.version.cmp(&b.version)) {
            return Ok(p);
        }
        if let Some(p) = fits.iter().max_by(|a, b| a.version.cmp(&b.version)) {
            return Err(format!(
                "{} {} needs GAY Engine {}, newer than this one ({}): update the engine",
                self.name,
                p.version,
                p.engine.as_deref().unwrap_or("?"),
                crate::version::VERSION
            ));
        }
        let all: Vec<String> = self.versions.iter().filter(|p| !p.yanked).map(|p| p.version.to_string()).collect();
        Err(if all.is_empty() { format!("{} has no versions to install", self.name) } else { format!("no version of {} fits that range (it has {})", self.name, all.join(", ")) })
    }
}

/// A package's files: `/`-separated paths and bytes.
pub type Files = Vec<(String, Vec<u8>)>;

/// The hash the lock keeps for a package's files, in Subresource Integrity
/// form (`sha256-<base64>`): SHA-256 over each file in path order, as its
/// path, a 0 byte, its length (8 bytes, little-endian) and its bytes.
pub fn tree_hash(files: &[(String, Vec<u8>)]) -> String {
    let mut sorted: Vec<&(String, Vec<u8>)> = files.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let mut h = Sha256::new();
    for (p, b) in sorted {
        h.update(p.as_bytes());
        h.update([0]);
        h.update((b.len() as u64).to_le_bytes());
        h.update(b);
    }
    format!("sha256-{}", base64::engine::general_purpose::STANDARD.encode(h.finalize()))
}

/// Where a `.gay` keeps what `pkg pack` writes about the package, at the
/// package's top: the index, and room for more later. Not part of the
/// package: it is left out when installing and from the hash.
pub const META_DIR: &str = ".gay";
/// The `.gay` index (docs/plugins.md, "The .gay file").
pub const INDEX: &str = ".gay/index.yaml";
/// The index format this engine writes and reads.
pub const INDEX_FORMAT: u64 = 1;
/// The zip comment that tells a `.gay` from a renamed zip.
pub const GAY_COMMENT: &str = "gay-package 1";

/// The index `kind` of a game package (`gay bundle --out FILE.gay`): a
/// whole game, not a plugin. Plugin kinds are in plugin.yaml; this one is
/// only in the index, since a game has no plugin.yaml.
pub const GAME_KIND: &str = "game";

/// The `kind` an index (`text`) gives, if it parses and has one.
pub fn index_kind(text: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(text).ok()?;
    let v = crate::load::load::<crate::load::Yaml>(text).ok()?.0;
    v.get("kind").and_then(Value::as_str).map(str::to_string)
}

/// The SHA-256 of `b` in hex, as the index lists each file's.
pub fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
}

/// Is `p` a path that is `.gay/...` to a file system that ignores case
/// (`.GAY/signature.json`) but not to the engine? A game package may not
/// have one: on such a disk it would stand in for the engine's own
/// `.gay/` files, and its writes there could go through to another copy.
pub fn meta_lookalike(p: &str) -> bool {
    let prefix = format!("{META_DIR}/");
    p.get(..prefix.len()).is_some_and(|h| h.eq_ignore_ascii_case(&prefix)) && !p.starts_with(&prefix)
}

/// Take the `.gay/` files out of a package's: the files, and the index's
/// bytes if there is one.
pub fn split_meta(files: Files) -> (Files, Option<Vec<u8>>) {
    let prefix = format!("{META_DIR}/");
    let mut index = None;
    let mut out = Vec::new();
    for (p, b) in files {
        if p == INDEX {
            index = Some(b);
        } else if !p.starts_with(&prefix) {
            out.push((p, b));
        }
    }
    (out, index)
}

/// The index `pkg pack` writes for `files` (without `.gay/`): the format, the
/// package's name, version and kind, its hash, and each file's path, size
/// and SHA-256, in path order.
pub fn index(name: &str, version: Option<&str>, kind: Option<&str>, files: &[(String, Vec<u8>)]) -> Value {
    let mut sorted: Vec<&(String, Vec<u8>)> = files.iter().collect();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));
    let list: Vec<Value> = sorted.iter().map(|(p, b)| json!({"path": p, "size": b.len(), "sha256": sha256_hex(b)})).collect();
    let mut m = Map::new();
    m.insert("format".into(), json!(INDEX_FORMAT));
    m.insert("name".into(), json!(name));
    if let Some(v) = version {
        m.insert("version".into(), json!(v));
    }
    if let Some(k) = kind {
        m.insert("kind".into(), json!(k));
    }
    m.insert("hash".into(), json!(tree_hash(files)));
    m.insert("files".into(), Value::Array(list));
    Value::Object(m)
}


/// Check a `.gay` index (`text`) against the files that came with it. The
/// hash is always worked out again from the files; the index only lets a
/// damaged or edited archive be caught and named. An error names the first
/// file that differs.
pub fn check_index(text: &[u8], files: &[(String, Vec<u8>)]) -> Result<(), String> {
    let text = std::str::from_utf8(text).map_err(|_| format!("{INDEX}: not UTF-8 text"))?;
    let v = crate::load::load::<crate::load::Yaml>(text).map_err(|e| format!("{INDEX}: {e}"))?.0;
    match v.get("format").and_then(Value::as_u64) {
        Some(f) if f > INDEX_FORMAT => {
            return Err(format!("{INDEX}: format {f} is newer than this engine reads ({INDEX_FORMAT}): a newer GAY Engine made it"));
        }
        Some(_) => {}
        None => return Err(format!("{INDEX}: no format: number")),
    }
    let want = v.get("hash").and_then(Value::as_str).ok_or_else(|| format!("{INDEX}: no hash"))?;
    let got = tree_hash(files);
    if want == got {
        return Ok(());
    }
    let listed: Vec<(&str, &str)> = v
        .get("files")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| Some((f.get("path")?.as_str()?, f.get("sha256")?.as_str()?)))
        .collect();
    // Maps, so a big (or hostile) index costs one pass, not files x entries.
    let have: std::collections::HashMap<&str, &[u8]> = files.iter().map(|(p, b)| (p.as_str(), b.as_slice())).collect();
    let named: std::collections::HashSet<&str> = listed.iter().map(|(p, _)| *p).collect();
    let why = listed
        .iter()
        .find_map(|(p, h)| match have.get(p) {
            None => Some(format!("{p} is missing")),
            Some(b) if sha256_hex(b) != *h => Some(format!("{p} changed")),
            _ => None,
        })
        .or_else(|| files.iter().find(|(p, _)| !named.contains(p.as_str())).map(|(p, _)| format!("{p} is not in the index")))
        .unwrap_or_else(|| "the index's hash is wrong".into());
    Err(format!("the archive doesn't match its {INDEX}: {why} (the index says {want}, the files give {got}): it was damaged or edited after packing"))
}

/// Archives often hold one folder (`repo-1.2.0/` from GitHub, `package/`
/// from npm): when every file is under the same first folder, drop it.
pub fn strip_top(files: Files) -> Files {
    let top = |p: &str| p.split_once('/').map(|(t, _)| t.to_string());
    let Some(first) = files.first().and_then(|(p, _)| top(p)) else { return files };
    if !files.iter().all(|(p, _)| top(p).as_deref() == Some(first.as_str())) {
        return files;
    }
    files.into_iter().map(|(p, b)| (p.split_once('/').map_or("", |(_, rest)| rest).to_string(), b)).collect()
}

/// Only the files under `subdir` (a package in a folder of a bigger
/// repository), with that folder dropped from their paths.
pub fn take_subdir(files: Files, subdir: &str) -> Result<Files, String> {
    let sub = subdir.trim_matches('/');
    if sub.is_empty() {
        return Ok(files);
    }
    let prefix = format!("{sub}/");
    let out: Files = files.into_iter().filter_map(|(p, b)| p.strip_prefix(&prefix).map(|r| (r.to_string(), b))).collect();
    if out.is_empty() {
        return Err(format!("the source has no files under {sub}/"));
    }
    Ok(out)
}

/// One package in the lock.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// What was asked for, such as `git+https://host/repo#v1.2`.
    pub source: String,
    /// What it resolved to: the same with an exact commit, or the archive's
    /// URL, or the folder.
    pub resolved: String,
    /// The folder of the source the package is in ("" for the top).
    pub subdir: String,
    /// The package's own version, from its plugin.yaml.
    pub version: Option<String>,
    /// [`tree_hash`] of the files as installed.
    pub hash: String,
    /// The package URL ([`purl`]), as `pkg` worked it out when it fetched
    /// the package (None in a format 1 lock: [`Lock::text`] works it out
    /// again, without the git tag).
    pub purl: Option<String>,
    /// Keys this engine doesn't know, kept when the lock is written again.
    pub extra: Map<String, Value>,
}

//------------------------------------------------------- owners and signatures

/// A package's signature in its `.gay` (docs/plugins.md, "Owners and
/// signatures"): `{format, id, version, hash, did, key, sig}`.
pub const SIGNATURE: &str = ".gay/signature.json";

/// The id of a key `pkg key new` makes, in its owner's DID document.
pub const KEY_FRAGMENT: &str = "gay-1";

pub use crate::plugin_manifest::{parse_id, short_name};

/// The `did:web` DID of a domain.
pub fn did_of(domain: &str) -> String {
    format!("did:web:{domain}")
}

/// What a package signature signs: its id, version and files' hash.
pub fn signed_message(id: &str, version: &str, hash: &str) -> Vec<u8> {
    format!("gay-package-signature 1\n{id}\n{version}\n{hash}\n").into_bytes()
}

/// A package's signature, as `.gay/signature.json` has it.
#[derive(Debug, Clone, PartialEq)]
pub struct Signature {
    pub id: String,
    pub version: String,
    pub hash: String,
    /// `did:web:<domain>`.
    pub did: String,
    /// The key's id in the DID document (`did:web:<domain>#gay-1`).
    pub key: String,
    pub sig: Vec<u8>,
}

impl Signature {
    /// The file's text.
    pub fn text(&self) -> String {
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let v = json!({"format": 1, "id": self.id, "version": self.version, "hash": self.hash, "did": self.did, "key": self.key, "sig": URL_SAFE_NO_PAD.encode(&self.sig)});
        format!("{}\n", serde_json::to_string_pretty(&v).unwrap_or_default())
    }
}

/// Read `.gay/signature.json`'s data.
pub fn signature_from(v: &Value) -> Result<Signature, String> {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    let t = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string).ok_or_else(|| format!("{SIGNATURE}: {k} is missing"));
    if v.get("format").and_then(Value::as_u64) != Some(1) {
        return Err(format!("{SIGNATURE}: format should be 1 (a newer engine may read this one)"));
    }
    let sig = URL_SAFE_NO_PAD.decode(t("sig")?).map_err(|_| format!("{SIGNATURE}: sig is not base64url"))?;
    let s = Signature { id: t("id")?, version: t("version")?, hash: t("hash")?, did: t("did")?, key: t("key")?, sig };
    let (domain, _) = parse_id(&s.id).map_err(|e| format!("{SIGNATURE}: {e}"))?;
    if s.did != did_of(&domain) {
        return Err(format!("{SIGNATURE}: {} is signed by {}, not by its owner {}", s.id, s.did, did_of(&domain)));
    }
    if !s.key.starts_with(&format!("{}#", s.did)) {
        return Err(format!("{SIGNATURE}: the key {} is not one of {}'s", s.key, s.did));
    }
    Ok(s)
}

/// Check `s` against the package it came with (its manifest's `id` and
/// `version`, its files' `hash`) and its owner's DID document `doc`
/// (`https://<domain>/.well-known/did.json`). Gives the key, multibase.
pub fn verify_signature(s: &Signature, id: Option<&str>, version: Option<&str>, hash: &str, doc: &Value) -> Result<String, String> {
    if id != Some(s.id.as_str()) {
        return Err(format!("the signature is for {}, but the package's plugin.yaml says id: {}", s.id, id.unwrap_or("(none)")));
    }
    if version != Some(s.version.as_str()) || hash != s.hash {
        return Err(format!("the signature is for {} {} with files {}, not these ({} {hash})", s.id, s.version, s.hash, version.unwrap_or("?")));
    }
    verify_did_signed(doc, &s.did, &s.key, &signed_message(&s.id, &s.version, &s.hash), &s.sig)
        .map_err(|e| format!("the signature of {} {}: {e}", s.id, s.version))
}

/// Check that `sig` (Ed25519) signs `message` with the key `key` that
/// `did`'s DID document `doc` lists for signing. The key, as multibase.
pub fn verify_did_signed(doc: &Value, did: &str, key: &str, message: &[u8], sig: &[u8]) -> Result<String, String> {
    let pk = did_key(doc, did, key)?;
    let vk = ed25519_dalek::VerifyingKey::from_bytes(&pk).map_err(|_| format!("{key}: not an Ed25519 key"))?;
    let sig = ed25519_dalek::Signature::from_slice(sig).map_err(|_| "not an Ed25519 signature".to_string())?;
    vk.verify_strict(message, &sig).map_err(|_| format!("it doesn't match {did}'s key {key}"))?;
    Ok(multibase_key(&pk))
}

/// What the owner signs to yank (or, `yanked` false, put back) a version
/// of the package `id`, at `time_ms` (Unix ms; a registry takes it for a
/// few minutes): `gay-package-yank 1\n{id}\n{version}\n{true|false}\n{time}\n`.
pub fn yank_message(id: &str, version: &str, yanked: bool, time_ms: u64) -> Vec<u8> {
    format!("gay-package-yank 1\n{id}\n{version}\n{yanked}\n{time_ms}\n").into_bytes()
}

/// The Ed25519 key `key` in the DID document `doc` of `did`: a
/// `Multikey` or `Ed25519VerificationKey2020` (`publicKeyMultibase`) or a
/// `JsonWebKey2020` (`publicKeyJwk`, OKP Ed25519), which the document must
/// list for signing (`assertionMethod`) when it lists any.
pub fn did_key(doc: &Value, did: &str, key: &str) -> Result<[u8; 32], String> {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    if doc.get("id").and_then(Value::as_str) != Some(did) {
        return Err(format!("the DID document is not {did}'s"));
    }
    let full = |id: &str| if id.starts_with('#') { format!("{did}{id}") } else { id.to_string() };
    if let Some(a) = doc.get("assertionMethod").and_then(Value::as_array) {
        let listed = a.iter().any(|m| m.as_str().or_else(|| m.get("id").and_then(Value::as_str)).is_some_and(|i| full(i) == key));
        if !listed {
            return Err(format!("{did}'s DID document doesn't list {key} under assertionMethod"));
        }
    }
    let mut methods: Vec<&Value> = doc.get("verificationMethod").and_then(Value::as_array).into_iter().flatten().collect();
    methods.extend(doc.get("assertionMethod").and_then(Value::as_array).into_iter().flatten().filter(|m| m.is_object()));
    let m = methods
        .into_iter()
        .find(|m| m.get("id").and_then(Value::as_str).is_some_and(|i| full(i) == key))
        .ok_or_else(|| format!("{did}'s DID document has no key {key}"))?;
    if let Some(mb) = m.get("publicKeyMultibase").and_then(Value::as_str) {
        return key_from_multibase(mb).map_err(|e| format!("{key}: {e}"));
    }
    if let Some(j) = m.get("publicKeyJwk") {
        let x = j.get("x").and_then(Value::as_str).and_then(|x| URL_SAFE_NO_PAD.decode(x).ok());
        return match (j.get("kty").and_then(Value::as_str), j.get("crv").and_then(Value::as_str), x) {
            (Some("OKP"), Some("Ed25519"), Some(x)) if x.len() == 32 => Ok(x.as_slice().try_into().unwrap_or([0; 32])),
            _ => Err(format!("{key}: not an Ed25519 key (kty OKP, crv Ed25519)")),
        };
    }
    Err(format!("{key}: no publicKeyMultibase or publicKeyJwk"))
}

/// The Ed25519 public key a multibase Multikey (`z6Mk...`, as
/// [`multibase_key`] writes it, or the bare 32 bytes) names.
pub fn key_from_multibase(mb: &str) -> Result<[u8; 32], String> {
    let b = mb.strip_prefix('z').and_then(base58_decode).ok_or("publicKeyMultibase is not base58btc (z...)")?;
    match b.as_slice() {
        [0xed, 0x01, rest @ ..] if rest.len() == 32 => Ok(rest.try_into().unwrap_or([0; 32])),
        _ if b.len() == 32 => Ok(b.as_slice().try_into().unwrap_or([0; 32])),
        _ => Err("not an Ed25519 public key".into()),
    }
}

/// An Ed25519 public key as a multibase Multikey (`z6Mk...`).
pub fn multibase_key(pk: &[u8; 32]) -> String {
    let mut b = vec![0xed, 0x01];
    b.extend_from_slice(pk);
    format!("z{}", base58_encode(&b))
}

/// The DID document that publishes `pk` as `did:web:<domain>`'s signing
/// key, for `https://<domain>/.well-known/did.json`.
pub fn did_document(domain: &str, pk: &[u8; 32]) -> Value {
    let did = did_of(domain);
    let key = format!("{did}#{KEY_FRAGMENT}");
    json!({
        "@context": ["https://www.w3.org/ns/did/v1", "https://w3id.org/security/multikey/v1"],
        "id": did,
        "verificationMethod": [{"id": key, "type": "Multikey", "controller": did, "publicKeyMultibase": multibase_key(pk)}],
        "assertionMethod": [key],
    })
}

const B58: &[u8; 58] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

fn base58_encode(b: &[u8]) -> String {
    let zeros = b.iter().take_while(|&&x| x == 0).count();
    let mut digits: Vec<u8> = Vec::new();
    for &byte in b {
        let mut carry = byte as u32;
        for d in digits.iter_mut() {
            carry += (*d as u32) << 8;
            *d = (carry % 58) as u8;
            carry /= 58;
        }
        while carry > 0 {
            digits.push((carry % 58) as u8);
            carry /= 58;
        }
    }
    let mut s = "1".repeat(zeros);
    s.extend(digits.iter().rev().filter_map(|&d| B58.get(usize::from(d))).map(|&c| char::from(c)));
    s
}

fn base58_decode(s: &str) -> Option<Vec<u8>> {
    if s.len() > 128 {
        return None;
    }
    let zeros = s.bytes().take_while(|&c| c == b'1').count();
    let mut bytes: Vec<u8> = Vec::new();
    for c in s.bytes() {
        let mut carry = B58.iter().position(|&x| x == c)? as u32;
        for b in bytes.iter_mut() {
            carry += (*b as u32) * 58;
            *b = (carry & 0xff) as u8;
            carry >>= 8;
        }
        while carry > 0 {
            bytes.push((carry & 0xff) as u8);
            carry >>= 8;
        }
    }
    let mut out = vec![0; zeros];
    out.extend(bytes.iter().rev());
    Some(out)
}

//------------------------------------------------------------- purl

/// The package URL (purl, ECMA-427) of the package `name` whose lock entry
/// is `e`: what it is and where it came from, for notices, SBOMs and
/// scanners (docs/plugins.md, "Package URLs"). It is an output only: the
/// lock's `source` is what fetches. `tag` is the git tag the source named,
/// when `pkg` saw that it was one.
///
/// - a registry: `pkg:gay/bogay.dev/trail@1.2.0?did=did:web:bogay.dev&repository_url=<registry>`
/// - git on GitHub or Bitbucket: `pkg:github/someone/gay-trail@v1.2?vcs_url=git%2Bhttps://github.com/someone/gay-trail%40<commit>#plugins/trail`
///   by tag, `pkg:github/someone/gay-trail@<commit>` by branch or commit
/// - git anywhere else: `pkg:git/<host>/<path>/<repo>@...`, the same way
/// - a GitHub release asset: `pkg:github/someone/gay-trail@v1.2?download_url=...`
/// - any other archive, a folder, git on this machine: `pkg:generic/trail@1.2`
///   with `download_url` or `vcs_url`
pub fn purl(name: &str, e: &Entry, tag: Option<&str>) -> String {
    let version = e.version.as_deref();
    let generic = |q: &[(&str, String)]| purl_text("generic", &[], name, version, q, "");
    match (parse_source(&e.source), parse_source(&e.resolved)) {
        (Ok(Source::Registry { name: id, .. }), _) => {
            let mut q: Vec<(&str, String)> = e.extra.get("owner").and_then(Value::as_str).map(|d| ("did", d.to_string())).into_iter().collect();
            q.extend(e.extra.get("registry").and_then(Value::as_str).map(|r| ("repository_url", r.to_string())));
            let owner = parse_id(&id).map(|(d, _)| d).unwrap_or_default();
            purl_text("gay", &[owner], name, version, &q, "")
        }
        (_, Ok(Source::Git { url, rev: Some(commit) })) => {
            let vcs = vec![("vcs_url", format!("git+{url}@{commit}"))];
            match git_home(&url) {
                Some((ty, ns, repo)) => match tag {
                    Some(t) => purl_text(ty, &ns, &repo, Some(t), &vcs, &e.subdir),
                    None => purl_text(ty, &ns, &repo, Some(&commit), &[], &e.subdir),
                },
                None => purl_text("generic", &[], name, Some(tag.or(version).unwrap_or(&commit)), &vcs, ""),
            }
        }
        (_, Ok(Source::Archive { url })) => match github_release(&url) {
            Some((owner, repo, t)) => purl_text("github", &[owner], &repo, Some(&t), &[("download_url", url.clone())], &e.subdir),
            None => generic(&[("download_url", url.clone())]),
        },
        _ => generic(&[]),
    }
}

/// The purl type, namespace and name of a git repository's URL: `github`
/// and `bitbucket` for those hosts (lower case, as their purl types
/// are), `git` with the host first for any other. None for one on this
/// machine (`file://`).
fn git_home(url: &str) -> Option<(&'static str, Vec<String>, String)> {
    let rest = url.split_once("://")?.1;
    let (authority, path) = rest.split_once('/')?;
    let host = authority.rsplit('@').next()?.split(':').next()?.to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts: Vec<String> = path.split('/').filter(|p| !p.is_empty()).map(str::to_string).collect();
    let repo = parts.pop()?;
    match host.as_str() {
        "github.com" | "bitbucket.org" if let [owner] = parts.as_slice() => {
            let ty = if host == "github.com" { "github" } else { "bitbucket" };
            Some((ty, vec![owner.to_ascii_lowercase()], repo.to_ascii_lowercase()))
        }
        _ => Some(("git", std::iter::once(host).chain(parts).collect(), repo)),
    }
}

/// The owner, repository and tag of a GitHub release asset's URL
/// (`https://github.com/<owner>/<repo>/releases/download/<tag>/<file>`).
pub fn github_release(url: &str) -> Option<(String, String, String)> {
    let rest = url.strip_prefix("https://github.com/")?;
    let p: Vec<&str> = rest.split(['?', '#']).next()?.split('/').collect();
    match p.as_slice() {
        [owner, repo, "releases", "download", tag, file] if !owner.is_empty() && !repo.is_empty() && !tag.is_empty() && !file.is_empty() => {
            Some((owner.to_ascii_lowercase(), repo.to_ascii_lowercase(), purl_unescape(tag)))
        }
        _ => None,
    }
}

/// `%XX` in a URL's part as the bytes they stand for.
fn purl_unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        if c == b'%'
            && let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(c);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A purl from its parts, each percent-encoded as ECMA-427 says, the
/// qualifiers sorted by key and `subpath` without its outer slashes.
pub fn purl_text(ty: &str, namespace: &[String], name: &str, version: Option<&str>, qualifiers: &[(&str, String)], subpath: &str) -> String {
    let enc = |s: &str, keep: &str| {
        let mut o = String::new();
        for b in s.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~:".contains(&b) || keep.as_bytes().contains(&b) {
                o.push(b as char);
            } else {
                o.push_str(&format!("%{b:02X}"));
            }
        }
        o
    };
    let mut s = format!("pkg:{ty}/");
    for n in namespace {
        s.push_str(&enc(n, ""));
        s.push('/');
    }
    s.push_str(&enc(name, ""));
    if let Some(v) = version.filter(|v| !v.is_empty()) {
        s.push('@');
        s.push_str(&enc(v, ""));
    }
    let mut q: Vec<&(&str, String)> = qualifiers.iter().filter(|(_, v)| !v.is_empty()).collect();
    q.sort_by_key(|(k, _)| *k);
    for (i, (k, v)) in q.iter().enumerate() {
        s.push(if i == 0 { '?' } else { '&' });
        s.push_str(&format!("{k}={}", enc(v, "/")));
    }
    let sub: Vec<String> = subpath.split('/').filter(|p| !p.is_empty() && *p != "." && *p != "..").map(|p| enc(p, "")).collect();
    if !sub.is_empty() {
        s.push('#');
        s.push_str(&sub.join("/"));
    }
    s
}

/// `plugins.lock`: the packages by name (their folder in `plugins/`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lock {
    pub packages: std::collections::BTreeMap<String, Entry>,
}

/// The [`Lock::id`] of the game in `dir` (its plugins.lock) over the
/// packages it loads (`loaded`, crates/gay-core/src/game/ `wanted_plugins`), or None when
/// it loads none or has no lock that reads.
pub fn game_packs(dir: &std::path::Path, loaded: &[String]) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(LOCK_FILE)).ok()?;
    parse_lock(&text).ok()?.id_of(Some(loaded))
}

/// Read a lock file's text.
pub fn parse_lock(text: &str) -> Result<Lock, String> {
    let v = crate::load::load::<crate::load::Yaml>(text).map_err(|e| format!("{LOCK_FILE}: {e}"))?.0;
    lock_from(&v)
}

/// Check a lock file's data.
pub fn lock_from(v: &Value) -> Result<Lock, String> {
    let m = match v {
        Value::Null => return Ok(Lock::default()),
        Value::Object(m) => m,
        _ => return Err(format!("{LOCK_FILE}: should be a map with format and packages")),
    };
    match m.get("format") {
        None | Some(Value::Null) => {}
        Some(f) => match f.as_u64() {
            Some(n) if (1..=LOCK_FORMAT).contains(&n) => {}
            Some(n) if n > LOCK_FORMAT => {
                return Err(format!(
                    "{LOCK_FILE} is format {n}, newer than GAY Engine {} reads ({LOCK_FORMAT}): update the engine",
                    crate::version::VERSION
                ));
            }
            _ => return Err(format!("{LOCK_FILE}: format should be a whole number like {LOCK_FORMAT}, got {f}")),
        },
    }
    let mut lock = Lock::default();
    let pkgs = match m.get("packages") {
        None | Some(Value::Null) => return Ok(lock),
        Some(Value::Object(p)) => p,
        Some(other) => return Err(format!("{LOCK_FILE}: packages should be a map of name to package, got {other}")),
    };
    for (name, e) in pkgs {
        let at = format!("{LOCK_FILE}: package {name}");
        if !valid_name(name) {
            return Err(format!("{at}: not a package name (letters, digits, -, _ and .)"));
        }
        let Value::Object(e) = e else { return Err(format!("{at}: should be a map (source, resolved, hash)")) };
        let text = |k: &str, need: bool| -> Result<Option<String>, String> {
            match e.get(k) {
                Some(Value::String(s)) => Ok(Some(s.clone())),
                None | Some(Value::Null) if !need => Ok(None),
                None | Some(Value::Null) => Err(format!("{at}: {k} is missing")),
                Some(other) => Err(format!("{at}: {k} should be text, got {other}")),
            }
        };
        let source = text("source", true)?.unwrap_or_default();
        let resolved = text("resolved", false)?.unwrap_or_else(|| source.clone());
        let hash = text("hash", true)?.unwrap_or_default();
        if !hash.starts_with("sha256-") {
            return Err(format!("{at}: hash should be sha256-..., got {hash:?}"));
        }
        let subdir = text("subdir", false)?.unwrap_or_default();
        if !subdir.is_empty() && !crate::load_archive::safe_path(subdir.trim_matches('/')) {
            return Err(format!("{at}: subdir {subdir:?} should be a folder inside the source"));
        }
        let version = text("version", false)?;
        let purl = text("purl", false)?;
        if purl.as_deref().is_some_and(|p| !p.starts_with("pkg:")) {
            return Err(format!("{at}: purl should be a package URL, pkg:..., got {purl:?}"));
        }
        let extra: Map<String, Value> = e
            .iter()
            .filter(|(k, _)| !["source", "resolved", "subdir", "version", "hash", "purl"].contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        lock.packages.insert(name.clone(), Entry { source, resolved, subdir, version, hash, purl, extra });
    }
    Ok(lock)
}

/// A value as YAML text: JSON's form for strings and data is valid YAML once
/// [`crate::plugin_manifest::yaml_safe`] escapes what YAML would read back
/// differently (a NEL in a source, #1056).
fn y(v: &Value) -> String {
    crate::plugin_manifest::yaml_safe(serde_json::to_string(v).unwrap_or_default())
}

impl Lock {
    /// One short id for every package's files together (16 hex characters):
    /// SHA-256 over each package's name and [`tree_hash`], in name order.
    /// None for no packages. Two copies of a game with the same id have the
    /// same package files, wherever they were fetched from; online play and
    /// recordings compare it (docs/plugins.md, "Packages online and in
    /// replays").
    pub fn id(&self) -> Option<String> {
        self.id_of(None)
    }

    /// [`Lock::id`] over only the packages in `loaded` (the plugins the
    /// game turns on, crates/gay-core/src/game/ `wanted_plugins`), when given: one in
    /// plugins/ that `requires:` leaves off doesn't change it.
    pub fn id_of(&self, loaded: Option<&[String]>) -> Option<String> {
        let packages: Vec<(&String, &Entry)> = self.packages.iter().filter(|(n, _)| loaded.is_none_or(|l| l.contains(n))).collect();
        if packages.is_empty() {
            return None;
        }
        // The same text as crates/gay-formats/src/netcode.rs `packs_text`, which the browser
        // hashes (package.rs is also built without netcode.rs).
        let mut h = Sha256::new();
        for (name, e) in packages {
            h.update(format!("{name} {}\n", e.hash).as_bytes());
        }
        Some(h.finalize().iter().take(8).map(|b| format!("{b:02x}")).collect())
    }

    /// The lock file's text.
    pub fn text(&self) -> String {
        let mut s = String::from(
            "# Packages installed by `gay pkg` (docs/plugins.md, \"Packages\").\n\
             # Commit it with the plugins/ folders. Edit it with `gay pkg`.\n",
        );
        s.push_str(&format!("format: {LOCK_FORMAT}\n"));
        if self.packages.is_empty() {
            s.push_str("packages: {}\n");
            return s;
        }
        s.push_str("packages:\n");
        for (name, e) in &self.packages {
            s.push_str(&format!("  {}:\n", y(&json!(name))));
            s.push_str(&format!("    source: {}\n", y(&json!(e.source))));
            s.push_str(&format!("    resolved: {}\n", y(&json!(e.resolved))));
            if !e.subdir.is_empty() {
                s.push_str(&format!("    subdir: {}\n", y(&json!(e.subdir))));
            }
            if let Some(v) = &e.version {
                s.push_str(&format!("    version: {}\n", y(&json!(v))));
            }
            s.push_str(&format!("    hash: {}\n", y(&json!(e.hash))));
            let purl = e.purl.clone().unwrap_or_else(|| purl(name, e, None));
            s.push_str(&format!("    purl: {}\n", y(&json!(purl))));
            for (k, v) in &e.extra {
                s.push_str(&format!("    {}: {}\n", y(&json!(k)), y(v)));
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Strings with characters JSON writes as they are but YAML reads
    /// otherwise (fuzz/regressions/package-lock/crash-cee8da9...: a NEL in
    /// a source) read back as written.
    #[test]
    fn a_lock_keeps_characters_yaml_would_change() {
        let odd = "a\u{85}b\u{7f}c\u{9f}d\u{2028}e\u{2029}f\u{feff}g\u{202d}h";
        let mut lock = Lock::default();
        let mut extra = Map::new();
        extra.insert(format!("note{odd}"), json!([odd, {"k": odd}]));
        let e = Entry { source: format!("path:x{odd}"), resolved: format!("path:x{odd}"), hash: format!("sha256-{odd}"), extra, subdir: String::new(), version: None, purl: None };
        lock.packages.insert("p".into(), e);
        let text = lock.text();
        assert!(!text.contains('\u{85}') && text.contains("\\u0085"), "{text}");
        let back = parse_lock(&text).unwrap();
        assert_eq!(back.text(), text);
        assert_eq!(back.packages["p"].source, lock.packages["p"].source);
        assert_eq!(back.packages["p"].extra, lock.packages["p"].extra);
    }

    #[test]
    fn a_path_that_is_gay_meta_to_a_case_blind_disk_is_found() {
        for p in [".GAY/signature.json", ".Gay/verdict.json", ".gaY/x"] {
            assert!(meta_lookalike(p), "{p}");
        }
        for p in [".gay/index.yaml", ".gay/x", "gay/x", ".gayx/y", "a/.GAY/x", ".GA", "é.gay/x", "ééé/x"] {
            assert!(!meta_lookalike(p), "{p}");
        }
    }

    #[test]
    fn an_index_lists_the_files_and_catches_changes() {
        let files: Files = vec![("b.png".into(), b"bb".to_vec()), ("a.ys".into(), b"a".to_vec())];
        let i = index("t", Some("1.0"), Some("ys"), &files);
        assert_eq!(i["hash"], tree_hash(&files));
        assert_eq!(i["files"][0], json!({"path": "a.ys", "size": 1, "sha256": sha256_hex(b"a")}));
        let text = serde_json::to_string(&i).unwrap();
        check_index(text.as_bytes(), &files).unwrap();
        let mut changed = files.clone();
        changed[0].1 = b"cc".to_vec();
        assert!(check_index(text.as_bytes(), &changed).unwrap_err().contains("b.png changed"));
        assert!(check_index(text.as_bytes(), &files[..1]).unwrap_err().contains("a.ys is missing"));
        let mut more = files.clone();
        more.push(("c.ys".into(), vec![]));
        assert!(check_index(text.as_bytes(), &more).unwrap_err().contains("c.ys is not in the index"));
        assert!(check_index(b"format: 9\nhash: x\n", &files).unwrap_err().contains("newer"));
        let (rest, idx) = split_meta(vec![(INDEX.into(), b"i".to_vec()), (".gay/other".into(), vec![]), ("a".into(), vec![])]);
        assert_eq!((rest.len(), idx.as_deref()), (1, Some(&b"i"[..])));
    }

    #[test]
    fn sources_by_scheme() {
        assert_eq!(
            parse_source("git+https://github.com/a/b#v1.2").unwrap(),
            Source::Git { url: "https://github.com/a/b".into(), rev: Some("v1.2".into()) }
        );
        assert_eq!(parse_source("git+file:///tmp/r").unwrap(), Source::Git { url: "file:///tmp/r".into(), rev: None });
        assert_eq!(parse_source("https://x.org/t-1.0.zip").unwrap(), Source::Archive { url: "https://x.org/t-1.0.zip".into() });
        assert_eq!(parse_source("../shared/trail").unwrap(), Source::Path { path: "../shared/trail".into() });
        assert_eq!(parse_source("path:/a/b").unwrap(), Source::Path { path: "/a/b".into() });
        assert!(parse_source("npm:trail@1.2").unwrap_err().contains("npm registry"));
        assert!(parse_source("oci://ghcr.io/a/b:1").unwrap_err().contains("OCI"));
        assert!(parse_source("ipfs://abc").unwrap_err().contains("newer engine"));
        assert!(parse_source("git+https://h/r#--upload-pack=x").is_err());
        for s in ["git+https://a/b#v1", "https://x/y.tgz", "path:../t"] {
            assert_eq!(parse_source(s).unwrap().text(), s);
        }
    }

    #[test]
    fn names_from_sources() {
        let n = |s: &str| name_from_source(&parse_source(s).unwrap());
        assert_eq!(n("git+https://github.com/a/gay-trail.git#v1").as_deref(), Some("gay-trail"));
        assert_eq!(n("https://x.org/dl/trail-1.2.0.tgz").as_deref(), Some("trail"));
        assert_eq!(n("https://x.org/dl/trail-v2.zip?x=1").as_deref(), Some("trail"));
        assert_eq!(n("../shared/ruler/").as_deref(), Some("ruler"));
        assert_eq!(n("https://x.org/trail-1.2.0.gay").as_deref(), Some("trail"));
        assert_eq!(n("dl/trail-1.2.gay").as_deref(), Some("trail"));
        assert_eq!(n("../shared/trail-ui").as_deref(), Some("trail-ui"));
        assert!(valid_name("a.b-c_1") && !valid_name(".hidden") && !valid_name("a/b") && !valid_name(""));
    }

    #[test]
    fn the_hash_is_over_files_in_path_order() {
        let a = vec![("b.ys".to_string(), b"2".to_vec()), ("a.ys".to_string(), b"1".to_vec())];
        let b = vec![("a.ys".to_string(), b"1".to_vec()), ("b.ys".to_string(), b"2".to_vec())];
        assert_eq!(tree_hash(&a), tree_hash(&b));
        assert!(tree_hash(&a).starts_with("sha256-"));
        // Moving bytes between the path and the content changes it.
        let c = vec![("a".to_string(), b"b".to_vec())];
        let d = vec![("ab".to_string(), b"".to_vec())];
        assert_ne!(tree_hash(&c), tree_hash(&d));
    }

    #[test]
    fn ids_and_signatures() {
        assert_eq!(parse_id("bogay.dev/trail").unwrap(), ("bogay.dev".to_string(), "trail".to_string()));
        assert_eq!(parse_id("someone.github.io/gay-trail").unwrap().0, "someone.github.io");
        for bad in ["trail", "bogay/trail", "Bogay.dev/trail", "bogay.dev/", "-x.dev/t", "a.dev/b/c", "a..dev/t"] {
            assert!(parse_id(bad).is_err(), "{bad}");
        }
        assert_eq!((crate::plugin_manifest::short_name("bogay.dev/trail"), crate::plugin_manifest::short_name("trail"), crate::plugin_manifest::short_name("plugins/*")), ("trail", "trail", "plugins/*"));
        // Base58 round trips, leading zeros too.
        for b in [&[][..], &[0, 0, 1, 2], &[255; 34]] {
            assert_eq!(base58_decode(&base58_encode(b)).unwrap(), b);
        }
        let sk = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
        let pk = sk.verifying_key().to_bytes();
        assert!(multibase_key(&pk).starts_with("z6Mk"), "{}", multibase_key(&pk));
        let doc = did_document("bogay.dev", &pk);
        let key = "did:web:bogay.dev#gay-1";
        assert_eq!(did_key(&doc, "did:web:bogay.dev", key).unwrap(), pk);
        use ed25519_dalek::Signer;
        let sig = sk.sign(&signed_message("bogay.dev/trail", "1.2.0", "sha256-x")).to_bytes().to_vec();
        let s = Signature { id: "bogay.dev/trail".into(), version: "1.2.0".into(), hash: "sha256-x".into(), did: "did:web:bogay.dev".into(), key: key.into(), sig };
        let crate::load::Json(v) = crate::load::load::<crate::load::Json>(s.text().as_bytes()).unwrap();
        let back = signature_from(&v).unwrap();
        assert_eq!(back, s);
        assert_eq!(verify_signature(&s, Some("bogay.dev/trail"), Some("1.2.0"), "sha256-x", &doc).unwrap(), multibase_key(&pk));
        assert!(verify_signature(&s, Some("bogay.dev/trail"), Some("1.2.0"), "sha256-y", &doc).unwrap_err().contains("not these"));
        assert!(verify_signature(&s, Some("alice.dev/trail"), Some("1.2.0"), "sha256-x", &doc).unwrap_err().contains("id:"));
        let other = did_document("bogay.dev", &ed25519_dalek::SigningKey::from_bytes(&[8; 32]).verifying_key().to_bytes());
        assert!(verify_signature(&s, Some("bogay.dev/trail"), Some("1.2.0"), "sha256-x", &other).unwrap_err().contains("doesn't match"));
        assert!(did_key(&doc, "did:web:alice.dev", key).is_err());
        // A JWK works too; a key not listed for signing doesn't.
        use base64::Engine as _;
        let x = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(pk);
        let jwk = json!({"id": "did:web:bogay.dev", "verificationMethod": [{"id": "#k", "type": "JsonWebKey2020", "publicKeyJwk": {"kty": "OKP", "crv": "Ed25519", "x": x}}]});
        assert_eq!(did_key(&jwk, "did:web:bogay.dev", "did:web:bogay.dev#k").unwrap(), pk);
        let mut unlisted = doc.clone();
        unlisted["assertionMethod"] = json!([]);
        assert!(did_key(&unlisted, "did:web:bogay.dev", key).unwrap_err().contains("assertionMethod"));
        // Someone else's DID can't sign bogay.dev's package.
        let mut v2 = v.clone();
        v2["did"] = json!("did:web:alice.dev");
        assert!(signature_from(&v2).unwrap_err().contains("not by its owner"));
    }

    #[test]
    fn github_release_sources_and_their_files() {
        assert_eq!(
            parse_source("github:someone/gay-trail@v1.2").unwrap(),
            Source::GitHub { owner: "someone".into(), repo: "gay-trail".into(), tag: Some("v1.2".into()) }
        );
        for s in ["github:someone/gay-trail", "github:someone/gay-trail@latest"] {
            assert_eq!(parse_source(s).unwrap().text(), "github:someone/gay-trail");
        }
        for bad in ["github:someone", "github:a/b/c", "github:../x@v1", "github:a/b@-x", "github:a/b@v 1"] {
            assert!(parse_source(bad).is_err(), "{bad}");
        }
        assert_eq!(name_from_source(&parse_source("github:someone/trail@v1").unwrap()).as_deref(), Some("trail"));
        let a = |n: &str| json!({"name": n, "browser_download_url": format!("https://github.com/o/r/releases/download/v1/{n}")});
        let rel = |names: &[&str]| json!({"tag_name": "v1", "assets": names.iter().map(|n| a(n)).collect::<Vec<_>>()});
        assert!(release_asset(&rel(&["src.zip", "trail-1.0.gay"]), "trail").unwrap().ends_with("/trail-1.0.gay"));
        assert!(release_asset(&rel(&["trail-1.0.zip", "notes.md"]), "x").unwrap().ends_with("/trail-1.0.zip"));
        assert!(release_asset(&rel(&["trail-1.0.gay", "geom-1.0.gay"]), "geom").unwrap().ends_with("/geom-1.0.gay"));
        let e = release_asset(&rel(&["a-1.gay", "b-1.gay"]), "trail").unwrap_err();
        assert!(e.contains("several") && e.contains("a-1.gay, b-1.gay"), "{e}");
        assert!(release_asset(&rel(&["notes.md"]), "trail").unwrap_err().contains("pkg pack"));
    }

    #[test]
    fn package_urls_say_what_and_where_from() {
        let e = |source: &str, resolved: &str, subdir: &str, version: Option<&str>| Entry {
            source: source.into(),
            resolved: resolved.into(),
            subdir: subdir.into(),
            version: version.map(str::to_string),
            hash: "sha256-x".into(),
            purl: None,
            extra: Map::new(),
        };
        let gh = e("git+https://github.com/Someone/Gay-Trail.git#v1.2", "git+https://github.com/Someone/Gay-Trail.git#3f2c", "plugins/trail", Some("1.2.0"));
        assert_eq!(
            purl("trail", &gh, Some("v1.2")),
            "pkg:github/someone/gay-trail@v1.2?vcs_url=git%2Bhttps://github.com/Someone/Gay-Trail.git%403f2c#plugins/trail"
        );
        assert_eq!(purl("trail", &gh, None), "pkg:github/someone/gay-trail@3f2c#plugins/trail");
        let bb = e("git+ssh://git@bitbucket.org/team/trail#main", "git+ssh://git@bitbucket.org/team/trail#9a9a", "", None);
        assert_eq!(purl("trail", &bb, None), "pkg:bitbucket/team/trail@9a9a");
        let lab = e("git+https://gitlab.example:8443/a/b/trail", "git+https://gitlab.example:8443/a/b/trail#77", "", None);
        assert_eq!(purl("trail", &lab, Some("v2")), "pkg:git/gitlab.example/a/b/trail@v2?vcs_url=git%2Bhttps://gitlab.example:8443/a/b/trail%4077");
        let local = e("git+file:///tmp/r#main", "git+file:///tmp/r#abcd", "", Some("1.0"));
        assert_eq!(purl("trail", &local, None), "pkg:generic/trail@1.0?vcs_url=git%2Bfile:///tmp/r%40abcd");
        let rel = "https://github.com/Someone/gay-trail/releases/download/v1.2/trail-1.2.gay";
        assert_eq!(purl("trail", &e(rel, rel, "", Some("1.2")), None), format!("pkg:github/someone/gay-trail@v1.2?download_url={rel}"));
        let zip = "https://example.org/t.zip";
        assert_eq!(purl("trail", &e(zip, zip, "", None), None), format!("pkg:generic/trail?download_url={zip}"));
        assert_eq!(purl("trail", &e("path:../t", "path:../t", "", Some("0.1")), None), "pkg:generic/trail@0.1");
        let mut reg = e("reg:bogay.dev/trail@^1", "https://r.example/f/trail-1.2.0.gay", "", Some("1.2.0"));
        reg.extra.insert("registry".into(), json!("https://r.example"));
        assert_eq!(purl("trail", &reg, None), "pkg:gay/bogay.dev/trail@1.2.0?repository_url=https://r.example");
        reg.extra.insert("owner".into(), json!("did:web:bogay.dev"));
        assert_eq!(purl("trail", &reg, None), "pkg:gay/bogay.dev/trail@1.2.0?did=did:web:bogay.dev&repository_url=https://r.example");
        assert_eq!(purl_text("gay", &[], "a b", Some("1@2"), &[], "/x/../y/"), "pkg:gay/a%20b@1%402#x/y");
    }

    #[test]
    fn one_top_folder_is_dropped() {
        let f = |ps: &[&str]| ps.iter().map(|p| (p.to_string(), vec![])).collect::<Files>();
        assert_eq!(strip_top(f(&["r-1/a.ys", "r-1/x/b"])), f(&["a.ys", "x/b"]));
        assert_eq!(strip_top(f(&["r/a.ys", "s/b"])), f(&["r/a.ys", "s/b"]));
        assert_eq!(strip_top(f(&["a.ys", "r/b"])), f(&["a.ys", "r/b"]));
        assert_eq!(take_subdir(f(&["p/t/a.ys", "q"]), "p/t/").unwrap(), f(&["a.ys"]));
        assert!(take_subdir(f(&["q"]), "p").is_err());
    }

    #[test]
    fn a_lock_reads_back_as_written() {
        let mut lock = Lock::default();
        let mut extra = Map::new();
        extra.insert("note".into(), json!("kept"));
        lock.packages.insert(
            "trail".into(),
            Entry {
                source: "git+https://h/r#v1".into(),
                resolved: "git+https://h/r#0123abcd".into(),
                subdir: "pkgs/trail".into(),
                version: Some("1.0".into()),
                hash: "sha256-abc=".into(),
                purl: Some("pkg:git/h/r@v1?vcs_url=git%2Bhttps://h/r%400123abcd#pkgs/trail".into()),
                extra,
            },
        );
        let text = lock.text();
        assert_eq!(parse_lock(&text).unwrap(), lock);
        // A format 1 lock has no purl: writing it again works one out.
        let mut old = lock.clone();
        old.packages.get_mut("trail").unwrap().purl = None;
        assert!(old.text().contains("    purl: \"pkg:git/h/r@0123abcd#pkgs/trail\"\n"), "{}", old.text());
        assert!(parse_lock("format: 1\npackages: {}\n").is_ok());
        assert!(parse_lock("packages: {x: {source: a, hash: sha256-x, purl: nope}}").unwrap_err().contains("purl"));
        assert_eq!(parse_lock("").unwrap(), Lock::default());
        assert!(parse_lock("format: 9\n").unwrap_err().contains("newer"));
        assert!(parse_lock("packages: {x: {source: a}}").unwrap_err().contains("hash"));
        assert!(parse_lock("packages: {x: {source: a, hash: md5-x}}").is_err());
        assert!(parse_lock("packages: {'../x': {source: a, hash: sha256-x}}").is_err());
    }

    #[test]
    fn a_lock_id_follows_the_files_not_the_sources() {
        let lock = |src: &str, hash: &str| parse_lock(&format!("packages: {{ui: {{source: {src}, hash: {hash}}}, sfx: {{source: x, hash: sha256-s}}}}")).unwrap();
        let id = lock("git+https://h/ui#v1", "sha256-a").id().unwrap();
        assert_eq!(id.len(), 16);
        assert_eq!(lock("path:../ui", "sha256-a").id().unwrap(), id);
        assert_ne!(lock("path:../ui", "sha256-b").id().unwrap(), id);
        assert_eq!(Lock::default().id(), None);
    }

    #[test]
    fn versions_and_ranges() {
        let v = |s: &str| Version::parse(s).unwrap();
        assert!(v("1.2.0") < v("1.10.0") && v("1.2.0-beta.1") < v("1.2.0") && v("1.2") == v("1.2.0"));
        assert_eq!(v("v1.2.3-rc.1").to_string(), "1.2.3-rc.1");
        assert!(Version::parse_full("1.2").is_none() && Version::parse_full("1.2.0").is_some());
        for bad in ["01.2.0", "1.2.3.4", "1.x", "", "1.2.0-", "1.2.0-a b", "-1.0.0"] {
            assert!(Version::parse(bad).is_none(), "{bad}");
        }
        let fits = |r: &str, s: &str| Range::parse(r).unwrap().matches(&v(s));
        assert!(fits("^1.2", "1.9.9") && !fits("^1.2", "2.0.0") && !fits("^1.2", "1.1.9"));
        assert!(fits("^1", "1.0.0") && fits("^1", "1.99.0") && !fits("^1", "2.0.0"));
        assert!(fits("^0.2.3", "0.2.9") && !fits("^0.2.3", "0.3.0") && fits("^0.0.3", "0.0.3") && !fits("^0.0.3", "0.0.4"));
        assert!(fits("~1.2.3", "1.2.9") && !fits("~1.2.3", "1.3.0") && fits("~1", "1.9.0"));
        assert!(fits(">=1.2", "7.0.0") && !fits(">=1.2", "1.1.0"));
        assert!(fits("1.2.3", "1.2.3") && !fits("1.2.3", "1.2.4") && fits("1.2", "1.2.7") && !fits("1.2", "1.3.0") && fits("=1", "1.4.0"));
        assert!(fits("", "3.0.0") && fits("*", "0.0.1"));
        // A pre-release only when named.
        assert!(!fits("^1", "1.5.0-beta.1") && !fits("", "1.0.0-rc.1") && fits("1.5.0-beta.1", "1.5.0-beta.1"));
        for bad in ["^", "^x", ">1.0", "1.2.3.4", "~1-beta"] {
            assert!(Range::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_registry_index_picks_the_newest_that_fits() {
        assert!(reg_index_from(&json!({"name": "trail", "versions": []})).is_err(), "a registry name has its owner");
        let i = reg_index_from(&json!({"name": "bogay.dev/trail", "versions": [
            {"version": "1.0.0", "file": "f/1.gay", "hash": "sha256-a"},
            {"version": "1.4.0", "file": "f/4.gay", "hash": "sha256-b", "requires": ["geom", {"name": "bogay.dev/ui", "version": "2.1"}]},
            {"version": "1.5.0", "file": "f/5.gay", "hash": "sha256-c", "yanked": true},
            {"version": "1.6.0", "file": "f/6.gay", "hash": "sha256-d", "engine": "99.0"},
        ]})).unwrap();
        let pick = |r: &str| i.pick(&Range::parse(r).unwrap()).map(|p| p.version.to_string());
        assert_eq!(pick("^1").unwrap(), "1.4.0", "1.5.0 is yanked, 1.6.0 needs a newer engine");
        assert_eq!(i.versions[1].requires, vec![("geom".to_string(), None), ("bogay.dev/ui".to_string(), Some("2.1".to_string()))]);
        assert!(pick("~1.6").unwrap_err().contains("newer"));
        assert!(pick("~1.5").unwrap_err().contains("no version"));
        assert_eq!(pick("1.0.0").unwrap(), "1.0.0");
        let listed = |versions: &[&str]| {
            let versions: Vec<Value> = versions.iter().map(|v| json!({"version": v, "file": "f", "hash": "sha256-a"})).collect();
            reg_index_from(&json!({"name": "bogay.dev/trail", "versions": versions})).unwrap().listed().map(|p| p.version.to_string())
        };
        assert_eq!(listed(&["1.0.0", "1.1.0-rc.1", "0.9.0"]).as_deref(), Some("1.0.0"), "a pre-release isn't what an add installs");
        assert_eq!((listed(&["1.0.0-a", "1.0.0-b"]).as_deref(), listed(&[])), (Some("1.0.0-b"), None));
        for bad in [json!([]), json!({"name": "../x", "versions": []}), json!({"name": "t"}), json!({"name": "t", "versions": [{"version": "1.2", "file": "f", "hash": "sha256-a"}]}),
            json!({"name": "t", "versions": [{"version": "1.2.0", "file": "f", "hash": "md5-a"}]}), json!({"name": "t", "versions": [{"version": "1.2.0", "hash": "sha256-a"}]})] {
            assert!(reg_index_from(&bad).is_err(), "{bad}");
        }
        assert_eq!(parse_source("reg:bogay.dev/trail@^1.2").unwrap(), Source::Registry { name: "bogay.dev/trail".into(), range: "^1.2".into() });
        assert!(parse_source("reg:trail@^1.2").is_err(), "unscoped names are the built-ins'");
        assert_eq!(parse_source("reg:bogay.dev/trail").unwrap().text(), "reg:bogay.dev/trail");
        assert!(parse_source("reg:trail@^x").is_err() && parse_source("reg:../t").is_err());
        assert_eq!(name_from_source(&parse_source("reg:bogay.dev/trail@1").unwrap()).as_deref(), Some("trail"));
    }
}
