//! What a `camera3d` shows behind and between its meshes: the sky and fog
//! (re-exported from crates/gay-render/src/mesh.rs).

/// A `camera3d` command's `sky`: what shows where no mesh covers the 3D
/// view. A gradient from `bottom` through `horizon` to `top` (linear RGB),
/// or an equirectangular `image` (a texture id) turned `turn` radians
/// around the y axis. Fog without a colour fades into it, and `light3d`'s
/// `ambient: sky` takes its light from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sky {
    pub top: [f32; 3],
    pub horizon: [f32; 3],
    pub bottom: [f32; 3],
    pub image: Option<u32>,
    pub turn: f32,
}

/// Linear fog by distance from the camera: none up to `near`, all `color`
/// (linear RGB) from `far` on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fog {
    pub color: [f32; 3],
    pub near: f32,
    pub far: f32,
    /// Fade into the camera's sky (the sky's colour behind each pixel) in
    /// place of `color`.
    pub sky: bool,
}
