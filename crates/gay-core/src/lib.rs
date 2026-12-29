//! GAY Engine's game core: the [`game::Game`], its tick and view, and the
//! modules it needs, for the desktop and `wasm32-unknown-unknown` alike.
//!
//! The core does no IO of its own: files, the clock, the network, sound,
//! notifications and dialogs are the platform's ([`platform::Platform`]).
//! Natively the desktop binary (crates/gay) gives it its own platform
//! (`os::Desktop`), or `platform::Native` headless.

pub mod capabilities;
pub mod dialogs;
pub mod files;
pub mod fs_check;
pub mod fs_scope;
pub mod game;
pub mod input;
pub mod memprof;
pub mod notify;
pub mod pack_check;
pub mod pack_override;
pub mod packs;
pub mod platform;
pub mod plugin_sources;
pub mod profiler;
pub mod sandbox;
pub mod save;
pub mod scenes;
pub mod system;
pub mod videos;
pub mod view;
pub mod window_looks;
pub mod text_fns;
pub mod yaml_fns;
pub mod ys;
pub mod ysc_backend;

// The engine's other crates, by the names the core's files use.
/// The engine's messages and the log a bug report sends.
pub use gay_formats::{note, notes};

use gay_formats::{config_keys, load, load_archive, pack_exports, package, plugin_manifest, save_slot, sources, version, yaml_out, yaml_patch};
use gay_http as http;
use gay_physics as physics;
use gay_render::{draw, fonts, node};
#[cfg(not(target_arch = "wasm32"))]
use gay_render::gpu;
#[cfg(test)]
use gay_render::packed;
#[cfg(test)]
use gay_render::host_input::fill_input;

/// Each prelude plugin's guide and manifest by name, for `gay doc`'s plugin
/// pages (build/prelude.rs `plugin_docs`).
pub const PLUGIN_DOCS: &[(&str, Option<&str>, Option<&str>)] = include!(concat!(env!("OUT_DIR"), "/plugin_docs.rs"));
