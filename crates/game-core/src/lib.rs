//! GAY Engine's game core, compiled from src/ as it is, for
//! `wasm32-unknown-unknown` (web-unify G1). Nothing uses this crate yet: it
//! keeps src/game/ and the modules it needs building for the browser, so
//! the browser can later run the same game loop as the desktop (G2).
//!
//! The core does no IO of its own: files, the clock and the network are the
//! platform's (src/platform.rs). Natively that is `platform::Native`; here
//! nothing provides one yet.

#![allow(dead_code, unused_imports)]

#[path = "../../../src/atlas.rs"]
mod atlas;
#[path = "../../../src/audio.rs"]
mod audio;
#[path = "../../../src/audio_rules.rs"]
mod audio_rules;
#[path = "../../../src/capabilities.rs"]
mod capabilities;
#[path = "../../../src/config_keys.rs"]
mod config_keys;
#[path = "../../../src/dialogs.rs"]
mod dialogs;
#[path = "../../../src/draw/mod.rs"]
mod draw;
#[path = "../../../src/files.rs"]
mod files;
#[path = "../../../src/fs_check.rs"]
mod fs_check;
#[path = "../../../src/fonts.rs"]
mod fonts;
#[path = "../../../src/game/mod.rs"]
pub mod game;
#[path = "../../../src/http.rs"]
mod http;
#[path = "../../../src/input.rs"]
pub mod input;
#[path = "../../../src/load.rs"]
mod load;
#[path = "../../../src/load_media.rs"]
mod load_media;
#[path = "../../../src/memprof.rs"]
mod memprof;
#[path = "../../../src/mesh.rs"]
mod mesh;
#[path = "../../../src/node.rs"]
mod node;
#[path = "../../../src/notify/mod.rs"]
mod notify;
#[path = "../../../src/pack_exports.rs"]
mod pack_exports;
#[path = "../../../src/pack_override.rs"]
mod pack_override;
#[path = "../../../src/packs.rs"]
mod packs;
#[path = "../../../src/physics/mod.rs"]
mod physics;
#[path = "../../../src/platform.rs"]
pub mod platform;
#[path = "../../../src/plugin_manifest.rs"]
mod plugin_manifest;
#[path = "../../../src/plugin_sources.rs"]
mod plugin_sources;
#[path = "../../../src/profiler.rs"]
mod profiler;
#[path = "../../../src/save.rs"]
mod save;
#[path = "../../../src/save_slot.rs"]
mod save_slot;
#[path = "../../../src/scenes.rs"]
mod scenes;
#[path = "../../../src/sources.rs"]
mod sources;
#[path = "../../../src/version.rs"]
mod version;
#[path = "../../../src/view.rs"]
mod view;
#[path = "../../../src/yaml_fns.rs"]
mod yaml_fns;
#[path = "../../../src/yaml_out.rs"]
mod yaml_out;
#[path = "../../../src/ys.rs"]
mod ys;
#[path = "../../../src/ysc_backend.rs"]
mod ysc_backend;
#[path = "../../../src/window_looks.rs"]
mod window_looks;
