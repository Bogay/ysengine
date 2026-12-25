//! Developer commands: lint, LSP, fmt, doc, test runs, scripts, the server tools, yarn and VFX
//! strips, and the editor's own `fs` requests (`editor_fs`).
//!
//! The binary (crates/gay) runs each command and re-exports these modules at their old
//! `crate::<module>` paths. The commands that need the binary's window or headless host (bench,
//! movie, the in-window devtools and `edit --cmd`) stay in crates/gay/src/tools/. The profilers
//! are in gay_core.

pub mod lint;
pub mod lsp;
pub mod fmt;
pub mod doc;
pub mod testrun;
pub mod coverage;
pub mod testphys;
pub mod script;
pub mod server;
pub mod yarn;
pub mod vfxstrip;
pub mod editor_fs;
