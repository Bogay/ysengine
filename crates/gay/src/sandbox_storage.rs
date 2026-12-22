//! Where a sandboxed game (src/sandbox.rs) keeps what it writes.

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// Where a sandboxed game keeps what it writes: a folder of its own in the
/// player's data folder (`GAY Engine games/<key>/`, with `saves/`, `user/`,
/// `secrets.json`), keyed by who it is, as the engine knows it:
///
/// - a game package whose signature the engine verified when it was
///   downloaded (`.gay/verdict.json`): its signer's DID and id, so each new
///   version keeps the saves and a game of the same name from someone else
///   doesn't get them. The first key it was signed with is kept
///   (`identity.json`): did:web has no key history, so a domain that
///   changes hands, or a new key, gets no saves (run it as a new game by
///   removing that folder). Its version may only go up, so an older,
///   perhaps broken, version can't be slipped in to read them;
/// - an unsigned (or unverified) package: its hash, so each version starts
///   afresh;
/// - a plain folder: its path.
#[derive(Debug, Clone, PartialEq)]
pub struct Storage {
    pub dir: PathBuf,
    /// How it is known: `signer did:web:bogay.dev id bogay.dev/farm`,
    /// `hash sha256-...` or `folder /path`.
    pub key: String,
}

impl Storage {
    /// The storage of the game in `game_dir`, under `base` (the player's data
    /// folder's `GAY Engine games/`). `kept`: `game_dir` is a pack the
    /// engine downloaded and checked (crates/gay-packages/src/runtime_packs.rs), so its verdict
    /// and hash are the engine's; any other folder is known by its path, as
    /// anyone could have written a `.gay/` claiming another game's. Fails
    /// when a signed game's key or version doesn't follow what was kept.
    pub fn of(game_dir: &Path, base: &Path, kept: bool) -> Result<Storage> {
        let (key, verdict) = who(game_dir, kept);
        let dir = base.join(&gay_formats::package::sha256_hex(key.as_bytes())[..32]);
        if let Some(v) = &verdict {
            pin(&dir, v)?;
        }
        Ok(Storage { dir, key })
    }

    /// Who the game in `game_dir` is, as its storage is keyed (see above).
    pub fn key_of(game_dir: &Path) -> String {
        who(game_dir, crate::runtime_packs::is_kept(game_dir)).0
    }

    /// The storage under the player's data folder.
    pub fn for_game(game_dir: &Path) -> Result<Storage> {
        let base = gay_core::save::user_dir(BASE).and_then(|d| d.parent().map(Path::to_path_buf)).context("no user data folder (HOME is not set) for the game's saves")?;
        Storage::of(game_dir, &base, crate::runtime_packs::is_kept(game_dir))
    }
}

/// The storage key of the game in `game_dir`, and its verified signature
/// verdict if it has one.
fn who(game_dir: &Path, kept: bool) -> (String, Option<Value>) {
    let meta = |p: &str| -> Option<Value> {
        if !kept {
            return None;
        }
        let text = std::fs::read_to_string(game_dir.join(p)).ok()?;
        gay_formats::load::load::<gay_formats::load::Yaml>(&text).ok().map(|y| y.0)
    };
    let verdict = meta(crate::runtime_packs::VERDICT).filter(|v| v["verified"] == true);
    let hash = meta(gay_formats::package::INDEX).and_then(|i| i.get("hash").and_then(Value::as_str).map(str::to_string));
    let key = match (&verdict, &hash) {
        (Some(v), _) => format!("signer {} id {}", v["did"].as_str().unwrap_or(""), v["id"].as_str().unwrap_or("")),
        (None, Some(h)) => format!("hash {h}"),
        (None, None) => format!("folder {}", std::fs::canonicalize(game_dir).unwrap_or_else(|_| game_dir.to_path_buf()).display()),
    };
    (key, verdict)
}

/// The data folder's name for sandboxed games' storage.
const BASE: &str = "GAY Engine games";
/// The first signing key and the latest version a signed game ran with.
const IDENTITY: &str = "identity.json";

/// Check a verified signer's key and version against the ones kept in
/// `dir`, and keep them (the first key, the newest version).
fn pin(dir: &Path, v: &Value) -> Result<()> {
    let file = dir.join(IDENTITY);
    let (key, version) = (v["key"].as_str().unwrap_or(""), v["version"].as_str().unwrap_or(""));
    if let Ok(text) = std::fs::read_to_string(&file) {
        let kept = gay_formats::load::load::<gay_formats::load::Json>(text.as_bytes()).map(|j| j.0).unwrap_or(Value::Null);
        let kept_key = kept["key"].as_str().unwrap_or("");
        if kept_key != key {
            bail!("{} is signed with another key now ({key}, was {kept_key}): its saves stay with the old key's games (remove {} to start it afresh)", v["id"].as_str().unwrap_or("this game"), dir.display());
        }
        let kept_version = kept["version"].as_str().unwrap_or("");
        if older(version, kept_version) {
            bail!("{} {version} is older than {kept_version}, which already ran here: an older version doesn't get a newer one's saves", v["id"].as_str().unwrap_or("this game"));
        }
        if kept_version == version {
            return Ok(());
        }
    }
    std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    let keep = json!({"did": v["did"], "id": v["id"], "key": key, "version": version});
    std::fs::write(&file, gay_formats::yaml_out::to_json(&keep)).with_context(|| format!("writing {}", file.display()))?;
    Ok(())
}

/// Is version `a` older than `b`? Dot-separated numbers compared in turn
/// (`1.10.0` after `1.9.2`); a `-pre` part comes before the plain version;
/// parts that aren't numbers compare as text.
pub fn older(a: &str, b: &str) -> bool {
    let split = |v: &str| -> (Vec<String>, Option<String>) {
        let (main, pre) = match v.split_once('-') {
            Some((m, p)) => (m, Some(p.to_string())),
            None => (v, None),
        };
        (main.split('.').map(str::to_string).collect(), pre)
    };
    let ((am, ap), (bm, bp)) = (split(a.trim_start_matches('v')), split(b.trim_start_matches('v')));
    for i in 0..am.len().max(bm.len()) {
        let (x, y) = (am.get(i).map(String::as_str).unwrap_or("0"), bm.get(i).map(String::as_str).unwrap_or("0"));
        let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            _ => x.cmp(y),
        };
        if ord != std::cmp::Ordering::Equal {
            return ord.is_lt();
        }
    }
    match (ap, bp) {
        (Some(_), None) => true,
        (Some(x), Some(y)) => x < y,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(older("1.9.2", "1.10.0"));
        assert!(older("1.2.0-beta", "1.2.0"));
        assert!(!older("1.2.0", "1.2.0"));
        assert!(!older("2.0", "1.99.99"));
        assert!(older("1.2", "1.2.1"));
    }

    #[test]
    fn storage_follows_the_signer_and_pins_its_key() {
        let home = std::env::temp_dir().join(format!("gay-sandbox-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let (game, base) = (home.join("game"), home.join("games"));
        std::fs::create_dir_all(game.join(".gay")).unwrap();
        // A plain folder: by path.
        let plain = Storage::of(&game, &base, true).unwrap();
        assert!(plain.key.starts_with("folder "), "{}", plain.key);
        // Unsigned: by hash.
        std::fs::write(game.join(gay_formats::package::INDEX), "format: 1\nhash: sha256-a\n").unwrap();
        assert_eq!(Storage::of(&game, &base, true).unwrap().key, "hash sha256-a");
        // Signed: by signer, the same for each version.
        let verdict = |key: &str, version: &str| {
            std::fs::write(game.join(crate::runtime_packs::VERDICT), json!({"verified": true, "did": "did:web:bogay.dev", "id": "bogay.dev/farm", "version": version, "key": key}).to_string()).unwrap();
        };
        verdict("z6Mk1", "1.0.0");
        let first = Storage::of(&game, &base, true).unwrap();
        assert_eq!(first.key, "signer did:web:bogay.dev id bogay.dev/farm");
        // The same .gay/ in a folder the engine didn't keep: by path, so a
        // forged verdict or hash gets no one else's saves.
        assert_eq!(Storage::of(&game, &base, false).unwrap(), plain);
        std::fs::write(game.join(gay_formats::package::INDEX), "format: 1\nhash: sha256-b\n").unwrap();
        verdict("z6Mk1", "1.1.0");
        assert_eq!(Storage::of(&game, &base, true).unwrap().dir, first.dir);
        // Back to 1.0.0, or another key: refused.
        verdict("z6Mk1", "1.0.0");
        assert!(Storage::of(&game, &base, true).unwrap_err().to_string().contains("older"));
        verdict("z6Mk2", "1.2.0");
        assert!(Storage::of(&game, &base, true).unwrap_err().to_string().contains("another key"));
        // Not verified: by hash again.
        std::fs::write(game.join(crate::runtime_packs::VERDICT), r#"{"verified": false, "why": "unsigned"}"#).unwrap();
        assert_eq!(Storage::of(&game, &base, true).unwrap().key, "hash sha256-b");
        let _ = std::fs::remove_dir_all(&home);
    }
}
