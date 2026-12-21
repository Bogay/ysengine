//! Developer commands: lint, LSP, fmt, doc, bench, movie, test runs, the editor's commands and profilers.
//!
//! The crate root re-exports the modules defined here or in other crates (not gay_core's, which are named
//! `gay_core::<module>`), so the rest of the engine names them `crate::<module>`.

pub(crate) mod lint;
pub(crate) mod lsp;
pub(crate) mod fmt;
pub(crate) mod doc;
pub(crate) mod bench;
pub(crate) mod movie;
pub(crate) mod vfxstrip;
pub(crate) mod testrun;
pub(crate) mod testphys;
pub(crate) mod editcmd;
pub(crate) mod devtools;
pub(crate) mod script;
pub(crate) mod server;
pub(crate) mod yarn;
