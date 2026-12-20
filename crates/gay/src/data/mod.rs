//! Files and outside input: parsing (load*), the game's folders, saves, secrets, caches and YAML.
//!
//! The crate root re-exports each module here, so the rest of the engine names them
//! `crate::<module>` as before, also those that now live in other crates.

pub(crate) use gay_core::fs_check;
pub(crate) use gay_core::files;
pub(crate) mod editor_fs;
pub(crate) use gay_core::save;
pub(crate) use gay_desktop::secrets;
pub(crate) mod cache;
pub(crate) use gay_core::yaml_fns;
