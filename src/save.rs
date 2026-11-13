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

    /// Read every `<dir>/<slot>.json`. Missing dir means no saves yet.
    pub fn read_dir(dir: &Path) -> Result<Map<String, Value>> {
        read_json_dir(dir)
    }

    /// Slots from `dir`, with later `save` effects written back there.
    pub fn open(dir: &Path) -> Result<Saves> {
        Ok(Saves { dir: Some(dir.to_path_buf()), slots: Self::read_dir(dir)? })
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

fn read_json_dir(dir: &Path) -> Result<Map<String, Value>> {
    let mut out = Map::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return Ok(out) };
    let mut files: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    files.sort();
    for p in files.iter().filter(|p| p.extension().is_some_and(|x| x == "json")) {
        let Some(name) = p.file_stem().and_then(|s| s.to_str()) else { continue };
        let text = std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?;
        let v = serde_json::from_str(&text).with_context(|| format!("parsing {}", p.display()))?;
        out.insert(name.to_string(), v);
    }
    Ok(out)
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
    fn memory_slots_never_touch_disk() {
        let mut s = Saves::memory(Map::new());
        s.apply(&json!({"save": 1})).unwrap();
        assert_eq!(s.slots["main"], json!(1));
    }
}
