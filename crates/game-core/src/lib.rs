//! GAY Engine's game core, compiled from src/ as it is, for
//! `wasm32-unknown-unknown` (web-unify G1). Nothing uses this crate yet: it
//! keeps src/game/ and the modules it needs building for the browser, so
//! the browser can later run the same game loop as the desktop (G2).
//!
//! The core does no IO of its own: files, the clock and the network are the
//! platform's (src/desktop/platform.rs). Natively that is `platform::Native`; here
//! nothing provides one yet.

#![allow(dead_code, unused_imports)]

#[path = "../../../src/render/atlas.rs"]
mod atlas;
#[path = "../../../src/desktop/audio.rs"]
mod audio;
#[path = "../../../src/desktop/audio_rules.rs"]
mod audio_rules;
#[path = "../../../src/capabilities.rs"]
mod capabilities;
#[path = "../../../src/config_keys.rs"]
mod config_keys;
#[path = "../../../src/desktop/dialogs.rs"]
mod dialogs;
#[path = "../../../src/render/draw/mod.rs"]
mod draw;
#[path = "../../../src/data/files.rs"]
mod files;
#[path = "../../../src/data/fs_check.rs"]
mod fs_check;
#[path = "../../../src/render/fonts.rs"]
mod fonts;
#[path = "../../../src/game/mod.rs"]
pub mod game;
#[path = "../../../src/http.rs"]
mod http;
#[path = "../../../src/input.rs"]
pub mod input;
#[path = "../../../src/data/load.rs"]
mod load;
#[path = "../../../src/data/load_media.rs"]
mod load_media;
#[path = "../../../src/tools/memprof.rs"]
mod memprof;
#[path = "../../../src/render/mesh.rs"]
mod mesh;
#[path = "../../../src/render/node.rs"]
mod node;
#[path = "../../../src/desktop/notify/mod.rs"]
mod notify;
#[path = "../../../src/packages/pack_exports.rs"]
mod pack_exports;
#[path = "../../../src/packages/pack_override.rs"]
mod pack_override;
#[path = "../../../src/packages/packs.rs"]
mod packs;
#[path = "../../../src/physics/mod.rs"]
mod physics;
#[path = "../../../src/desktop/platform.rs"]
pub mod platform;
#[path = "../../../src/packages/plugin_manifest.rs"]
mod plugin_manifest;
#[path = "../../../src/packages/plugin_sources.rs"]
mod plugin_sources;
#[path = "../../../src/tools/profiler.rs"]
mod profiler;
#[path = "../../../src/data/save.rs"]
mod save;
#[path = "../../../src/data/save_slot.rs"]
mod save_slot;
#[path = "../../../src/scenes.rs"]
mod scenes;
#[path = "../../../src/sources.rs"]
mod sources;
#[path = "../../../src/version.rs"]
mod version;
#[path = "../../../src/render/view.rs"]
mod view;
#[path = "../../../src/data/yaml_fns.rs"]
mod yaml_fns;
#[path = "../../../src/data/yaml_out.rs"]
mod yaml_out;
#[path = "../../../src/ys.rs"]
mod ys;
#[path = "../../../src/ysc_backend.rs"]
mod ysc_backend;
#[path = "../../../src/desktop/window_looks.rs"]
mod window_looks;
