//! Where the folder or file a `game` effect names is.

use super::Hosts;
use std::path::{Path, PathBuf};

impl Hosts {
    /// Where an open effect's `dir` is: relative to the hosting game's own
    /// folder (as its `fs` paths are; under `gay edit`, the edited
    /// folder's root). It may go up with `..` (examples/games/studio opens
    /// `../tumble`) but must stay inside the root folder (the current
    /// directory under `run`) or the game's own folder. Until 0.3 a `dir`
    /// not found in the game's folder but found in the root folder (what
    /// `dir` was always relative to) is taken from there, with a warning.
    /// `key` is the effect's key for the path, for a problem's text.
    /// `check`: whether the folder has to exist for that fallback (not for
    /// a game whose files come in memory).
    pub(super) fn resolve(&self, key: &str, rel: &str, check: bool) -> Result<PathBuf, String> {
        let bad = || format!("game open: {key} must be a relative path inside the root, not {rel:?}");
        if rel.is_empty() || Path::new(rel).is_absolute() || rel.contains(':') {
            return Err(bad());
        }
        let Some(own) = &self.game_dir else {
            // The editor: relative to the root, with no way out of it.
            return if Path::new(rel).components().any(|c| c.as_os_str() == "..") { Err(bad()) } else { Ok(self.root.join(rel)) };
        };
        let real = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let (root, own_real) = (real(&self.root), real(own));
        let here = lexical(&own_real.join(rel)).filter(|p| p.starts_with(&root) || p.starts_with(&own_real)).ok_or_else(|| {
            format!(
                "game open: {rel:?} leads out of the current directory ({}) and the game's folder; run from a folder that holds both",
                root.display()
            )
        })?;
        if !check || here.is_dir() || Path::new(rel).components().any(|c| c.as_os_str() == "..") {
            return Ok(here);
        }
        let there = self.root.join(rel);
        if there.is_dir() {
            // The same folder named from the game's: up to the root, then down.
            let up = own_real.strip_prefix(&root).map_or(0, |p| p.components().count());
            gay_formats::note!(
                "warning: host-open {rel:?}: no folder {} in the game's folder; using {} from the current directory instead. \
                 That fallback goes away in 0.3: name it from the game's folder: {:?}",
                here.display(),
                there.display(),
                format!("{}{rel}", "../".repeat(up))
            );
            return Ok(there);
        }
        Ok(here)
    }
}

/// `path` with its `.` and `..` parts worked out by name (it need not
/// exist); None if a `..` would climb above its start.
fn lexical(path: &Path) -> Option<PathBuf> {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    return None;
                }
                out.pop();
            }
            other => out.push(other),
        }
    }
    Some(out)
}
