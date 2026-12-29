//! The shapes, on plain Rust data. Each is rings of points with a skin over them.

use crate::faces::{Faces, add, len, scale, unit};
use gay_csg::tri;
use gay_plugin::mesh::{V3, cross, dot, sub};
use std::f64::consts::{FRAC_PI_2, TAU};

type P2 = [f64; 2];

/// How rings are joined.
#[derive(Clone, Copy)]
pub struct Skin {
    /// The last point of a ring is joined to its first.
    pub closed: bool,
    /// The last ring is joined to the first.
    pub looped: bool,
    /// The first and the last ring are filled.
    pub caps: bool,
}

/// A skin over rings of equally many points, each counter-clockwise seen from the last ring.
/// u runs round the ring and v along the rings, in metres.
pub fn skin(out: &mut Faces, rings: &[Vec<V3>], how: Skin) -> Result<(), String> {
    let (Some(first), Some(last)) = (rings.first(), rings.last()) else { return Ok(()) };
    let points = first.len();
    let sides = if how.closed { points } else { points - 1 };
    let base = out.points.len();
    out.points.extend(rings.iter().flatten());
    // One u for all rings, the longest one's, so that a pattern doesn't lean where they narrow.
    let around = |r: &Vec<V3>| {
        let mut u = vec![0.0; sides + 1];
        (0..sides).for_each(|j| u[j + 1] = u[j] + len(sub(r[(j + 1) % points], r[j])));
        u
    };
    let u = rings.iter().map(around).max_by(|a, b| a[sides].total_cmp(&b[sides])).unwrap_or_default();
    let mut v = 0.0;
    for i in 0..if how.looped { rings.len() } else { rings.len() - 1 } {
        let next = (i + 1) % rings.len();
        let far = v + rings[i].iter().zip(&rings[next]).map(|(a, b)| len(sub(*b, *a))).sum::<f64>() / points as f64;
        for j in 0..sides {
            let k = (j + 1) % points;
            let at = |ring: usize, j: usize| base + ring * points + j;
            out.quad([(at(i, j), [u[j], v]), (at(i, k), [u[j + 1], v]), (at(next, k), [u[j + 1], far]), (at(next, j), [u[j], far])]);
        }
        v = far;
    }
    if how.caps && how.closed && !how.looped {
        cap(out, std::slice::from_ref(first), true)?;
        cap(out, std::slice::from_ref(last), false)?;
    }
    Ok(())
}

/// Fills an outline with holes, on the side it goes counter-clockwise round, or on the other. One
/// without area, as the tip of a cone, needs nothing.
fn cap(out: &mut Faces, loops: &[Vec<V3>], behind: bool) -> Result<(), String> {
    let points = loops.concat();
    let mut next = 0..;
    let numbers: Vec<Vec<usize>> = loops.iter().map(|l| next.by_ref().take(l.len()).collect()).collect();
    let normal = numbers.first().map_or([0.0; 3], |l| tri::newell(&points, l));
    let wide = points.iter().map(|p| sub(*p, points[0])).fold(0.0f64, |m, d| m.max(dot(d, d)));
    if len(normal) <= wide * 1e-9 {
        return Ok(());
    }
    let triangles = tri::face(&points, &numbers).map_err(|e| format!("an end can't be filled: its outline {e}"))?;
    let normal = unit(scale(normal, if behind { -1.0 } else { 1.0 }));
    // uvs along the ground for a flat end, else upright, from the corner nearest 0.
    let up = if normal[1].abs() > 0.9 { [0.0, 0.0, -normal[1].signum()] } else { [0.0, 1.0, 0.0] };
    let across = unit(cross(up, normal));
    let up = cross(normal, across);
    let flat: Vec<P2> = points.iter().map(|p| [dot(*p, across), dot(*p, up)]).collect();
    let low = flat.iter().fold([f64::INFINITY; 2], |m, p| [m[0].min(p[0]), m[1].min(p[1])]);
    let base = out.points.len();
    out.points.extend(points);
    for [a, b, c] in triangles {
        let t = if behind { [a, c, b] } else { [a, b, c] };
        out.triangles.push(t.map(|i| (base + i, [flat[i][0] - low[0], flat[i][1] - low[1]])));
    }
    Ok(())
}

/// A line of [height radius] turned round the y axis. From the bottom up its outside is out.
pub fn lathe(profile: &[P2], sides: usize, caps: bool) -> Result<Faces, String> {
    let turn: Vec<P2> = (0..sides).map(|i| libm::sincos(TAU * i as f64 / sides as f64)).map(|(s, c)| [c, s]).collect();
    let rings: Vec<Vec<V3>> = profile.iter().map(|[y, r]| turn.iter().map(|[c, s]| [r * c, *y, -r * s]).collect()).collect();
    let mut out = Faces::default();
    skin(&mut out, &rings, Skin { closed: true, looped: false, caps })?;
    Ok(out)
}

/// A circle as an outline.
pub fn circle(radius: f64, sides: usize) -> Vec<P2> {
    (0..sides).map(|i| libm::sincos(TAU * i as f64 / sides as f64)).map(|(s, c)| [radius * c, radius * s]).collect()
}

/// Twice the area of an outline, positive when it goes counter-clockwise.
fn area(l: &[P2]) -> f64 {
    (0..l.len()).map(|i| (l[i], l[(i + 1) % l.len()])).map(|(a, b)| a[0] * b[1] - a[1] * b[0]).sum()
}

/// A point of a sweep's path, and how much wider the section is there, across and up.
#[derive(Clone, Copy)]
pub struct Stop {
    pub at: V3,
    pub size: P2,
}

/// `section`, [right up] seen looking along the path, moved along `path`. With `up`, the section's
/// up stays as near it as the path allows; without, it turns only as the path bends.
pub fn sweep(path: &[Stop], section: &[P2], up: Option<V3>, how: Skin) -> Result<Faces, String> {
    let mut path = path.to_vec();
    path.dedup_by(|b, a| len(sub(b.at, a.at)) < 1e-9);
    if how.looped && path.len() > 2 && len(sub(path[0].at, path[path.len() - 1].at)) < 1e-9 {
        path.pop();
    }
    let n = path.len();
    if n < if how.looped { 3 } else { 2 } {
        return Err(format!("path needs {} different points", if how.looped { "three" } else { "two" }));
    }
    // The way from point i to the next.
    let ahead = |i: usize| unit(sub(path[(i + 1) % n].at, path[i % n].at));
    let ways: Vec<(V3, V3)> = (0..n)
        .map(|i| match i {
            0 if !how.looped => (ahead(0), ahead(0)),
            i if i == n - 1 && !how.looped => (ahead(i - 1), ahead(i - 1)),
            i => (ahead(i + n - 1), ahead(i)),
        })
        .collect();
    // Half way between the way in and the way out. A path that turns right back keeps the way in.
    let along: Vec<V3> = ways.iter().map(|(a, b)| add(*a, *b)).zip(&ways).map(|(t, w)| if len(t) < 1e-6 { w.0 } else { unit(t) }).collect();
    let ups = match up {
        Some(up) => along.iter().map(|t| upright(up, *t)).collect(),
        None => untwisted(&path, &along, how.looped),
    };
    let mut section = section.to_vec();
    if how.closed && area(&section) > 0.0 {
        // `skin` wants it counter-clockwise from the path's end.
        section.reverse();
    }
    let rings: Vec<Vec<V3>> = (0..n)
        .map(|i| {
            let right = cross(along[i], ups[i]);
            // Across a corner the section is longer, so that the sides keep their width.
            let half = dot(ways[i].0, along[i]).max(0.25);
            let bend = unit(sub(ways[i].0, scale(along[i], half)));
            let longer = 1.0 / half - 1.0;
            section
                .iter()
                .map(|[x, y]| add(scale(right, x * path[i].size[0]), scale(ups[i], y * path[i].size[1])))
                .map(|o| add(path[i].at, add(o, scale(bend, dot(o, bend) * longer))))
                .collect()
        })
        .collect();
    let mut out = Faces::default();
    skin(&mut out, &rings, how)?;
    Ok(out)
}

/// The direction at right angles to `t` nearest `up`; when they are in line, some other.
fn upright(up: V3, t: V3) -> V3 {
    let flat = |v: V3| sub(v, scale(t, dot(v, t)));
    let mut out = flat(unit(up));
    if len(out) < 0.05 {
        out = flat(if t[2].abs() < 0.9 { [0.0, 0.0, -1.0] } else { [1.0, 0.0, 0.0] });
    }
    unit(out)
}

/// Directions at right angles to the path that turn only as it bends (Wang et al., "Computation
/// of rotation minimizing frames": each is the one before, mirrored twice). Round a loop, what
/// is left at the end is spread over the points.
fn untwisted(path: &[Stop], along: &[V3], looped: bool) -> Vec<V3> {
    let mirrored = |v: V3, by: V3| {
        let l = dot(by, by);
        if l < 1e-300 { v } else { sub(v, scale(by, 2.0 * dot(v, by) / l)) }
    };
    let step = |r: V3, i: usize, j: usize| {
        let by = sub(path[j].at, path[i].at);
        let (r, t) = (mirrored(r, by), mirrored(along[i], by));
        unit(mirrored(r, sub(along[j], t)))
    };
    let mut ups = vec![upright([0.0, 1.0, 0.0], along[0])];
    (1..path.len()).for_each(|i| ups.push(step(ups[i - 1], i - 1, i)));
    if looped {
        let (first, back) = (ups[0], step(ups[path.len() - 1], path.len() - 1, 0));
        let off = libm::atan2(dot(cross(back, first), along[0]), dot(back, first));
        for (i, up) in ups.iter_mut().enumerate() {
            let (s, c) = libm::sincos(off * i as f64 / path.len() as f64);
            *up = add(scale(*up, c), scale(cross(along[i], *up), s));
        }
    }
    ups
}

/// The outline `d` further in, on its left. None when that turns one of its edges round.
fn inset(l: &[P2], d: f64) -> Option<Vec<P2>> {
    let n = l.len();
    let way = |i: usize| {
        let (a, b) = (l[i % n], l[(i + 1) % n]);
        let (x, y) = (b[0] - a[0], b[1] - a[1]);
        let k = (x * x + y * y).sqrt();
        [x / k, y / k]
    };
    let moved: Vec<P2> = (0..n)
        .map(|i| {
            let (a, b) = (way(i + n - 1), way(i));
            let k = (1.0 + a[0] * b[0] + a[1] * b[1]).max(0.1);
            [l[i][0] - d * (a[1] + b[1]) / k, l[i][1] + d * (a[0] + b[0]) / k]
        })
        .collect();
    let forward = |i: usize| {
        let (w, a, b) = (way(i), moved[i], moved[(i + 1) % n]);
        (b[0] - a[0]) * w[0] + (b[1] - a[1]) * w[1] > 0.0
    };
    (0..n).all(forward).then_some(moved)
}

/// Outlines on the ground ([x z], the first the outer one and the rest its holes) pulled up from
/// y 0 to `height`, the edges at the top and the bottom rounded off by `bevel` in `steps` flat
/// parts.
pub fn extrude(loops: &[Vec<P2>], height: f64, bevel: f64, steps: usize) -> Result<Faces, String> {
    if bevel * 2.0 >= height && bevel > 0.0 {
        return Err("bevel is half the height or more".into());
    }
    // How far in and how high each ring is.
    let mut rows: Vec<P2> = vec![[0.0, 0.0]];
    if bevel > 0.0 {
        let quarter = |k: usize| libm::sincos(FRAC_PI_2 * k as f64 / steps as f64);
        rows = (0..=steps).map(quarter).map(|(s, c)| [bevel * (1.0 - s), bevel * (1.0 - c)]).collect();
    }
    rows.extend(rows.clone().into_iter().rev().map(|[d, y]| [d, height - y]));
    let mut out = Faces::default();
    let (mut bottom, mut top) = (vec![], vec![]);
    for (i, l) in loops.iter().enumerate() {
        // z towards the viewer: seen from above, x and -z turn the usual way.
        let mut flat: Vec<P2> = l.iter().map(|[x, z]| [*x, -z]).collect();
        flat.dedup();
        if flat.first() == flat.last() {
            flat.pop();
        }
        if flat.len() < 3 || area(&flat) == 0.0 {
            return Err(format!("{} has no area", if i == 0 { "the outline".into() } else { format!("hole {i}") }));
        }
        if (area(&flat) > 0.0) != (i == 0) {
            flat.reverse();
        }
        let ring = |[d, y]: &P2| {
            let l = inset(&flat, *d).ok_or("bevel is too wide for the outline or for a gap between holes")?;
            Ok(l.into_iter().map(|[x, z]| [x, *y, -z]).collect())
        };
        let rings: Vec<Vec<V3>> = rows.iter().map(ring).collect::<Result<_, String>>()?;
        skin(&mut out, &rings, Skin { closed: true, looped: false, caps: false })?;
        bottom.extend(rings.first().cloned());
        top.extend(rings.last().cloned());
    }
    cap(&mut out, &bottom, true)?;
    cap(&mut out, &top, false)?;
    Ok(out)
}
