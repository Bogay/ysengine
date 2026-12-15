//! GAY Engine in the browser, as one wasm module (web/wasm.js loads it):
//!
//! - [`runtime`]: the YS runtime (gay-ys-front + ysc through crates/gay-ys-host), one
//!   `YsInstance` per game;
//! - [`render`]: the engine's wgpu renderer, src/render/draw/ and src/render/gpu/
//!   compiled unchanged, with the helpers the page needs from src/ (font
//!   metrics, packed views);
//! - [`fs`]: what `fs` effects decide (src/data/fs_check.rs) and the YAML
//!   writer; web/fs.js only stores the files;
//! - [`host`]: hosted games' viewports and input routing (src/render/draw/,
//!   src/host_input.rs) for web/host.js;
//! - [`rules`]: versions, formats, `requires:`, joined sources and their
//!   errors, save slots;
//! - [`http`]: the checks and answers of `http` effects (web/http.js sends
//!   them with fetch);
//! - [`audio`]: the rules of the sound and music effects (src/desktop/audio_rules.rs),
//!   which web/audio.js plays with Web Audio;
//! - [`net`]: the multiplayer protocol (src/network/netcode.rs) for web/net.js.
//!
//! The engine's own modules below are compiled from src/ as they are, so
//! the browser runs the same code as the desktop. Physics (web/physics)
//! stays a module of its own, loaded only by games that use it.

#[path = "../../../src/render/atlas.rs"]
mod atlas;
#[path = "../../../src/desktop/audio_rules.rs"]
#[allow(dead_code)]
mod audio_rules;
#[path = "../../../src/render/draw/mod.rs"]
mod draw;
#[path = "../../../src/host_input.rs"]
mod host_input;
#[path = "../../../src/render/fonts.rs"]
#[allow(dead_code)]
mod fonts;
#[path = "../../../src/render/mesh.rs"]
#[allow(dead_code)]
mod mesh;
#[path = "../../../src/render/node.rs"]
mod node;
#[path = "../../../src/render/packed.rs"]
mod packed;
#[path = "../../../src/render/particles_gpu.rs"]
mod particles_gpu;
#[path = "../../../src/render/gpu/mod.rs"]
#[allow(dead_code)]
mod gpu;
#[path = "../../../src/data/yaml_out.rs"]
mod yaml_out;
#[path = "../../../src/data/yaml_fns.rs"]
mod yaml_fns;
#[path = "../../../src/data/fs_check.rs"]
#[allow(dead_code)]
mod fs_check;
// Atlases, glTF JSON, PNGs and fonts are read through the engine's loader.
#[path = "../../../src/data/load.rs"]
mod load;
#[path = "../../../src/data/load_media.rs"]
mod load_media;
// Zips and tarballs the studio opens (web/studio.js), read as `gay pkg` reads packages.
#[path = "../../../src/data/load_archive.rs"]
mod load_archive;
// The multiplayer protocol and its wire format, as on the desktop.
#[path = "../../../src/network/netcode.rs"]
#[allow(dead_code)]
mod netcode;
#[path = "../../../src/network/wire.rs"]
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
#[path = "../../../src/data/save_slot.rs"]
mod save_slot;
#[path = "../../../src/packages/plugin_manifest.rs"]
mod plugin_manifest;
#[path = "../../../src/packages/pack_exports.rs"]
#[allow(dead_code)]
mod pack_exports;
#[path = "../../../src/packages/pack_override.rs"]
mod pack_override;
// Asset packs a game loads while it runs (http "as" "pack"): checked as
// on the desktop, their files handed to the page (http.rs httpPack).
#[path = "../../../src/packages/package.rs"]
#[allow(dead_code)]
mod package;
#[path = "../../../src/packages/pack_check.rs"]
mod pack_check;

mod audio;
mod fs;
mod host;
// The http effect's checks; `Http` and `send` are the desktop's.
#[path = "../../../src/http.rs"]
#[allow(dead_code)]
mod engine_http;
mod http;
// The source effect's engine (#490): one set per game in engine.js.
#[path = "../../../src/packages/plugin_sources.rs"]
mod engine_sources;
mod source;
mod render;
mod rules;
mod runtime;

/// The files of a zip, `.gay` or `.tgz` (src/data/load_archive.rs, with its caps
/// and path checks): an array of `[path, Uint8Array]`, or an `Error` thrown.
#[wasm_bindgen::prelude::wasm_bindgen(js_name = unpackArchive)]
pub fn unpack_archive(bytes: &[u8]) -> Result<js_sys::Array, wasm_bindgen::JsValue> {
    let files = load::load::<load_archive::Files>(bytes).map_err(|e| wasm_bindgen::JsValue::from(js_sys::Error::new(&e.0)))?;
    let out = js_sys::Array::new();
    for (path, data) in files.0 {
        out.push(&js_sys::Array::of2(&wasm_bindgen::JsValue::from_str(&path), &js_sys::Uint8Array::from(&data[..])));
    }
    Ok(out)
}
