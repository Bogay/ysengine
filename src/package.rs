//! Packages: plugins that `gay-engine pkg` fetched from somewhere, and the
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
//! (a zip, what `gay-engine pkg pack` writes), `.zip` or `.tgz`, and `path:`
//! for a local folder or archive. `npm:` and `oci://` are kept
//! for later: this engine names them and says it can't fetch them yet, and
//! a scheme it doesn't know at all needs a newer engine.
//!
//! This file has no IO (src/pkg.rs does the fetching and the files), and
//! depends on src/load.rs and src/load_archive.rs only, so crates/fuzz-cases includes it with
//! `#[path]` for the `package-lock` fuzz case.

use base64::Engine as _;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

/// The lock file's name, next to the game's `main.ys`.
pub const LOCK_FILE: &str = "plugins.lock";

/// The newest lock format this engine reads and writes.
pub const LOCK_FORMAT: u64 = 1;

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
    /// A package by name from a registry (`reg:trail@^1.2`): the newest
    /// version that fits `range` ("" for any). Which registry is not part of
    /// the source: `--registry`, `GAY_REGISTRY` or the game's plugins.yaml
    /// says, and the lock keeps it beside the entry.
    Registry { name: String, range: String },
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
        if !valid_name(name) {
            return Err(format!("{s}: a registry source is reg:<name> or reg:<name>@<range>, such as reg:trail@^1.2"));
        }
        Range::parse(range).map_err(|e| format!("{s}: {e}"))?;
        return Ok(Source::Registry { name: name.to_string(), range: range.trim().to_string() });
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
            "{s}: GAY Engine {} doesn't know the source {scheme}: (it knows git+https:, https:, path:); a newer engine may",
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
        }
    }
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
        Source::Registry { name, .. } => return Some(name.clone()),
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
    /// The plugins it requires: name, and the oldest version it needs.
    pub requires: Vec<(String, Option<String>)>,
    /// The GAY Engine it needs (its plugin.yaml `engine`).
    pub engine: Option<String>,
    /// Taken back by its owner: never picked for a new add, but a lock
    /// that names it still installs it.
    pub yanked: bool,
}

/// A registry's `index/<name>.json`: `{"name" "description"? "versions"
/// [{"version" "file" "hash" "requires"? "engine"? "yanked"?}]}`.
#[derive(Debug, Clone, PartialEq)]
pub struct RegIndex {
    pub name: String,
    pub description: Option<String>,
    pub versions: Vec<Published>,
}

/// Check a registry index (InputKind::Registry, read with load::Json).
pub fn reg_index_from(v: &Value) -> Result<RegIndex, String> {
    let m = v.as_object().ok_or("a registry index should be a map with name and versions")?;
    let name = m.get("name").and_then(Value::as_str).filter(|n| valid_name(n)).ok_or("a registry index needs the package's name")?.to_string();
    let description = m.get("description").and_then(Value::as_str).map(str::to_string);
    let mut versions = Vec::new();
    for e in m.get("versions").and_then(Value::as_array).ok_or_else(|| format!("{name}: the index has no versions list"))? {
        let at = |k: &str| format!("{name}: a version's {k} is missing or wrong");
        let text = |k: &str| e.get(k).and_then(Value::as_str);
        let version = text("version").and_then(Version::parse_full).ok_or_else(|| at("version"))?;
        let file = text("file").filter(|f| !f.is_empty()).ok_or_else(|| at("file"))?.to_string();
        let hash = text("hash").filter(|h| h.starts_with("sha256-")).ok_or_else(|| at("hash"))?.to_string();
        let requires = crate::plugin_manifest::requires_of(&format!("{name} {version}"), e.get("requires"))?;
        let engine = text("engine").map(str::to_string);
        let yanked = e.get("yanked").and_then(Value::as_bool).unwrap_or(false);
        versions.push(Published { version, file, hash, requires, engine, yanked });
    }
    Ok(RegIndex { name, description, versions })
}

impl RegIndex {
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

/// The SHA-256 of `b` in hex, as the index lists each file's.
pub fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|x| format!("{x:02x}")).collect()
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
    files.into_iter().map(|(p, b)| (p[first.len() + 1..].to_string(), b)).collect()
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
    /// Keys this engine doesn't know, kept when the lock is written again.
    pub extra: Map<String, Value>,
}

/// `plugins.lock`: the packages by name (their folder in `plugins/`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lock {
    pub packages: std::collections::BTreeMap<String, Entry>,
}

/// The [`Lock::id`] of the game in `dir` (its plugins.lock) over the
/// packages it loads (`loaded`, src/game.rs `wanted_plugins`), or None when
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
            Some(n) if n <= LOCK_FORMAT && n >= 1 => {}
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
        let extra: Map<String, Value> = e
            .iter()
            .filter(|(k, _)| !["source", "resolved", "subdir", "version", "hash"].contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        lock.packages.insert(name.clone(), Entry { source, resolved, subdir, version, hash, extra });
    }
    Ok(lock)
}

/// A value as YAML text: JSON's form for strings and data is valid YAML.
fn y(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

impl Lock {
    /// One short id for every package's files together (16 hex characters):
    /// SHA-256 over each package's name and [`tree_hash`], in name order.
    /// None for no packages. Two copies of a game with the same id have the
    /// same package files, wherever they were fetched from; online play and
    /// recordings compare it (docs/plugins.md, "Packages online and in
    /// replays").
    #[cfg(test)]
    pub fn id(&self) -> Option<String> {
        self.id_of(None)
    }

    /// [`Lock::id`] over only the packages in `loaded` (the plugins the
    /// game turns on, src/game.rs `wanted_plugins`), when given: one in
    /// plugins/ that `requires:` leaves off doesn't change it.
    pub fn id_of(&self, loaded: Option<&[String]>) -> Option<String> {
        let packages: Vec<(&String, &Entry)> = self.packages.iter().filter(|(n, _)| loaded.is_none_or(|l| l.contains(n))).collect();
        if packages.is_empty() {
            return None;
        }
        // The same text as src/netcode.rs `packs_text`, which the browser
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
            "# Packages installed by `gay-engine pkg` (docs/plugins.md, \"Packages\").\n\
             # Commit it with the plugins/ folders. Edit it with `gay-engine pkg`.\n",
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
                extra,
            },
        );
        let text = lock.text();
        assert_eq!(parse_lock(&text).unwrap(), lock);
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
        let i = reg_index_from(&json!({"name": "trail", "versions": [
            {"version": "1.0.0", "file": "f/1.gay", "hash": "sha256-a"},
            {"version": "1.4.0", "file": "f/4.gay", "hash": "sha256-b", "requires": ["geom", {"name": "ui", "version": "2.1"}]},
            {"version": "1.5.0", "file": "f/5.gay", "hash": "sha256-c", "yanked": true},
            {"version": "1.6.0", "file": "f/6.gay", "hash": "sha256-d", "engine": "99.0"},
        ]})).unwrap();
        let pick = |r: &str| i.pick(&Range::parse(r).unwrap()).map(|p| p.version.to_string());
        assert_eq!(pick("^1").unwrap(), "1.4.0", "1.5.0 is yanked, 1.6.0 needs a newer engine");
        assert_eq!(i.versions[1].requires, vec![("geom".to_string(), None), ("ui".to_string(), Some("2.1".to_string()))]);
        assert!(pick("~1.6").unwrap_err().contains("newer"));
        assert!(pick("~1.5").unwrap_err().contains("no version"));
        assert_eq!(pick("1.0.0").unwrap(), "1.0.0");
        for bad in [json!([]), json!({"name": "../x", "versions": []}), json!({"name": "t"}), json!({"name": "t", "versions": [{"version": "1.2", "file": "f", "hash": "sha256-a"}]}),
            json!({"name": "t", "versions": [{"version": "1.2.0", "file": "f", "hash": "md5-a"}]}), json!({"name": "t", "versions": [{"version": "1.2.0", "hash": "sha256-a"}]})] {
            assert!(reg_index_from(&bad).is_err(), "{bad}");
        }
        assert_eq!(parse_source("reg:trail@^1.2").unwrap(), Source::Registry { name: "trail".into(), range: "^1.2".into() });
        assert_eq!(parse_source("reg:trail").unwrap().text(), "reg:trail");
        assert!(parse_source("reg:trail@^x").is_err() && parse_source("reg:../t").is_err());
        assert_eq!(name_from_source(&parse_source("reg:trail@1").unwrap()).as_deref(), Some("trail"));
    }
}
