//! The player's own files, for `fs` `save-as`, `offer` and `open-file`
//! (crates/gay-core/src/fs_check.rs checks them): the core's half, the jobs and the
//! queue of their answers. The platform opens the dialog and carries the job
//! out ([`crate::platform::Platform::dialog`]; on the desktop,
//! crates/gay-desktop/src/file_dialogs.rs), so the game keeps drawing while it is open.
//! Its answer comes in a later input's `fs` under the request's id, as a
//! watched file's change does: `{"ok" true "name" "level.yaml"}` (saved
//! under that file name), `{"name" "a.yaml" "data" ...}` (opened, as a
//! `read` answers), `{"cancelled" true}` or `{"error" ...}`. The answers are
//! recorded with the input, so replays never open a dialog.

use serde_json::{Map, Value};
use std::sync::mpsc::{channel, Receiver, Sender};

/// The largest file an `open-file` reads.
pub const MAX_OPEN: u64 = 64 << 20;

/// What a dialog is for.
#[derive(Debug, Clone, PartialEq)]
pub enum Job {
    /// Save `bytes` where the player chooses, offering `name`.
    Save { name: String, bytes: Vec<u8> },
    /// Read a file the player picks, as a `read` with `as_` would, offering
    /// files with the `accept` extensions (".yaml"; empty: any).
    Open { accept: Vec<String>, as_: Option<String>, side: Option<u32> },
}

/// Where a platform sends a dialog's answer, once the player chose.
pub type Done = Box<dyn FnOnce(Value) + Send>;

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
    /// Have `platform` open a dialog for the request answered under `id`.
    pub fn start(&mut self, id: String, job: Job, platform: &dyn crate::platform::Platform) {
        let tx = self.tx.clone();
        platform.dialog(job, Box::new(move |answer| {
            let _ = tx.send((id, answer));
        }));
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

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn answers_come_back_by_id() {
        struct Cancels;
        impl crate::platform::Disk for Cancels {
            fn read(&self, _: &std::path::Path) -> std::io::Result<Vec<u8>> {
                Err(std::io::ErrorKind::NotFound.into())
            }
            fn list(&self, _: &std::path::Path) -> std::io::Result<Vec<std::path::PathBuf>> {
                Ok(vec![])
            }
            fn meta(&self, _: &std::path::Path) -> Option<crate::platform::Meta> {
                None
            }
        }
        impl crate::platform::Platform for Cancels {
            fn now(&self) -> std::time::Duration {
                std::time::Duration::ZERO
            }
            fn http_transport(&self) -> Option<Box<dyn crate::http::Transport>> {
                None
            }
            fn dialog(&self, _: Job, done: Done) {
                done(json!({"cancelled": true}));
            }
        }
        let mut d = Dialogs::default();
        d.start("pick".into(), Job::Open { accept: vec![], as_: None, side: None }, &Cancels);
        assert_eq!(Value::Object(d.poll()), json!({"pick": {"cancelled": true}}));
        assert!(d.poll().is_empty());

        // A platform with no dialogs answers at once.
        d.start("save".into(), Job::Save { name: "a.yaml".into(), bytes: vec![] }, &crate::platform::Native);
        let a = d.poll();
        assert!(a["save"]["error"].as_str().is_some_and(|e| e.contains("dialogs")), "{a:?}");
    }
}
