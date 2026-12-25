//! The lamps of a 3D scene: `light3d` commands with a `pos`, point lights and
//! spot lights. The sun is `mesh::Light`.

use crate::mesh::{Mat4, dot, normalize, sub, transform_point};
use crate::node::{Node, fixed};

/// Most point lights one 3D scene lights per pixel: the size of the 3D
/// shader's light array (crates/gay-render/src/gpu/). More are fine; the nearest to the
/// camera are used (`nearest_points`).
pub const MAX_POINT_LIGHTS: usize = 8;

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

/// The `MAX_POINT_LIGHTS` of `lights` nearest to `eye`, nearest first;
/// lights at the same distance keep their command order.
pub fn nearest_points(lights: &[PointLight], eye: [f32; 3]) -> Vec<PointLight> {
    let dist = |l: &PointLight| {
        let d = sub(l.pos, eye);
        dot(d, d)
    };
    let mut v = lights.to_vec();
    // Stable, so ties go by command order.
    v.sort_by(|a, b| dist(a).total_cmp(&dist(b)));
    v.truncate(MAX_POINT_LIGHTS);
    v
}
