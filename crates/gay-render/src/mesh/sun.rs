//! The sun's shadow maps: where each one looks (crates/gay-render/src/gpu/three.rs draws them).

use super::*;

/// The sun's shadow map (`light3d`'s `shadows: true` or `{size distance soft cascades}`):
/// `size` texels square, covering what the camera sees up to `distance` from it, with edges
/// blurred over `soft` texels. With `cascades` over 1, that many maps of `size`, each over
/// a slice of the view, the near ones thin and so sharper.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadows {
    pub size: u32,
    pub distance: f32,
    pub soft: f32,
    pub cascades: usize,
}

/// Most cascades a sun's shadows have: the size of the 3D shader's arrays.
pub const MAX_CASCADES: usize = 4;

impl Default for Shadows {
    fn default() -> Self {
        Shadows { size: 2048, distance: 40.0, soft: 1.5, cascades: 1 }
    }
}

impl Shadows {
    /// How far from `cam` the maps reach, in world units.
    pub fn reach(&self, cam: &Camera) -> f32 {
        cam.far.min(self.distance.max(cam.near * 2.0))
    }
}

/// One of the sun's shadow maps: its view from the sun.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SunView {
    /// World -> clip, depth 0..1.
    pub vp: Mat4,
    /// A texel's size in world units.
    pub texel: f32,
    /// The depth range in world units.
    pub range: f32,
}

/// The slices of `cam`'s view its sun's shadow maps cover, as (near, far) distances,
/// nearest first. Each far is mostly the one before times a fixed ratio, so a texel
/// covers about as much of the screen in every slice, eased toward equal steps so the
/// first isn't too thin.
fn cascade_slices(cam: &Camera, s: &Shadows) -> Vec<(f32, f32)> {
    let far = s.reach(cam);
    let n = s.cascades.clamp(1, MAX_CASCADES);
    // Cameras stand close to nothing: ratios count from a hundredth of the way.
    let from = cam.near.max(far * 0.01);
    let mut near = cam.near;
    (1..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let end = if i == n { far } else { 0.85 * from * (far / from).powf(t) + 0.15 * (from + (far - from) * t) };
            (std::mem::replace(&mut near, end), end)
        })
        .collect()
}

/// Where the sun's shadow maps look, nearest slice of the view first (`cascade_slices`):
/// each an orthographic view along `dir` holding the sphere round its slice (of `cam`'s
/// view, drawn at `aspect`), and everything up to `back` further toward the sun (what
/// casts shadows into it; as far for every slice as the last one needs, so a hill
/// shadows the near maps too). A view moves in whole texels, so shadow edges hold still
/// as the camera moves.
pub fn sun_shadow_views(cam: &Camera, aspect: f32, dir: [f32; 3], s: &Shadows) -> Vec<SunView> {
    let spheres: Vec<([f32; 3], f32)> = cascade_slices(cam, s).into_iter().map(|(near, far)| slice_sphere(cam, aspect, near, far)).collect();
    let back = spheres.last().map_or(0.0, |s| 2.0 * s.1 + 20.0);
    spheres.into_iter().map(|(centre, r)| sun_view(centre, r, back, dir, s.size)).collect()
}

/// The sphere round `cam`'s view between the distances `near` and `far`: its centre and radius.
fn slice_sphere(cam: &Camera, aspect: f32, near: f32, far: f32) -> ([f32; 3], f32) {
    let f = normalize(sub(cam.target, cam.pos));
    let mut side = normalize(cross(f, cam.up));
    if side == [0.0; 3] {
        side = normalize(cross(f, if f[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 0.0, 1.0] }));
    }
    let up = cross(side, f);
    let mut corners = Vec::with_capacity(8);
    for z in [near, far] {
        let hh = match cam.ortho {
            Some(h) => h / 2.0,
            None => z * (cam.fov.to_radians() / 2.0).tan(),
        };
        let hw = hh * aspect;
        for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let p = (0..3).map(|i| cam.pos[i] + f[i] * z + side[i] * hw * a + up[i] * hh * b).collect::<Vec<f32>>();
            corners.push([p[0], p[1], p[2]]);
        }
    }
    let n = corners.len() as f32;
    let centre = (0..3).map(|i| corners.iter().map(|c| c[i]).sum::<f32>() / n).collect::<Vec<f32>>();
    let centre = [centre[0], centre[1], centre[2]];
    let r = corners.iter().map(|c| dot(sub(*c, centre), sub(*c, centre)).sqrt()).fold(0.0f32, f32::max);
    // A sixteenth of a unit at a time, so the map's scale holds still too.
    (centre, ((r * 16.0).ceil() / 16.0).max(0.25))
}

/// The view along `dir` of the sphere at `centre` of radius `r` and what is up to `back`
/// in front of it, `size` texels square.
fn sun_view(centre: [f32; 3], r: f32, back: f32, dir: [f32; 3], size: u32) -> SunView {
    let l_up = if dir[1].abs() > 0.99 { [0.0, 0.0, 1.0] } else { [0.0, 1.0, 0.0] };
    let view = look_at([0.0; 3], dir, l_up);
    let c = transform_point(&view, centre);
    let texel = 2.0 * r / size.max(1) as f32;
    let (cx, cy) = ((c[0] / texel).round() * texel, (c[1] / texel).round() * texel);
    // View space looks down -z: depth -z, from the sphere's near side less `back` to its far side.
    let (near, far) = (-c[2] - r - back, -c[2] + r);
    let range = far - near;
    let mut proj = IDENTITY;
    proj[0] = 1.0 / r;
    proj[5] = 1.0 / r;
    proj[10] = -1.0 / range;
    proj[12] = -cx / r;
    proj[13] = -cy / r;
    proj[14] = -near / range;
    SunView { vp: mul(&proj, &view), texel, range }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sun's shadow view holds what the camera sees up to `distance` (in its x, y
    /// and depth range), and moves in whole texels as the camera moves.
    #[test]
    fn sun_shadow_view_holds_the_view_and_snaps() {
        let cam = Camera { pos: [0.0, 5.0, 10.0], target: [0.0, 0.0, 0.0], ..Default::default() };
        let sh = Shadows { size: 1024, distance: 20.0, soft: 1.0, cascades: 1 };
        let one = |cam: &Camera| sun_shadow_views(cam, 16.0 / 9.0, normalize([-0.5, -1.0, -0.3]), &sh)[0];
        let SunView { vp: m, texel, range } = one(&cam);
        assert!(texel > 0.0 && range > 0.0);
        for p in [[0.0, 0.0, 0.0], [3.0, 0.0, 2.0], [-4.0, 1.0, -3.0], [0.0, 4.9, 9.5]] {
            let q = transform_point(&m, p);
            assert!(q[0].abs() < 1.0 && q[1].abs() < 1.0 && q[2] > 0.0 && q[2] < 1.0, "{p:?} -> {q:?}");
        }
        // Something high above, toward the sun, still lands in the depth range.
        let q = transform_point(&m, [0.0, 15.0, 0.0]);
        assert!(q[2] > 0.0 && q[2] < 1.0, "a caster above: {q:?}");
        // Moving the camera a hair sideways moves the map by whole texels (or not at all).
        let moved = Camera { pos: [0.013, 5.0, 10.0], target: [0.013, 0.0, 0.0], ..cam.clone() };
        let SunView { vp: m2, texel: texel2, .. } = one(&moved);
        assert_eq!(texel, texel2);
        let shift = (transform_point(&m2, [0.0; 3])[0] - transform_point(&m, [0.0; 3])[0]) * sh.size as f32 / 2.0;
        assert!((shift - shift.round()).abs() < 1e-2, "moved {shift} texels");
    }

    /// Cascades cut the view up to `distance` into slices with no gap, each held whole by
    /// its own map, the first the sharpest; a caster high up reaches every map.
    #[test]
    fn sun_shadow_cascades_cover_the_view() {
        let cam = Camera { pos: [0.0, 2.0, 0.0], target: [0.0, 2.0, -1.0], far: 1000.0, ..Default::default() };
        for cascades in 1..=MAX_CASCADES {
            let sh = Shadows { size: 1024, distance: 400.0, soft: 1.0, cascades };
            let slices = cascade_slices(&cam, &sh);
            assert_eq!((slices.len(), slices[0].0, slices[cascades - 1].1), (cascades, cam.near, 400.0));
            assert!(slices.windows(2).all(|w| w[0].1 == w[1].0 && w[0].0 < w[0].1), "{slices:?}");
            let views = sun_shadow_views(&cam, 16.0 / 9.0, normalize([-0.5, -0.6, -0.3]), &sh);
            assert!(views.windows(2).all(|w| w[0].texel < w[1].texel), "sharper near the camera");
            for (view, (near, far)) in views.iter().zip(&slices) {
                for t in [0.0, 0.5, 1.0] {
                    let z = near + (far - near) * t;
                    let q = transform_point(&view.vp, [z * 0.5, 2.0, -z]);
                    assert!(q[0].abs() <= 1.0 && q[1].abs() <= 1.0 && q[2] > 0.0 && q[2] < 1.0, "{z}: {q:?}");
                }
                // A hilltop 150 toward the sun from the camera.
                let q = transform_point(&view.vp, [75.0, 92.0, 45.0]);
                assert!(q[2] > 0.0 && q[2] < 1.0, "a far caster: {q:?}");
            }
        }
        let first = cascade_slices(&cam, &Shadows { distance: 400.0, cascades: 3, ..Default::default() })[0].1;
        assert!(first > 30.0 && first < 45.0, "{first}");
    }
}
