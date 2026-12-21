//! Developer commands: lint, LSP, fmt, doc, bench, movie, test runs, the editor's commands and scripts.
//!
//! The crate root re-exports the modules defined here, so the rest of the engine names them
//! `crate::<module>`. The profilers are in gay_core.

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
