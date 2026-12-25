//! GAY Engine's renderer: draw commands to wgpu (`gpu`, WGSL in
//! gpu/shaders/), the draw command builder (`draw`), meshes and rigs, fonts,
//! texture atlases, GPU particles, packed views and hosted games' viewports
//! (`host_input`). The desktop engine and the browser's module (web/engine)
//! both draw with it; it reads files through the platform, never itself.
//!
//! The tests that open a game (most of the renderer's) live in the engine,
//! crates/gay/src/render/.

// Outside input is parsed by gay-formats; netcode has the input edges.
use gay_formats::{load, load_media, netcode};

pub mod atlas;
pub mod draw;
pub mod fonts;
pub mod shaping;
pub mod gpu;
pub mod host_input;
pub mod lamps;
pub mod mesh;
pub mod node;
pub mod packed;
pub mod particles_gpu;
