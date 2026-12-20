//! Developer commands: lint, LSP, fmt, doc, bench, movie, test runs, the editor's commands and profilers.
//!
//! The crate root re-exports each module here, so the rest of the engine names them
//! `crate::<module>` as before, also those that now live in other crates.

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
pub(crate) use gay_core::profiler;
pub(crate) use gay_core::memprof;
pub(crate) mod script;
pub(crate) mod yarn;
