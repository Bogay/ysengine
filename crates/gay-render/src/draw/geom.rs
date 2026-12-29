//! Geometry: edges, convex hulls, triangulation, polylines with joints and caps.

/// A closed outline's edges, wound so that its inside is on each edge's
/// left (`LightSet::edges`), whichever way the points go round.
pub(super) fn closed_edges(pts: &[[f32; 2]], out: &mut Vec<[f32; 4]>) {
    let pts: Vec<[f32; 2]> = pts.iter().copied().filter(|p| p[0].is_finite() && p[1].is_finite()).collect();
    if pts.len() < 2 {
        return;
    }
    let n = pts.len();
    let area: f32 = (0..n).map(|i| {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        a[0] * b[1] - b[0] * a[1]
    }).sum();
    for i in 0..n {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        if a == b || (n == 2 && i == 1) {
            continue;
        }
        out.push(if area >= 0.0 { [a[0], a[1], b[0], b[1]] } else { [b[0], b[1], a[0], a[1]] });
    }
    if n == 2 {
        // Two points: a line, blocking from both sides.
        let [ax, ay, bx, by] = out[out.len() - 1];
        out.push([bx, by, ax, ay]);
    }
}

/// An open line's edges, each both ways round (it blocks from both sides).
pub(super) fn open_edges(pts: &[[f32; 2]], out: &mut Vec<[f32; 4]>) {
    for w in pts.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a != b && a.iter().chain(&b).all(|v| v.is_finite()) {
            out.push([a[0], a[1], b[0], b[1]]);
            out.push([b[0], b[1], a[0], a[1]]);
        }
    }
}

/// Edges without those two touching boxes share (the same edge, once each
/// way round, to within 1/64 pixel): what is left outlines the boxes' union.
pub(super) fn without_shared(edges: Vec<[f32; 4]>) -> Vec<[f32; 4]> {
    let key = |e: [f32; 4]| e.map(|v| (v * 64.0).round() as i64);
    let all: std::collections::HashSet<[i64; 4]> = edges.iter().map(|&e| key(e)).collect();
    edges.into_iter().filter(|&[ax, ay, bx, by]| !all.contains(&key([bx, by, ax, ay]))).collect()
}

/// The convex hull of `pts`, counter-clockwise in screen coordinates (y
/// down), without repeated points. Non-finite points are dropped.
pub fn convex_hull(mut pts: Vec<[f32; 2]>) -> Vec<[f32; 2]> {
    pts.retain(|p| p[0].is_finite() && p[1].is_finite());
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let mut hull: Vec<[f32; 2]> = Vec::with_capacity(pts.len() + 1);
    for pass in 0..2 {
        let start = hull.len();
        let it: Box<dyn Iterator<Item = &[f32; 2]>> = if pass == 0 { Box::new(pts.iter()) } else { Box::new(pts.iter().rev()) };
        for &p in it {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
    }
    hull
}

/// A convex hull cut to a clip box x0 y0 x1 y1 (None: as it is).
pub fn clip_hull(hull: Vec<[f32; 2]>, clip: Option<[f32; 4]>) -> Vec<[f32; 2]> {
    let Some([x0, y0, x1, y1]) = clip else { return hull };
    if x1 <= x0 || y1 <= y0 {
        return Vec::new();
    }
    // Sutherland-Hodgman against each edge; a dot or a segment (one or two
    // points) goes through as a degenerate polygon.
    let mut pts = hull;
    for (axis, bound, keep_below) in [(0, x0, false), (0, x1, true), (1, y0, false), (1, y1, true)] {
        if pts.is_empty() {
            break;
        }
        let inside = |p: &[f32; 2]| if keep_below { p[axis] <= bound } else { p[axis] >= bound };
        let cut = |a: [f32; 2], b: [f32; 2]| {
            let t = (bound - a[axis]) / (b[axis] - a[axis]);
            let mut p = [a[0] + t * (b[0] - a[0]), a[1] + t * (b[1] - a[1])];
            p[axis] = bound;
            p
        };
        let mut out = Vec::with_capacity(pts.len() + 2);
        for i in 0..pts.len() {
            let (prev, cur) = (pts[(i + pts.len() - 1) % pts.len()], pts[i]);
            match (inside(&prev), inside(&cur)) {
                (true, true) => out.push(cur),
                (true, false) => out.push(cut(prev, cur)),
                (false, true) => out.extend([cut(prev, cur), cur]),
                (false, false) => {}
            }
        }
        pts = out;
    }
    convex_hull(pts)
}

/// Is `p` inside (or on the edge of) a convex hull? A hull of one or two
/// points (a dot, a zero-width line) counts within half a pixel.
pub fn hull_contains(hull: &[[f32; 2]], p: [f32; 2]) -> bool {
    let near_segment = |a: [f32; 2], b: [f32; 2]| {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len2 = dx * dx + dy * dy;
        let t = if len2 > 0.0 { (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0) } else { 0.0 };
        let (ex, ey) = (a[0] + t * dx - p[0], a[1] + t * dy - p[1]);
        ex * ex + ey * ey <= 0.25
    };
    match hull.len() {
        0 => false,
        1 => near_segment(hull[0], hull[0]),
        2 => near_segment(hull[0], hull[1]),
        n => (0..n).all(|i| {
            let (a, b) = (hull[i], hull[(i + 1) % n]);
            (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0]) >= -1e-3
        }),
    }
}

/// Triangles (as indices into `pts`) that fill a polygon. A polygon whose
/// corners all turn the same way gets the fan from its first point (as
/// `poly` always drew); any other simple polygon is cut by ear clipping.
/// One that crosses itself still fills, though not by any fill rule.
/// web/engine.js `triangulate` is the same.
pub fn triangulate(pts: &[[f32; 2]]) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let cross = |o: [f32; 2], a: [f32; 2], b: [f32; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let (mut pos, mut neg) = (false, false);
    for i in 0..n {
        let c = cross(pts[i], pts[(i + 1) % n], pts[(i + 2) % n]);
        pos |= c > 0.0;
        neg |= c < 0.0;
    }
    if !(pos && neg) {
        return (1..n - 1).map(|i| [0, i, i + 1]).collect();
    }
    // Repeated points are dropped; the rest go counter-clockwise (in y-up
    // terms: positive area), so a convex corner has a positive cross.
    let mut idx: Vec<usize> = (0..n).filter(|&i| pts[i] != pts[(i + n - 1) % n]).collect();
    let m = idx.len();
    let area: f32 = (0..m).map(|i| {
        let (a, b) = (pts[idx[i]], pts[idx[(i + 1) % m]]);
        a[0] * b[1] - b[0] * a[1]
    }).sum();
    if area < 0.0 {
        idx.reverse();
    }
    let inside = |p: [f32; 2], a: [f32; 2], b: [f32; 2], c: [f32; 2]| {
        cross(a, b, p) >= 0.0 && cross(b, c, p) >= 0.0 && cross(c, a, p) >= 0.0
    };
    let mut out = Vec::with_capacity(n - 2);
    let (mut i, mut misses) = (0, 0);
    while idx.len() > 3 {
        let m = idx.len();
        let (a, b, c) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
        let (pa, pb, pc) = (pts[a], pts[b], pts[c]);
        let ear = cross(pa, pb, pc) > 0.0
            && !idx.iter().any(|&j| {
                let p = pts[j];
                p != pa && p != pb && p != pc && inside(p, pa, pb, pc)
            });
        // Gone all the way round without an ear (it crosses itself, or
        // what is left has no area): cut one anyway, so it ends.
        if ear || misses >= m {
            out.push([a, b, c]);
            idx.remove(i);
            if i >= idx.len() {
                i = 0;
            }
            misses = 0;
        } else {
            i = (i + 1) % m;
            misses += 1;
        }
    }
    if idx.len() == 3 {
        out.push([idx[0], idx[1], idx[2]]);
    }
    out
}

/// How a `polyline` turns a corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Joint {
    Miter,
    Round,
    Bevel,
}

/// How an open `polyline` ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cap {
    Butt,
    Square,
    Round,
}

/// A line's joint, its cap, and whether it closes.
pub type LineStyle = (Joint, Cap, bool);

/// The box around `pts`, as [left top right bottom].
pub(super) fn bbox_of(pts: impl Iterator<Item = [f32; 2]>) -> [f32; 4] {
    pts.fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |b, p| [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])])
}

/// A miter longer than this many half widths is cut to a bevel.
pub const MITER_LIMIT: f32 = 4.0;

/// The pieces of a thick polyline: each a convex polygon (filled as a fan
/// from its first point), each corner tagged with the index of the input
/// point whose color it takes. `k` is how much a group scales it up (for
/// round joints' and caps' segments). Points repeated one after another
/// count once; a closed line ending where it starts drops the last. The
/// segments come first, then each point's joint or cap.
pub fn polyline_pieces(pts: &[[f32; 2]], width: f32, joint: Joint, cap: Cap, closed: bool, k: f32) -> Vec<Vec<([f32; 2], usize)>> {
    let mut keep: Vec<usize> = Vec::with_capacity(pts.len());
    for (i, p) in pts.iter().enumerate() {
        if p[0].is_finite() && p[1].is_finite() && keep.last().is_none_or(|&j| pts[j] != *p) {
            keep.push(i);
        }
    }
    if closed && keep.len() > 1 && pts[keep[0]] == pts[keep[keep.len() - 1]] {
        keep.pop();
    }
    let n = keep.len();
    let hw = width.abs() / 2.0;
    if n < 2 || !(hw > 0.0) {
        return Vec::new();
    }
    let closed = closed && n >= 3;
    let at = |i: usize| pts[keep[i % n]];
    let add = |a: [f32; 2], b: [f32; 2], s: f32| [a[0] + b[0] * s, a[1] + b[1] * s];
    // The unit direction and length of segment s (from point s to s + 1).
    let seg = |s: usize| {
        let (a, b) = (at(s), at(s + 1));
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = (dx * dx + dy * dy).sqrt();
        ([dx / len, dy / len], len)
    };
    let normal = |d: [f32; 2]| [-d[1] * hw, d[0] * hw];
    // Segments of a full circle of this radius, as `circle` uses.
    let full = ((hw * k * 0.8) as usize).clamp(12, 64) as f32;
    let fan = |c: [f32; 2], v0: [f32; 2], sweep: f32| -> Vec<[f32; 2]> {
        let m = ((full * sweep.abs() / std::f32::consts::TAU).ceil() as usize).max(1);
        (0..=m)
            .map(|j| {
                let (s, co) = (sweep * j as f32 / m as f32).sin_cos();
                [c[0] + v0[0] * co - v0[1] * s, c[1] + v0[0] * s + v0[1] * co]
            })
            .collect()
    };
    // Where the segment arriving at each point ends and the one leaving it
    // starts: [its +normal side, its -normal side].
    let mut ends = vec![[[0.0; 2]; 2]; n];
    let mut starts = vec![[[0.0; 2]; 2]; n];
    let mut extra: Vec<Vec<([f32; 2], usize)>> = Vec::new();
    for v in 0..n {
        let c = at(v);
        let tag = |q: Vec<[f32; 2]>| q.into_iter().map(|p| (p, keep[v])).collect::<Vec<_>>();
        if closed || (v > 0 && v < n - 1) {
            let (d0, l0) = seg((v + n - 1) % n);
            let (d1, l1) = seg(v);
            let (n0, n1) = (normal(d0), normal(d1));
            let cr = d0[0] * d1[1] - d0[1] * d1[0];
            let dt = d0[0] * d1[0] + d0[1] * d1[1];
            if cr.abs() < 1e-6 && dt > 0.0 {
                // Straight on.
                ends[v] = [add(c, n0, 1.0), add(c, n0, -1.0)];
                starts[v] = [add(c, n1, 1.0), add(c, n1, -1.0)];
                continue;
            }
            // The outside of the turn: -normal when it turns toward +normal.
            let s = if cr.abs() < 1e-6 || cr < 0.0 { 1.0 } else { -1.0 };
            let (o0, o1) = (add(c, n0, s), add(c, n1, s));
            // The inner edges meet `along` from the point on each segment;
            // when that fits, both segments end there and nothing overlaps.
            let along = if 1.0 + dt > 1e-6 { hw * cr.abs() / (1.0 + dt) } else { f32::INFINITY };
            let (ux, uy) = (n0[0] + n1[0], n0[1] + n1[1]);
            let ul = (ux * ux + uy * uy).sqrt();
            let u = [ux / ul, uy / ul];
            // From the point to where the edges meet, inside or outside.
            let dist = if 1.0 + dt > 1e-6 { hw / ((1.0 + dt) / 2.0).sqrt() } else { f32::INFINITY };
            let inner = (along <= l0.min(l1) / 2.0).then(|| add(c, u, -s * dist));
            let hub = inner.unwrap_or(c);
            let (a0, a1) = (inner.unwrap_or(add(c, n0, -s)), inner.unwrap_or(add(c, n1, -s)));
            (ends[v], starts[v]) = if s > 0.0 { ([o0, a0], [o1, a1]) } else { ([a0, o0], [a1, o1]) };
            let piece = match joint {
                Joint::Miter if dist <= MITER_LIMIT * hw => vec![hub, o0, add(c, u, s * dist), o1],
                Joint::Round => {
                    let (v0, v1) = ([o0[0] - c[0], o0[1] - c[1]], [o1[0] - c[0], o1[1] - c[1]]);
                    let sweep = if cr.abs() < 1e-6 {
                        -std::f32::consts::PI * s
                    } else {
                        (v0[0] * v1[1] - v0[1] * v1[0]).atan2(v0[0] * v1[0] + v0[1] * v1[1])
                    };
                    let mut q = vec![hub];
                    q.extend(fan(c, v0, sweep));
                    q
                }
                _ => vec![hub, o0, o1],
            };
            extra.push(tag(piece));
        } else {
            // An end of an open line.
            let first = v == 0;
            let (d, _) = seg(if first { 0 } else { n - 2 });
            let nn = normal(d);
            let e = if first { [-d[0] * hw, -d[1] * hw] } else { [d[0] * hw, d[1] * hw] };
            let base = if cap == Cap::Square { add(c, e, 1.0) } else { c };
            let side = [add(base, nn, 1.0), add(base, nn, -1.0)];
            (ends[v], starts[v]) = (side, side);
            if cap == Cap::Round {
                // From +normal round through e to -normal.
                let sweep = if first { std::f32::consts::PI } else { -std::f32::consts::PI };
                let mut q = vec![c];
                q.extend(fan(c, nn, sweep));
                extra.push(tag(q));
            }
        }
    }
    let segs = if closed { n } else { n - 1 };
    let mut out: Vec<Vec<([f32; 2], usize)>> = (0..segs)
        .map(|s| {
            let (a, b) = (s, (s + 1) % n);
            vec![(starts[a][0], keep[a]), (ends[b][0], keep[b]), (ends[b][1], keep[b]), (starts[a][1], keep[a])]
        })
        .collect();
    out.extend(extra);
    out
}

/// Is `p` inside (or on the edge of) a triangle, either way round?
pub fn tri_contains([a, b, c]: &[[f32; 2]; 3], p: [f32; 2]) -> bool {
    let cross = |o: [f32; 2], q: [f32; 2]| (q[0] - o[0]) * (p[1] - o[1]) - (q[1] - o[1]) * (p[0] - o[0]);
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    if area == 0.0 {
        return false;
    }
    let s = area.signum();
    [(*a, *b), (*b, *c), (*c, *a)].iter().all(|&(o, q)| cross(o, q) * s >= -1e-3)
}
