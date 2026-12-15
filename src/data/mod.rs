//! Files and outside input: parsing (load*), the game's folders, saves, secrets, caches and YAML.
//!
//! The crate root re-exports each module here, so the rest of the engine names them
//! `crate::<module>` as before; other crates include some of these files with `#[path]`.

pub(crate) mod load;
pub(crate) mod load_media;
pub(crate) mod load_archive;
pub(crate) mod fs_check;
pub(crate) mod files;
pub(crate) mod save;
pub(crate) mod save_slot;
pub(crate) mod secrets;
pub(crate) mod cache;
pub(crate) mod yaml_fns;
pub(crate) mod yaml_out;
