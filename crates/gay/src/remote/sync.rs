//! Hot reload over a remote link (#906): the editor's side watches the
//! game's folder on its own machine and sends the text files changed since
//! it started listening, all of them each time one changes and to each game
//! that links (so edits made while none was linked still reach it), which the game lays over
//! its own folder (src/app/remote.rs, web/remote.js) and reloads as it does
//! when its files change on disk. Pictures, sounds and other binary files
//! are not sent; deleting a file is not either.

use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

/// How often the folder is looked at.
const EVERY: Duration = Duration::from_millis(500);
/// The most folder entries looked at, and the most text sent (the game's in-memory
/// files' limit, crates/gay-core/src/platform.rs MEM_FILES_LIMIT).
const MAX_FILES: usize = 5000;
const MAX_BYTES: usize = 16 << 20;

/// The files that go: code and the game's text data.
const KINDS: &[&str] = &["ys", "yaml", "yml", "json", "csv", "tsv", "yarn", "txt", "md"];
/// Folders that are not the game's (build output, movies, saves, tools').
const SKIP: &[&str] = &["target", "out", "movies", "saves", "node_modules"];

pub(super) struct Watch {
    dir: PathBuf,
    seen: HashMap<PathBuf, SystemTime>,
    /// What changed since the link started: path (with /) -> text.
    changed: BTreeMap<String, String>,
    looked: Instant,
    /// A game just linked: send it everything changed so far.
    again: bool,
}

impl Watch {
    /// Start from the folder as it is now: only later changes are sent.
    pub(super) fn new(dir: &Path) -> Watch {
        Watch { dir: dir.to_path_buf(), seen: stamps(dir), changed: BTreeMap::new(), looked: Instant::now(), again: false }
    }

    /// A game just linked: the next look sends it every change so far.
    pub(super) fn resend(&mut self) {
        self.again = true;
    }

    /// Every file that changed since the start, when one did since the last
    /// look (at most every `EVERY`), as `{"path" "text"}`.
    pub(super) fn poll(&mut self) -> Option<Value> {
        if self.looked.elapsed() < EVERY && !self.again {
            return None;
        }
        self.looked = Instant::now();
        let now = stamps(&self.dir);
        let mut news = std::mem::take(&mut self.again) && !self.changed.is_empty();
        for (path, t) in &now {
            if self.seen.get(path) == Some(t) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(path) else { continue };
            let Ok(rel) = path.strip_prefix(&self.dir) else { continue };
            let rel = rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
            if super::link::runs_a_program(&rel) {
                continue; // the game refuses it (src/remote/link.rs)
            }
            let size: usize = self.changed.iter().filter(|(k, _)| **k != rel).map(|(_, v)| v.len()).sum();
            if size + text.len() > MAX_BYTES {
                eprintln!("[remote] {rel}: not sent, the changed files are over {} MB", MAX_BYTES >> 20);
                continue;
            }
            if self.changed.get(&rel) != Some(&text) {
                self.changed.insert(rel, text);
                news = true;
            }
        }
        self.seen = now;
        news.then(|| Value::Object(self.changed.iter().map(|(k, v)| (k.clone(), Value::String(v.clone()))).collect::<Map<_, _>>()))
    }
}

/// The modified times of the folder's files that go (looking at most at
/// `MAX_FILES` entries of any kind, in name order, so the same ones each time).
fn stamps(dir: &Path) -> HashMap<PathBuf, SystemTime> {
    let mut out = HashMap::new();
    let mut todo = vec![dir.to_path_buf()];
    let mut looked = 0;
    while let Some(d) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else { continue };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for e in entries {
            looked += 1;
            if looked > MAX_FILES {
                return out;
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(kind) = e.file_type() else { continue };
            if name.starts_with('.') || kind.is_symlink() {
                continue;
            }
            let path = e.path();
            if kind.is_dir() {
                if !SKIP.contains(&name.as_str()) {
                    todo.push(path);
                }
            } else if path.extension().and_then(|x| x.to_str()).is_some_and(|x| KINDS.contains(&x))
                && let Ok(t) = e.metadata().and_then(|m| m.modified())
            {
                out.insert(path, t);
            }
        }
    }
    out
}
