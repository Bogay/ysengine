//! The editor's `fs` operations (`editor_fs`) and the caches (`cache`).
//!
//! The crate root re-exports these two modules, so the rest of the engine names them `crate::<module>`.
//! Parsing, saves and YAML are in gay_core, gay_formats and gay_desktop (`gay_desktop::secrets`).

pub(crate) mod editor_fs;
pub(crate) mod cache;
