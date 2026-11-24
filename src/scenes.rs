//! Scene, prefab, animation, tileset, particle, effect and input files: the
//! game's world as data an editor can write.
//!
//! `scenes/<name>.yaml`, `prefabs/<name>.yaml`, `animations/<name>.yaml`,
//! `tilesets/<name>.yaml`, `particles/<name>.yaml` and `vfx/<name>.yaml` in
//! the game folder are read with the source, like `data/`, and reach `init` as
//! `env.scenes`, `env.prefabs`, `env.animations`, `env.tilesets`,
//! `env.particles` and `env.vfx` (`{name: data}`, raw: prefabs are not merged
//! in, particle shorthand is not turned into stages). The
//! one `input.yaml` at the game's root (the input actions,
//! docs/prelude/input.md) reaches it as `env.input`, raw, or `{}` when there
//! is none. The engine never looks inside them, except for the top-level `format:` key: a
//! file newer than this engine reads is an error that names it
//! (src/version.rs). The scene, sprite, terrain, particle and vfx prelude
//! modules read the rest.
//!
//! `lang/<locale>.yaml`, the game's string tables (docs/prelude/lang.md),
//! are read here too, as `"lang"`, so they reload and ship (scenes.json) the
//! same way. They are not part of env, edits or the hash: the engine hands
//! them to the prelude's `engine-lang` instead (src/game.rs `apply_lang`).
//!
//! While `run` is going, changed files reach the game as `input.scene-edit`
//! (`{"scenes": {name: data-or-null}, "prefabs": {...}, "animations": {...},
//! "tilesets": {...}, "particles": {...}, "vfx": {...}}`, only what changed;
//! null is a deleted file, plus `"input": data` when input.yaml changed, `{}`
//! when it was deleted). The driver hands it to `scene-edited(s edit)`
//! before `update`. It is part of the input, so recordings replay it.

use anyhow::{Context, Result};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The folders, in the order they appear in env and in edits.
pub const KINDS: [&str; 6] = ["scenes", "prefabs", "animations", "tilesets", "particles", "vfx"];

/// The input actions file at the game's root (`input.yml` works too), and its
/// key in env, edits and scenes.json.
pub const INPUT: &str = "input";

/// The string tables folder, and its key in scenes.json.
pub const LANG: &str = "lang";

/// `{"scenes": {...}, "prefabs": {...}, "animations": {...}, "tilesets": {...},
/// "particles": {...}, "input": {...}}` as read from a game folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Scenes(pub Value);

impl Default for Scenes {
    fn default() -> Self {
        Scenes(json!({"scenes": {}, "prefabs": {}, "animations": {}, "tilesets": {}, "particles": {}, "vfx": {}, "input": {}, "lang": {}}))
    }
}

impl Scenes {
    /// Read the folders. A missing folder is empty; a bad file is an error
    /// that names it, which the game shows like a YS error.
    pub fn read(game_dir: &Path) -> Result<Scenes> {
        let mut out = Map::new();
        for kind in KINDS {
            let mut m = Map::new();
            for (name, p) in yaml_files(&game_dir.join(kind)) {
                if m.contains_key(&name) {
                    anyhow::bail!("{kind}/{name}: both a .yaml and a .yml file");
                }
                let v = read_yaml(&p)?;
                crate::version::check_format(&format!("{kind}/{}", p.file_name().unwrap_or_default().to_string_lossy()), &v, crate::version::FILE_FORMAT)?;
                m.insert(name, v);
            }
            out.insert(kind.to_string(), Value::Object(m));
        }
        out.insert(INPUT.to_string(), read_input(game_dir)?);
        out.insert(LANG.to_string(), read_lang(game_dir)?);
        Ok(Scenes(Value::Object(out)))
    }

    /// input.yaml as read (`{}` when there is none).
    pub fn input(&self) -> Value {
        self.0.get(INPUT).filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({}))
    }

    /// lang/*.yaml as read: `{locale: table}`.
    pub fn lang(&self) -> Value {
        self.0.get(LANG).filter(|v| v.is_object()).cloned().unwrap_or_else(|| json!({}))
    }

    pub fn get(&self, kind: &str) -> &Map<String, Value> {
        static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
        self.0.get(kind).and_then(Value::as_object).unwrap_or_else(|| EMPTY.get_or_init(Map::new))
    }

    /// What changed from `self` to `new`, as an `input.scene-edit` value, or
    /// None when nothing did.
    pub fn diff(&self, new: &Scenes) -> Option<Value> {
        let mut edit = Map::new();
        let mut any = false;
        for kind in KINDS {
            let (old, new) = (self.get(kind), new.get(kind));
            let mut m = Map::new();
            for (name, v) in new {
                if old.get(name) != Some(v) {
                    m.insert(name.clone(), v.clone());
                }
            }
            for name in old.keys().filter(|n| !new.contains_key(*n)) {
                m.insert(name.clone(), Value::Null);
            }
            any |= !m.is_empty();
            edit.insert(kind.to_string(), Value::Object(m));
        }
        // Only there when it changed, so games without input.yaml see the
        // edits they always did.
        if self.input() != new.input() {
            edit.insert(INPUT.to_string(), new.input());
            any = true;
        }
        any.then_some(Value::Object(edit))
    }

    /// A short hash of the contents, for recording headers. serde_json keeps
    /// maps sorted, so the same files give the same hash on every machine.
    /// An empty animations/, tilesets/, particles/ or vfx/ and a missing input.yaml are left out,
    /// so games without them hash as they did before those files existed (older recordings still
    /// match).
    pub fn hash(&self) -> String {
        let mut v = self.0.clone();
        if let Some(m) = v.as_object_mut() {
            // Strings never reach the state, so they don't change a replay.
            m.remove(LANG);
            for kind in ["animations", "tilesets", "particles", "vfx", INPUT] {
                if m.get(kind).and_then(Value::as_object).is_some_and(Map::is_empty) {
                    m.remove(kind);
                }
            }
        }
        let digest = Sha256::digest(v.to_string().as_bytes());
        digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
    }

    pub fn is_empty(&self) -> bool {
        KINDS.iter().all(|k| self.get(k).is_empty()) && self.get(INPUT).is_empty() && self.get(LANG).is_empty()
    }
}

/// `input.yaml` (or `.yml`) at the game's root: a map, `{}` when missing or
/// empty, with its `format:` checked like the scene files.
fn read_input(game_dir: &Path) -> Result<Value> {
    let files: Vec<PathBuf> = input_files(game_dir);
    if files.len() > 1 {
        anyhow::bail!("{INPUT}: both an {INPUT}.yaml and an {INPUT}.yml file");
    }
    let Some(p) = files.first() else { return Ok(json!({})) };
    let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
    let v = match read_yaml(p)? {
        Value::Null => json!({}),
        v @ Value::Object(_) => v,
        _ => anyhow::bail!("{name}: the input actions file must be a map (format, deadzone, actions)"),
    };
    crate::version::check_format(&name, &v, crate::version::FILE_FORMAT)?;
    Ok(v)
}

/// `lang/<locale>.yaml`: `{locale: table}`, each table a map (an empty file
/// is `{}`). The prelude flattens and checks the rest (76-lang.ys).
fn read_lang(game_dir: &Path) -> Result<Value> {
    let mut m = Map::new();
    for (name, p) in yaml_files(&game_dir.join(LANG)) {
        if m.contains_key(&name) {
            anyhow::bail!("{LANG}/{name}: both a .yaml and a .yml file");
        }
        let v = match read_yaml(&p)? {
            Value::Null => json!({}),
            v @ Value::Object(_) => v,
            _ => anyhow::bail!("{LANG}/{name}: a string table must be a map of keys to text"),
        };
        m.insert(name, v);
    }
    Ok(Value::Object(m))
}

fn input_files(game_dir: &Path) -> Vec<PathBuf> {
    ["yaml", "yml"].iter().map(|x| game_dir.join(format!("{INPUT}.{x}"))).filter(|p| p.is_file()).collect()
}

/// Fold a later edit into an earlier one that the game hasn't seen yet.
pub fn merge_edits(older: &mut Value, newer: Value) {
    for kind in KINDS {
        if let (Some(o), Some(Value::Object(n))) = (older.get_mut(kind).and_then(Value::as_object_mut), newer.get(kind)) {
            for (k, v) in n {
                o.insert(k.clone(), v.clone());
            }
        }
    }
    if let (Some(o), Some(input)) = (older.as_object_mut(), newer.get(INPUT)) {
        o.insert(INPUT.to_string(), input.clone());
    }
}

/// Modification times and sizes of every file in the folders: a cheap way
/// to notice a change without reading the files.
pub fn stamp(game_dir: &Path) -> Vec<(PathBuf, Option<SystemTime>, u64)> {
    let mut out = Vec::new();
    for kind in KINDS.iter().chain([&LANG]) {
        for (_, p) in yaml_files(&game_dir.join(kind)) {
            let meta = std::fs::metadata(&p).ok();
            out.push((p, meta.as_ref().and_then(|m| m.modified().ok()), meta.map_or(0, |m| m.len())));
        }
    }
    for p in input_files(game_dir) {
        let meta = std::fs::metadata(&p).ok();
        out.push((p, meta.as_ref().and_then(|m| m.modified().ok()), meta.map_or(0, |m| m.len())));
    }
    out
}

/// The `.yaml`/`.yml` files in `dir`, sorted, with their stems.
fn yaml_files(dir: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    files.sort();
    files
        .into_iter()
        .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "yaml" || x == "yml"))
        .filter_map(|p| Some((p.file_stem()?.to_str()?.to_string(), p)))
        .collect()
}

fn read_yaml(p: &Path) -> Result<Value> {
    let text = std::fs::read_to_string(p).with_context(|| format!("reading {}", p.display()))?;
    parse_yaml(&text).with_context(|| format!("parsing {}", p.display()))
}

/// Parse YAML into JSON data. Map keys become strings (`1: wall` has the
/// key "1"), the same as js-yaml gives in the browser. An empty file is null.
pub fn parse_yaml(text: &str) -> Result<Value> {
    let v: serde_yaml_ng::Value = serde_yaml_ng::from_str(text)?;
    to_json(v)
}

fn to_json(v: serde_yaml_ng::Value) -> Result<Value> {
    use serde_yaml_ng::Value as Y;
    Ok(match v {
        Y::Null => Value::Null,
        Y::Bool(b) => Value::Bool(b),
        Y::Number(n) => {
            if let Some(i) = n.as_i64() {
                json!(i)
            } else if let Some(u) = n.as_u64() {
                json!(u)
            } else {
                let f = n.as_f64().unwrap_or(f64::NAN);
                anyhow::ensure!(f.is_finite(), "numbers must be finite (got {f})");
                json!(f)
            }
        }
        Y::String(s) => Value::String(s),
        Y::Sequence(items) => Value::Array(items.into_iter().map(to_json).collect::<Result<_>>()?),
        Y::Mapping(m) => {
            let mut out = Map::new();
            for (k, v) in m {
                let key = match k {
                    Y::String(s) => s,
                    Y::Number(n) => n.to_string(),
                    Y::Bool(b) => b.to_string(),
                    Y::Null => "null".to_string(),
                    other => anyhow::bail!("map keys must be plain values, got {other:?}"),
                };
                out.insert(key, to_json(v)?);
            }
            Value::Object(out)
        }
        Y::Tagged(t) => to_json(t.value)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gay-scenes-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn reads_both_folders_with_string_keys() {
        let g = tmp("read");
        fs::create_dir_all(g.join("scenes")).unwrap();
        fs::create_dir_all(g.join("prefabs")).unwrap();
        fs::write(g.join("scenes/level1.yaml"), "entities:\n- id: a\n  pos: [1, 2.5]\nlegend: {1: wall, '#': rock}\n").unwrap();
        fs::write(g.join("prefabs/crate.yml"), "look: {rect: [26, 26]}\n").unwrap();
        fs::write(g.join("scenes/notes.txt"), "ignored").unwrap();
        let s = Scenes::read(&g).unwrap();
        assert_eq!(s.0["scenes"]["level1"]["entities"][0]["pos"], json!([1, 2.5]));
        assert_eq!(s.0["scenes"]["level1"]["legend"]["1"], "wall");
        assert_eq!(s.0["prefabs"]["crate"]["look"]["rect"], json!([26, 26]));
        assert_eq!(s.get("scenes").len(), 1);
    }

    #[test]
    fn reads_animation_clips_as_they_are() {
        let g = tmp("anims");
        fs::create_dir_all(g.join("animations")).unwrap();
        fs::write(g.join("animations/run.yaml"), "sheet: hero\nframes: [run-1, run-2]\nfps: 8\n").unwrap();
        // Keys the sprite module doesn't know (a timeline clip's tracks) pass through.
        fs::write(g.join("animations/door.yaml"), "length: 1\ntracks: {pos: [[0, [0, 0]]]}\n").unwrap();
        let s = Scenes::read(&g).unwrap();
        assert_eq!(s.0["animations"]["run"], json!({"sheet": "hero", "frames": ["run-1", "run-2"], "fps": 8}));
        assert_eq!(s.0["animations"]["door"]["tracks"]["pos"], json!([[0, [0, 0]]]));
        assert!(!s.is_empty());
        let mut b = s.clone();
        b.0["animations"]["run"]["fps"] = json!(12);
        assert_eq!(s.diff(&b).unwrap()["animations"], json!({"run": b.0["animations"]["run"].clone()}));
        // An empty animations/ hashes as before it existed.
        let old = Scenes(json!({"scenes": {}, "prefabs": {}}));
        assert_eq!(Scenes::default().hash(), old.hash());
        assert_ne!(s.hash(), old.hash());
        // Clip files follow the scene `format:` rule.
        fs::write(g.join("animations/new.yaml"), "format: 2\nframes: [a]\n").unwrap();
        let err = Scenes::read(&g).unwrap_err().to_string();
        assert!(err.contains("animations/new.yaml") && err.contains("format 2"), "{err}");
    }

    #[test]
    fn reads_particle_systems_as_they_are() {
        let g = tmp("particles");
        fs::create_dir_all(g.join("particles")).unwrap();
        // Stage form and flat shorthand both pass through unchanged (the particle module reads them).
        fs::write(g.join("particles/fire.yaml"), "spawn:\n- rate: 40\noutput:\n- shape: circle\n").unwrap();
        fs::write(g.join("particles/boom.yaml"), "speed: [40, 160]\nshape: rect\n").unwrap();
        let s = Scenes::read(&g).unwrap();
        assert_eq!(s.0["particles"]["fire"]["spawn"], json!([{"rate": 40}]));
        assert_eq!(s.0["particles"]["boom"], json!({"speed": [40, 160], "shape": "rect"}));
        assert!(!s.is_empty());
        // A changed system is a live edit under "particles"; a deleted one is null.
        let mut b = s.clone();
        b.0["particles"]["fire"]["spawn"][0]["rate"] = json!(80);
        assert_eq!(s.diff(&b).unwrap()["particles"], json!({"fire": b.0["particles"]["fire"].clone()}));
        let mut gone = s.clone();
        gone.0["particles"] = json!({"fire": s.0["particles"]["fire"].clone()});
        assert_eq!(s.diff(&gone).unwrap()["particles"], json!({"boom": null}));
        // An empty particles/ hashes as before it existed; a system changes the hash.
        let old = Scenes(json!({"scenes": {}, "prefabs": {}}));
        assert_eq!(Scenes::default().hash(), old.hash());
        assert_ne!(s.hash(), old.hash());
        // Particle files follow the `format:` rule.
        fs::write(g.join("particles/new.yaml"), "format: 2\nspawn: []\n").unwrap();
        let err = Scenes::read(&g).unwrap_err().to_string();
        assert!(err.contains("particles/new.yaml") && err.contains("format 2"), "{err}");
    }

    #[test]
    fn reads_effect_files() {
        let g = tmp("vfx");
        fs::create_dir_all(g.join("vfx")).unwrap();
        fs::write(g.join("vfx/hit.yaml"), "format: 1
cues:
- {t: 0, particles: sparks, burst: 12}
- {t: 0, shake: 0.3}
").unwrap();
        let s = Scenes::read(&g).unwrap();
        assert_eq!(s.0["vfx"]["hit"]["cues"][1], json!({"t": 0, "shake": 0.3}));
        assert!(!s.is_empty());
        // A changed effect is a live edit under "vfx".
        let mut b = s.clone();
        b.0["vfx"]["hit"]["length"] = json!(0.5);
        assert_eq!(s.diff(&b).unwrap()["vfx"], json!({"hit": b.0["vfx"]["hit"].clone()}));
        // An empty vfx/ hashes as before it existed; an effect changes the hash.
        let old = Scenes(json!({"scenes": {}, "prefabs": {}}));
        assert_eq!(Scenes::default().hash(), old.hash());
        assert_ne!(s.hash(), old.hash());
        // Effect files follow the `format:` rule.
        fs::write(g.join("vfx/new.yaml"), "format: 2
cues: []
").unwrap();
        let err = Scenes::read(&g).unwrap_err().to_string();
        assert!(err.contains("vfx/new.yaml") && err.contains("format 2"), "{err}");
    }

    #[test]
    fn input_file_reads_checks_and_diffs() {
        let g = tmp("input");
        let none = Scenes::read(&g).unwrap();
        assert_eq!(none.input(), json!({}));
        fs::write(g.join("input.yaml"), "format: 1\ndeadzone: 0.3\nactions:\n  jump: [space, pad-a]\n  fire: {keys: [x], repeat: 0.15}\n").unwrap();
        let s = Scenes::read(&g).unwrap();
        assert_eq!(s.input()["actions"]["fire"], json!({"keys": ["x"], "repeat": 0.15}));
        assert!(!s.is_empty());
        assert_ne!(s.hash(), none.hash());
        // No input.yaml hashes as before the file existed.
        assert_eq!(none.hash(), Scenes(json!({"scenes": {}, "prefabs": {}})).hash());
        // A change (and a deletion, as {}) is an edit under "input"; other edits leave it out.
        let d = none.diff(&s).unwrap();
        assert_eq!(d["input"], s.input());
        assert_eq!(s.diff(&none).unwrap()["input"], json!({}));
        let mut m = json!({"scenes": {}, "prefabs": {}, "animations": {}});
        merge_edits(&mut m, d);
        assert_eq!(m["input"]["deadzone"], json!(0.3));
        assert!(stamp(&g).iter().any(|(p, _, _)| p.ends_with("input.yaml")));
        // An empty file is {}; a newer format, a list or two files are errors naming it.
        fs::write(g.join("input.yaml"), "").unwrap();
        assert_eq!(Scenes::read(&g).unwrap().input(), json!({}));
        fs::write(g.join("input.yaml"), "format: 2\n").unwrap();
        let e = format!("{:#}", Scenes::read(&g).unwrap_err());
        assert!(e.contains("input.yaml is format 2"), "{e}");
        fs::write(g.join("input.yaml"), "- jump\n").unwrap();
        let e = format!("{:#}", Scenes::read(&g).unwrap_err());
        assert!(e.contains("input.yaml") && e.contains("must be a map"), "{e}");
        fs::write(g.join("input.yaml"), "{}\n").unwrap();
        fs::write(g.join("input.yml"), "{}\n").unwrap();
        assert!(Scenes::read(&g).is_err());
    }

    #[test]
    fn reads_tilesets_as_they_are() {
        let g = tmp("tilesets");
        fs::create_dir_all(g.join("tilesets")).unwrap();
        let ts = "sheet: tiles\ntile: 16\ntiles: {water: {solid: true}}\nterrains:\n  grass: {mode: sides, layout: sides-4x4, at: [0, 1], tiles: {'n e': grass-ne}}\n";
        fs::write(g.join("tilesets/ground.yaml"), ts).unwrap();
        let s = Scenes::read(&g).unwrap();
        assert_eq!(s.0["tilesets"]["ground"]["terrains"]["grass"]["at"], json!([0, 1]));
        assert_eq!(s.0["tilesets"]["ground"]["terrains"]["grass"]["tiles"]["n e"], "grass-ne");
        assert_eq!(s.0["tilesets"]["ground"]["tiles"]["water"], json!({"solid": true}));
        assert!(!s.is_empty());
        // A changed tileset is a live edit under "tilesets".
        let mut b = s.clone();
        b.0["tilesets"]["ground"]["tile"] = json!(32);
        let d = s.diff(&b).unwrap();
        assert_eq!(d["tilesets"], json!({"ground": b.0["tilesets"]["ground"].clone()}));
        assert_eq!(d["scenes"], json!({}));
        let mut gone = s.clone();
        gone.0["tilesets"] = json!({});
        assert_eq!(s.diff(&gone).unwrap()["tilesets"], json!({"ground": null}));
        // An empty tilesets/ hashes as before it existed; a tileset changes the hash.
        let old = Scenes(json!({"scenes": {}, "prefabs": {}}));
        assert_eq!(Scenes::default().hash(), old.hash());
        assert_ne!(s.hash(), old.hash());
        // Tilesets follow the scene `format:` rule.
        fs::write(g.join("tilesets/new.yaml"), "format: 2\nsheet: tiles\n").unwrap();
        let err = Scenes::read(&g).unwrap_err().to_string();
        assert!(err.contains("tilesets/new.yaml") && err.contains("format 2"), "{err}");
    }

    #[test]
    fn missing_folders_are_empty_and_bad_files_name_themselves() {
        let g = tmp("bad");
        assert_eq!(Scenes::read(&g).unwrap(), Scenes::default());
        fs::create_dir_all(g.join("scenes")).unwrap();
        fs::write(g.join("scenes/broken.yaml"), "a: [1, 2\n").unwrap();
        let e = format!("{:#}", Scenes::read(&g).unwrap_err());
        assert!(e.contains("broken.yaml"), "{e}");
    }

    #[test]
    fn newer_formats_are_refused_by_name() {
        let g = tmp("format");
        fs::create_dir_all(g.join("prefabs")).unwrap();
        fs::write(g.join("prefabs/old.yaml"), "format: 1\nlook: {}\n").unwrap();
        assert!(Scenes::read(&g).is_ok());
        fs::write(g.join("prefabs/new.yaml"), "format: 2\nlook: {}\n").unwrap();
        let e = format!("{:#}", Scenes::read(&g).unwrap_err());
        assert!(e.contains("prefabs/new.yaml is format 2"), "{e}");
    }

    #[test]
    fn diff_lists_changed_added_and_deleted_files() {
        let a = Scenes(json!({"scenes": {"one": {"n": 1}, "two": {"n": 2}}, "prefabs": {"p": {}}}));
        let b = Scenes(json!({"scenes": {"one": {"n": 1}, "two": {"n": 3}, "three": {}}, "prefabs": {}}));
        assert_eq!(a.diff(&a), None);
        let d = a.diff(&b).unwrap();
        assert_eq!(d, json!({"scenes": {"two": {"n": 3}, "three": {}}, "prefabs": {"p": null}, "animations": {}, "tilesets": {}, "particles": {}, "vfx": {}}));
        let mut m = d.clone();
        merge_edits(&mut m, json!({"scenes": {"two": null}, "prefabs": {"q": {}}}));
        assert_eq!(m, json!({"scenes": {"two": null, "three": {}}, "prefabs": {"p": null, "q": {}}, "animations": {}, "tilesets": {}, "particles": {}, "vfx": {}}));
        assert_ne!(a.hash(), b.hash());
        assert_eq!(a.hash(), a.clone().hash());
    }
}
