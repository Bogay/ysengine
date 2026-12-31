//! Leaving out what a view can't show: a mesh's bounding box, placed in the world once
//! (`Placed`), against the view volume of the camera and of each of the sun's shadow maps
//! (`Volume`).

use super::{mul, transform_point, Mat4};

/// How far outside a plane counts as outside, against rounding in the GPU's own clipping:
/// this much of the numbers that went into the distance.
const MARGIN: f32 = 1e-5;

/// A box `lo`..`hi` of a mesh where its model matrix puts it: tested against several
/// `Volume`s without placing it again.
pub struct Placed<'a> {
    model: &'a Mat4,
    lo: [f32; 3],
    hi: [f32; 3],
    /// Its centre in the world.
    pub centre: [f32; 3],
    /// From the centre to the middle of three of its faces.
    half: [[f32; 3]; 3],
    /// How far from the world's origin it reaches along each axis, at most.
    reach: [f32; 3],
    /// The model matrix has a perspective part (one written by hand): the box is no
    /// box in the world, and its corners are tested one by one.
    bent: bool,
}

impl<'a> Placed<'a> {
    #[inline]
    pub fn new(model: &'a Mat4, lo: [f32; 3], hi: [f32; 3]) -> Placed<'a> {
        let centre = transform_point(model, [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, (lo[2] + hi[2]) / 2.0]);
        let mut half = [[0.0; 3]; 3];
        let mut reach = [0.0; 3];
        for r in 0..3 {
            for k in 0..3 {
                half[k][r] = model[k * 4 + r] * ((hi[k] - lo[k]) / 2.0);
            }
            reach[r] = centre[r].abs() + half[0][r].abs() + half[1][r].abs() + half[2][r].abs();
        }
        Placed { model, lo, hi, centre, half, reach, bent: [model[3], model[7], model[11], model[15]] != [0.0, 0.0, 0.0, 1.0] }
    }
}

/// One number for each of a volume's planes: left, right, bottom, top, near, far, and two
/// that never leave anything out, so that all of them are worked out four at a time.
type Planes = [f32; 8];

/// What a view-projection matrix shows of the world.
pub struct Volume {
    vp: Mat4,
    /// The planes, coordinate by coordinate: x y z times the first three plus the last is
    /// 0 or more on the side that shows.
    planes: [Planes; 4],
    /// The sizes of the matrix's numbers, summed over its rows (for `MARGIN`).
    size: [f32; 4],
}

impl Volume {
    pub fn new(vp: &Mat4) -> Volume {
        let of = |c: usize| {
            let [x, y, z, w] = [vp[c * 4], vp[c * 4 + 1], vp[c * 4 + 2], vp[c * 4 + 3]];
            ([w + x, w - x, w + y, w - y, z, w - z, 0.0, 0.0], x.abs() + y.abs() + z.abs() + w.abs())
        };
        let columns = [of(0), of(1), of(2), of(3)];
        Volume { vp: *vp, planes: columns.map(|c| c.0), size: columns.map(|c| c.1) }
    }

    /// Is the box wholly outside, so that nothing of it can reach the screen? Conservative:
    /// a box that crosses a corner of the volume may be kept, never one that shows dropped.
    #[inline]
    pub fn misses(&self, b: &Placed) -> bool {
        if b.bent {
            return corners_outside(&mul(&self.vp, b.model), b.lo, b.hi);
        }
        let [x, y, z, w] = &self.planes;
        // How far inside each plane the box's innermost corner is.
        let mut inside = [0.0; 8];
        for i in 0..8 {
            let along = |v: &[f32; 3]| x[i] * v[0] + y[i] * v[1] + z[i] * v[2];
            inside[i] = along(&b.centre) + w[i] + along(&b.half[0]).abs() + along(&b.half[1]).abs() + along(&b.half[2]).abs();
        }
        let margin = -MARGIN * (self.size[0] * b.reach[0] + self.size[1] * b.reach[1] + self.size[2] * b.reach[2] + self.size[3]);
        // NaN (a broken matrix) is not below, so it counts as inside.
        inside.iter().fold(false, |out, d| out | (*d < margin))
    }
}

/// `Volume::misses` for any matrix `m` (a view-projection times a model matrix): all
/// eight corners of `lo`..`hi` lie outside one plane.
fn corners_outside(m: &Mat4, lo: [f32; 3], hi: [f32; 3]) -> bool {
    // Bit k of `out` stays set while every corner is outside plane k.
    let mut out = 0b11_1111u8;
    for k in 0..8 {
        let p = [if k & 1 == 0 { lo[0] } else { hi[0] }, if k & 2 == 0 { lo[1] } else { hi[1] }, if k & 4 == 0 { lo[2] } else { hi[2] }];
        let c = |r: usize| m[r] * p[0] + m[4 + r] * p[1] + m[8 + r] * p[2] + m[12 + r];
        let (x, y, z, w) = (c(0), c(1), c(2), c(3));
        let eps = MARGIN * (x.abs() + y.abs() + z.abs() + w.abs());
        let planes = [w + x, w - x, w + y, w - y, z, w - z];
        let mut here = 0u8;
        for (i, v) in planes.iter().enumerate() {
            if *v < -eps {
                here |= 1 << i;
            }
        }
        out &= here;
        if out == 0 {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::{compose, euler_matrix, Camera};

    /// Numbers from 0 to 1, the same every run.
    fn rng() -> impl FnMut() -> f32 {
        let mut s = 7u32;
        move || {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (s >> 8) as f32 / (1 << 24) as f32
        }
    }

    #[test]
    fn a_volume_leaves_out_the_boxes_whose_corners_are_all_outside() {
        let mut r = rng();
        let (mut both, mut kept) = (0, 0);
        for ortho in [None, Some(12.0)] {
            let cam = Camera { pos: [30.0, 9.0, -40.0], target: [28.0, 4.0, 0.0], far: 60.0, ortho, ..Default::default() };
            let vp = cam.view_proj(1.6);
            let volume = Volume::new(&vp);
            for _ in 0..20_000 {
                let mut v = |k: f32| [0; 3].map(|_| (r() - 0.5) * k);
                let (at, turn, size, a, b) = (v(160.0), v(6.0), v(9.0), v(2.0), v(2.0));
                let model = compose(at, &euler_matrix(turn), size);
                let (lo, hi) = ([0, 1, 2].map(|k| a[k].min(b[k])), [0, 1, 2].map(|k| a[k].max(b[k])));
                let old = corners_outside(&mul(&vp, &model), lo, hi);
                let new = volume.misses(&Placed::new(&model, lo, hi));
                assert!(old || !new, "a box that shows was left out: {model:?} {lo:?} {hi:?}");
                both += (old && new) as u32;
                kept += (old && !new) as u32;
            }
        }
        assert!(both > 20_000 && kept < 20, "{both} left out, {kept} kept though outside");
    }

    #[test]
    fn a_broken_or_bent_matrix_is_still_drawn() {
        let volume = Volume::new(&Camera::default().view_proj(1.0));
        let (lo, hi) = ([-0.5; 3], [0.5; 3]);
        assert!(!volume.misses(&Placed::new(&[f32::NAN; 16], lo, hi)));
        // Divides by 100: a box far to the right ends up in the middle.
        let mut m = crate::mesh::IDENTITY;
        (m[12], m[15]) = (30.0, 100.0);
        assert!(!volume.misses(&Placed::new(&m, lo, hi)));
        m[15] = 1.0;
        assert!(volume.misses(&Placed::new(&m, lo, hi)));
    }
}
