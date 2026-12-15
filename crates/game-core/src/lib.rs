//! GAY Engine's game core, compiled from src/ as it is, for
//! `wasm32-unknown-unknown` (web-unify G1). Nothing uses this crate yet: it
//! keeps crates/gay/src/game/ and the modules it needs building for the browser, so
//! the browser can later run the same game loop as the desktop (G2).
//!
//! The core does no IO of its own: files, the clock and the network are the
//! platform's (crates/gay/src/desktop/platform.rs). Natively that is `platform::Native`; here
//! nothing provides one yet.

#![allow(dead_code, unused_imports)]

use gay_render::atlas;
#[path = "../../gay/src/desktop/audio.rs"]
mod audio;
use gay_formats::audio_rules;
#[path = "../../gay/src/capabilities.rs"]
mod capabilities;
use gay_formats::config_keys;
#[path = "../../gay/src/desktop/dialogs.rs"]
mod dialogs;
use gay_render::draw;
#[path = "../../gay/src/data/files.rs"]
mod files;
#[path = "../../gay/src/data/fs_check.rs"]
mod fs_check;
use gay_render::fonts;
#[path = "../../gay/src/game/mod.rs"]
pub mod game;
#[path = "../../gay/src/http.rs"]
mod http;
#[path = "../../gay/src/input.rs"]
pub mod input;
use gay_formats::load;
use gay_formats::load_media;
#[path = "../../gay/src/tools/memprof.rs"]
mod memprof;
use gay_render::mesh;
use gay_render::node;
#[path = "../../gay/src/desktop/notify/mod.rs"]
mod notify;
use gay_formats::pack_exports;
#[path = "../../gay/src/packages/pack_override.rs"]
mod pack_override;
#[path = "../../gay/src/packages/packs.rs"]
mod packs;
use gay_physics as physics;
#[path = "../../gay/src/desktop/platform.rs"]
pub mod platform;
use gay_formats::plugin_manifest;
#[path = "../../gay/src/packages/plugin_sources.rs"]
mod plugin_sources;
#[path = "../../gay/src/tools/profiler.rs"]
mod profiler;
#[path = "../../gay/src/data/save.rs"]
mod save;
use gay_formats::save_slot;
#[path = "../../gay/src/scenes.rs"]
mod scenes;
use gay_formats::sources;
use gay_formats::version;
#[path = "../../gay/src/render/view.rs"]
mod view;
#[path = "../../gay/src/data/yaml_fns.rs"]
mod yaml_fns;
use gay_formats::yaml_out;
#[path = "../../gay/src/ys.rs"]
mod ys;
#[path = "../../gay/src/ysc_backend.rs"]
mod ysc_backend;
#[path = "../../gay/src/desktop/window_looks.rs"]
mod window_looks;
