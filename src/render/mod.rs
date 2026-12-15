//! Drawing: the wgpu renderer, draw commands, meshes, fonts, atlases and the view tree.
//!
//! The crate root re-exports each module here, so the rest of the engine names them
//! `crate::<module>` as before; other crates include some of these files with `#[path]`.

pub(crate) mod atlas;
pub(crate) mod fonts;
pub(crate) mod sysfont;
pub(crate) mod gpu;
pub(crate) mod draw;
pub(crate) mod mesh;
pub(crate) mod particles_gpu;
pub(crate) mod node;
#[cfg(test)]
pub(crate) mod packed;
pub(crate) mod view;
