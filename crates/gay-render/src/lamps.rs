//! The lamps of a 3D scene: `light3d` commands with a `pos`, point lights and
//! spot lights. The sun is `mesh::Light`.

use crate::mesh::{Mat4, dot, normalize, sub, transform_point};
use crate::node::{Node, fixed};

/// Most point and spot lights one 3D scene uses in a frame: the size of the 3D
/// shader's light array, and the bits of a tile (`Lit::tiles`). More are fine;
/// of those that light something in the picture, the nearest to the camera
/// are used (`lit`).
pub const MAX_POINT_LIGHTS: usize = 64;

/// A `light3d` command with `pos`: a point light, in world space (after
/// any 3D groups), with its colour in linear RGB times `energy`. It lights
/// `color * (1 - d / range)^2` at distance `d`, nothing past `range`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointLight {
    pub pos: [f32; 3],
    pub color: [f32; 3],
    pub range: f32,
    /// With `cone`: it lights only what is inside.
    pub spot: Option<Spot>,
}

/// A spot light's cone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    /// The way the light travels (normalized, after any 3D groups).
    pub dir: [f32; 3],
    /// The cosine of half the cone's width: past it, no light.
    pub outer: f32,
    /// The cosine of the angle up to which the light is full, above `outer`.
    pub inner: f32,
}

impl PointLight {
    /// The light as the 3D shader takes it (`PointLight` in common-3d.wgsl).
    pub fn floats(&self) -> [f32; LIGHT_FLOATS] {
        let ([x, y, z], [r, g, b]) = (self.pos, self.color);
        // Without a cone, `(cosine + 2) * 1` is never under 1: lit all round.
        let ([dx, dy, dz], outer, scale) = self.spot.map_or(([0.0; 3], -2.0, 1.0), |s| (s.dir, s.outer, 1.0 / (s.inner - s.outer)));
        [x, y, z, self.range, r, g, b, scale, dx, dy, dz, outer]
    }
}

/// Floats of one light in the 3D shader's uniforms.
pub const LIGHT_FLOATS: usize = 12;

/// A spot light's cone from its command: `light3d: [dx dy dz]` (the way it
/// shines, straight down without one), `cone` (its whole width in radians,
/// 0.8 without one when there is a direction; 0 or a full circle is a point
/// light) and `soft` (0 to 1, how much of it fades out toward the edge).
/// `group` is the 3D group around it, which turns it.
pub(crate) fn spot<'v, N: Node<'v>>(cmd: N, group: Option<&Mat4>) -> Result<Option<Spot>, String> {
    let dir = cmd.get("light3d").and_then(|d| fixed::<N, 3>(Some(d)));
    let number = |k: &str, d: f64, max: f64| match cmd.get(k) {
        None => Ok(d),
        Some(v) => match v.as_f64() {
            Some(x) if (0.0..=max).contains(&x) => Ok(x),
            _ => Err(format!("light3d {k} needs a number from 0 to {max:.4}, not {}", v.to_json())),
        },
    };
    let half = (number("cone", if dir.is_some() { 0.8 } else { 0.0 }, std::f64::consts::TAU)? / 2.0) as f32;
    let soft = number("soft", 0.2, 1.0)? as f32;
    if half <= 0.0 || half >= std::f32::consts::PI {
        return Ok(None);
    }
    let dir = dir.unwrap_or([0.0, -1.0, 0.0]);
    if dir == [0.0; 3] {
        return Err("light3d needs a direction [x y z] that isn't 0".into());
    }
    let dir = group.map_or(dir, |g| sub(transform_point(g, dir), transform_point(g, [0.0; 3])));
    let outer = half.cos();
    Ok(Some(Spot { dir: normalize(dir), outer, inner: (half * (1.0 - soft)).cos().max(outer + 1e-4) }))
}

impl PointLight {
    /// A sphere around everywhere it lights: (centre, radius). A narrow
    /// cone's is smaller than its range.
    fn reach(&self) -> ([f32; 3], f32) {
        let Some(s) = self.spot.filter(|s| s.outer > 0.0) else { return (self.pos, self.range) };
        // Under a quarter turn from the middle to the edge, the sphere through
        // the light and the cone's rim; else the one with the rim around it.
        let (ahead, r) = if s.outer > std::f32::consts::FRAC_1_SQRT_2 {
            let r = self.range / (2.0 * s.outer);
            (r, r)
        } else {
            (self.range * s.outer, self.range * (1.0 - s.outer * s.outer).sqrt())
        };
        (std::array::from_fn(|i| self.pos[i] + s.dir[i] * ahead), r)
    }
}

/// The picture's tiles, across and down: the 3D shader looks up which lights
/// reach a pixel's tile and works out only those.
pub const TILES: [usize; 2] = [16, 8];

/// The lights one frame of a scene uses, as the 3D shader takes them.
pub struct Lit {
    /// The lights, nearest the camera first.
    pub lights: Vec<PointLight>,
    /// For each tile, row by row from the top left: bit `k` for `lights[k]`,
    /// the low 32 bits first.
    pub tiles: [[u32; 2]; TILES[0] * TILES[1]],
}

/// The lights of `lights` that reach something in the picture, for a camera at
/// `eye` with the view-projection `vp`: the `MAX_POINT_LIGHTS` nearest the
/// camera, nearest first (lights at the same distance keep their command
/// order), and which tiles each may light.
pub fn lit(lights: &[PointLight], eye: [f32; 3], vp: &Mat4) -> Lit {
    let dist = |l: &PointLight| {
        let d = sub(l.pos, eye);
        dot(d, d)
    };
    let mut seen: Vec<(PointLight, [u32; 2])> = lights.iter().filter_map(|l| Some((*l, tile_span(l, vp)?))).collect();
    // Stable, so ties go by command order.
    seen.sort_by(|a, b| dist(&a.0).total_cmp(&dist(&b.0)));
    seen.truncate(MAX_POINT_LIGHTS);
    let mut tiles = [[0; 2]; TILES[0] * TILES[1]];
    for (k, (_, [cols, rows])) in seen.iter().enumerate() {
        for (at, tile) in tiles.iter_mut().enumerate() {
            if cols >> (at % TILES[0]) & rows >> (at / TILES[0]) & 1 == 1 {
                tile[k / 32] |= 1 << (k % 32);
            }
        }
    }
    Lit { lights: seen.into_iter().map(|s| s.0).collect(), tiles }
}

/// The columns and rows of tiles a light may reach, as bits; None when it
/// reaches nothing in the picture. A tile's sides are planes through the
/// camera, and the light reaches past one unless its whole sphere is behind it.
fn tile_span(l: &PointLight, vp: &Mat4) -> Option<[u32; 2]> {
    let (c, r) = l.reach();
    // A little more than its reach, for rounding.
    let r = r * 1.002 + 1e-4;
    let row = |i: usize| [vp[i], vp[4 + i], vp[8 + i], vp[12 + i]];
    let (x, y, w) = (row(0), row(1), row(3));
    // Is any of the sphere where `p` (a plane: a x + b y + c z + d) is above 0?
    let past = |p: [f32; 4]| dot([p[0], p[1], p[2]], c) + p[3] >= -r * dot([p[0], p[1], p[2]], [p[0], p[1], p[2]]).sqrt();
    if !past(w) {
        return None;
    }
    let span = |axis: [f32; 4], n: usize| {
        let edge = |i: usize| i as f32 * 2.0 / n as f32 - 1.0;
        let side = |at: f32, way: f32| past(std::array::from_fn(|k| (axis[k] - at * w[k]) * way));
        (0..n).filter(|&i| side(edge(i), 1.0) && side(edge(i + 1), -1.0)).fold(0, |bits, i| bits | 1 << i)
    };
    // Clip space's y goes up, the tiles' rows down.
    let span = [span(x, TILES[0]), span(y.map(|v| -v), TILES[1])];
    (span[0] != 0 && span[1] != 0).then_some(span)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Camera;

    fn lamp(pos: [f32; 3], range: f32) -> PointLight {
        PointLight { pos, color: [1.0; 3], range, spot: None }
    }

    /// Past MAX_POINT_LIGHTS, the nearest to the camera, ties in command
    /// order; lights that reach nothing in the picture don't count.
    #[test]
    fn the_nearest_in_the_picture() {
        let cam = Camera { pos: [0.0; 3], target: [0.0, 0.0, -1.0], far: 1000.0, ..Default::default() };
        let vp = cam.view_proj(1.0);
        // Farthest first, and as many behind the camera.
        let mut lights: Vec<PointLight> = (1..=80).rev().flat_map(|i| [lamp([0.0, 0.0, -3.0 * i as f32], 1.0), lamp([0.0, 0.0, 3.0 * i as f32], 1.0)]).collect();
        lights.push(lamp([0.0, 0.0, -3.0], 2.0)); // as far as the nearest, and after it
        let got = lit(&lights, cam.pos, &vp).lights;
        assert_eq!(got.len(), MAX_POINT_LIGHTS);
        assert_eq!([(got[0].pos[2], got[0].range), (got[1].pos[2], got[1].range)], [(-3.0, 1.0), (-3.0, 2.0)]);
        assert!(got.iter().all(|l| l.pos[2] < 0.0));
        assert_eq!(got[63].pos[2], -3.0 * 63.0);
        // The first is in the middle of the picture, not in its corners.
        let tiles = lit(&lights, cam.pos, &vp).tiles;
        assert_eq!((tiles[3 * 16 + 7][0] & 1, tiles[0][0] & 1, tiles[127][0] & 1), (1, 0, 0));
    }

    /// Every place a light reaches is in a tile that has it, wherever the
    /// light, its cone and the camera are.
    #[test]
    fn no_tile_misses_a_light() {
        let mut seed = 7u32;
        let mut rnd = |lo: f32, hi: f32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            lo + (hi - lo) * ((seed >> 8) as f32 / 16_777_216.0)
        };
        let (mut checked, mut bits) = (0, 0);
        for round in 0..400 {
            let cam = Camera { pos: [rnd(-9.0, 9.0), rnd(0.5, 9.0), rnd(-9.0, 9.0)], target: [rnd(-2.0, 2.0), 0.0, rnd(-2.0, 2.0)], ..Default::default() };
            let vp = cam.view_proj(16.0 / 9.0);
            let mut l = lamp([rnd(-6.0, 6.0), rnd(-3.0, 6.0), rnd(-6.0, 6.0)], rnd(0.5, 6.0));
            if round % 2 == 0 {
                let half = rnd(0.05, 3.0);
                l.spot = Some(Spot { dir: normalize([rnd(-1.0, 1.0), rnd(-1.0, 1.0), rnd(-1.0, 1.0) + 1e-3]), outer: half.cos(), inner: 1.0 });
            }
            let got = lit(&[l], cam.pos, &vp);
            bits += got.tiles.iter().filter(|t| t[0] == 1).count();
            for _ in 0..200 {
                let to: [f32; 3] = std::array::from_fn(|_| rnd(-1.0, 1.0) * l.range);
                let d = dot(to, to).sqrt();
                if d >= l.range || l.spot.is_some_and(|s| dot(to, s.dir) < d * s.outer) {
                    continue;
                }
                let p: [f32; 4] = std::array::from_fn(|r| (0..3).map(|c| vp[c * 4 + r] * (l.pos[c] + to[c])).sum::<f32>() + vp[12 + r]);
                let (x, y) = (p[0] / p[3], p[1] / p[3]);
                if p[3] <= 0.0 || x.abs() >= 1.0 || y.abs() >= 1.0 {
                    continue;
                }
                let at = ((0.5 - y * 0.5) * 8.0) as usize * 16 + ((x * 0.5 + 0.5) * 16.0) as usize;
                assert_eq!(got.tiles[at][0], 1, "{l:?} at {to:?}");
                checked += 1;
            }
        }
        assert!(checked > 5000, "{checked}");
        // And most tiles are left out.
        assert!(bits < 400 * 128 / 2, "{bits}");
    }
}
