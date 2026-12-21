//! `camera3d`'s `clip: [nx ny nz d]` (`Camera::clip`): only what is on the plane's front
//! side (nx x + ny y + nz z + d >= 0, world units) is drawn. A view through a portal cuts
//! at the far portal's plane, so what stands between that camera and the portal doesn't
//! cover it. Here: parsing it, and leaving out what is wholly behind it.

use super::{transform_point, Mat4};
use crate::node::{fixed, Node};

/// `clip: [nx ny nz d]` (nil: none), the normal made unit length.
pub(super) fn parse<'a, N: Node<'a>>(v: Option<N>) -> Result<Option<[f32; 4]>, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else { return Ok(None) };
    let bad = || format!("camera3d clip needs [nx ny nz d] (a plane; what is on its normal's side shows), not {}", v.to_json());
    let [x, y, z, d] = fixed::<N, 4>(Some(v)).ok_or_else(bad)?;
    let len = (x * x + y * y + z * z).sqrt();
    if !(len > 1e-6 && len.is_finite() && d.is_finite()) {
        return Err(bad());
    }
    Ok(Some([x / len, y / len, z / len, d / len]))
}

/// Is the box `lo`..`hi`, placed by `model`, wholly on the cut side of a
/// `clip` plane (kept where nx x + ny y + nz z + d >= 0)?
pub fn behind_clip(model: &Mat4, lo: [f32; 3], hi: [f32; 3], plane: [f32; 4]) -> bool {
    (0..8).all(|k| {
        let p = transform_point(model, [if k & 1 == 0 { lo[0] } else { hi[0] }, if k & 2 == 0 { lo[1] } else { hi[1] }, if k & 4 == 0 { lo[2] } else { hi[2] }]);
        plane[0] * p[0] + plane[1] * p[1] + plane[2] * p[2] + plane[3] < 0.0
    })
}
