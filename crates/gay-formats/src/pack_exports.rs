//! A package's public files: `exports:` in its plugin.yaml (docs/plugins.md,
//! "Public and internal files").
//!
//! ```yaml
//! exports:
//!   - buttons/**        # every file under buttons/ (assets/buttons/..., prefabs/buttons/...)
//!   - prefabs/button    # one data file: only the prefab, not an image of that name
//!   - click
//! ```
//!
//! No `exports:` means every file is public. The rest are internal: the
//! package may move them in any version. This is checked, not enforced: a
//! package's own files and code share one namespace with the game's, so the
//! engine can't tell who asked for an address when it loads one. Instead
//! [`warnings`] looks at the game's own files (its code, scenes, prefabs and
//! other data, config's override map) and warns about each internal address
//! they name; the game loads and `pkg verify` print them.
//!
//! Only serde_json and crates/gay-formats/src/plugin_manifest.rs are used, so web/engine can
//! include this file as it is (it includes that one too).

use serde_json::Value;

/// What an address starts with (crates/gay-core/src/packs.rs `SCHEME`).
const SCHEME: &str = "pack://";

/// The characters that end an address (besides white space).
const END: &str = "\"'()[]{},;`<>|\\";

/// Does the `pack://` at byte `i` of `text` start an address, rather than end
/// a longer scheme (`mypack://`, `x-pack://`)?
fn starts_address(text: &str, i: usize) -> bool {
    !text[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || "+-._".contains(c))
}

/// The folders a package's files are in, as a pattern may start with them
/// (crates/gay-formats/src/load.rs `DATA_FOLDERS`, plus assets/).
const KIND_DIRS: &[&str] = &["assets", "scenes", "prefabs", "animations", "tilesets", "particles", "vfx"];

/// A manifest's `exports:`: None when it has none (everything public), else
/// its patterns. A bad one is the error, naming `file`.
pub fn exports_of(file: &str, v: Option<&Value>) -> Result<Option<Vec<String>>, String> {
    let a = match v {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Array(a)) => a,
        Some(other) => return Err(format!("{file}: exports should be a list of paths, like [buttons/**, click], got {other}")),
    };
    let mut out = Vec::new();
    for p in a {
        match p.as_str() {
            Some(s) if !s.is_empty() && !s.starts_with('/') && !s.contains(['\\', ':']) && s.split('/').all(|c| !c.is_empty() && c != "." && c != "..") => {
                out.push(s.to_string())
            }
            _ => return Err(format!("{file}: exports: {p} should be a path in the package, like buttons/** or click")),
        }
    }
    Ok(Some(out))
}

/// Does the glob `pat` match `path`: `*` is any part of one folder or file
/// name, `**` any number of whole folders (and names).
pub fn glob(pat: &str, path: &str) -> bool {
    fn parts(p: &[&str], s: &[&str]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some(&"**"), _) => parts(&p[1..], s) || (!s.is_empty() && parts(p, &s[1..])),
            (Some(a), Some(b)) => name(a.as_bytes(), b.as_bytes()) && parts(&p[1..], &s[1..]),
            _ => false,
        }
    }
    fn name(p: &[u8], s: &[u8]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some(b'*'), _) => name(&p[1..], s) || (!s.is_empty() && name(p, &s[1..])),
            (Some(a), Some(b)) => a == b && name(&p[1..], &s[1..]),
            _ => false,
        }
    }
    let p: Vec<&str> = pat.split('/').collect();
    let s: Vec<&str> = path.split('/').collect();
    parts(&p, &s)
}

/// Is the file at `path` (an address's path, without the package) public
/// under `exports`? A pattern that starts with a kind's folder
/// (`prefabs/button`) only covers that kind, which an address alone can't
/// tell, so it counts for any kind.
pub fn exported(exports: &[String], path: &str) -> bool {
    exports.iter().any(|pat| {
        glob(pat, path)
            || pat.split_once('/').is_some_and(|(dir, rest)| KIND_DIRS.contains(&dir) && glob(rest, path))
    })
}

/// The pack addresses in a text: `pack://<package>/<path>`, up to the first
/// character that can't be in one (space, quote, bracket, comma, ...). An
/// ending a file name may carry (`.png`) is dropped.
pub fn addresses(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = text;
    while let Some(i) = rest.find(SCHEME) {
        let after = &rest[i + SCHEME.len()..];
        let end = after.find(|c: char| c.is_whitespace() || END.contains(c)).unwrap_or(after.len());
        let addr = &after[..end];
        if !starts_address(rest, i) {
            rest = &after[end..];
            continue;
        }
        if let Some((pack, path)) = addr.split_once('/') {
            let path = path.trim_end_matches([':', '.']);
            let path = match path.rsplit_once('.') {
                Some((stem, ext)) if !stem.is_empty() && !ext.contains('/') && ext.chars().all(|c| c.is_ascii_alphanumeric()) => stem,
                _ => path,
            };
            if !pack.is_empty() && !path.is_empty() {
                out.push((pack.to_string(), path.to_string()));
            }
        }
        rest = &after[end..];
    }
    out
}

/// `text` with the addresses of the package `pack` that `renamed` moves
/// ((old path, new path), as plugin_manifest::renamed_of gives them) written
/// with their new path: `pack://ui/blue.png` becomes `pack://ui/buttons/blue.png`
/// for `blue: buttons/blue`. An ending (`.png`) is kept; everything else in
/// the text is left as it is. None when nothing changes.
pub fn fix_addresses(text: &str, pack: &str, renamed: &[(String, String)]) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut changed = false;
    while let Some(i) = rest.find(SCHEME) {
        let start = i + SCHEME.len();
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let end = after.find(|c: char| c.is_whitespace() || END.contains(c)).unwrap_or(after.len());
        let addr = &after[..end];
        let moved = addr.split_once('/').filter(|(p, _)| *p == pack && starts_address(rest, i)).and_then(|(_, path)| {
            let found = addresses(&format!("{SCHEME}{addr}")).pop()?.1;
            let new = &renamed.iter().find(|(o, _)| *o == found)?.1;
            // The address's path starts with the found path; the rest is its ending.
            path.strip_prefix(found.as_str()).map(|tail| format!("{pack}/{new}{tail}"))
        });
        match moved {
            Some(m) => {
                out.push_str(&m);
                changed = true;
            }
            None => out.push_str(addr),
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    changed.then_some(out)
}

/// The warnings for internal addresses in the game's own files. `files` are
/// (file name, text) for the game's code and data, not its packages';
/// `exports` are (package, its `exports:`) for the packages that have one.
/// One warning per address, naming the first file that uses it.
pub fn warnings(files: &[(String, String)], exports: &[(String, Vec<String>)]) -> Vec<String> {
    let mut seen: Vec<(String, String)> = Vec::new();
    let mut out = Vec::new();
    for (file, text) in files {
        for (pack, path) in addresses(text) {
            let Some((_, ex)) = exports.iter().find(|(p, _)| *p == pack) else { continue };
            if exported(ex, &path) || seen.iter().any(|(p, q)| *p == pack && *q == path) {
                continue;
            }
            out.push(format!(
                "{file}: {SCHEME}{pack}/{path} is internal to the package {pack} (not in its plugin.yaml exports:): \
                 it may move or go in any update"
            ));
            seen.push((pack, path));
        }
    }
    out
}

/// What kind of file a package's file is, for completion: by its folder
/// and ending. None for a file the engine doesn't read as an asset.
fn file_kind(path: &str) -> Option<(&'static str, String)> {
    let (dir, rest) = path.split_once('/')?;
    let lower = rest.to_ascii_lowercase();
    if dir == "assets" {
        if let Some(stem) = rest.strip_suffix(".atlas.json") {
            return Some(("image", stem.to_string()));
        }
        let (stem, ext) = rest.rsplit_once('.')?;
        let ext = ext.to_ascii_lowercase();
        let kind = match ext.as_str() {
            "png" => "image",
            "wav" | "ogg" | "mp3" | "flac" => "sound",
            "ttf" | "otf" => "font",
            "glb" | "gltf" | "obj" => "mesh",
            _ => return None,
        };
        return Some((kind, stem.to_string()));
    }
    // Data files: the top of a kind's folder, by name (crates/gay-core/src/scenes.rs reads no subfolders).
    if KIND_DIRS.contains(&dir) && !rest.contains('/') {
        let stem = [".yaml", ".yml", ".json"].iter().find_map(|e| lower.ends_with(e).then(|| &rest[..rest.len() - e.len()]))?;
        let kind = match dir {
            "scenes" => "scene",
            "prefabs" => "prefab",
            "animations" => "clip",
            "tilesets" => "tileset",
            "particles" => "particles",
            _ => "vfx",
        };
        return Some((kind, stem.to_string()));
    }
    None
}

/// The pack addresses a game can use, for completing `pack://` in the
/// editor's Code tool and the LSP: one item (`name` the address, `kind`
/// "address", `sig` what it is and which file) per public file of each
/// package. `packs` are (name, plugin.yaml text if any, its files by `/`
/// path under the package's folder: `assets/buttons/blue.png`,
/// `prefabs/button.yaml`). A package with `exports:` gives only those.
pub fn completions(packs: &[(String, Option<String>, Vec<String>)]) -> Vec<Value> {
    let mut out: Vec<(String, Value)> = Vec::new();
    for (pack, manifest, files) in packs {
        let exports = manifest
            .as_deref()
            .and_then(|t| crate::plugin_manifest::parse(pack, t).ok())
            .and_then(|m| exports_of(pack, m.get("exports")).ok().flatten());
        for f in files {
            let Some((kind, path)) = file_kind(f) else { continue };
            if exports.as_ref().is_some_and(|ex| !exported(ex, &path)) {
                continue;
            }
            let name = format!("{SCHEME}{pack}/{path}");
            let item = serde_json::json!({"name": name, "kind": "address", "sig": format!("{kind}: {pack}'s {f}"), "doc": ""});
            // An image and its atlas are one address, named by the image.
            let same = out.iter().position(|(n, v)| *n == name && v["sig"].as_str().is_some_and(|s| s.starts_with(&format!("{kind}:"))));
            match same {
                Some(i) if !f.ends_with(".atlas.json") => out[i].1 = item,
                Some(_) => {}
                None => out.push((name, item)),
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.into_iter().map(|(_, v)| v).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn completions_list_public_files_by_address() {
        let files = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let packs = vec![
            ("ui".to_string(), Some("name: ui\nexports: [buttons/**, prefabs/button]\n".to_string()), files(&["assets/buttons/blue.atlas.json", "assets/buttons/blue.png", "assets/secret.png", "prefabs/button.yaml", "prefabs/inner.yaml", "plugin.yaml", "05-ui.ys"])),
            ("sfx".to_string(), None, files(&["assets/click.ogg", "assets/font.ttf", "assets/readme.txt", "scenes/demo.yaml", "prefabs/sub/x.yaml"])),
        ];
        let got: Vec<(String, String)> = completions(&packs).iter().map(|v| (v["name"].as_str().unwrap().to_string(), v["sig"].as_str().unwrap().to_string())).collect();
        assert_eq!(got, vec![
            ("pack://sfx/click".to_string(), "sound: sfx's assets/click.ogg".to_string()),
            ("pack://sfx/demo".to_string(), "scene: sfx's scenes/demo.yaml".to_string()),
            ("pack://sfx/font".to_string(), "font: sfx's assets/font.ttf".to_string()),
            ("pack://ui/button".to_string(), "prefab: ui's prefabs/button.yaml".to_string()),
            ("pack://ui/buttons/blue".to_string(), "image: ui's assets/buttons/blue.png".to_string()),
        ]);
    }

    #[test]
    fn fix_addresses_writes_moved_paths() {
        let moved = vec![("blue".to_string(), "buttons/blue".to_string()), ("a/b".to_string(), "c".to_string())];
        let text = "sprite: pack://ui/blue\nimg: \"pack://ui/blue.png\"\nkeep: pack://ui/bluer pack://other/blue\nx: [pack://ui/a/b, pack://ui/a/b/c]\n";
        assert_eq!(
            fix_addresses(text, "ui", &moved).as_deref(),
            Some("sprite: pack://ui/buttons/blue\nimg: \"pack://ui/buttons/blue.png\"\nkeep: pack://ui/bluer pack://other/blue\nx: [pack://ui/c, pack://ui/a/b/c]\n")
        );
        assert_eq!(fix_addresses("pack://ui/buttons/blue", "ui", &moved), None);
        assert_eq!(fix_addresses("pack://ui/blue: tick", "ui", &moved).as_deref(), Some("pack://ui/buttons/blue: tick"));
        // Only whole addresses: not the end of a longer scheme.
        assert_eq!(fix_addresses("mypack://ui/blue x-pack://ui/blue", "ui", &moved), None);
        assert_eq!(fix_addresses("# see pack://ui/blue.", "ui", &moved).as_deref(), Some("# see pack://ui/buttons/blue."));
        // A file moved twice goes straight to where it is now (renamed_of flattens the chain).
        let chain = crate::plugin_manifest::renamed_of("plugin.yaml", Some(&serde_json::json!({"a": "b", "b": "c"}))).unwrap();
        assert_eq!(fix_addresses("pack://ui/a pack://ui/b", "ui", &chain).as_deref(), Some("pack://ui/c pack://ui/c"));
    }

    #[test]
    fn globs_match_names_and_folders() {
        assert!(glob("buttons/**", "buttons/blue"));
        assert!(glob("buttons/**", "buttons/a/b"));
        assert!(!glob("buttons/**", "panels/blue"));
        assert!(glob("click", "click"));
        assert!(!glob("click", "click2"));
        assert!(glob("b*e", "blue"));
        assert!(!glob("b*", "buttons/blue"));
        assert!(glob("**/blue", "a/b/blue"));
        assert!(glob("**", "x"));
    }

    #[test]
    fn exports_are_read_and_checked() {
        assert_eq!(exports_of("f", None).unwrap(), None);
        assert_eq!(exports_of("f", Some(&json!(["buttons/**", "click"]))).unwrap(), Some(vec!["buttons/**".into(), "click".into()]));
        assert!(exports_of("f", Some(&json!("x"))).unwrap_err().contains("list of paths"));
        assert!(exports_of("f", Some(&json!(["../x"]))).unwrap_err().contains("a path in the package"));
        assert!(exports_of("f", Some(&json!([3]))).is_err());
        let ex = vec!["buttons/**".to_string(), "prefabs/button".to_string()];
        assert!(exported(&ex, "buttons/blue"));
        assert!(exported(&ex, "button"));
        assert!(!exported(&ex, "secret"));
    }

    #[test]
    fn addresses_are_found_in_code_and_data() {
        let got = addresses("sprite: pack://ui/buttons/blue\nx: \"pack://ui/click.ogg\" [pack://sfx/a, pack://ui/b]\npack://bad pack:// pack://ui/c:");
        let want: Vec<(String, String)> = [("ui", "buttons/blue"), ("ui", "click"), ("sfx", "a"), ("ui", "b"), ("ui", "c")]
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        assert_eq!(got, want);
    }

    #[test]
    fn internal_addresses_in_the_games_files_warn_once() {
        let files = vec![
            ("main.ys".to_string(), "x: \"pack://ui/secret\"\ny: \"pack://ui/buttons/blue\"\nz: \"pack://free/any\"".to_string()),
            ("prefabs/a.yaml".to_string(), "sprite: pack://ui/secret\n".to_string()),
        ];
        let w = warnings(&files, &[("ui".to_string(), vec!["buttons/**".to_string()])]);
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].starts_with("main.ys: pack://ui/secret is internal to the package ui"), "{w:?}");
    }
}
