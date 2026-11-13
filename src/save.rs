//! Save slots and data files.
//!
//! `init(env)` gets `env.saves` (every save slot, `{slot: data}`) and
//! `env.data` (every `data/<name>.json`, `{name: data}`). A game writes a slot
//! by returning the effect `{"save": data, "slot": "main"}` from `update`.
//!
//! `run` keeps slots in `<game>/saves/<slot>.json`. `replay` and `shot` start
//! from the slots stored in the recording (or `--saves DIR`) and never write,
//! so they stay deterministic.

use anyhow::{Context, Result};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

pub const DEFAULT_SLOT: &str = "main";

#[derive(Debug, Clone, Default)]
pub struct Saves {
    /// Where `save` effects are written. None keeps them in memory only.
    pub dir: Option<PathBuf>,
    pub slots: Map<String, Value>,
}

impl Saves {
    /// In-memory slots: nothing is read from or written to disk.
    pub fn memory(slots: Map<String, Value>) -> Saves {
        Saves { dir: None, slots }
    }

    /// Read every `<dir>/<slot>.json`. Missing dir means no saves yet. A slot
    /// that can't be read or parsed is skipped with a warning, so one corrupt
    /// save never stops the game from starting.
    pub fn read_dir(dir: &Path) -> Result<Map<String, Value>> {
        Ok(read_slots(dir, false))
    }

    /// Slots from `dir`, with later `save` effects written back there. A
    /// corrupt slot is moved aside to `<slot>.json.bad` so the next save of
    /// that slot doesn't overwrite what might still be recovered by hand.
    pub fn open(dir: &Path) -> Result<Saves> {
        Ok(Saves { dir: Some(dir.to_path_buf()), slots: read_slots(dir, true) })
    }

    /// Apply one `save` effect: update the slot in memory, then on disk.
    /// A null value deletes the slot.
    pub fn apply(&mut self, effect: &Value) -> Result<()> {
        let slot = match effect.get("slot") {
            None | Some(Value::Null) => DEFAULT_SLOT,
            Some(Value::String(s)) => s.as_str(),
            Some(other) => anyhow::bail!("save: slot must be a string, got {other}"),
        };
        anyhow::ensure!(valid_slot(slot), "save: bad slot name {slot:?} (use letters, digits, - and _)");
        let data = effect.get("save").cloned().unwrap_or(Value::Null);
        let path = self.dir.as_ref().map(|d| d.join(format!("{slot}.json")));
        if data.is_null() {
            self.slots.remove(slot);
            if let Some(p) = path.filter(|p| p.exists()) {
                std::fs::remove_file(&p).with_context(|| format!("deleting {}", p.display()))?;
            }
        } else {
            if let (Some(dir), Some(p)) = (&self.dir, &path) {
                std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
                // Write then rename, so a crash never leaves half a save.
                let tmp = p.with_extension("json.tmp");
                std::fs::write(&tmp, serde_json::to_string_pretty(&data)?)
                    .with_context(|| format!("writing {}", tmp.display()))?;
                std::fs::rename(&tmp, p).with_context(|| format!("writing {}", p.display()))?;
            }
            self.slots.insert(slot.to_string(), data);
        }
        Ok(())
    }
}

/// Every `data/<name>.json` in the game folder, as `{name: data}`.
pub fn read_data(game_dir: &Path) -> Result<Map<String, Value>> {
    read_json_dir(&game_dir.join("data"))
}

fn valid_slot(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// The `.json` files in `dir`, sorted, with their stems. A missing dir is empty.
fn json_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    files.sort();
    files
        .into_iter()
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| Some((p.file_stem()?.to_str()?.to_string(), p)))
        .collect()
}

fn read_json(p: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parsing {}", p.display()))
}

/// Data files are part of the game, so a bad one is an error the game shows.
fn read_json_dir(dir: &Path) -> Result<Map<String, Value>> {
    let mut out = Map::new();
    for (name, p) in json_files(dir) {
        out.insert(name, read_json(&p)?);
    }
    Ok(out)
}

/// Save slots are the player's, so a bad one is skipped (and moved aside
/// when `quarantine` is set) instead of keeping the game from starting.
fn read_slots(dir: &Path, quarantine: bool) -> Map<String, Value> {
    let mut out = Map::new();
    for (name, p) in json_files(dir) {
        match read_json(&p) {
            Ok(v) => {
                out.insert(name, v);
            }
            Err(e) => {
                eprintln!("save: skipping slot {name:?}: {e:#}");
                if quarantine {
                    let bad = p.with_extension("json.bad");
                    match std::fs::rename(&p, &bad) {
                        Ok(()) => eprintln!("save: moved it to {}", bad.display()),
                        Err(e) => eprintln!("save: could not move it aside: {e}"),
                    }
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn slots_round_trip_on_disk() {
        let dir = std::env::temp_dir().join(format!("gay-engine-saves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut s = Saves::open(&dir).unwrap();
        assert!(s.slots.is_empty());
        s.apply(&json!({"save": {"best": 3}})).unwrap();
        s.apply(&json!({"save": [1, 2], "slot": "two"})).unwrap();
        assert_eq!(Saves::open(&dir).unwrap().slots, s.slots);
        assert_eq!(s.slots["main"], json!({"best": 3}));
        s.apply(&json!({"save": null, "slot": "two"})).unwrap();
        assert!(!dir.join("two.json").exists());
        assert_eq!(Saves::open(&dir).unwrap().slots.len(), 1);
        assert!(s.apply(&json!({"save": 1, "slot": "../x"})).is_err());
        assert!(s.apply(&json!({"save": 1, "slot": 5})).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn corrupt_slots_are_skipped_and_moved_aside() {
        let dir = std::env::temp_dir().join(format!("gay-engine-bad-saves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.json"), "{\"best\": 1}").unwrap();
        std::fs::write(dir.join("bad.json"), "not json").unwrap();
        assert_eq!(Saves::read_dir(&dir).unwrap().len(), 1);
        assert!(dir.join("bad.json").exists(), "read_dir is read only");
        let s = Saves::open(&dir).unwrap();
        assert_eq!(s.slots.len(), 1);
        assert!(!dir.join("bad.json").exists());
        assert_eq!(std::fs::read_to_string(dir.join("bad.json.bad")).unwrap(), "not json");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn memory_slots_never_touch_disk() {
        let mut s = Saves::memory(Map::new());
        s.apply(&json!({"save": 1})).unwrap();
        assert_eq!(s.slots["main"], json!(1));
    }
}
