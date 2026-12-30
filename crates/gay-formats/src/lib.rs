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

// Outside input must never stop the engine: what can panic is an error here, in the whole crate.
// Where a panic can't happen for a reason the compiler doesn't see, `#[expect]` the lint there and
// give the reason. Tests may panic.
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::string_slice,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::unimplemented
    )
)]

pub mod audio_buses;
pub mod audio_rules;
pub mod auth;
pub mod config_keys;
#[cfg(feature = "creation")]
pub mod creation;
#[cfg(feature = "creation")]
mod creation_png;
pub mod dev_vars;
#[cfg(feature = "archive")]
pub mod gay_file;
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
pub mod plugin_wants;
#[cfg(feature = "archive")]
pub mod release;
pub mod save_slot;
pub mod secret;
pub mod serde_read;
pub mod sources;
pub mod version;
pub mod wav;
pub mod wire;
pub mod yaml_out;
pub mod yaml_patch;

/// Set `key` of a message, a JSON object.
pub(crate) fn set(message: &mut serde_json::Value, key: &str, to: serde_json::Value) {
    if let Some(m) = message.as_object_mut() {
        m.insert(key.to_string(), to);
    }
}
