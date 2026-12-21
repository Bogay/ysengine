//! GAY Engine's `video` plugin (#908): AV1 video in WebM, for the engine's
//! `video` effect (crates/gay-core/src/videos.rs, docs/video.md).
//!
//! It has no functions, only a maker of pictures
//! ([`gay_plugin::picture::PictureBackend`]): the engine opens each video a
//! game plays with it and asks it, before each frame, for the picture at
//! the video's time on the game's clock. Each open video decodes on a
//! thread of its own (rav1d, through gay-formats' loader), a few pictures
//! ahead of the time last asked for, and jumps to the keyframe before a
//! time behind it or far ahead of it.
//!
//! Off by default: build with `--features video`. The browser plays videos
//! with its own `<video>` element instead (web/video.js): there the plugin
//! only answers `requires: [video]`.

#[cfg(not(target_arch = "wasm32"))]
mod player;

use gay_plugin::NativePlugin;
use gay_plugin::picture::PictureBackend;

pub struct Video;

impl NativePlugin for Video {
    fn name(&self) -> &'static str {
        "video"
    }

    fn description(&self) -> &'static str {
        "plays AV1 video in WebM for the video effect"
    }

    fn functions(&self) -> &'static [gay_plugin::NativeFunction] {
        &[]
    }

    fn version(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_VERSION"))
    }

    fn license(&self) -> Option<&'static str> {
        Some(env!("CARGO_PKG_LICENSE"))
    }

    fn notice(&self) -> Option<&'static str> {
        Some(include_str!("../NOTICE"))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn pictures(&self) -> Option<Box<dyn PictureBackend>> {
        Some(Box::new(player::Player::default()))
    }

    /// In the browser the page draws the frames (web/video.js), not the plugin.
    #[cfg(target_arch = "wasm32")]
    fn pictures(&self) -> Option<Box<dyn PictureBackend>> {
        None
    }
}
