//! The browser wasm packages (`web/engine/pkg`, `web/physics/pkg`) for
//! `gay bundle --web` when no checkout has them built.
//!
//! The Release: publish workflow attaches `gay-engine-web-pkg-<version>.tar.gz` (both
//! packages, as `web/engine/pkg/...` and `web/physics/pkg/...`) and a
//! `.sha256` file to each GitHub release. [`fetch`] downloads the one for this
//! engine's version, checks its SHA-256, unpacks it into the user cache
//! (`<cache>/web/<version>/`, see [`crate::cache::dir`]) and returns the
//! two folders; the next export finds them there without the network. The
//! archive is read by crates/gay-formats/src/load_archive.rs like any package archive.

use crate::load::load;
use crate::load_archive::Files;
use anyhow::{Context, Result, anyhow, bail};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Path, PathBuf};

const REPO: &str = "https://github.com/Bogay/ysengine";
const ENGINE_WASM: &str = "gay_engine_web_bg.wasm";
const PHYSICS_WASM: &str = "gay_physics_web_bg.wasm";

/// The engine and physics package folders.
#[derive(Debug)]
pub struct Pkgs {
    pub engine: PathBuf,
    pub physics: PathBuf,
}

/// The archive's name for a release.
pub fn archive_name(version: &str) -> String {
    format!("gay-engine-web-pkg-{version}.tar.gz")
}

/// A release version (`X.Y.Z`), as opposed to a build from git, which has a
/// suffix (or no release at all).
pub fn is_release(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// Where the packages of `version` are kept under `cache`.
fn version_dir(cache: &Path, version: &str) -> PathBuf {
    cache.join("web").join(version)
}

/// The cache folder: `GAY_ENGINE_CACHE` or the user's cache folder; with the
/// cache turned off (`GAY_ENGINE_CACHE=off`) a temp folder.
fn cache_root() -> PathBuf {
    match crate::cache::dir() {
        Some(d) if !crate::cache::disabled() => d,
        _ => std::env::temp_dir().join("gay-engine"),
    }
}

/// The packages of `version` already unpacked under `cache`, if both are whole.
pub fn cached(cache: &Path, version: &str) -> Option<Pkgs> {
    let dir = version_dir(cache, version);
    let p = Pkgs {
        engine: dir.join("web/engine/pkg"),
        physics: dir.join("web/physics/pkg"),
    };
    (p.engine.join(ENGINE_WASM).is_file() && p.physics.join(PHYSICS_WASM).is_file()).then_some(p)
}

/// The first hex SHA-256 in a `.sha256` file (`<hash>  <name>` or just the hash).
pub fn parse_sha256(text: &str) -> Option<String> {
    let h = text.split_whitespace().next()?.to_ascii_lowercase();
    (h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())).then_some(h)
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Check `archive` against `expected` (hex SHA-256), unpack it into
/// `<cache>/web/<version>/` and return the folders. Nothing is written when
/// the hash is wrong or the archive lacks a package; the folder appears whole
/// (unpacked beside it, then renamed).
pub fn install(cache: &Path, version: &str, archive: &[u8], expected: &str) -> Result<Pkgs> {
    let got = sha256_hex(archive);
    if !got.eq_ignore_ascii_case(expected) {
        bail!(
            "the web archive's SHA-256 is {got}, not the expected {expected}: refusing to use it"
        );
    }
    let files = load::<Files>(archive).map_err(|e| anyhow!("{e}"))?;
    let has = |p: &str| files.0.iter().any(|(f, _)| f == p);
    if !has(&format!("web/engine/pkg/{ENGINE_WASM}"))
        || !has(&format!("web/physics/pkg/{PHYSICS_WASM}"))
    {
        bail!("the web archive has no web/engine/pkg and web/physics/pkg");
    }
    let dest = version_dir(cache, version);
    let tmp = dest.with_extension(format!("tmp{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let unpack = || -> Result<()> {
        for (path, bytes) in &files.0 {
            // Only the two packages; load_archive has already refused unsafe paths.
            if !path.starts_with("web/engine/pkg/") && !path.starts_with("web/physics/pkg/") {
                continue;
            }
            let to = tmp.join(path);
            fs::create_dir_all(to.parent().expect("a file has a folder"))
                .with_context(|| format!("creating {}", tmp.display()))?;
            fs::write(&to, bytes).with_context(|| format!("writing {}", to.display()))?;
        }
        let _ = fs::remove_dir_all(&dest);
        fs::rename(&tmp, &dest)
            .with_context(|| format!("moving {} to {}", tmp.display(), dest.display()))
    };
    if let Err(e) = unpack() {
        // No half-written folder left behind in the cache.
        let _ = fs::remove_dir_all(&tmp);
        return Err(e);
    }
    cached(cache, version).ok_or_else(|| anyhow!("the unpacked web packages are incomplete"))
}

/// What to do by hand, for an error.
fn workaround(version: &str) -> String {
    format!(
        "Instead: build them in a checkout of GAY Engine {version} (scripts/build-web.sh engine physics) and run \
         `gay bundle --web` from inside it, or unpack {} from the release \
         into the folder you run it from (it holds web/engine/pkg and web/physics/pkg).",
        archive_name(version)
    )
}

/// The packages for this engine's version: from the cache, else downloaded
/// from its GitHub release and cached.
pub fn fetch(version: &str) -> Result<Pkgs> {
    if !is_release(version) {
        bail!(
            "this is a development build ({version}), which has no release to download the web packages from. \
             Build them with scripts/build-web.sh engine physics in the engine's checkout, or use a released engine."
        );
    }
    let cache = cache_root();
    if let Some(p) = cached(&cache, version) {
        return Ok(p);
    }
    let base = std::env::var("GAY_ENGINE_WEB_URL")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| format!("{REPO}/releases/download/v{version}"));
    let name = archive_name(version);
    eprintln!("downloading the web packages for GAY Engine {version} from {base}/{name}");
    let go = || -> Result<Pkgs> {
        let sum = download(&format!("{base}/{name}.sha256"), 4096)?;
        let want = parse_sha256(&String::from_utf8_lossy(&sum))
            .ok_or_else(|| anyhow!("{name}.sha256 holds no SHA-256"))?;
        let bytes = download(&format!("{base}/{name}"), 64 << 20)?;
        install(&cache, version, &bytes, &want)
    };
    go().map_err(|e| {
        anyhow!(
            "could not get the web packages for GAY Engine {version}: {e:#}\n\
             (Offline, or the v{version} release has no {name}: releases before 0.3.0 do not ship it.) {}",
            workaround(version)
        )
    })
}

#[cfg(not(test))]
fn download(url: &str, limit: u64) -> Result<Vec<u8>> {
    if !url.starts_with("https://")
        && !url.starts_with("http://127.0.0.1")
        && !url.starts_with("http://localhost")
    {
        bail!("{url}: downloads are https only");
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(300)))
        .user_agent(format!("gay-engine/{}", crate::version::VERSION))
        .https_only(url.starts_with("https://"))
        .build()
        .into();
    let mut resp = agent
        .get(url)
        .call()
        .map_err(|e| anyhow!("downloading {url}: {e}"))?;
    resp.body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| anyhow!("downloading {url}: {e}"))
}

/// Tests never touch the network.
#[cfg(test)]
fn download(url: &str, _limit: u64) -> Result<Vec<u8>> {
    bail!("{url}: no network in tests")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tgz(files: &[(&str, &[u8])]) -> Vec<u8> {
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut t = tar::Builder::new(gz);
        for (p, b) in files {
            let mut h = tar::Header::new_gnu();
            h.set_size(b.len() as u64);
            h.set_mode(0o644);
            h.set_cksum();
            t.append_data(&mut h, p, *b).unwrap();
        }
        t.into_inner().unwrap().finish().unwrap()
    }

    fn fixture() -> Vec<u8> {
        tgz(&[
            ("web/engine/pkg/gay_engine_web.js", b"js"),
            ("web/engine/pkg/gay_engine_web_bg.wasm", b"\0asm-e"),
            ("web/physics/pkg/gay_physics_web.js", b"js"),
            ("web/physics/pkg/gay_physics_web_bg.wasm", b"\0asm-p"),
        ])
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gay-webpkgs-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn extracts_and_is_then_found_in_the_cache() {
        let cache = tmp("ok");
        let a = fixture();
        assert!(cached(&cache, "1.2.3").is_none());
        let p = install(&cache, "1.2.3", &a, &sha256_hex(&a)).unwrap();
        assert_eq!(
            fs::read(p.engine.join("gay_engine_web_bg.wasm")).unwrap(),
            b"\0asm-e"
        );
        assert_eq!(
            fs::read(p.physics.join("gay_physics_web.js")).unwrap(),
            b"js"
        );
        let c = cached(&cache, "1.2.3").expect("cached");
        assert_eq!(c.engine, p.engine);
        assert!(
            cached(&cache, "1.2.4").is_none(),
            "another version has its own folder"
        );
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_wrong_hash_writes_nothing() {
        let cache = tmp("bad");
        let e = install(&cache, "1.2.3", &fixture(), &"0".repeat(64))
            .unwrap_err()
            .to_string();
        assert!(e.contains("SHA-256") && e.contains("refusing"), "{e}");
        assert!(!cache.exists());
    }

    #[test]
    fn an_archive_without_both_packages_is_refused() {
        let cache = tmp("part");
        let a = tgz(&[("web/engine/pkg/gay_engine_web_bg.wasm", b"x")]);
        let e = install(&cache, "1.2.3", &a, &sha256_hex(&a))
            .unwrap_err()
            .to_string();
        assert!(e.contains("no web/engine/pkg and web/physics/pkg"), "{e}");
        assert!(cached(&cache, "1.2.3").is_none());
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_non_archive_is_refused() {
        let cache = tmp("evil");
        // (A path with `..` is refused by load_archive, whose tests cover it.)
        assert!(install(&cache, "1.2.3", b"nope", &sha256_hex(b"nope")).is_err());
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn versions_and_sha_files() {
        assert!(is_release("0.3.0") && is_release("10.20.30"));
        for v in ["0.3.0-dev", "0.3.0+abc1234", "0.3", "", "a.b.c", "0.3.0.1"] {
            assert!(!is_release(v), "{v}");
        }
        let h = "ab".repeat(32);
        assert_eq!(
            parse_sha256(&format!("{}  x.tar.gz\n", h.to_uppercase())),
            Some(h.clone())
        );
        assert_eq!(parse_sha256(&h), Some(h));
        assert_eq!(parse_sha256("nothex"), None);
        assert_eq!(archive_name("0.3.0"), "gay-engine-web-pkg-0.3.0.tar.gz");
    }

    #[test]
    fn a_development_build_and_no_network_say_what_to_do() {
        let e = fetch("0.3.0-dev").err().unwrap().to_string();
        assert!(
            e.contains("development build") && e.contains("build-web.sh"),
            "{e}"
        );
        let e = fetch("999.0.0").err().unwrap().to_string();
        assert!(
            e.contains("999.0.0")
                && e.contains("gay-engine-web-pkg-999.0.0.tar.gz")
                && e.contains("build-web.sh"),
            "{e}"
        );
    }
}
