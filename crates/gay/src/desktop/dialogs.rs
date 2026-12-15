//! The player's own files, for `fs` `save-as`, `offer` and `open-file`
//! (src/data/fs_check.rs checks them): a save dialog that puts a file where the
//! player chooses, and an open dialog that reads one the player picks.
//!
//! The dialogs are the system's own, through rfd (the `dialogs` feature):
//! the xdg desktop portal on Linux, so no GTK. Each runs on its own thread,
//! so the game keeps drawing while it is open, and its answer comes in a
//! later input's `fs` under the request's id, as a watched file's change
//! does: `{"ok" true "name" "level.yaml"}` (saved under that file name),
//! `{"name" "a.yaml" "data" ...}` (opened, as a `read` answers),
//! `{"cancelled" true}` or `{"error" ...}`. The answers are recorded with the
//! input, so replays never open a dialog.
//!
//! Scripts and tests can stand in for the player: with `GAY_ENGINE_DIALOG`
//! set to a file path, every dialog chooses that file at once (a save writes
//! it, an open reads it), and with `cancel`, every dialog is cancelled.

use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};

/// The largest file an `open-file` reads.
pub const MAX_OPEN: u64 = 64 << 20;

/// The most picked files (`open-file` `"as" "file"`) kept at once; the
/// oldest handle is forgotten past it.
const MAX_PICKED: usize = 256;

/// Files the player picked with `"as" "file"`, by handle: their paths, read
/// only when an `http` upload sends them (src/http.rs `upload_body`).
static PICKED: std::sync::Mutex<Vec<(String, PathBuf)>> = std::sync::Mutex::new(Vec::new());

/// Keep a picked file: its handle, `file-<n>-<random>`, so one game can't
/// guess a handle another game was given.
pub fn pick(path: &Path) -> String {
    use std::hash::{BuildHasher, Hasher};
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let salt = std::collections::hash_map::RandomState::new().build_hasher().finish() as u32;
    let handle = format!("file-{n}-{salt:08x}");
    let mut picked = PICKED.lock().unwrap_or_else(|e| e.into_inner());
    if picked.len() >= MAX_PICKED {
        picked.remove(0);
    }
    picked.push((handle.clone(), path.to_path_buf()));
    handle
}

/// The path of a picked file, by the handle its answer gave.
pub fn picked(handle: &str) -> Option<PathBuf> {
    let picked = PICKED.lock().unwrap_or_else(|e| e.into_inner());
    picked.iter().find(|(h, _)| h == handle).map(|(_, p)| p.clone())
}

/// What a dialog is for.
#[derive(Debug, Clone, PartialEq)]
pub enum Job {
    /// Save `bytes` where the player chooses, offering `name`.
    Save { name: String, bytes: Vec<u8> },
    /// Read a file the player picks, as a `read` with `as_` would, offering
    /// files with the `accept` extensions (".yaml"; empty: any).
    Open { accept: Vec<String>, as_: Option<String> },
}

/// The dialogs a game has open, and their answers once the player chose.
pub struct Dialogs {
    tx: Sender<(String, Value)>,
    rx: Receiver<(String, Value)>,
}

impl Default for Dialogs {
    fn default() -> Dialogs {
        let (tx, rx) = channel();
        Dialogs { tx, rx }
    }
}

impl Dialogs {
    /// Open a dialog for the request answered under `id`.
    pub fn start(&mut self, id: String, job: Job) {
        let ask = Asked::new(&job);
        self.wait_for(id, job, ask);
    }

    fn wait_for(&mut self, id: String, job: Job, ask: Asked) {
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let answer = finish(job, ask.wait());
            let _ = tx.send((id, answer));
        });
    }

    /// The answers of the dialogs closed since the last call, by id.
    pub fn poll(&mut self) -> Map<String, Value> {
        let mut out = Map::new();
        while let Ok((id, answer)) = self.rx.try_recv() {
            out.insert(id, answer);
        }
        out
    }
}

/// What the player chose.
#[derive(Debug, Clone, PartialEq)]
enum Chosen {
    File(PathBuf),
    Cancelled,
    #[cfg_attr(feature = "dialogs", allow(dead_code))] // only without dialogs
    Error(String),
}

/// A dialog asked for (on the thread that has the window, which macOS
/// wants), to wait for on another.
enum Asked {
    Now(Chosen),
    #[cfg(feature = "dialogs")]
    Later(std::pin::Pin<Box<dyn std::future::Future<Output = Option<rfd::FileHandle>> + Send>>),
}

impl Asked {
    fn new(job: &Job) -> Asked {
        if let Ok(v) = std::env::var("GAY_ENGINE_DIALOG") {
            return Asked::Now(if v == "cancel" { Chosen::Cancelled } else { Chosen::File(PathBuf::from(v)) });
        }
        Asked::native(job)
    }

    #[cfg(feature = "dialogs")]
    fn native(job: &Job) -> Asked {
        let d = rfd::AsyncFileDialog::new();
        Asked::Later(match job {
            Job::Save { name, .. } => Box::pin(d.set_file_name(name).save_file()),
            Job::Open { accept, .. } => {
                let d = if accept.is_empty() {
                    d
                } else {
                    let exts: Vec<&str> = accept.iter().map(|e| e.trim_start_matches('.')).collect();
                    d.add_filter(exts.join(", "), &exts)
                };
                Box::pin(d.pick_file())
            }
        })
    }

    #[cfg(not(feature = "dialogs"))]
    fn native(_: &Job) -> Asked {
        Asked::Now(Chosen::Error("this engine was built without file dialogs (the `dialogs` feature)".into()))
    }

    fn wait(self) -> Chosen {
        match self {
            Asked::Now(c) => c,
            #[cfg(feature = "dialogs")]
            Asked::Later(f) => match pollster::block_on(f) {
                Some(h) => Chosen::File(h.path().to_path_buf()),
                None => Chosen::Cancelled,
            },
        }
    }
}

/// Carry out the job on the chosen file, and answer.
fn finish(job: Job, chosen: Chosen) -> Value {
    let path = match chosen {
        Chosen::File(p) => p,
        Chosen::Cancelled => return crate::fs_check::cancelled_answer(),
        Chosen::Error(e) => return json!({ "error": e }),
    };
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let result = match job {
        Job::Save { bytes, .. } => save(&path, &bytes).map(|()| crate::fs_check::saved_answer(&name)),
        Job::Open { as_, .. } if as_.as_deref() == Some("file") => size(&path).map(|n| crate::fs_check::picked_answer(&name, &pick(&path), n)),
        Job::Open { as_, .. } => open(&path).and_then(|bytes| crate::fs_check::opened_answer(&name, bytes, as_.as_deref())),
    };
    result.unwrap_or_else(|e| json!({ "error": e }))
}

fn save(path: &Path, bytes: &[u8]) -> Result<(), String> {
    crate::files::write_atomic(path, bytes).map_err(|e| format!("save-as {}: {e}", path.display()))
}

/// A file's size, if an `open-file` may take it.
fn size(path: &Path) -> Result<u64, String> {
    let shown = path.display();
    let meta = std::fs::metadata(path).map_err(|e| format!("open-file {shown}: {e}"))?;
    if !meta.is_file() {
        return Err(format!("open-file {shown}: not a file"));
    }
    let size = meta.len();
    if size > MAX_OPEN {
        return Err(format!("open-file {shown}: {size} bytes is more than the {MAX_OPEN} an open-file reads"));
    }
    Ok(size)
}

fn open(path: &Path) -> Result<Vec<u8>, String> {
    size(path)?;
    std::fs::read(path).map_err(|e| format!("open-file {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_and_open_the_chosen_file() {
        let dir = std::env::temp_dir().join(format!("gay-dialogs-{}", std::process::id()));
        let at = dir.join("out/board.yaml");
        let saved = finish(Job::Save { name: "x.yaml".into(), bytes: b"n: 1\n".to_vec() }, Chosen::File(at.clone()));
        assert_eq!(saved, json!({"ok": true, "name": "board.yaml"}));
        let opened = finish(Job::Open { accept: vec![], as_: Some("yaml".into()) }, Chosen::File(at.clone()));
        assert_eq!(opened, json!({"name": "board.yaml", "data": {"n": 1}}));
        let text = finish(Job::Open { accept: vec![], as_: None }, Chosen::File(at));
        assert_eq!(text, json!({"name": "board.yaml", "text": "n: 1\n"}));
        assert_eq!(finish(Job::Open { accept: vec![], as_: None }, Chosen::Cancelled), json!({"cancelled": true}));
        let picked = finish(Job::Open { accept: vec![], as_: Some("file".into()) }, Chosen::File(dir.join("out/board.yaml")));
        assert_eq!((picked["name"].clone(), picked["size"].clone()), (json!("board.yaml"), json!(5)), "{picked}");
        let handle = picked["file"].as_str().unwrap();
        assert!(handle.starts_with("file-"), "{handle}");
        assert_eq!(super::picked(handle), Some(dir.join("out/board.yaml")));
        assert_eq!(super::picked("file-0-00000000"), None);
        let gone = finish(Job::Open { accept: vec![], as_: None }, Chosen::File(dir.join("gone.txt")));
        assert!(gone["error"].as_str().is_some_and(|e| e.starts_with("open-file")), "{gone}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn answers_come_back_by_id() {
        let mut d = Dialogs::default();
        d.wait_for("pick".into(), Job::Open { accept: vec![], as_: None }, Asked::Now(Chosen::Cancelled));
        let mut got = Map::new();
        for _ in 0..200 {
            got.extend(d.poll());
            if !got.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(Value::Object(got), json!({"pick": {"cancelled": true}}));
    }
}
