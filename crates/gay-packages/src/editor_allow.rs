//! What the user lets each editor plugin touch, in place of what its own
//! `wants:` asks for: `allow:` in `plugins.yaml` in the editor's own folder
//! ([`crate::pkg::editor_root`]), outside every project, so a project that
//! was downloaded can't change it (docs/plugins.md, "Files an editor plugin
//! may touch").
//!
//! ```yaml
//! allow:
//!   tile-import: {files: {read: ["**/*.tmx"], write: [assets/tiles/**]}}
//! ```

use anyhow::{anyhow, bail, Context, Result};
use gay_formats::load::{load, Yaml};
use gay_formats::plugin_wants::{files_of, Files};
use gay_formats::{yaml_out, yaml_patch};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

/// The plugins that come with the editor (editor/plugins/).
const SHIPPED: &[&str] = &["blender-import", "cartridge", "graphs", "modeller", "packages", "path", "pixel-art", "ruler", "sound-fx", "vfx-graph"];

fn file(root: &Path) -> PathBuf {
    root.join("plugins.yaml")
}

/// The whole file and its text; empty when there is none.
fn whole(root: &Path) -> Result<(Map<String, Value>, String)> {
    let p = file(root);
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Map::new(), String::new())),
        Err(e) => return Err(e).with_context(|| format!("reading {}", p.display())),
    };
    match load::<Yaml>(&text).map_err(|e| anyhow!("{}: {e}", p.display()))? {
        Yaml(Value::Null) => Ok((Map::new(), text)),
        Yaml(Value::Object(m)) => Ok((m, text)),
        _ => bail!("{}: should be a map, like allow: {{...}}", p.display()),
    }
}

fn entries(root: &Path, m: &Map<String, Value>) -> Result<Map<String, Value>> {
    let at = file(root).display().to_string();
    let allow = match m.get("allow") {
        None | Some(Value::Null) => return Ok(Map::new()),
        Some(Value::Object(a)) => a,
        Some(v) => bail!("{at}: allow: should be a map from a plugin's name to {{files: {{read: [...], write: [...]}}}}, not {v}"),
    };
    let mut out = Map::new();
    for (name, v) in allow {
        if let Some(f) = files_of(&format!("{at}: allow: {name}"), Some(v)).map_err(|e| anyhow!("{e}"))? {
            out.insert(name.clone(), json!({"files": {"read": f.read, "write": f.write}}));
        }
    }
    Ok(out)
}

/// `allow:` as `{plugin {"files" {"read" [...] "write" [...]}}}`. A file that
/// doesn't read is an error, never "nothing set": that would give a plugin
/// back what the user took from it.
pub fn read(root: &Path) -> Result<Map<String, Value>> {
    let (m, _) = whole(root)?;
    entries(root, &m)
}

/// Let `name` touch `files`, or None: what its own `wants:` asks for again.
/// The rest of the file, its comments included, stays. Gives `allow:` as it
/// is now.
pub fn set(root: &Path, name: &str, files: Option<&Files>) -> Result<Map<String, Value>> {
    if !gay_formats::package::valid_name(name) {
        bail!("allow: {name:?} is not a plugin's name");
    }
    let (mut m, old) = whole(root)?;
    entries(root, &m)?;
    let mut allow = m.get("allow").and_then(Value::as_object).cloned().unwrap_or_default();
    match files {
        Some(f) => {
            let v = allow.entry(name).or_insert_with(|| json!({}));
            if !v.is_object() {
                *v = json!({});
            }
            v["files"] = json!({"read": f.read, "write": f.write});
        }
        None => {
            allow.remove(name);
        }
    }
    if allow.is_empty() {
        m.remove("allow");
    } else {
        m.insert("allow".into(), Value::Object(allow));
    }
    let v = Value::Object(m);
    let text = yaml_patch::patch_yaml(&old, &v).unwrap_or_else(|| yaml_out::to_yaml(&v));
    std::fs::create_dir_all(root).with_context(|| format!("making {}", root.display()))?;
    let p = file(root);
    gay_core::files::write_atomic(&p, text.as_bytes()).with_context(|| format!("writing {}", p.display()))?;
    read(root)
}

/// A plugin's `{"files" {...}}` as `gay pkg allow --editor` prints it.
fn said(f: &Files) -> String {
    let list = |v: &[String]| if v.is_empty() { "nothing".to_string() } else { v.join(", ") };
    format!("reads {}; writes {}", list(&f.read), list(&f.write))
}

/// `gay pkg allow --editor [NAME [--read GLOB]... [--write GLOB]... | --reset]`.
/// With no option it prints; `--none` lets the plugin touch no files.
pub fn cmd(root: &Path, names: &[String], new: Option<Files>, reset: bool) -> Result<()> {
    if new.is_some() || reset {
        let [name] = names else { bail!("pkg allow: give one plugin's name") };
        if new.is_some() && reset {
            bail!("pkg allow: --reset takes no --read, --write or --none");
        }
        if let Some(f) = &new {
            files_of("pkg allow", Some(&json!({"files": {"read": f.read, "write": f.write}}))).map_err(|e| anyhow!("{e}"))?;
        }
        set(root, name, new.as_ref())?;
        if new.is_some() && !SHIPPED.contains(&name.as_str()) && !root.join("plugins").join(name).is_dir() {
            println!("no editor plugin {name} is installed here: the list counts once one is, or for one in a project's own plugins/");
        }
    }
    let allow = read(root)?;
    if allow.is_empty() && names.is_empty() {
        println!("every editor plugin may touch what its own plugin.yaml wants ({} has no allow:)", file(root).display());
    }
    for (name, v) in allow.iter().filter(|(n, _)| names.is_empty() || names.contains(n)) {
        println!("{name}: {}  (set by you)", said(&files_of("allow", Some(v)).map_err(|e| anyhow!("{e}"))?.unwrap_or_default()));
    }
    for name in names.iter().filter(|n| !allow.contains_key(*n)) {
        println!("{name}: what its own plugin.yaml wants");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = gay_test_tmp::dir().join(format!("gay-allow-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn what_the_user_allows_is_kept_beside_the_rest() {
        let d = tmp("set");
        assert!(read(&d).unwrap().is_empty());
        let f = Files { read: vec!["data/**".into()], write: vec![] };
        let a = set(&d, "art", Some(&f)).unwrap();
        assert_eq!(a["art"], json!({"files": {"read": ["data/**"], "write": []}}));
        std::fs::write(file(&d), "# mine\nregistry: https://reg.example.org\nallow:\n  art: {files: {write: [assets/**]}, later: 1}\n").unwrap();
        let a = set(&d, "ruler", Some(&Files::default())).unwrap();
        assert_eq!((a.len(), &a["art"]["files"]["write"]), (2, &json!(["assets/**"])));
        let text = std::fs::read_to_string(file(&d)).unwrap();
        assert!(text.starts_with("# mine\nregistry: https://reg.example.org\n") && text.contains("later"), "{text}");
        assert_eq!(set(&d, "ruler", None).unwrap().len(), 1);
        assert!(set(&d, "art", None).unwrap().is_empty());
        assert!(!std::fs::read_to_string(file(&d)).unwrap().contains("allow"));
        assert!(set(&d, "../x", None).is_err());
    }

    #[test]
    fn the_shipped_plugins_are_the_editors() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../editor/plugins");
        let mut names: Vec<_> = std::fs::read_dir(dir).unwrap().flatten().filter(|e| e.path().join("plugin.yaml").is_file()).map(|e| e.file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, SHIPPED);
    }

    #[test]
    fn a_file_that_does_not_read_is_an_error_and_stays() {
        let d = tmp("bad");
        std::fs::create_dir_all(&d).unwrap();
        for bad in ["allow: [art]", "allow: {art: 1}", "allow: {art: {files: {read: [../x]}}}", "allow: {art: {files: {red: []}}}", "- a", "a: ["] {
            std::fs::write(file(&d), bad).unwrap();
            assert!(read(&d).is_err(), "{bad}");
            assert!(set(&d, "ruler", None).is_err(), "{bad}");
            assert_eq!(std::fs::read_to_string(file(&d)).unwrap(), bad);
        }
    }
}
