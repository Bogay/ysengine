//! GAY Engine in the browser, as one wasm module (web/wasm.js loads it):
//!
//! - [`runtime`]: the YS runtime (ys-front + ysc through crates/ysc-host), one
//!   `YsInstance` per game;
//! - [`render`]: the engine's wgpu renderer, src/draw.rs and src/gpu.rs
//!   compiled unchanged, with the helpers the page needs from src/ (font
//!   metrics, packed views);
//! - [`fs`]: what `fs` effects decide (src/fs_check.rs) and the YAML
//!   writer; web/fs.js only stores the files;
//! - [`host`]: hosted games' viewports and input routing (src/draw.rs,
//!   src/host_input.rs) for web/host.js;
//! - [`rules`]: versions, formats, `requires:`, joined sources and their
//!   errors, save slots;
//! - [`http`]: the checks and answers of `http` effects (web/http.js sends
//!   them with fetch);
//! - [`audio`]: the rules of the sound and music effects (src/audio_rules.rs),
//!   which web/audio.js plays with Web Audio;
//! - [`net`]: the multiplayer protocol (src/netcode.rs) for web/net.js.
//!
//! The engine's own modules below are compiled from src/ as they are, so
//! the browser runs the same code as the desktop. Physics (web/physics)
//! stays a module of its own, loaded only by games that use it.

#[path = "../../../src/atlas.rs"]
mod atlas;
#[path = "../../../src/audio_rules.rs"]
#[allow(dead_code)]
mod audio_rules;
#[path = "../../../src/draw.rs"]
mod draw;
#[path = "../../../src/host_input.rs"]
mod host_input;
#[path = "../../../src/fonts.rs"]
#[allow(dead_code)]
mod fonts;
#[path = "../../../src/mesh.rs"]
#[allow(dead_code)]
mod mesh;
#[path = "../../../src/node.rs"]
mod node;
#[path = "../../../src/packed.rs"]
mod packed;
#[path = "../../../src/particles_gpu.rs"]
mod particles_gpu;
#[path = "../../../src/gpu.rs"]
#[allow(dead_code)]
mod gpu;
#[path = "../../../src/yaml_out.rs"]
mod yaml_out;
#[path = "../../../src/yaml_fns.rs"]
mod yaml_fns;
#[path = "../../../src/fs_check.rs"]
#[allow(dead_code)]
mod fs_check;
// Atlases, glTF JSON, PNGs and fonts are read through the engine's loader.
#[path = "../../../src/load.rs"]
mod load;
#[path = "../../../src/load_media.rs"]
mod load_media;
// The multiplayer protocol and its wire format, as on the desktop.
#[path = "../../../src/netcode.rs"]
#[allow(dead_code)]
mod netcode;
#[path = "../../../src/wire.rs"]
#[allow(dead_code)]
mod wire;

mod net;
#[path = "../../../src/version.rs"]
#[allow(dead_code)]
mod version;
// Its desktop half (cargo features) is the desktop's.
#[path = "../../../src/capabilities.rs"]
#[allow(dead_code, unexpected_cfgs)]
mod capabilities;
#[path = "../../../src/sources.rs"]
#[allow(dead_code)]
mod sources;
#[path = "../../../src/save_slot.rs"]
mod save_slot;
#[path = "../../../src/plugin_manifest.rs"]
mod plugin_manifest;
#[path = "../../../src/pack_exports.rs"]
#[allow(dead_code)]
mod pack_exports;
#[path = "../../../src/pack_override.rs"]
mod pack_override;

mod audio;
mod fs;
mod host;
// The http effect's checks; `Http` and `send` are the desktop's.
#[path = "../../../src/http.rs"]
#[allow(dead_code)]
mod engine_http;
mod http;
// The source effect's engine (#490): one set per game in engine.js.
#[path = "../../../src/plugin_sources.rs"]
mod engine_sources;
mod source;
mod render;
mod rules;
mod runtime;
#[cfg(any(feature = "spike-lua", feature = "spike-wasm"))]
mod guest_spike;
