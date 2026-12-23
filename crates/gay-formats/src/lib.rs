//! GAY Engine's rules and formats: everything that reads outside input
//! (`load`, `load_media`, `load_archive`, the only places that parse it, each
//! kind fuzzed through crates/fuzz-cases), versions and formats, plugin and
//! package manifests, the online wire format, the relay's rules and netcode,
//! sign-in tokens, save slots and the YAML writer.
//!
//! None of it does I/O of its own, so the desktop engine, the browser's module
//! (web/engine), gay-server, the Cloudflare relay and the fuzz cases all use
//! the same code. Features: `media` (images and fonts), `audio` (sounds, with
//! rodio), `archive` (zip, `.gay` and `.tgz` packages).

pub mod audio_buses;
pub mod audio_rules;
pub mod auth;
pub mod config_keys;
pub mod dev_vars;
pub mod kyaml;
pub mod load;
#[cfg(feature = "archive")]
pub mod load_archive;
#[cfg(feature = "media")]
pub mod load_media;
pub mod netcode;
pub mod notes;
pub mod pack_exports;
#[cfg(feature = "archive")]
pub mod package;
pub mod plugin_manifest;
#[cfg(feature = "archive")]
pub mod release;
pub mod save_slot;
pub mod serde_read;
pub mod sources;
pub mod version;
pub mod wire;
pub mod yaml_out;
pub mod yaml_patch;
