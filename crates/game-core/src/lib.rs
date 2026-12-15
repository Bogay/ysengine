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
use gay_formats::audio_rules;
#[path = "../../../src/capabilities.rs"]
mod capabilities;
use gay_formats::config_keys;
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
use gay_formats::load;
use gay_formats::load_media;
#[path = "../../../src/tools/memprof.rs"]
mod memprof;
#[path = "../../../src/render/mesh.rs"]
mod mesh;
#[path = "../../../src/render/node.rs"]
mod node;
#[path = "../../../src/desktop/notify/mod.rs"]
mod notify;
use gay_formats::pack_exports;
#[path = "../../../src/packages/pack_override.rs"]
mod pack_override;
#[path = "../../../src/packages/packs.rs"]
mod packs;
use gay_physics as physics;
#[path = "../../../src/desktop/platform.rs"]
pub mod platform;
use gay_formats::plugin_manifest;
#[path = "../../../src/packages/plugin_sources.rs"]
mod plugin_sources;
#[path = "../../../src/tools/profiler.rs"]
mod profiler;
#[path = "../../../src/data/save.rs"]
mod save;
use gay_formats::save_slot;
#[path = "../../../src/scenes.rs"]
mod scenes;
use gay_formats::sources;
use gay_formats::version;
#[path = "../../../src/render/view.rs"]
mod view;
#[path = "../../../src/data/yaml_fns.rs"]
mod yaml_fns;
use gay_formats::yaml_out;
#[path = "../../../src/ys.rs"]
mod ys;
#[path = "../../../src/ysc_backend.rs"]
mod ysc_backend;
#[path = "../../../src/desktop/window_looks.rs"]
mod window_looks;
