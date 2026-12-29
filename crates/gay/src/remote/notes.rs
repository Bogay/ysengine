//! Which editor windows on this machine take an agent (src/app/agent.rs): each leaves a note in the
//! user's data folder while it listens, `<data>/GAY Engine editor/windows/<pid>.json`, with its
//! folder, port and token. Only the user can read them, as a program of theirs may.

use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};

fn folder() -> Option<PathBuf> {
    Some(gay_core::save::user_dir("GAY Engine editor")?.parent()?.join("windows"))
}

/// The note of a window, gone with it.
pub(crate) struct Note(PathBuf);

impl Note {
    pub(crate) fn leave(root: &Path, port: u16, token: &str) -> Result<Note> {
        let dir = folder().context("there is no data folder to tell an agent about this window (HOME is not set)")?;
        Note::leave_in(&dir, root, port, token)
    }

    fn leave_in(dir: &Path, root: &Path, port: u16, token: &str) -> Result<Note> {
        std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
        let root = root.canonicalize().with_context(|| format!("finding {}", root.display()))?;
        let path = dir.join(format!("{}.json", std::process::id()));
        // One left by an ended process of the same number, perhaps with other rights.
        let _ = std::fs::remove_file(&path);
        let mut how = std::fs::OpenOptions::new();
        how.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut how, 0o600);
        let mut f = how.open(&path).with_context(|| format!("writing {}", path.display()))?;
        let note = Note(path);
        writeln!(f, "{}", json!({"dir": root, "port": port, "token": token}))?;
        Ok(note)
    }
}

impl Drop for Note {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// A window that takes an agent.
pub(crate) struct Open {
    pub(crate) port: u16,
    pub(crate) token: String,
    note: PathBuf,
}

impl Open {
    /// Nothing listens there any more: its process ended without taking its note along.
    pub(crate) fn forget(&self) {
        let _ = std::fs::remove_file(&self.note);
    }
}

/// The windows that edit `root` and take an agent, the last one to start doing so first.
pub(crate) fn open_on(root: &Path) -> Vec<Open> {
    folder().map(|d| open_in(&d, root)).unwrap_or_default()
}

fn open_in(dir: &Path, root: &Path) -> Vec<Open> {
    let (Ok(root), Ok(notes)) = (root.canonicalize(), std::fs::read_dir(dir)) else { return Vec::new() };
    let mut found: Vec<_> = notes
        .flatten()
        .filter_map(|e| {
            let note = e.path();
            let v: Value = gay_formats::load::trusted_json(&std::fs::read_to_string(&note).ok()?).ok()?;
            let at = e.metadata().ok()?.modified().ok()?;
            let open = Open { port: v["port"].as_u64()?.try_into().ok()?, token: v["token"].as_str()?.into(), note };
            (v["dir"] == json!(root)).then_some((at, open))
        })
        .collect();
    found.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    found.into_iter().map(|(_, o)| o).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_is_found_by_its_folder_until_it_ends() {
        let dir = std::env::temp_dir().join(format!("gay-notes-{}", std::process::id()));
        let (notes, game, other) = (dir.join("windows"), dir.join("game"), dir.join("other"));
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        assert!(open_in(&notes, &game).is_empty(), "no notes yet");
        let note = Note::leave_in(&notes, &game, 4321, "abc").unwrap();
        let found = open_in(&notes, &other.join("../game"));
        assert_eq!(found.iter().map(|o| (o.port, o.token.as_str())).collect::<Vec<_>>(), [(4321, "abc")]);
        assert!(open_in(&notes, &other).is_empty());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(note.0.metadata().unwrap().permissions().mode() & 0o777, 0o600, "its token is the user's alone");
        }
        drop(note);
        assert!(open_in(&notes, &game).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
