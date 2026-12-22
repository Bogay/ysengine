//! The desktop platform of a game the engine runs for real: [`Native`]'s
//! files, clock and http, plus what the core's platform leaves out because
//! it reaches the system: the game's own programs (`kind: source` plugins,
//! crates/gay-desktop/src/process_source.rs) and, for a player, the system's
//! notifications (crates/gay-desktop/src/notify_os/) and its save and open dialogs
//! (crates/gay-desktop/src/file_dialogs.rs).
//!
//! `run`, `edit` and hosted games use [`Desktop::PLAYER`], `gay edit --cmd`
//! [`Desktop::HEADLESS`]; the tools, tests, `shot` and replays open games on
//! [`Native`], which runs no program, shows no notification and opens no
//! dialog (they ask for none).

use crate::platform::{Disk, Meta, Native, Platform};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Copy, Debug)]
pub struct Desktop {
    /// A player sees it: notifications and file dialogs too.
    pub player: bool,
    /// The program's pack checks and picked files for http (see
    /// [`Platform::http_hooks`]). `PLAYER` and `HEADLESS` bring none; the
    /// binary adds its own with [`Desktop::with_hooks`].
    pub hooks: crate::http::HttpHooks,
}

impl Desktop {
    pub const PLAYER: Desktop = Desktop { player: true, hooks: crate::http::HttpHooks { pack_check: None, game_pack: None, game_kept: None, game_delta: None, picked: None, pick: None, release: None } };
    /// For a tool with no player (`gay edit --cmd`): the game's programs only.
    pub const HEADLESS: Desktop = Desktop { player: false, ..Desktop::PLAYER };

    /// The same, with these http hooks.
    pub const fn with_hooks(self, hooks: crate::http::HttpHooks) -> Desktop {
        Desktop { hooks, ..self }
    }
}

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
        Some(Box::new(crate::http::Threads::new(self.hooks)))
    }

    fn http_hooks(&self) -> crate::http::HttpHooks {
        self.hooks
    }

    fn notifier(&self) -> Option<Box<dyn crate::notify::Notifier>> {
        if !self.player {
            return None;
        }
        Some(Box::new(crate::notify_os::Thread::new()))
    }

    fn dialog(&self, job: crate::dialogs::Job, done: crate::dialogs::Done) {
        if !self.player {
            return Native.dialog(job, done);
        }
        crate::file_dialogs::start(job, done)
    }

    fn process_sources(&self, game: &Path, plugins: &[String], manifests: &[(String, String)]) -> crate::platform::ProcessSources {
        let specs = crate::process_source::specs(game, plugins, manifests);
        Box::new(move |name| {
            let spec = specs.get(name)?;
            Some(Box::new(crate::process_source::ProcessSource::new(spec.clone())) as Box<dyn gay_ys_host::plugins::source::SourceBackend>)
        })
    }
}
