//! The engine's side of drawing: the system font lookup, the view tree (YS
//! values to draw commands), and the renderer's tests that open a game. The
//! renderer itself is crates/gay-render; the crate root re-exports its modules,
//! so the rest of the engine names them `crate::gpu`, `crate::draw` as before.

pub(crate) use gay_desktop::sysfont;
#[cfg(test)]
mod gpu_tests;
#[cfg(test)]
mod gpu_tests_3d;
#[cfg(test)]
mod gpu_tests_alpha;
#[cfg(test)]
mod particles_gpu_tests;
#[cfg(all(test, feature = "video"))]
mod video_tests;
