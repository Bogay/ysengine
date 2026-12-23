//! Saves of hosted games from game packages (docs/prelude/host.md, "Games
//! from game packages"): a game package opened in a viewport keeps its
//! `save` slots on disk, in the same sandbox storage as the same package
//! in a window or run by itself (crates/gay-packages/src/sandbox_storage.rs
//! `Storage`: keyed by its signer and id, else its hash), so a world keeps
//! its progress across runs.
//! Folder and in-memory hosted games keep their slots in memory, as before.
//!
//! Replays stay exact. In a live run the hosting game's process reads the
//! slots when it opens the package and hands them to the hosted game's
//! process with the folder to write to; the slots it started from also go
//! into the hosting game's next input (`input.games.<id>.saves`), which a
//! recording keeps. Anywhere else (a replay, `shot`, `test`) nothing is read
//! or written: the package's process starts one update later, from the
//! slots that input gives (none: no slots).

use gay_core::save::Saves;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The hosting game's side.
#[derive(Default)]
pub struct PackSaves {
    /// Opens waiting for the next input's slots (not live), by id, with
    /// the effects for that id that came meanwhile.
    held: BTreeMap<String, (Value, Vec<Value>)>,
    /// Slots read for opens since the last input, by id.
    report: BTreeMap<String, Value>,
    /// Versions being tried (opened with `"trial"`, live), by id: the
    /// package's folder and the tag its trial slots are kept under.
    trials: BTreeMap<String, (PathBuf, String)>,
    /// How `host-confirm`s went since the last input, by id
    /// (`input.games.<id>.confirm`).
    confirms: BTreeMap<String, Value>,
}

impl PackSaves {
    /// For the open effect `e` of the package in `pack`: the `"saves"` its
    /// process gets, or None when the open waits for the next input
    /// (`given`: that input's slots, for an open that waited).
    pub fn start(&mut self, id: &str, e: &Value, pack: &Path, live: bool, given: Option<Value>) -> Result<Option<Value>, String> {
        self.held.remove(id);
        self.report.remove(id);
        self.end_trial(id);
        if let Some(slots) = given {
            return Ok(Some(json!({"slots": if slots.is_object() { slots } else { json!({}) }})));
        }
        if !live {
            self.held.insert(id.to_string(), (e.clone(), Vec::new()));
            return Ok(None);
        }
        use crate::sandbox_storage::Storage;
        let flag = |k: &str| e.get(k) == Some(&Value::Bool(true));
        let storage = if flag("rollback") {
            Storage::roll_back_game(pack)
        } else if flag("trial") {
            Storage::trial_for_game(pack)
        } else {
            Storage::for_game(pack)
        };
        let storage = storage.map_err(|e| format!("game open: its saves: {e:#}"))?;
        let slots = Value::Object(Saves::read_dir(&storage.saves()).unwrap_or_default());
        let dir = if flag("trial") {
            let tag = e.get("pack").and_then(Value::as_str).unwrap_or("trial").to_string();
            let dir = storage.start_trial(&tag).map_err(|e| format!("game open: its trial saves: {e:#}"))?;
            self.trials.insert(id.to_string(), (pack.to_path_buf(), tag));
            dir
        } else {
            storage.saves()
        };
        self.report.insert(id.to_string(), slots.clone());
        Ok(Some(json!({"dir": dir, "slots": slots})))
    }

    /// For an open whose game is in `dir`: the `"saves"` its process gets
    /// (null: none, not a package), or None when it waits. A problem
    /// reading them becomes `dir`'s.
    pub fn on_open(&mut self, id: &str, e: &Value, dir: &mut Result<PathBuf, String>, live: bool, slots: Option<Value>) -> Option<Value> {
        let Ok(d) = dir.as_ref() else { return Some(Value::Null) };
        if e.get("pack").is_none_or(Value::is_null) {
            return Some(Value::Null);
        }
        match self.start(id, e, &d.clone(), live, slots) {
            Ok(s) => s,
            Err(w) => {
                *dir = Err(w);
                Some(Value::Null)
            }
        }
    }

    /// Put the slots read and the confirms since the last input into
    /// `input.games`.
    pub fn report(&mut self, all: &mut Map<String, Value>) {
        for (key, map) in [("saves", std::mem::take(&mut self.report)), ("confirm", std::mem::take(&mut self.confirms))] {
            for (id, v) in map {
                if let Some(Value::Object(g)) = all.get_mut(&id) {
                    g.insert(key.into(), v);
                }
            }
        }
    }

    /// `host-confirm` of the version tried as `id`: its slots and version
    /// are kept (`Storage::confirm_trial`). Some(request) tells its process
    /// (`saves_dir`); None when nothing changed on disk (failed, or
    /// not live: a replay's input says how it went). Live, how it went is
    /// in the next input as `confirm` ({"ok" true} or {"error" why}).
    pub fn confirm(&mut self, id: &str, live: bool) -> Option<Value> {
        if !live {
            return None;
        }
        let done = match self.trials.get(id) {
            None => Err(format!("{id} is not a version being tried (host-open-pack with \"trial\" true)")),
            Some((pack, tag)) => crate::sandbox_storage::Storage::trial_for_game(pack)
                .and_then(|s| s.confirm_trial(tag, pack, crate::runtime_packs::is_kept(pack)))
                .map_err(|e| format!("{e:#}")),
        };
        self.confirms.insert(id.to_string(), match &done {
            Ok(_) => json!({"ok": true}),
            Err(why) => json!({"error": why}),
        });
        let (dir, taken) = done.ok()?;
        self.trials.remove(id);
        let taken: Map<String, Value> = taken
            .iter()
            .filter_map(|(name, b)| {
                let v = gay_formats::load::load::<gay_formats::load::Json>(b).ok()?.0;
                Some((name.strip_suffix(".json")?.to_string(), v))
            })
            .collect();
        Some(json!({"op": "saves-dir", "dir": dir, "taken": taken}))
    }

    /// A version tried as `id` closed (or replaced) unconfirmed: its trial
    /// slots go.
    pub fn end_trial(&mut self, id: &str) {
        if let Some((pack, tag)) = self.trials.remove(id)
            && let Ok(s) = crate::sandbox_storage::Storage::trial_for_game(&pack)
        {
            s.drop_trial(&tag);
        }
    }

    /// Keep an effect for an id whose open waits (sent once it opens, so
    /// `host-send` and `host-play` beside `host-open-pack` work the same
    /// live and replayed). False: none waits.
    pub fn queue(&mut self, id: &str, e: &Value) -> bool {
        match self.held.get_mut(id) {
            Some((_, later)) => {
                later.push(e.clone());
                true
            }
            None => false,
        }
    }

    /// The opens that waited, with the slots `input` gives each and the
    /// effects that came meanwhile.
    pub fn release(&mut self, input: &Value) -> Vec<(String, Value, Value, Vec<Value>)> {
        let games = input.get("games");
        std::mem::take(&mut self.held)
            .into_iter()
            .map(|(id, (e, later))| {
                let slots = games.and_then(|g| g.get(&id)).and_then(|g| g.get("saves")).cloned().unwrap_or_else(|| json!({}));
                (id, e, slots, later)
            })
            .collect()
    }

    /// Does effect `e` for `id` wait for an open (queued)? A close, or an
    /// open in a window (`window`), forgets the open that waited.
    pub fn waits(&mut self, id: &str, e: &Value, window: bool) -> bool {
        match e.get("game").and_then(Value::as_str) {
            _ if window => self.forget(id),
            Some("close") => self.forget(id),
            Some("open") => {}
            _ => return self.queue(id, e),
        }
        false
    }

    /// A game closed or replaced by a window: forget what waited for it,
    /// and an unconfirmed trial's slots.
    pub fn forget(&mut self, id: &str) {
        self.held.remove(id);
        self.report.remove(id);
        self.end_trial(id);
    }
}

impl crate::host::Hosts {
    /// Before an update of the hosting game, once its input is known: open
    /// the packages that waited for their slots.
    pub fn open_held(&mut self, input: &Value) {
        for (id, e, slots, later) in self.pack_saves.release(input) {
            self.open(&id, &e, Some(slots));
            for e in later {
                self.effect(&e);
            }
        }
    }
}

/// The hosted game's side of a confirmed update: its slots go to the
/// game's own folder now, not the trial's.
pub fn saves_dir(game: Option<&mut gay_core::game::Game>, req: &Value) {
    if let (Some(g), Some(d)) = (game, req.get("dir").and_then(Value::as_str)) {
        move_saves(&mut g.saves, d.into(), req.get("taken").unwrap_or(&Value::Null));
    }
}

/// Write `saves` to `dir` from now on, and what changed in it since its
/// slots were `taken` from the trial's folder: an update that ran while the
/// confirm was on its way may have saved.
fn move_saves(saves: &mut Saves, dir: PathBuf, taken: &Value) {
    let old = saves.dir.replace(dir);
    let none = Map::new();
    let taken = taken.as_object().unwrap_or(&none);
    let names: std::collections::BTreeSet<String> = taken.keys().chain(saves.slots.keys()).cloned().collect();
    for slot in names {
        let now = saves.slots.get(&slot);
        if now != taken.get(&slot) {
            let e = json!({"save": now, "slot": slot});
            if let Err(e) = saves.apply(&e) {
                gay_formats::note!("[save] {e:#}");
            }
        }
    }
    if let Some(old) = old.filter(|o| Some(o) != saves.dir.as_ref()) {
        let _ = std::fs::remove_dir_all(old);
    }
}

/// The hosted game's side: the slots its game opens with. An open request
/// brings them (`"saves"` {"dir" "slots"}: written back to `dir` when it has
/// one); a restart that opens the game afresh keeps the ones `before` has.
pub fn child(req: &Value, before: Option<&Saves>) -> Saves {
    match req.get("saves").filter(|s| s.is_object()) {
        Some(s) => Saves {
            dir: s.get("dir").and_then(Value::as_str).map(Into::into),
            slots: s.get("slots").and_then(Value::as_object).cloned().unwrap_or_default(),
        },
        None => before.cloned().unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_that_is_not_live_waits_for_its_slots() {
        let mut p = PackSaves::default();
        let e = json!({"game": "open", "id": "cave", "pack": "sha256-x"});
        assert_eq!(p.start("cave", &e, Path::new("/nowhere"), false, None), Ok(None));
        // The next input gives its slots (a recording's); none: no slots.
        let send = json!({"game": "send", "id": "cave", "message": 1});
        assert!(p.queue("cave", &send) && !p.queue("meadow", &send));
        let got = p.release(&json!({"games": {"cave": {"saves": {"best": 3}}}}));
        assert_eq!(got, vec![("cave".to_string(), e.clone(), json!({"best": 3}), vec![send])]);
        assert!(p.release(&json!({})).is_empty(), "released once");
        p.start("cave", &e, Path::new("/nowhere"), false, None).unwrap();
        assert_eq!(p.release(&json!({}))[0].2, json!({}));
        // Released, it opens with those slots and no folder to write to.
        let s = p.start("cave", &e, Path::new("/nowhere"), false, Some(json!({"best": 3}))).unwrap().unwrap();
        assert_eq!(s, json!({"slots": {"best": 3}}));
        let saves = child(&json!({"op": "open", "saves": s}), None);
        assert!(saves.dir.is_none());
        assert_eq!(saves.slots["best"], 3);
    }

    #[test]
    fn a_restart_keeps_the_slots_it_had() {
        let before = Saves::memory(Map::from_iter([("best".to_string(), json!(9))]));
        assert_eq!(child(&json!({"op": "restart"}), Some(&before)).slots["best"], 9);
        assert!(child(&json!({"op": "open"}), None).slots.is_empty());
    }

    #[test]
    fn slots_read_live_go_into_the_next_input() {
        let mut p = PackSaves::default();
        p.report.insert("cave".into(), json!({"best": 1}));
        let mut all = Map::from_iter([("cave".to_string(), json!({"tick": 0})), ("other".to_string(), json!({}))]);
        p.report(&mut all);
        assert_eq!(all["cave"]["saves"], json!({"best": 1}));
        assert!(all["other"].get("saves").is_none());
        p.report(&mut all);
        assert!(p.report.is_empty());
    }

    /// What the tried version saved or deleted while its confirm was on the
    /// way is brought along; slots it didn't touch stay as the merge left them.
    #[test]
    fn saves_made_during_a_confirm_are_kept() {
        let home = std::env::temp_dir().join(format!("gay-confirm-saves-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let (old, new) = (home.join("trial/x/saves"), home.join("saves"));
        std::fs::create_dir_all(&new).unwrap();
        std::fs::write(new.join("a.json"), "\"merged\"").unwrap();
        std::fs::write(new.join("gone.json"), "1").unwrap();
        let mut saves = Saves::memory(Map::from_iter([("a".to_string(), json!(1)), ("late".to_string(), json!(2))]));
        saves.dir = Some(old.clone());
        saves.apply(&json!({"save": 3, "slot": "late"})).unwrap();
        move_saves(&mut saves, new.clone(), &json!({"a": 1, "late": 2, "gone": 1}));
        assert_eq!(Value::Object(Saves::read_dir(&new).unwrap()), json!({"a": "merged", "late": 3}));
        assert!(!old.exists());
        let _ = std::fs::remove_dir_all(&home);
    }
}
