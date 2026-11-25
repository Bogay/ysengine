//! GAY Engine in the browser, as one wasm module (web/wasm.js loads it):
//!
//! - [`runtime`]: the YS runtime (ys-front + ysc through crates/ysc-host), one
//!   `YsInstance` per game;
//! - [`render`]: the engine's wgpu renderer, src/draw.rs and src/gpu.rs
//!   compiled unchanged;
//! - [`particles`]: the particle evaluator for the Canvas 2D renderer;
//! - [`audio`]: the rules of the sound and music effects (src/audio_rules.rs),
//!   which web/audio.js plays with Web Audio.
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

mod audio;
mod particles;
mod render;
mod runtime;
