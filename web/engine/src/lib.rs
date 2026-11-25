//! GAY Engine in the browser, as one wasm module (web/wasm.js loads it):
//!
//! - [`runtime`]: the YS runtime (ys-front + ysc through crates/ysc-host), one
//!   `YsInstance` per game;
//! - [`render`]: the engine's wgpu renderer, src/draw.rs and src/gpu.rs
//!   compiled unchanged;
//! - [`particles`]: the particle evaluator for the Canvas 2D renderer;
//! - [`net`]: the multiplayer protocol (src/netcode.rs) for web/net.js.
//!
//! The engine's own modules below are compiled from src/ as they are, so
//! the browser runs the same code as the desktop. Physics (web/physics)
//! stays a module of its own, loaded only by games that use it.

#[path = "../../../src/atlas.rs"]
mod atlas;
#[path = "../../../src/draw.rs"]
mod draw;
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
#[path = "../../../src/gpu.rs"]
#[allow(dead_code)]
mod gpu;
#[path = "../../../src/yaml_out.rs"]
mod yaml_out;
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
mod particles;
mod render;
mod runtime;
