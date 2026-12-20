//! The desktop platform of an interactive game: [`Native`]'s files, clock
//! and http, plus what the core's platform leaves out because it owns an OS
//! handle: the system's notifications (src/desktop/notify_os/) and its save
//! and open dialogs (src/desktop/file_dialogs.rs).
//!
//! `run`, `edit` and hosted games use it; the tools, tests, `shot` and
//! replays open games on [`Native`], which shows no notification and opens
//! no dialog (they ask for neither).

use crate::platform::{Disk, Meta, Native, Platform};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default)]
pub struct Desktop;

impl Disk for Desktop {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        Native.read(path)
    }

    fn read_to_string(&self, path: &Path) -> io::Result<String> {
        Native.read_to_string(path)
    }

    fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        Native.list(dir)
    }

    fn meta(&self, path: &Path) -> Option<Meta> {
        Native.meta(path)
    }
}

impl Platform for Desktop {
    fn now(&self) -> Duration {
        Native.now()
    }

    fn http_transport(&self) -> Option<Box<dyn crate::http::Transport>> {
        Native.http_transport()
    }

    fn notifier(&self) -> Option<Box<dyn crate::notify::Notifier>> {
        Some(Box::new(crate::notify_os::Thread::new()))
    }

    fn dialog(&self, job: crate::dialogs::Job, done: crate::dialogs::Done) {
        crate::file_dialogs::start(job, done)
    }
}
