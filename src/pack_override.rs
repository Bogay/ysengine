//! The override map: a game replaces single files of a package without
//! touching the package (docs/plugins.md, "Overriding a package's files"),
//! like a JS import map:
//!
//! ```yaml
//! # config()
//! assets:
//!   override:
//!     pack://kenney-ui/buttons/blue: blue-recoloured   # the game's assets/blue-recoloured.png
//!     pack://kenney-ui/click: pack://other-sfx/tick    # or another package's file
//! ```
//!
//! Every lookup of the address goes to the replacement, including lookups
//! from the package's own prefabs: images (and their `.atlas.json`), sounds,
//! fonts and meshes are read from the replacement's file ([`Overrides::redirect`],
//! src/packs.rs `asset_path` and web/engine.js `assetUrl`), and a data file
//! (prefab, scene, clip, ...) under that address is the replacement's when
//! the game has one of that kind ([`Overrides::data`]). One step only: a
//! replacement is not looked up again, so two entries can't loop.
//!
//! Only serde_json is used, so web/engine includes this file as it is.

use serde_json::{Map, Value};
use std::borrow::Cow;

/// What an address starts with (src/packs.rs `SCHEME`).
const SCHEME: &str = "pack://";

/// The endings a file name gets after an asset's name: a sprite's image and
/// atlas, a sound's, a font's and a mesh's files.
const ENDINGS: &[&str] = &[
    ".png",
    ".atlas.json",
    ".wav",
    ".ogg",
    ".mp3",
    ".ttf",
    ".otf",
    ".glb",
    ".gltf",
    ".obj",
];

/// A game's override map, from config `assets: {override: ...}`: (address,
/// replacement) pairs, and its packages' renames (`renamed:` in each
/// plugin.yaml, [`Overrides::with_renames`]): (old address, new address).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Overrides(pub Vec<(String, String)>, pub Vec<(String, String)>);

/// Is `s` a pack address: `pack://<package>/<path>` with a package name and
/// a relative path (src/packs.rs `split`).
pub fn is_address(s: &str) -> bool {
    pack_of(s).is_some()
}

/// The package an address names.
fn pack_of(s: &str) -> Option<&str> {
    let (pack, path) = s.strip_prefix(SCHEME)?.split_once('/')?;
    let mut c = pack.chars();
    let ok_pack = c.next().is_some_and(|f| f.is_ascii_alphanumeric())
        && c.all(|ch| ch.is_ascii_alphanumeric() || "-_.".contains(ch))
        && pack.len() <= 64;
    (ok_pack && plain_path(path)).then_some(pack)
}

/// A relative path with no empty, `.` or `..` parts and none of
/// `\ : % ? #` or NUL, as src/packs.rs `split` refuses: in the browser a
/// replacement becomes a URL under the game's `assets/`, where `%2e%2e`
/// is a `..` part and would leave the game's folder.
fn plain_path(p: &str) -> bool {
    !p.is_empty()
        && !p.contains(['\\', ':', '%', '?', '#', '\0'])
        && p.split('/').all(|s| !s.is_empty() && s != "." && s != "..")
}

impl Overrides {
    /// The override map in `config` (config()'s map), and warnings for the
    /// entries left out. `packs` are the packages the game has (plugins and
    /// the built-in packages it requires): an address naming another one is
    /// kept but warned about, since nothing will ask for it.
    pub fn read(config: &Value, packs: &[String]) -> (Overrides, Vec<String>) {
        let mut out = Vec::new();
        let mut warnings = Vec::new();
        let Some(assets) = config.get("assets") else {
            return (Overrides(out, vec![]), warnings);
        };
        let Some(Value::Object(m)) = assets.get("override") else {
            if let Some(v) = assets.get("override") {
                warnings.push(format!(
                    "assets: override should be a map from pack:// addresses to files, got {v}"
                ));
            }
            return (Overrides(out, vec![]), warnings);
        };
        for (from, to) in m {
            let Some(pack) = pack_of(from) else {
                warnings.push(format!("assets: override: {from:?} is not a pack address (pack://<package>/<path>): only a package's files can be overridden"));
                continue;
            };
            let to = match to {
                Value::String(s) if is_address(s) || (!s.starts_with(SCHEME) && plain_path(s)) => {
                    s.clone()
                }
                other => {
                    warnings.push(format!(
                        "assets: override: {from} should go to the game's own file (a name, like my-blue) or a pack:// address, got {other}"
                    ));
                    continue;
                }
            };
            if to == *from {
                warnings.push(format!("assets: override: {from} goes to itself"));
                continue;
            }
            if !packs.iter().any(|p| p == pack) {
                warnings.push(format!("assets: override: {from} names the package {pack}, which this game doesn't have"));
            }
            out.push((from.clone(), to));
        }
        // The longest address first, so a deeper one wins over a shorter one
        // that happens to be its start.
        out.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        (Overrides(out, vec![]), warnings)
    }

    /// Add the packages' renames, (package, old path, new path), as
    /// src/plugin_manifest.rs `renames` gives them.
    pub fn with_renames(mut self, renames: &[(String, String, String)]) -> Overrides {
        self.1 = renames
            .iter()
            .map(|(p, o, n)| (format!("{SCHEME}{p}/{o}"), format!("{SCHEME}{p}/{n}")))
            .collect();
        self.1
            .sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        self
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty() && self.1.is_empty()
    }

    /// The replacement of an address, if it has one.
    pub fn get(&self, address: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(f, _)| f == address)
            .map(|(_, t)| t.as_str())
    }

    /// The file to read for `file`, a name as the renderer, audio and fonts
    /// ask for it (`pack://ui/buttons/blue.png`, `pack://ui/click.ogg`): the
    /// replacement's file with the same ending when the address is
    /// overridden, else `file`. A replacement that is the game's own name is
    /// relative to the game's assets/, as plain names always are.
    pub fn redirect<'a>(&self, file: &'a str) -> Cow<'a, str> {
        if let Some((_, to)) = step(&self.0, file) {
            return Cow::Owned(to);
        }
        match step(&self.1, file) {
            // The game's override of the new address still counts.
            Some((_, moved)) => {
                Cow::Owned(step(&self.0, &moved).map(|(_, to)| to).unwrap_or(moved))
            }
            None => Cow::Borrowed(file),
        }
    }

    /// When `file` (a name as [`Overrides::redirect`] takes it) uses an
    /// address its package renamed and the game doesn't override: (the old
    /// address, the file under the new one).
    pub fn renamed(&self, file: &str) -> Option<(String, String)> {
        if step(&self.0, file).is_some() {
            return None;
        }
        step(&self.1, file).map(|(old, to)| (old.to_string(), to))
    }

    /// Put each overridden data file (one kind's files, `{name: data}`) in
    /// place: the address's entry becomes a copy of the replacement's, when
    /// this kind has the replacement. The address of a package's sprite and
    /// of its prefab can be the same, so a replacement only counts for the
    /// kinds it has. A renamed file is also under its old address, as the
    /// new one reads after the overrides, unless the game overrides the old
    /// one.
    pub fn data(&self, files: &mut Map<String, Value>) {
        let moved: Vec<&(String, String)> = self
            .1
            .iter()
            .filter(|(old, new)| !files.contains_key(old) && files.contains_key(new))
            .collect();
        for (old, new) in &moved {
            let v = files[new.as_str()].clone();
            files.insert(old.clone(), v);
        }
        for (from, to) in &self.0 {
            if files.contains_key(from)
                && let Some(v) = files.get(to).cloned()
            {
                files.insert(from.clone(), v);
            }
        }
        for (old, new) in moved {
            if !self.get(old).is_some_and(|to| files.contains_key(to)) {
                let v = files[new.as_str()].clone();
                files.insert(old.clone(), v);
            }
        }
    }
}

/// One lookup of `file` in `map` (longest address first): the replacement
/// with the file's ending, when an address matches, and that address.
fn step<'m>(map: &'m [(String, String)], file: &str) -> Option<(&'m str, String)> {
    if map.is_empty() || !file.starts_with(SCHEME) {
        return None;
    }
    for (from, to) in map {
        let Some(rest) = file.strip_prefix(from.as_str()) else {
            continue;
        };
        if rest.is_empty() || ENDINGS.contains(&rest) {
            return Some((from, format!("{to}{rest}")));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(v: Value) -> (Overrides, Vec<String>) {
        Overrides::read(
            &json!({"assets": {"override": v}}),
            &["ui".to_string(), "sfx".to_string()],
        )
    }

    #[test]
    fn the_map_is_read_and_bad_entries_are_warned_about() {
        let (o, w) =
            read(json!({"pack://ui/buttons/blue": "blue2", "pack://ui/click": "pack://sfx/tick"}));
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(o.get("pack://ui/buttons/blue"), Some("blue2"));
        assert_eq!(o.get("pack://ui/click"), Some("pack://sfx/tick"));
        let (o, w) = read(json!({
            "blue": "x", "pack://ui/a": 3, "pack://ui/b": "../x", "pack://ui/c": "pack://ui/c",
            "pack://nope/d": "d", "pack://ui/e": "pack://bad", "pack://ui/f": "f",
            "pack://ui/g": "%2e%2e/%2e%2e/secret", "pack://ui/h": "a?b", "pack://ui/i": "/abs", "pack://ui/%2e%2e": "j"
        }));
        assert_eq!(w.len(), 10, "{w:#?}");
        assert!(
            w.iter()
                .any(|w| w.contains("\"blue\" is not a pack address")),
            "{w:#?}"
        );
        assert!(
            w.iter().any(|w| w.contains("pack://ui/c goes to itself")),
            "{w:#?}"
        );
        assert!(
            w.iter()
                .any(|w| w.contains("package nope, which this game doesn't have")),
            "{w:#?}"
        );
        // An unknown package is warned about but kept; the bad ones are left out.
        assert_eq!(
            o.0.iter().map(|(f, _)| f.as_str()).collect::<Vec<_>>(),
            ["pack://nope/d", "pack://ui/f"]
        );
        assert!(
            Overrides::read(&json!({"assets": {"override": [1]}}), &[]).1[0]
                .contains("should be a map")
        );
        assert_eq!(
            Overrides::read(&json!({"width": 3}), &[]),
            (Overrides::default(), vec![])
        );
    }

    #[test]
    fn files_go_to_the_replacement_with_their_ending() {
        let (o, _) = read(
            json!({"pack://ui/blue": "my-blue", "pack://ui/click": "pack://sfx/tick", "pack://ui/blue/dark": "dark"}),
        );
        assert_eq!(o.redirect("pack://ui/blue.png"), "my-blue.png");
        assert_eq!(
            o.redirect("pack://ui/blue.atlas.json"),
            "my-blue.atlas.json"
        );
        assert_eq!(o.redirect("pack://ui/click.ogg"), "pack://sfx/tick.ogg");
        assert_eq!(o.redirect("pack://ui/blue/dark.png"), "dark.png");
        // Other files, and names that only start the same, are left alone.
        assert_eq!(o.redirect("pack://ui/blue2.png"), "pack://ui/blue2.png");
        assert_eq!(o.redirect("pack://ui/blue.v2.png"), "pack://ui/blue.v2.png");
        assert_eq!(o.redirect("blue.png"), "blue.png");
        // One step only.
        let (o, _) = read(json!({"pack://ui/a": "pack://ui/b", "pack://ui/b": "c"}));
        assert_eq!(o.redirect("pack://ui/a.png"), "pack://ui/b.png");
    }

    #[test]
    fn renamed_files_follow_their_new_address() {
        let renames = [(
            "ui".to_string(),
            "buttons/blue".to_string(),
            "ui/blue".to_string(),
        )];
        let o = Overrides::default().with_renames(&renames);
        assert_eq!(
            o.redirect("pack://ui/buttons/blue.png"),
            "pack://ui/ui/blue.png"
        );
        assert_eq!(
            o.renamed("pack://ui/buttons/blue.png"),
            Some((
                "pack://ui/buttons/blue".into(),
                "pack://ui/ui/blue.png".into()
            ))
        );
        assert_eq!(o.renamed("pack://ui/ui/blue.png"), None);
        // An override of the old address wins.
        let (o, _) = read(json!({"pack://ui/buttons/blue": "mine"}));
        let o = o.with_renames(&renames);
        assert_eq!(o.redirect("pack://ui/buttons/blue.png"), "mine.png");
        // Data: the old address finds the new file, unless the old one is still there.
        let mut prefabs = json!({"pack://ui/ui/blue": 1});
        Overrides::default()
            .with_renames(&renames)
            .data(prefabs.as_object_mut().unwrap());
        assert_eq!(prefabs["pack://ui/buttons/blue"], 1);
        // The game's override of the new address applies to the old one too,
        // and an overridden old address isn't reported as renamed.
        let (o, _) = read(json!({"pack://ui/ui/blue": "mine"}));
        let o = o.with_renames(&renames);
        assert_eq!(o.redirect("pack://ui/buttons/blue.png"), "mine.png");
        let mut prefabs = json!({"pack://ui/ui/blue": 1, "mine": 2});
        o.data(prefabs.as_object_mut().unwrap());
        assert_eq!(prefabs["pack://ui/buttons/blue"], 2);
        let (o, _) = read(json!({"pack://ui/buttons/blue": "mine"}));
        let o = o.with_renames(&renames);
        assert_eq!(o.renamed("pack://ui/buttons/blue.png"), None);
        let mut prefabs = json!({"pack://ui/ui/blue": 1, "mine": 2});
        o.data(prefabs.as_object_mut().unwrap());
        assert_eq!(prefabs["pack://ui/buttons/blue"], 2);
    }

    #[test]
    fn data_files_take_the_replacements_when_the_kind_has_one() {
        let (o, _) = read(json!({"pack://ui/button": "my-button", "pack://ui/panel": "my-panel"}));
        let mut prefabs = json!({"pack://ui/button": {"look": "pack"}, "my-button": {"look": "mine"}, "pack://ui/panel": {"look": "p"}});
        o.data(prefabs.as_object_mut().unwrap());
        assert_eq!(prefabs["pack://ui/button"]["look"], "mine");
        // No my-panel prefab: the package's stays.
        assert_eq!(prefabs["pack://ui/panel"]["look"], "p");
    }
}
