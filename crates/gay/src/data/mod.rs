//! Files and outside input: parsing (load*), the game's folders, saves, secrets, caches and YAML.
//!
//! The crate root re-exports the modules defined here or in other crates (not gay_core's, which are named
//! `gay_core::<module>`), so the rest of the engine names them `crate::<module>`.

pub(crate) mod editor_fs;
pub(crate) use gay_desktop::secrets;
pub(crate) mod cache;
