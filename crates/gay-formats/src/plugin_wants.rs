//! What a plugin says it needs beyond its own files: `wants:` in its
//! plugin.yaml (docs/plugins.md, "Files an editor plugin may touch").

use crate::plugin_manifest::key;
use serde::Deserialize;
use serde_json::{json, Map, Value};

/// The files an editor plugin may touch (`wants: files:`), as globs under
/// the edited folder.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Files {
    pub read: Vec<String>,
    pub write: Vec<String>,
}

/// `wants:`. Keys it doesn't know are kept for a newer engine.
#[derive(Deserialize)]
struct Wants {
    files: Option<Map<String, Value>>,
    #[serde(flatten)]
    _other: Map<String, Value>,
}

/// A manifest's `wants: {files: {read: [...], write: [...]}}`: None when it
/// has no `wants:` (the whole folder), and nothing for a list left out.
/// crates/gay-core/src/fs_scope.rs holds an editor plugin to it.
pub fn files_of(file: &str, v: Option<&Value>) -> Result<Option<Files>, String> {
    let Some(wants) = key::<Wants>(file, "wants", v)? else { return Ok(None) };
    let files = wants.files.unwrap_or_default();
    if let Some(k) = files.keys().find(|k| !["read", "write"].contains(&k.as_str())) {
        return Err(format!("{file}: wants: files: unknown {k:?} (use read and write)"));
    }
    let list = |k: &str| -> Result<Vec<String>, String> {
        let at = format!("wants.files.{k}");
        let globs = key::<Vec<String>>(file, &at, files.get(k))?.unwrap_or_default();
        match globs.iter().find(|g| g.contains(['\\', ':']) || g.split('/').any(|c| c.is_empty() || c == "." || c == "..")) {
            Some(g) => Err(format!("{file}: wants: files: {k}: {} should be a path in the edited folder, like assets/** or data/sfx.yaml", json!(g))),
            None => Ok(globs),
        }
    };
    Ok(Some(Files { read: list("read")?, write: list("write")? }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_lists_paths_in_the_folder() {
        let of = |v: Value| files_of("p.yaml", Some(&v));
        assert_eq!(files_of("p.yaml", None), Ok(None));
        assert_eq!(of(json!({})), Ok(Some(Files::default())));
        assert_eq!(of(json!({"later": 1, "files": {"write": ["assets/**"]}})), Ok(Some(Files { read: vec![], write: vec!["assets/**".into()] })));
        for bad in [json!([]), json!({"files": ["a"]}), json!({"files": {"red": []}}), json!({"files": {"read": "a"}})] {
            assert!(of(bad.clone()).is_err(), "{bad}");
        }
        for glob in ["", "/etc/**", "../x", "a//b", "user://a", "a\\b", "assets/"] {
            assert!(of(json!({"files": {"read": [glob]}})).unwrap_err().contains("in the edited folder"), "{glob}");
        }
        assert!(crate::plugin_manifest::check("p", &json!({"wants": {"files": {"read": ["../x"]}}})).is_err());
    }
}
