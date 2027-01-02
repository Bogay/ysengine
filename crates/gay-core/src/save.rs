//! Save slots and data files.
//!
//! `init(env)` gets `env.saves` (every save slot, `{slot: data}`) and
//! `env.data` (every `data/<name>.json`, `.yaml` and `.yml`, `{name: data}`). A game writes a slot
//! by returning the effect `{"save": data, "slot": "main"}` from `update`.
//!
//! `run` keeps slots in `<game>/saves/<slot>.json`. A bundled game keeps them
//! in the player's data folder instead ([`user_dir`]), since a bundle is often
//! unpacked somewhere read-only or shared. `replay` and `shot` start from the
//! slots stored in the recording (or `--saves DIR`) and never write, so they
//! stay deterministic.

use crate::platform::Disk;
use anyhow::{Context, Result};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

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

    /// An online game's slots: none to start from, so every machine's init
    /// sees the same env, but `save` effects (on settled ticks) still reach
    /// `dir`, this machine's own slots, where a later offline start finds them.
    pub fn online(dir: Option<PathBuf>) -> Saves {
        Saves { dir, slots: Map::new() }
    }

    /// Take back the slots an online game (`online`) wrote: read again from
    /// `dir`, or, kept in memory, the online ones over these.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn back_from_online(&mut self, online: Saves) {
        match &self.dir {
            Some(d) => self.slots = read_slots(d, false),
            None => self.slots.extend(online.slots),
        }
    }

    /// Read every `<dir>/<slot>.json`. Missing dir means no saves yet. A slot
    /// that can't be read or parsed is skipped with a warning, so one corrupt
    /// save never stops the game from starting.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read_dir(dir: &Path) -> Result<Map<String, Value>> {
        Ok(read_slots(dir, false))
    }

    /// Slots from `dir`, with later `save` effects written back there. A
    /// corrupt slot is moved aside to `<slot>.json.bad` so the next save of
    /// that slot doesn't overwrite what might still be recovered by hand.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(dir: &Path) -> Result<Saves> {
        Ok(Saves { dir: Some(dir.to_path_buf()), slots: read_slots(dir, true) })
    }

    /// What a slot holds now (null when empty). With a folder that is its file, which another program
    /// running the same game may have written since; one that can't be read leaves what was known.
    pub fn now(&mut self, slot: &str) -> Value {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(p) = self.dir.as_ref().map(|d| d.join(format!("{slot}.json"))) {
            if !p.exists() {
                self.slots.shift_remove(slot);
            } else {
                match read_json(&crate::platform::Native, &p) {
                    Ok(v) => { self.slots.insert(slot.to_string(), v); }
                    Err(e) => crate::note!("load: slot {slot:?}: {e:#}"),
                }
            }
        }
        self.slots.get(slot).cloned().unwrap_or(Value::Null)
    }

    /// Apply one `save` effect: update the slot in memory, then on disk
    /// (when `dir` is set). A null value deletes the slot. Returns the slot.
    /// crates/gay-formats/src/save_slot.rs checks the effect.
    pub fn apply(&mut self, effect: &Value) -> Result<String> {
        let crate::save_slot::SaveEffect { slot, data, .. } = crate::save_slot::parse(effect)?;
        let data = data.clone();
        let path = self.dir.as_ref().map(|d| d.join(format!("{slot}.json")));
        if data.is_null() {
            self.slots.shift_remove(slot);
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
        Ok(slot.to_string())
    }
}

/// Where a bundled game named `name` keeps its slots: `<data>/<name>/saves`,
/// where `<data>` is `$XDG_DATA_HOME` (else `~/.local/share`) on Linux,
/// `~/Library/Application Support` on macOS and `%APPDATA%` on Windows. None
/// when that folder isn't known (no `HOME`); the caller then keeps slots in
/// the game folder.
pub fn user_dir(name: &str) -> Option<PathBuf> {
    user_dir_from(name, |k| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from))
}

fn user_dir_from(name: &str, env: impl Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    let base = if cfg!(windows) {
        env("APPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        env("XDG_DATA_HOME").or_else(|| env("HOME").map(|h| h.join(".local/share")))
    };
    Some(base?.join(folder_name(name)).join("saves"))
}

/// `name` as one safe folder name: anything but letters, digits, `-`, `_`,
/// `.` and space becomes `_`, and leading dots go, so it can't climb out.
/// Trailing dots go too, since Windows drops them from folder names.
pub fn folder_name(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| if c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | ' ') { c } else { '_' })
        .collect();
    let s = s.trim().trim_matches('.').trim().to_string();
    if s.is_empty() { "game".to_string() } else { s }
}

/// Copy the slots in `old` (a bundle's `game/saves/`, where bundles made
/// before 0.2 kept them) to `new` once, when `new` has none yet. The old
/// files stay, so going back to an older engine still finds them.
#[cfg(not(target_arch = "wasm32"))]
pub fn adopt(old: &Path, new: &Path) -> Result<usize> {
    let disk = &crate::platform::Native;
    if !json_files(disk, new).is_empty() {
        return Ok(0);
    }
    let files = json_files(disk, old);
    if files.is_empty() {
        return Ok(0);
    }
    std::fs::create_dir_all(new).with_context(|| format!("creating {}", new.display()))?;
    for (_, p) in &files {
        let to = new.join(p.file_name().unwrap_or_default());
        std::fs::copy(p, &to).with_context(|| format!("copying {} to {}", p.display(), to.display()))?;
    }
    Ok(files.len())
}

/// The files in `data/` that `env.data` is read from, sorted.
pub fn data_files(disk: &dyn Disk, game_dir: &Path) -> Vec<PathBuf> {
    let mut files = disk.list(&game_dir.join("data")).unwrap_or_default();
    files.retain(|p| p.extension().is_some_and(|x| x == "json" || x == "yaml" || x == "yml"));
    files.sort();
    files
}

/// Every `data/<name>.json`, `.yaml` and `.yml` in the game folder, as
/// `{name: data}`. Two files with one name (`cards.json` and `cards.yaml`)
/// are an error: the game would silently use only one of them. A bad file is
/// an error too, since data files are part of the game.
pub fn read_data(disk: &dyn Disk, game_dir: &Path) -> Result<Map<String, Value>> {
    let mut out = Map::new();
    let mut from: std::collections::HashMap<String, PathBuf> = std::collections::HashMap::new();
    for p in data_files(disk, game_dir) {
        let (Some(stem), Some(ext)) = (p.file_stem().and_then(|s| s.to_str()), p.extension().and_then(|e| e.to_str())) else { continue };
        if let Some(first) = from.get(stem) {
            let file = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            anyhow::bail!("data/{} and data/{} both give data \"{stem}\": keep one", file(first), file(&p));
        }
        let text = disk.read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
        let v = if ext == "json" {
            crate::load::load::<crate::load::Json>(text.as_bytes()).map(|j| j.0)
        } else {
            crate::load::load::<crate::load::Yaml>(&text).map(|y| y.0)
        };
        out.insert(stem.to_string(), v.with_context(|| format!("parsing {}", p.display()))?);
        from.insert(stem.to_string(), p);
    }
    Ok(out)
}

/// The `.json` files in `dir`, sorted, with their stems. A missing dir is empty.
#[cfg(not(target_arch = "wasm32"))]
fn json_files(disk: &dyn Disk, dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(mut files) = disk.list(dir) else { return Vec::new() };
    files.sort();
    files
        .into_iter()
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| Some((p.file_stem()?.to_str()?.to_string(), p)))
        .collect()
}

#[cfg(not(target_arch = "wasm32"))]
fn read_json(disk: &dyn Disk, p: &Path) -> Result<Value> {
    let text = disk.read_to_string(p).with_context(|| format!("reading {}", p.display()))?;
    Ok(crate::load::load::<crate::load::Json>(text.as_bytes()).with_context(|| format!("parsing {}", p.display()))?.0)
}

/// Save slots are the player's, so a bad one is skipped (and moved aside
/// when `quarantine` is set) instead of keeping the game from starting.
#[cfg(not(target_arch = "wasm32"))]
fn read_slots(dir: &Path, quarantine: bool) -> Map<String, Value> {
    let disk = &crate::platform::Native;
    let mut out = Map::new();
    for (name, p) in json_files(disk, dir) {
        match read_json(disk, &p) {
            Ok(v) => {
                out.insert(name, v);
            }
            Err(e) => {
                crate::note!("save: skipping slot {name:?}: {e:#}");
                if quarantine {
                    let bad = p.with_extension("json.bad");
                    match std::fs::rename(&p, &bad) {
                        Ok(()) => crate::note!("save: moved it to {}", bad.display()),
                        Err(e) => crate::note!("save: could not move it aside: {e}"),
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

    /// An online game starts with no slots but writes its saves to the
    /// player's own folder; back offline, the slots read it again (#484).
    #[test]
    fn online_saves_reach_the_players_slots() {
        let dir = gay_test_tmp::dir().join(format!("gay-online-saves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut offline = Saves::open(&dir).unwrap();
        offline.apply(&json!({"save": {"prefs": 1}, "slot": "prefs"})).unwrap();
        offline.apply(&json!({"save": {"old": true}, "slot": "gone"})).unwrap();
        let mut online = Saves::online(offline.dir.clone());
        assert!(online.slots.is_empty(), "init sees no slots online");
        online.apply(&json!({"save": {"board": [1, 2]}, "slot": "live"})).unwrap();
        online.apply(&json!({"save": null, "slot": "gone"})).unwrap();
        assert!(dir.join("live.json").exists());
        offline.back_from_online(online);
        assert_eq!(Value::Object(offline.slots.clone()), json!({"prefs": {"prefs": 1}, "live": {"board": [1, 2]}}));
        assert_eq!(Value::Object(Saves::open(&dir).unwrap().slots), Value::Object(offline.slots));
        // Kept in memory (no folder): the online slots go over the offline ones.
        let mut mem = Saves::memory(json!({"a": 1, "b": 2}).as_object().unwrap().clone());
        let mut on = Saves::online(None);
        on.apply(&json!({"save": 3, "slot": "b"})).unwrap();
        mem.back_from_online(on);
        assert_eq!(Value::Object(mem.slots), json!({"a": 1, "b": 3}));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// data/ holds JSON and YAML (`.yaml` and `.yml`), with map keys as strings
    /// as in scenes; a name in two files is an error, and other files are left.
    #[test]
    fn data_reads_json_and_yaml() {
        let dir = gay_test_tmp::dir().join(format!("gay-data-yaml-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        let w = |n: &str, t: &str| std::fs::write(dir.join("data").join(n), t).unwrap();
        let disk = &crate::platform::Native;
        assert!(read_data(disk, &dir.join("nowhere")).unwrap().is_empty());
        w("items.json", r#"["sword"]"#);
        w("cards.yaml", "# damage per card\nstrike: {cost: 1, dmg: 6}\n1: wall\n");
        w("waves.yml", "- {n: 3}\n");
        w("notes.txt", "ignored");
        let d = read_data(disk, &dir).unwrap();
        assert_eq!(
            Value::Object(d),
            json!({"items": ["sword"], "cards": {"strike": {"cost": 1, "dmg": 6}, "1": "wall"}, "waves": [{"n": 3}]})
        );
        // The file's key order, in every build (crates/gay-ys/Cargo.toml).
        w("order.yaml", "zeta: 1\nalpha: 2\nmid: 3\n");
        w("order2.json", r#"{"zeta": 1, "alpha": 2, "mid": 3}"#);
        let d = read_data(disk, &dir).unwrap();
        for n in ["order", "order2"] {
            assert_eq!(d[n].as_object().unwrap().keys().collect::<Vec<_>>(), ["zeta", "alpha", "mid"], "{n}");
        }
        w("cards.json", "{}");
        let e = read_data(disk, &dir).unwrap_err().to_string();
        assert!(e.contains("cards.json") && e.contains("cards.yaml") && e.contains("keep one"), "{e}");
        std::fs::remove_file(dir.join("data/cards.json")).unwrap();
        w("waves.yml", "a: [1");
        let e = format!("{:#}", read_data(disk, &dir).unwrap_err());
        assert!(e.contains("parsing") && e.contains("waves.yml"), "{e}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two programs of one game share its folder, as a wallpaper and the window the town is built in do.
    #[test]
    fn a_slot_another_program_wrote_is_read() {
        let dir = gay_test_tmp::dir().join(format!("gay-saves-now-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (mut a, mut b) = (Saves::open(&dir).unwrap(), Saves::open(&dir).unwrap());
        assert_eq!(a.now("main"), json!(null));
        b.apply(&json!({"save": {"n": 2}})).unwrap();
        assert_eq!(a.now("main"), json!({"n": 2}));
        std::fs::write(dir.join("main.json"), "{").unwrap();
        assert_eq!(a.now("main"), json!({"n": 2}), "a broken file leaves what was known");
        b.apply(&json!({"save": null})).unwrap();
        assert_eq!(a.now("main"), json!(null));
        assert_eq!(Saves::memory(json!({"main": 1}).as_object().unwrap().clone()).now("main"), json!(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Slots that start with _ are the engine's: only `_save` writes them,
    /// and `_save` writes nothing else.
    #[test]
    fn underscore_slots_are_reserved() {
        let mut s = Saves::memory(Map::new());
        assert!(s.apply(&json!({"save": 1, "slot": "_input"})).unwrap_err().to_string().contains("kept for the engine"));
        assert!(s.apply(&json!({"_save": 1, "slot": "input"})).unwrap_err().to_string().contains("must start with _"));
        assert!(s.apply(&json!({"_save": 1})).is_err(), "no default slot");
        s.apply(&json!({"_save": {"actions": {}}, "slot": "_input"})).unwrap();
        s.apply(&json!({"save": 2})).unwrap();
        assert_eq!(Value::Object(s.slots.clone()), json!({"_input": {"actions": {}}, "main": 2}));
        s.apply(&json!({"_save": null, "slot": "_input"})).unwrap();
        assert_eq!(Value::Object(s.slots.clone()), json!({"main": 2}));
    }

    #[test]
    fn user_dir_follows_the_os_data_folder() {
        let env = |k: &str| match k {
            "XDG_DATA_HOME" => Some(PathBuf::from("/x/data")),
            "HOME" => Some(PathBuf::from("/home/p")),
            "APPDATA" => Some(PathBuf::from("C:/Users/p/AppData/Roaming")),
            _ => None,
        };
        let home_only = |k: &str| (k == "HOME").then(|| PathBuf::from("/home/p"));
        let want = |base: &str| Some(Path::new(base).join("pong").join("saves"));
        if cfg!(windows) {
            assert_eq!(user_dir_from("pong", env), want("C:/Users/p/AppData/Roaming"));
        } else if cfg!(target_os = "macos") {
            assert_eq!(user_dir_from("pong", env), want("/home/p/Library/Application Support"));
        } else {
            assert_eq!(user_dir_from("pong", env), want("/x/data"));
            assert_eq!(user_dir_from("pong", home_only), want("/home/p/.local/share"));
        }
        assert_eq!(user_dir_from("pong", |_| None), None);
    }

    #[test]
    fn game_names_become_one_safe_folder() {
        assert_eq!(folder_name("My Game"), "My Game");
        assert_eq!(folder_name("../../etc"), "_.._etc");
        assert_eq!(folder_name("a/b\\c:d"), "a_b_c_d");
        assert_eq!(folder_name(".."), "game");
        assert_eq!(folder_name("game. "), "game");
        assert_eq!(folder_name(""), "game");
    }

    #[test]
    fn old_bundle_saves_are_adopted_once() {
        let root = gay_test_tmp::dir().join(format!("gay-save-adopt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (old, new) = (root.join("game/saves"), root.join("data/saves"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("main.json"), "{\"level\": 3}").unwrap();
        assert_eq!(adopt(&old, &new).unwrap(), 1);
        assert_eq!(Saves::read_dir(&new).unwrap()["main"], json!({"level": 3}));
        assert!(old.join("main.json").exists(), "the old slot stays");
        // Once the new folder has slots, the old ones are left alone.
        std::fs::write(old.join("main.json"), "{\"level\": 1}").unwrap();
        assert_eq!(adopt(&old, &new).unwrap(), 0);
        assert_eq!(Saves::read_dir(&new).unwrap()["main"], json!({"level": 3}));
        // Nothing to adopt: no folder is made.
        let none = root.join("none/saves");
        assert_eq!(adopt(&root.join("missing"), &none).unwrap(), 0);
        assert!(!none.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn slots_round_trip_on_disk() {
        let dir = gay_test_tmp::dir().join(format!("gay-engine-saves-{}", std::process::id()));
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
        let dir = gay_test_tmp::dir().join(format!("gay-engine-bad-saves-{}", std::process::id()));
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
