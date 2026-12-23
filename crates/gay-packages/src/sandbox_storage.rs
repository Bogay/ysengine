//! Where a sandboxed game (crates/gay-core/src/sandbox.rs) keeps what it writes.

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
            pin(&dir, v, Pin::Keep)?;
        }
        Ok(Storage { dir, key })
    }

    /// As [`Storage::of`], for a version being tried (`host-open-pack`
    /// with `"trial"`): its key and version are checked but not kept, so a
    /// new version that turns out broken doesn't lock out the one before it.
    pub fn of_trial(game_dir: &Path, base: &Path, kept: bool) -> Result<Storage> {
        let (key, verdict) = who(game_dir, kept);
        let dir = base.join(&gay_formats::package::sha256_hex(key.as_bytes())[..32]);
        if let Some(v) = &verdict {
            pin(&dir, v, Pin::Check)?;
        }
        Ok(Storage { dir, key })
    }

    /// The slots folder: `saves/`.
    pub fn saves(&self) -> PathBuf {
        self.dir.join("saves")
    }

    /// Start trying a version (`tag`: its package hash): its slots go to a
    /// folder of their own (`trial/<tag>/saves/`), which starts as a copy of
    /// `saves/`, beside a copy of what it started from (`base/`). The
    /// version that runs meanwhile keeps writing `saves/`. Returns the
    /// trial's slots folder.
    pub fn start_trial(&self, tag: &str) -> Result<PathBuf> {
        let at = self.trial_dir(tag);
        let _ = std::fs::remove_dir_all(&at);
        for part in ["base", "saves"] {
            copy_slots(&self.saves(), &at.join(part))?;
        }
        Ok(at.join("saves"))
    }

    /// Keep the version tried as `tag` (the game in `game_dir`): the slots
    /// it changed (written or deleted since it started) over the ones in
    /// `saves/` now, so what the old version saved meanwhile stays unless
    /// the new one changed the same slot. The slots before go to
    /// `previous/saves/` and its version into `identity.json`, for one
    /// [`Storage::roll_back`]; then the new version is the floor. A version
    /// that is the floor already leaves both as they are. Returns the slots
    /// folder the new version writes from now on, and the trial's slots as
    /// they were taken (what the version saves after that is its own to
    /// bring: `host_saves::saves_dir`).
    pub fn confirm_trial(&self, tag: &str, game_dir: &Path, kept: bool) -> Result<(PathBuf, Slots)> {
        let at = self.trial_dir(tag);
        if !at.is_dir() {
            bail!("no trial of this version to confirm (open it with \"trial\" true first)");
        }
        let (base, mine, now) = (slots(&at.join("base")), slots(&at.join("saves")), slots(&self.saves()));
        let mut merged = now.clone();
        for name in base.keys().chain(mine.keys()) {
            if base.get(name) != mine.get(name) {
                match mine.get(name) {
                    Some(b) => merged.insert(name.clone(), b.clone()),
                    None => merged.remove(name),
                };
            }
        }
        let fresh = self.dir.join("saves.new");
        let _ = std::fs::remove_dir_all(&fresh);
        std::fs::create_dir_all(&fresh).with_context(|| format!("making {}", fresh.display()))?;
        for (name, bytes) in &merged {
            std::fs::write(fresh.join(name), bytes).with_context(|| format!("writing {}", fresh.join(name).display()))?;
        }
        let (_, verdict) = who(game_dir, kept);
        let update = verdict.as_ref().is_some_and(|v| self.floor()["version"] != v["version"]);
        let before = self.dir.join("saves.old");
        let _ = std::fs::remove_dir_all(&before);
        let had = self.saves().is_dir();
        if had {
            std::fs::rename(self.saves(), &before).context("keeping the slots before the update")?;
        }
        if let Err(e) = std::fs::rename(&fresh, self.saves()) {
            if had {
                let _ = std::fs::rename(&before, self.saves());
            }
            return Err(e).context("putting the updated slots in place");
        }
        if update {
            let previous = self.dir.join("previous");
            let _ = std::fs::remove_dir_all(&previous);
            std::fs::create_dir_all(&previous).with_context(|| format!("making {}", previous.display()))?;
            if had {
                std::fs::rename(&before, previous.join("saves")).context("keeping the slots before the update")?;
            }
        } else {
            let _ = std::fs::remove_dir_all(&before);
        }
        if let Some(v) = &verdict {
            pin(&self.dir, v, Pin::Confirm)?;
        }
        let _ = std::fs::remove_dir_all(&at);
        Ok((self.saves(), mine))
    }

    /// Stop trying `tag`: its slots go, `saves/` is as the running version left it.
    pub fn drop_trial(&self, tag: &str) {
        let _ = std::fs::remove_dir_all(self.trial_dir(tag));
    }

    /// Go back to the version before the last confirmed update, once: the
    /// game in `game_dir` must be that version. Its slots from before the
    /// update come back (what was saved since is lost) and its version is
    /// the floor again.
    pub fn roll_back(game_dir: &Path, base: &Path, kept: bool) -> Result<Storage> {
        let (key, verdict) = who(game_dir, kept);
        let Some(v) = verdict else { bail!("only a signed game package can go back a version") };
        let dir = base.join(&gay_formats::package::sha256_hex(key.as_bytes())[..32]);
        let storage = Storage { dir, key };
        let mut kept_id = storage.floor();
        let version = v["version"].as_str().unwrap_or("");
        let back_to = kept_id["previous"].as_str().unwrap_or("");
        if back_to.is_empty() {
            bail!("{} has no update to go back from", v["id"].as_str().unwrap_or("this game"));
        }
        if back_to != version || kept_id["key"] != v["key"] {
            bail!("{} can only go back to {back_to}, not {version}", v["id"].as_str().unwrap_or("this game"));
        }
        let before = storage.dir.join("previous").join("saves");
        let _ = std::fs::remove_dir_all(storage.saves());
        if before.is_dir() {
            std::fs::rename(&before, storage.saves()).context("bringing back the slots before the update")?;
        }
        let _ = std::fs::remove_dir_all(storage.dir.join("previous"));
        kept_id["version"] = json!(version);
        kept_id.as_object_mut().map(|m| m.remove("previous"));
        let file = storage.dir.join(IDENTITY);
        std::fs::write(&file, gay_formats::yaml_out::to_json(&kept_id)).with_context(|| format!("writing {}", file.display()))?;
        Ok(storage)
    }

    /// What `identity.json` keeps (Null: nothing yet).
    fn floor(&self) -> Value {
        let text = std::fs::read_to_string(self.dir.join(IDENTITY)).unwrap_or_default();
        gay_formats::load::load::<gay_formats::load::Json>(text.as_bytes()).map_or(Value::Null, |j| j.0)
    }

    fn trial_dir(&self, tag: &str) -> PathBuf {
        self.dir.join("trial").join(gay_core::save::folder_name(tag))
    }

    /// Who the game in `game_dir` is, as its storage is keyed (see above).
    pub fn key_of(game_dir: &Path) -> String {
        who(game_dir, crate::runtime_packs::is_kept(game_dir)).0
    }

    /// The storage under the player's data folder.
    pub fn for_game(game_dir: &Path) -> Result<Storage> {
        Storage::of(game_dir, &base()?, crate::runtime_packs::is_kept(game_dir))
    }

    /// The storage of the signed game `id` by `did`, under `base`, as a
    /// verified package of it would have: for what is kept about the game
    /// before any version of it ran (its release statements,
    /// crates/gay-packages/src/release.rs). Nothing is checked or written.
    pub fn of_signer(did: &str, id: &str, base: &Path) -> Storage {
        let key = format!("signer {did} id {id}");
        Storage { dir: base.join(&gay_formats::package::sha256_hex(key.as_bytes())[..32]), key }
    }

    /// The key (multibase) its first signed version was signed with, once
    /// one has run here.
    pub fn pinned_key(&self) -> Option<String> {
        let text = std::fs::read_to_string(self.dir.join(IDENTITY)).ok()?;
        let kept = gay_formats::load::load::<gay_formats::load::Json>(text.as_bytes()).ok()?.0;
        kept.get("key").and_then(Value::as_str).filter(|k| !k.is_empty()).map(str::to_string)
    }

    /// [`Storage::of_trial`] under the player's data folder.
    pub fn trial_for_game(game_dir: &Path) -> Result<Storage> {
        Storage::of_trial(game_dir, &base()?, crate::runtime_packs::is_kept(game_dir))
    }

    /// [`Storage::roll_back`] under the player's data folder.
    pub fn roll_back_game(game_dir: &Path) -> Result<Storage> {
        Storage::roll_back(game_dir, &base()?, crate::runtime_packs::is_kept(game_dir))
    }
}

/// The player's data folder's `GAY Engine games/`.
pub fn base() -> Result<PathBuf> {
    gay_core::save::user_dir(BASE).and_then(|d| d.parent().map(Path::to_path_buf)).context("no user data folder (HOME is not set) for the game's saves")
}

/// Slot files by file name.
pub type Slots = std::collections::BTreeMap<String, Vec<u8>>;

/// The slot files (`*.json`) in `dir`.
fn slots(dir: &Path) -> Slots {
    let Ok(rd) = std::fs::read_dir(dir) else { return Default::default() };
    rd.flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (name.ends_with(".json") && e.path().is_file()).then(|| std::fs::read(e.path()).ok().map(|b| (name, b))).flatten()
        })
        .collect()
}

/// Copy the slot files in `from` to `to` (made, even when there are none).
fn copy_slots(from: &Path, to: &Path) -> Result<()> {
    std::fs::create_dir_all(to).with_context(|| format!("making {}", to.display()))?;
    for (name, bytes) in slots(from) {
        std::fs::write(to.join(&name), bytes).with_context(|| format!("writing {}", to.join(&name).display()))?;
    }
    Ok(())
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

/// What [`pin`] does with a version that passes.
#[derive(Clone, Copy, PartialEq)]
enum Pin {
    /// Keep it as the floor (a version opened as it is).
    Keep,
    /// Only check it (a version being tried).
    Check,
    /// Keep it, and the floor before it as `previous` (a confirmed update).
    Confirm,
}

/// Check a verified signer's key and version against the ones kept in
/// `dir`, and keep them (the first key, the newest version) unless `how`
/// only checks.
fn pin(dir: &Path, v: &Value, how: Pin) -> Result<()> {
    let file = dir.join(IDENTITY);
    let (key, version) = (v["key"].as_str().unwrap_or(""), v["version"].as_str().unwrap_or(""));
    let mut previous = None;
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
        if kept_version == version || how == Pin::Check {
            return Ok(());
        }
        if how == Pin::Confirm {
            previous = Some(kept_version.to_string());
        }
    }
    if how == Pin::Check {
        return Ok(());
    }
    std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    let mut keep = json!({"did": v["did"], "id": v["id"], "key": key, "version": version});
    if let Some(p) = previous {
        keep["previous"] = json!(p);
    }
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

    /// A version tried doesn't move the floor; confirmed, it keeps the
    /// slots it changed over the ones the old version saved meanwhile, and
    /// the old version may come back once.
    #[test]
    fn a_tried_version_moves_the_floor_only_when_confirmed() {
        let home = std::env::temp_dir().join(format!("gay-sandbox-trial-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let (game, base) = (home.join("game"), home.join("games"));
        std::fs::create_dir_all(game.join(".gay")).unwrap();
        let verdict = |version: &str| {
            std::fs::write(game.join(crate::runtime_packs::VERDICT), json!({"verified": true, "did": "did:web:bogay.dev", "id": "bogay.dev/farm", "version": version, "key": "z6Mk1"}).to_string()).unwrap();
        };
        let floor = |s: &Storage| -> Value { serde_json::from_str(&std::fs::read_to_string(s.dir.join(IDENTITY)).unwrap()).unwrap() };
        let write = |d: &Path, slot: &str, v: &str| {
            std::fs::create_dir_all(d).unwrap();
            std::fs::write(d.join(format!("{slot}.json")), v).unwrap();
        };
        let read = |d: &Path, slot: &str| std::fs::read_to_string(d.join(format!("{slot}.json"))).ok();
        verdict("1.0.0");
        let old = Storage::of(&game, &base, true).unwrap();
        for (slot, v) in [("a", "1"), ("b", "1"), ("c", "1"), ("d", "1")] {
            write(&old.saves(), slot, v);
        }
        // 1.1.0 tried: checked, not kept; its slots start as a copy.
        verdict("1.1.0");
        let s = Storage::of_trial(&game, &base, true).unwrap();
        assert_eq!(s, old);
        let trial = s.start_trial("sha256-new").unwrap();
        assert_eq!(read(&trial, "a").as_deref(), Some("1"));
        assert_eq!(floor(&s)["version"], "1.0.0", "a version tried is not the floor");
        // A broken trial dropped: 1.0.0 opens as before.
        verdict("1.0.0");
        Storage::of(&game, &base, true).unwrap();
        // Tried again: meanwhile the old version saves a and b, the new one
        // saves b and c and deletes d.
        verdict("1.1.0");
        let trial = s.start_trial("sha256-new").unwrap();
        write(&old.saves(), "a", "old");
        write(&old.saves(), "b", "old");
        write(&trial, "b", "new");
        write(&trial, "c", "new");
        std::fs::remove_file(trial.join("d.json")).unwrap();
        let (dir, taken) = s.confirm_trial("sha256-new", &game, true).unwrap();
        assert_eq!(dir, s.saves());
        assert_eq!(taken.keys().collect::<Vec<_>>(), ["a.json", "b.json", "c.json"]);
        assert_eq!([read(&dir, "a"), read(&dir, "b"), read(&dir, "c"), read(&dir, "d")], [Some("old".into()), Some("new".into()), Some("new".into()), None]);
        assert!(!s.dir.join("trial/sha256-new").exists(), "the trial's folder goes");
        assert_eq!(floor(&s)["version"], "1.1.0");
        assert_eq!(floor(&s)["previous"], "1.0.0");
        // The floor tried and confirmed again: the way back stays 1.0.0's.
        let trial = s.start_trial("sha256-new").unwrap();
        write(&trial, "a", "again");
        s.confirm_trial("sha256-new", &game, true).unwrap();
        assert_eq!(read(&s.saves(), "a").as_deref(), Some("again"));
        assert_eq!(floor(&s)["previous"], "1.0.0");
        verdict("1.0.0");
        assert!(Storage::of(&game, &base, true).unwrap_err().to_string().contains("older"), "confirmed: the floor");
        // Going back once, to 1.0.0 only: its slots from before come back.
        verdict("0.9.0");
        assert!(Storage::roll_back(&game, &base, true).unwrap_err().to_string().contains("only go back to 1.0.0"));
        verdict("1.0.0");
        let back = Storage::roll_back(&game, &base, true).unwrap();
        assert_eq!([read(&back.saves(), "a"), read(&back.saves(), "b"), read(&back.saves(), "d")], [Some("old".into()), Some("old".into()), Some("1".into())]);
        assert_eq!(floor(&back)["version"], "1.0.0");
        assert!(floor(&back).get("previous").is_none());
        Storage::of(&game, &base, true).unwrap();
        assert!(Storage::roll_back(&game, &base, true).unwrap_err().to_string().contains("no update to go back from"), "once");
        // Nothing tried: nothing to confirm.
        assert!(s.confirm_trial("sha256-other", &game, true).unwrap_err().to_string().contains("no trial"));
        let _ = std::fs::remove_dir_all(&home);
    }
}
