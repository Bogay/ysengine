//! `gay cart`: one scene and everything it uses as one cartridge file.
//!
//!   gay cart pack <game-dir> <scene> [--out FILE.gay] [--name N] [--version V]
//!                 [--title T] [--author A] [--description D] [--thumb FILE.png]
//!                 [--include PATH]... [--allow-missing]
//!
//! A cartridge is an asset pack (`kind: assets` `.gay`, docs/plugins.md),
//! so it can never carry code, with a `cart.yaml` beside its `plugin.yaml`
//! that names the scene to play. Inside, the files keep the game folder's
//! layout (`scenes/`, `prefabs/`, `animations/`, `tilesets/`, `particles/`,
//! `vfx/`, `assets/`), so a scene's names mean the same in the cartridge as
//! in the game.
//!
//! What goes in is found by walking the scene: an entity's `prefab`, a
//! look's `sprite`, `sheet`, `normal`, `texture`, `mesh`, `anim` and `vfx`,
//! a layer's `tileset`, the clips, tilesets and effects those name, and so
//! on, file after file. A string anywhere else that names a file in
//! `assets/` (a sound in an entity's `props`, say) comes along too. A file a
//! key must name (`prefab`, `tileset`, `vfx`, `sprite`, `sheet`, `normal`,
//! `texture`, `mesh`: [`DATA_KEYS`], [`ASSET_KEYS`]) that isn't there is an error naming the
//! file, the place in it and the key; `--include` adds what the walk can't
//! see. The editor's Cartridge tool runs the same code through
//! `{"fs" "pkg" "op" "cart-pack"}` ([`answer`]).

use crate::package::Files;
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};

const USAGE: &str = "usage:
  gay cart pack <game-dir> <scene> [--out FILE.gay] [--name N] [--version V]
                [--title T] [--author A] [--description D] [--thumb FILE.png]
                [--include PATH]... [--allow-missing]
Packs scenes/<scene>.yaml and every file it uses (prefabs, clips, tilesets, effects,
pictures, sounds, meshes, fonts) into a kind: assets .gay with a cart.yaml.
--include adds a file or folder of the game the walk can't see (a sound picked by code);
--allow-missing packs anyway when a named file is missing (a warning, not an error).";

/// The cartridge's own file: what to play and who made it.
pub const CART_FILE: &str = "cart.yaml";

/// The format of [`CART_FILE`].
pub const CART_FORMAT: u64 = 1;

/// Where the editor writes a cartridge, in the game's folder.
pub const EDITOR_OUT: &str = "carts";

/// Keys whose string names a data file: (key, folder, must exist).
const DATA_KEYS: &[(&str, &str, bool)] = &[
    ("prefab", "prefabs", true),
    ("tileset", "tilesets", true),
    ("vfx", "vfx", true),
    // A look's frame clip, a timeline clip; or a clip of a glTF mesh, which
    // isn't a file: so only when there is one.
    ("anim", "animations", false),
    ("clip", "animations", false),
    ("particles", "particles", false),
    ("particle", "particles", false),
];

/// Keys whose string names a file in `assets/`, and whether it must exist.
/// A mesh may be built in (src/mesh.rs BUILTIN), a font too: those are
/// looked up only when there is such a file.
const ASSET_KEYS: &[(&str, bool)] = &[
    ("sprite", true),
    ("sheet", true),
    ("normal", true),
    ("texture", true),
    ("image", false),
    ("mesh", true),
    ("font", false),
    ("sound", false),
    ("music", false),
    ("icon", false),
];

/// The file kinds a running game reads from `assets/`: anything else there
/// (a `.aseprite`, a `.blend`, notes) stays out of a cartridge unless
/// `--include` names it.
const RUNTIME_EXT: &[&str] = &["png", "jpg", "jpeg", "webp", "gif", "json", "wav", "ogg", "mp3", "flac", "glb", "gltf", "bin", "obj", "mtl", "ttf", "otf", "woff2"];

/// What the cartridge says about itself (cart.yaml) and its package name.
#[derive(Debug, Default, Clone)]
pub struct Meta {
    pub name: Option<String>,
    pub version: Option<String>,
    pub title: Option<String>,
    pub author: Option<String>,
    pub description: Option<String>,
    /// A PNG (a path on this machine, or in the game folder) shown in lists.
    pub thumb: Option<PathBuf>,
    /// Game-relative files or folders to add.
    pub include: Vec<String>,
    /// A missing named file is a warning, not an error.
    pub allow_missing: bool,
}

/// A packed cartridge.
#[derive(Debug)]
pub struct Cart {
    pub name: String,
    pub version: String,
    pub bytes: Vec<u8>,
    pub hash: String,
    /// The files in it (without plugin.yaml, cart.yaml and the index).
    pub paths: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn run(mut args: impl Iterator<Item = String>) -> Result<()> {
    let cmd = args.next().ok_or_else(|| anyhow!("{USAGE}"))?;
    let mut pos = Vec::new();
    let mut m = Meta::default();
    let mut out = None;
    while let Some(a) = args.next() {
        let mut val = |what: &str| args.next().ok_or_else(|| anyhow!("{a} needs {what}"));
        match a.as_str() {
            "--out" => out = Some(PathBuf::from(val("a file")?)),
            "--name" => m.name = Some(val("a name")?),
            "--version" => m.version = Some(val("a version")?),
            "--title" => m.title = Some(val("a title")?),
            "--author" => m.author = Some(val("a name")?),
            "--description" => m.description = Some(val("a line of text")?),
            "--thumb" => m.thumb = Some(PathBuf::from(val("a PNG file")?)),
            "--include" => m.include.push(val("a path in the game folder")?),
            "--allow-missing" => m.allow_missing = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            s if s.starts_with("--") => bail!("cart: unknown option {s}\n{USAGE}"),
            _ => pos.push(a),
        }
    }
    match cmd.as_str() {
        "pack" => {
            let [game, scene] = &pos[..] else { bail!("cart pack: give the game folder and the scene's name\n{USAGE}") };
            let game = Path::new(game);
            let c = pack(game, scene, &m)?;
            for w in &c.warnings {
                eprintln!("warning: {w}");
            }
            let out = out.unwrap_or_else(|| PathBuf::from(format!("{}-{}.gay", c.name, c.version)));
            fs::write(&out, &c.bytes).with_context(|| format!("writing {}", out.display()))?;
            println!("packed cartridge {} {} ({}) into {} ({} files, {}, hash {})", c.name, c.version, scene, out.display(), c.paths.len(), size(c.bytes.len()), c.hash);
            Ok(())
        }
        "-h" | "--help" | "help" => {
            println!("{USAGE}");
            Ok(())
        }
        other => bail!("cart: unknown command {other}\n{USAGE}"),
    }
}

/// The editor's `{"fs" "pkg" "op" "cart-pack" "scene" s}` (src/pkg.rs
/// `answer`): packs the scene with `title`, `author`, `description`,
/// `name` and `version` if given, and writes it to `carts/<name>.gay` in the
/// game folder. Answers `{"cart" {"path" "name" "version" "scene" "files"
/// "size" "hash" "warnings"}}`; the editor then offers the file to save
/// elsewhere (`fs-offer`).
pub fn answer(game: &Path, r: &Value) -> Result<Value, String> {
    let s = |k: &str| r.get(k).and_then(Value::as_str).filter(|v| !v.trim().is_empty()).map(|v| v.trim().to_string());
    let scene = s("scene").ok_or("cart-pack: which scene?")?;
    let m = Meta {
        name: s("name"),
        version: s("version"),
        title: s("title"),
        author: s("author"),
        description: s("description"),
        thumb: s("thumb").map(|t| game.join(t)),
        include: r.get("include").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect()).unwrap_or_default(),
        allow_missing: r.get("allow-missing").and_then(Value::as_bool).unwrap_or(false),
    };
    let c = pack(game, &scene, &m).map_err(|e| format!("{e:#}"))?;
    let rel = format!("{EDITOR_OUT}/{}.gay", c.name);
    let at = game.join(&rel);
    fs::create_dir_all(game.join(EDITOR_OUT)).map_err(|e| format!("making {EDITOR_OUT}/: {e}"))?;
    fs::write(&at, &c.bytes).map_err(|e| format!("writing {rel}: {e}"))?;
    Ok(json!({"cart": {
        "path": rel, "name": c.name, "version": c.version, "scene": scene,
        "files": c.paths.len(), "size": c.bytes.len(), "hash": c.hash, "warnings": c.warnings,
    }}))
}

/// Pack the scene `scene` of the game in `game` and what it uses.
pub fn pack(game: &Path, scene: &str, m: &Meta) -> Result<Cart> {
    if !game.is_dir() {
        bail!("{}: no such folder", game.display());
    }
    let ix = Index::of(game)?;
    let mut w = Walk { game, ix: &ix, files: BTreeSet::new(), warnings: Vec::new(), missing: Vec::new(), queue: VecDeque::new(), packs: BTreeSet::new() };
    let Some(path) = ix.data.get(&("scenes", scene.to_string())) else {
        let known: Vec<&str> = ix.data.keys().filter(|(f, _)| *f == "scenes").map(|(_, n)| n.as_str()).collect();
        bail!("no scene {scene:?} (scenes/{scene}.yaml){}", if known.is_empty() { String::new() } else { format!("; its scenes: {}", known.join(", ")) });
    };
    w.queue.push_back(path.clone());
    while let Some(p) = w.queue.pop_front() {
        w.file(&p)?;
    }
    for inc in &m.include {
        w.include(inc)?;
    }
    if !w.missing.is_empty() {
        let list = w.missing.join("\n  ");
        if !m.allow_missing {
            bail!("{} named file(s) missing:\n  {list}\n(add the file, fix the name, or pack anyway with --allow-missing)", w.missing.len());
        }
        w.warnings.push(format!("packed without missing file(s):\n  {list}"));
    }
    for p in &w.packs {
        w.warnings.push(format!("uses pack://{p}/...: a game that plays this cartridge needs the package {p} installed"));
    }

    let name = match &m.name {
        Some(n) => n.clone(),
        None => scene.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect::<String>().trim_start_matches(['-', '_', '.']).to_string(),
    };
    if !crate::package::valid_name(&name) {
        bail!("{name:?} can't be a cartridge's name (letters, digits, -, _ and ., starting with a letter or digit): give --name");
    }
    let version = m.version.clone().unwrap_or_else(|| "1.0.0".into());
    let title = m.title.clone().unwrap_or_else(|| scene.to_string());

    let mut files: Files = Vec::new();
    for rel in &w.files {
        let b = fs::read(game.join(rel)).with_context(|| format!("reading {rel}"))?;
        files.push((rel.clone(), b));
    }
    let paths: Vec<String> = w.files.iter().cloned().collect();
    let mut cart = Map::new();
    cart.insert("format".into(), json!(CART_FORMAT));
    cart.insert("title".into(), json!(title));
    cart.insert("scene".into(), json!(scene));
    if let Some(a) = &m.author {
        cart.insert("author".into(), json!(a));
    }
    if let Some(d) = &m.description {
        cart.insert("description".into(), json!(d));
    }
    if let Some(t) = &m.thumb {
        let b = fs::read(t).with_context(|| format!("reading the thumbnail {}", t.display()))?;
        if !b.starts_with(b"\x89PNG") {
            bail!("{}: the thumbnail should be a PNG", t.display());
        }
        files.push(("thumb.png".into(), b));
        cart.insert("thumb".into(), json!("thumb.png"));
    }
    let mut manifest = format!("# A cartridge (gay cart pack): an asset pack with {CART_FILE}.\nname: {name}\nversion: {}\nkind: assets\n", crate::yaml_out::to_yaml(&json!(version)).trim_end());
    let desc = m.description.clone().unwrap_or_else(|| format!("Cartridge: {title}"));
    manifest.push_str(&format!("description: {}", crate::yaml_out::to_yaml(&json!(desc))));
    files.push((crate::plugin_manifest::FILE.into(), manifest.into_bytes()));
    files.push((CART_FILE.into(), cart_yaml(&cart).into_bytes()));
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let p = crate::pkg::pack_files(files, Some(&name), false)?;
    Ok(Cart { name: p.name, version: p.version, bytes: p.bytes, hash: p.hash, paths, warnings: w.warnings })
}

/// cart.yaml with its keys in a person's order.
fn cart_yaml(cart: &Map<String, Value>) -> String {
    let mut out = String::new();
    for k in ["format", "title", "scene", "author", "description", "thumb"] {
        if let Some(v) = cart.get(k) {
            out.push_str(&format!("{k}: {}", crate::yaml_out::to_yaml(v)));
        }
    }
    out
}

/// The game's files a cartridge can take, by name.
struct Index {
    /// (folder, name) -> game-relative path, for the data folders.
    data: BTreeMap<(&'static str, String), String>,
    /// A name in `assets/` (`hero`, `ui/blue`) -> its files (`hero.png`,
    /// `hero.atlas.json`).
    assets: BTreeMap<String, Vec<String>>,
}

impl Index {
    fn of(game: &Path) -> Result<Index> {
        let mut data = BTreeMap::new();
        for folder in crate::scenes::KINDS {
            let Ok(rd) = fs::read_dir(game.join(folder)) else { continue };
            let mut names: Vec<PathBuf> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
            names.sort();
            for p in names {
                let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                if !p.is_file() || !(ext == "yaml" || ext == "yml") {
                    continue;
                }
                let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else { continue };
                let file = p.file_name().and_then(|s| s.to_str()).unwrap_or_default();
                data.entry((folder, stem.to_string())).or_insert_with(|| format!("{folder}/{file}"));
            }
        }
        let mut assets: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut stack = vec![game.join("assets")];
        while let Some(dir) = stack.pop() {
            let Ok(rd) = fs::read_dir(&dir) else { continue };
            for e in rd.filter_map(|e| e.ok()) {
                let p = e.path();
                let file = e.file_name().to_string_lossy().into_owned();
                if file.starts_with('.') {
                    continue;
                }
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                let ext = p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
                if !RUNTIME_EXT.contains(&ext.as_str()) {
                    continue;
                }
                let Some(rel) = rel_path(game, &p) else { continue };
                let under = rel.strip_prefix("assets/").unwrap_or(&rel);
                let dir_part = under.rsplit_once('/').map(|(d, _)| format!("{d}/")).unwrap_or_default();
                // `sheet.png` and `sheet.atlas.json` both answer to `sheet`;
                // `ui.v2.png` to `ui.v2` too.
                let short = file.split('.').next().unwrap_or(&file);
                let long = file.rsplit_once('.').map(|(s, _)| s).unwrap_or(&file);
                for k in BTreeSet::from([format!("{dir_part}{short}"), format!("{dir_part}{long}")]) {
                    assets.entry(k).or_default().push(rel.clone());
                }
            }
        }
        for v in assets.values_mut() {
            v.sort();
        }
        Ok(Index { data, assets })
    }
}

/// A walk from the scene file through what it names.
struct Walk<'a> {
    game: &'a Path,
    ix: &'a Index,
    /// Game-relative paths to pack.
    files: BTreeSet<String>,
    warnings: Vec<String>,
    /// "file: place key names x, but ..." for each missing named file.
    missing: Vec<String>,
    /// Data files still to read.
    queue: VecDeque<String>,
    /// Packages named by pack:// addresses.
    packs: BTreeSet<String>,
}

impl Walk<'_> {
    /// Take `rel` (a data file) and queue what it names.
    fn file(&mut self, rel: &str) -> Result<()> {
        if !self.files.insert(rel.to_string()) {
            return Ok(());
        }
        let text = fs::read_to_string(self.game.join(rel)).with_context(|| format!("reading {rel}"))?;
        let v = crate::scenes::parse_yaml(&text).with_context(|| format!("parsing {rel}"))?;
        self.value(rel, &mut Vec::new(), None, &v);
        Ok(())
    }

    fn value(&mut self, rel: &str, at: &mut Vec<String>, key: Option<&str>, v: &Value) {
        match v {
            Value::Object(m) => {
                for (k, x) in m {
                    at.push(k.clone());
                    self.value(rel, at, Some(k), x);
                    at.pop();
                }
            }
            Value::Array(a) => {
                for (i, x) in a.iter().enumerate() {
                    let last = at.pop().unwrap_or_default();
                    // An entity's place is its id.
                    let tag = match x.get("id").and_then(Value::as_str) {
                        Some(id) => format!("{last}[id {id}]"),
                        None => format!("{last}[{i}]"),
                    };
                    at.push(tag);
                    self.value(rel, at, key, x);
                    at.pop();
                    at.push(last);
                }
            }
            Value::String(s) => self.name(rel, at, key, s),
            _ => {}
        }
    }

    /// A string at `at` under `key`: a file it names, if any.
    fn name(&mut self, rel: &str, at: &[String], key: Option<&str>, s: &str) {
        if let Some(rest) = s.strip_prefix("pack://") {
            if let Some(p) = rest.split('/').next().filter(|p| !p.is_empty()) {
                self.packs.insert(p.to_string());
            }
            return;
        }
        if s.is_empty() || s.len() > 200 || s.contains("://") || s.starts_with('#') {
            return;
        }
        let place = || format!("{rel}: {}", at.join("."));
        if let Some(&(_, folder, must)) = key.and_then(|k| DATA_KEYS.iter().find(|(dk, _, _)| *dk == k)) {
            if let Some(p) = self.ix.data.get(&(folder, s.to_string())) {
                let p = p.clone();
                if !self.files.contains(&p) {
                    self.queue.push_back(p);
                }
                return;
            }
            if must {
                self.missing.push(format!("{} names {s}, but there is no {folder}/{s}.yaml", place()));
                return;
            }
        }
        let asset_key = key.and_then(|k| ASSET_KEYS.iter().find(|(ak, _)| *ak == k));
        if let Some(files) = self.ix.assets.get(s) {
            for f in files.clone() {
                self.asset(&f);
            }
            return;
        }
        if let Some(&(k, true)) = asset_key {
            if k == "mesh" && crate::mesh::BUILTIN.contains(&s) {
                return;
            }
            self.missing.push(format!("{} names {s}, but there is no assets/{s}.* file", place()));
        }
    }

    /// Take an asset file and the files it names (a glTF's buffers and
    /// pictures, an OBJ's materials).
    fn asset(&mut self, rel: &str) {
        if !self.files.insert(rel.to_string()) {
            return;
        }
        let dir = rel.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        let lower = rel.to_ascii_lowercase();
        let mut beside = Vec::new();
        if lower.ends_with(".gltf") {
            if let Ok(text) = fs::read_to_string(self.game.join(rel))
                && let Ok(v) = crate::load::load::<crate::load::Json>(text.as_bytes())
            {
                for list in ["buffers", "images"] {
                    for u in v.0.get(list).and_then(Value::as_array).into_iter().flatten().filter_map(|b| b.get("uri").and_then(Value::as_str)) {
                        if !u.starts_with("data:") {
                            beside.push(crate::load::percent_decode(u, false));
                        }
                    }
                }
            }
        } else if (lower.ends_with(".obj") || lower.ends_with(".mtl"))
            && let Ok(text) = fs::read_to_string(self.game.join(rel))
        {
            for line in text.lines() {
                let mut words = line.split_whitespace();
                match words.next() {
                    Some("mtllib") => beside.extend(words.next().map(str::to_string)),
                    Some(w) if w.starts_with("map_") || w == "bump" || w == "norm" => beside.extend(words.last().map(str::to_string)),
                    _ => {}
                }
            }
        }
        for b in beside {
            let p = if dir.is_empty() { b } else { format!("{dir}/{b}") };
            if crate::load_archive::safe_path(&p) && p.starts_with("assets/") && self.game.join(&p).is_file() {
                self.asset(&p);
            } else {
                self.warnings.push(format!("{rel} names {p}, which isn't a file in assets/: left out"));
            }
        }
    }

    /// `--include`: a game-relative file or folder.
    fn include(&mut self, inc: &str) -> Result<()> {
        let inc = inc.trim_end_matches('/');
        if inc.is_empty() || !crate::load_archive::safe_path(inc) {
            bail!("--include {inc:?}: give a path inside the game folder");
        }
        let at = self.game.join(inc);
        if at.is_file() {
            self.files.insert(inc.to_string());
            return Ok(());
        }
        if !at.is_dir() {
            bail!("--include {inc}: no such file or folder in {}", self.game.display());
        }
        let mut stack = vec![at];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d)?.filter_map(|e| e.ok()) {
                let p = e.path();
                if e.file_name().to_string_lossy().starts_with('.') {
                    continue;
                }
                if p.is_dir() {
                    stack.push(p);
                } else if let Some(r) = rel_path(self.game, &p) {
                    self.files.insert(r);
                }
            }
        }
        Ok(())
    }
}

/// `p` relative to `game`, with `/`.
fn rel_path(game: &Path, p: &Path) -> Option<String> {
    let r = p.strip_prefix(game).ok()?;
    Some(r.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect::<Vec<_>>().join("/"))
}

fn size(n: usize) -> String {
    if n >= 1 << 20 {
        format!("{:.1} MB", n as f64 / (1 << 20) as f64)
    } else if n >= 1 << 10 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{n} bytes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gay-cart-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn put(g: &Path, rel: &str, body: &[u8]) {
        let p = g.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, body).unwrap();
    }

    fn game(name: &str) -> PathBuf {
        let g = tmp(name);
        put(&g, "main.ys", b"!ys-0\n");
        put(&g, "scenes/letter.yaml", b"entities:\n- id: hero\n  prefab: walker\n  props: {hello: chime}\n- id: lamp\n  look: {mesh: cube}\nlayers:\n- tileset: ground\n");
        put(&g, "scenes/other.yaml", b"entities: []\n");
        put(&g, "prefabs/walker.yaml", b"look: {sprite: hero, anim: walk}\n");
        put(&g, "prefabs/unused.yaml", b"look: {rect: [1, 1]}\n");
        put(&g, "animations/walk.yaml", b"sheet: hero\nframes: [a, b]\nevents: [{vfx: puff}]\n");
        put(&g, "tilesets/ground.yaml", b"sheet: tiles\n");
        put(&g, "vfx/puff.yaml", b"stages: [{sound: pop}]\n");
        put(&g, "assets/hero.png", b"\x89PNG hero");
        put(&g, "assets/hero.atlas.json", b"{}");
        put(&g, "assets/hero.aseprite", b"source");
        put(&g, "assets/tiles.png", b"\x89PNG tiles");
        put(&g, "assets/pop.ogg", b"OggS");
        put(&g, "assets/chime.wav", b"RIFF");
        put(&g, "assets/unused.png", b"\x89PNG");
        put(&g, "src/x.ys", b"!ys-0\n");
        g
    }

    fn unzip(bytes: &[u8]) -> Files {
        crate::load::load::<crate::load_archive::Files>(bytes).unwrap().0
    }

    #[test]
    fn packs_the_scene_and_what_it_uses() {
        let g = game("walk");
        let c = pack(&g, "letter", &Meta { title: Some("For Ann".into()), author: Some("Bo".into()), ..Default::default() }).unwrap();
        assert_eq!(
            c.paths,
            [
                "animations/walk.yaml",
                "assets/chime.wav",
                "assets/hero.atlas.json",
                "assets/hero.png",
                "assets/pop.ogg",
                "assets/tiles.png",
                "prefabs/walker.yaml",
                "scenes/letter.yaml",
                "tilesets/ground.yaml",
                "vfx/puff.yaml"
            ]
        );
        assert_eq!((c.name.as_str(), c.version.as_str()), ("letter", "1.0.0"));
        let files = unzip(&c.bytes);
        let get = |p: &str| files.iter().find(|(f, _)| f.ends_with(&format!("/{p}"))).map(|(_, b)| String::from_utf8_lossy(b).into_owned());
        let cart = get(CART_FILE).unwrap();
        assert!(cart.starts_with("format: 1\ntitle: For Ann\nscene: letter\nauthor: Bo\n"), "{cart}");
        assert!(get("plugin.yaml").unwrap().contains("kind: assets"));
        assert!(files.iter().all(|(f, _)| !f.ends_with(".ys")));
        // The same scene packs to the same bytes.
        assert_eq!(pack(&g, "letter", &Meta { title: Some("For Ann".into()), author: Some("Bo".into()), ..Default::default() }).unwrap().hash, c.hash);
    }

    #[test]
    fn a_missing_file_names_where_and_which_key() {
        let g = game("missing");
        put(&g, "scenes/letter.yaml", b"entities:\n- id: hero\n  prefab: ghost\n- id: sign\n  look: {sprite: board}\n");
        let e = pack(&g, "letter", &Meta::default()).unwrap_err().to_string();
        assert!(e.contains("scenes/letter.yaml: entities[id hero].prefab names ghost, but there is no prefabs/ghost.yaml"), "{e}");
        assert!(e.contains("entities[id sign].look.sprite names board, but there is no assets/board.* file"), "{e}");
        let c = pack(&g, "letter", &Meta { allow_missing: true, ..Default::default() }).unwrap();
        assert!(c.warnings[0].contains("packed without missing"), "{:?}", c.warnings);
        assert!(pack(&g, "nope", &Meta::default()).unwrap_err().to_string().contains("its scenes: letter, other"));
    }

    #[test]
    fn include_thumb_packs_and_meshes() {
        let g = game("extra");
        put(&g, "scenes/letter.yaml", b"entities:\n- {id: a, look: {mesh: ship}}\n- {id: b, look: {sprite: pack://ui/blue}}\n");
        put(&g, "assets/ship.gltf", br#"{"buffers": [{"uri": "ship.bin"}], "images": [{"uri": "tex/hull%20a.png"}, {"uri": "data:x"}]}"#);
        put(&g, "assets/ship.bin", b"bin");
        put(&g, "assets/tex/hull a.png", b"\x89PNG");
        put(&g, "assets/music/a.ogg", b"OggS");
        put(&g, "thumb.png", b"\x89PNG thumb");
        let m = Meta { include: vec!["assets/music".into()], thumb: Some(g.join("thumb.png")), name: Some("ship-cart".into()), ..Default::default() };
        let c = pack(&g, "letter", &m).unwrap();
        assert_eq!(c.paths, ["assets/music/a.ogg", "assets/ship.bin", "assets/ship.gltf", "assets/tex/hull a.png", "scenes/letter.yaml"]);
        assert!(c.warnings.iter().any(|w| w.contains("needs the package ui")), "{:?}", c.warnings);
        let files = unzip(&c.bytes);
        assert!(files.iter().any(|(f, _)| f == "ship-cart-1.0.0/thumb.png"));
        let bad = Meta { include: vec!["src".into()], ..Default::default() };
        assert!(pack(&g, "letter", &bad).unwrap_err().to_string().contains("can't have code"));
    }

    #[test]
    fn the_editor_writes_it_to_carts() {
        let g = game("editor");
        let a = answer(&g, &json!({"scene": "letter", "title": "Hi"})).unwrap();
        assert_eq!(a["cart"]["path"], "carts/letter.gay");
        assert_eq!(a["cart"]["files"], 10);
        assert!(g.join("carts/letter.gay").is_file());
        assert!(answer(&g, &json!({})).unwrap_err().contains("which scene"));
    }
}
