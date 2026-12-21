//! The renderer's tests that open a game. The renderer itself is crates/gay-render,
//! named `gay_render::gpu`, `gay_render::draw` and so on; the system font lookup is
//! `gay_desktop::sysfont`.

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
