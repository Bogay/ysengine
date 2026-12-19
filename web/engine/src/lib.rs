//! GAY Engine in the browser, as one wasm module (web/wasm.js loads it):
//!
//! - [`runtime`]: the YS runtime (gay-ys-front + ysc through crates/gay-ys-host), one
//!   `YsInstance` per game;
//! - [`render`]: the engine's wgpu renderer (crates/gay-render), with the
//!   helpers the page needs (font metrics, packed views);
//! - [`fs`]: what `fs` effects decide (crates/gay/src/data/fs_check.rs) and the YAML
//!   writer; web/fs.js only stores the files;
//! - [`host`]: hosted games' viewports and input routing (crates/gay-render/src/draw/,
//!   crates/gay-render/src/host_input.rs) for web/host.js;
//! - [`rules`]: versions, formats, `requires:`, joined sources and their
//!   errors, save slots;
//! - [`http`]: the checks and answers of `http` effects (web/http.js sends
//!   them with fetch);
//! - [`audio`]: the rules of the sound and music effects (crates/gay-formats/src/audio_rules.rs),
//!   which web/audio.js plays with Web Audio;
//! - [`net`]: the multiplayer protocol (crates/gay-formats/src/netcode.rs) for web/net.js;
//! - [`profiling`]: each tick's times, the memory profiler and the profile
//!   files (crates/gay-ys-host), for engine.js and the studio's panels.
//!
//! The engine's own code: the gay-formats and gay-render crates, and a few
//! files still compiled from src/ as they are, so the browser runs the same
//! code as the desktop. Physics (web/physics)
//! stays a module of its own, loaded only by games that use it.

use gay_formats::audio_rules;
use gay_render::draw;
use gay_render::host_input;
use gay_render::fonts;
use gay_render::node;
use gay_render::packed;
use gay_render::gpu;
use gay_formats::yaml_out;
#[path = "../../../crates/gay/src/data/yaml_fns.rs"]
mod yaml_fns;
#[path = "../../../crates/gay/src/data/fs_check.rs"]
#[allow(dead_code)]
mod fs_check;
// Atlases, glTF JSON, PNGs and fonts are read through the engine's loader.
use gay_formats::load;
use gay_formats::load_media;
// Zips and tarballs the studio opens (web/studio.js), read as `gay pkg` reads packages.
use gay_formats::load_archive;
// The multiplayer protocol and its wire format, as on the desktop.
use gay_formats::netcode;
use gay_formats::wire;

mod net;
use gay_formats::version;
// Its desktop half (cargo features) is the desktop's.
#[path = "../../../crates/gay/src/capabilities.rs"]
#[allow(dead_code, unexpected_cfgs)]
mod capabilities;
use gay_formats::sources;
use gay_formats::save_slot;
use gay_formats::plugin_manifest;
use gay_formats::pack_exports;
#[path = "../../../crates/gay/src/packages/pack_override.rs"]
mod pack_override;
// Asset packs a game loads while it runs (http "as" "pack"): checked as
// on the desktop, their files handed to the page (http.rs httpPack).
use gay_formats::package;
#[path = "../../../crates/gay/src/packages/pack_check.rs"]
mod pack_check;

mod audio;
mod fs;
mod host;
// The http effect's checks; `Http` and `send` are the desktop's.
#[path = "../../../crates/gay/src/http.rs"]
#[allow(dead_code)]
mod engine_http;
mod http;
// The source effect's engine (#490): one set per game in engine.js.
#[path = "../../../crates/gay/src/packages/plugin_sources.rs"]
mod engine_sources;
mod source;
mod profiling;
mod render;
mod rules;
mod runtime;

/// The files of a zip, `.gay` or `.tgz` (crates/gay-formats/src/load_archive.rs, with its caps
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
