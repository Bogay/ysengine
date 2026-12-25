//! Cutting one flat face, an outline with holes, into triangles.
//!
//! A constrained Delaunay triangulation of the face's points with its loops as constraints. Each
//! triangle is then inside or outside by how often the loops go round it, so loops may touch
//! each other or themselves in a point, which ear clipping gets stuck on. No point is added
//! or dropped: a point on a straight edge stays a corner of a triangle, so faces that share the
//! edge still meet there.

use spade::handles::FixedVertexHandle;
use spade::{ConstrainedDelaunayTriangulation, Point2, Triangulation};
use std::collections::HashMap;

pub type V3 = [f64; 3];

/// How near a point must be to an edge, against the face's size, to count as lying on it when
/// the edge can't be laid straight, and to another point to count as in its place (`cut`'s `snap`).
const NEAR: f64 = 1e-9;

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// The normal of a loop, as long as twice its area.
pub fn newell(points: &[V3], l: &[usize]) -> V3 {
    let mut n = [0.0; 3];
    let Some(&first) = l.first() else { return n };
    for w in l.windows(2) {
        let c = cross(sub(points[w[0]], points[first]), sub(points[w[1]], points[first]));
        (0..3).for_each(|k| n[k] += c[k]);
    }
    n
}

/// The face's triangles as numbers of `points`, turning the same way as its outline. `loops` is
/// the outline and then the holes, which go round the other way. An error says why the loops
/// bound no face.
pub fn face(points: &[V3], loops: &[Vec<usize>]) -> Result<Vec<[usize; 3]>, String> {
    let Some(outline) = loops.first() else { return Err("has no outline".into()) };
    let n = newell(points, outline);
    // Points on one line can have a speck of area from rounding.
    let wide = outline.iter().map(|&i| sub(points[i], points[outline[0]])).fold(0.0f64, |m, d| m.max(dot(d, d)));
    let speck = dot(n, n).sqrt() <= wide * 1e-14;
    let plane = outline.first().filter(|_| !speck).and_then(|&i| Plane::new(n, points[i]));
    let Some(plane) = plane else { return Err("has no area".into()) };
    if let ([_], [a, b, c]) = (loops, outline.as_slice()) {
        return Ok(vec![[*a, *b, *c]]);
    }
    let flat: Vec<Vec<_>> = loops.iter().map(|l| l.iter().map(|&i| (i, plane.flat(points[i]))).collect()).collect();
    cut(&flat, false).or_else(|_| cut(&flat, true))
}

/// A plane with axes on it.
pub struct Plane {
    pub origin: V3,
    pub normal: V3,
    u: V3,
    v: V3,
}

impl Plane {
    /// None when the normal has no length.
    pub fn new(normal: V3, origin: V3) -> Option<Self> {
        let len = dot(normal, normal).sqrt();
        // NaN is no length either.
        if !(len > 1e-300 && len.is_finite()) {
            return None;
        }
        let n = normal.map(|x| x / len);
        // u x v = n, from the axis the normal leans on least.
        let k = (0..3).min_by(|a, b| n[*a].abs().total_cmp(&n[*b].abs())).unwrap_or(0);
        let mut axis = [0.0; 3];
        axis[k] = 1.0;
        let u = cross(axis, n);
        let ul = dot(u, u).sqrt();
        let u = u.map(|x| x / ul);
        Some(Plane { origin, normal: n, u, v: cross(n, u) })
    }

    /// Where p is on the plane, seen from its front.
    pub fn flat(&self, p: V3) -> [f64; 2] {
        let d = sub(p, self.origin);
        // spade refuses coordinates nearer zero than about 1e-43.
        [dot(d, self.u), dot(d, self.v)].map(|x| if x.abs() < 1e-40 { 0.0 } else { x })
    }

    /// How far p is in front of the plane.
    pub fn height(&self, p: V3) -> f64 {
        dot(sub(p, self.origin), self.normal)
    }
}

/// One corner of a loop: its point's number, where it comes from and where it goes.
struct Corner {
    id: usize,
    from: [f64; 2],
    to: [f64; 2],
}

type Cdt = ConstrainedDelaunayTriangulation<Point2<f64>>;

/// Rounding can put a hole's point that lies on the outline's edge a hair outside it, and the loops
/// then seem to cross. With `snap`, points nearly in one place are one, and every edge goes through
/// the points nearly on it; it looks at every point for every edge, so it is the second try.
fn cut(loops: &[Vec<(usize, [f64; 2])>], snap: bool) -> Result<Vec<[usize; 3]>, String> {
    let mut cdt = Cdt::new();
    let mut corners: Vec<Vec<Corner>> = vec![];
    let mut rings: Vec<Vec<FixedVertexHandle>> = vec![];
    let near = loops.iter().flatten().fold(0.0f64, |m, (_, p)| m.max(p[0].abs()).max(p[1].abs())) * NEAR;
    for l in loops {
        let mut ring = Vec::with_capacity(l.len());
        for (i, &(id, p)) in l.iter().enumerate() {
            let same = |q: Point2<f64>| (q.x - p[0]).hypot(q.y - p[1]) <= near;
            let h = match snap.then(|| cdt.vertices().find(|v| same(v.position()))).flatten() {
                Some(v) => v.fix(),
                // A point in the same place as an earlier one gives that one's handle.
                None => cdt.insert(Point2::new(p[0], p[1])).map_err(|e| format!("has a point out of range ({e})"))?,
            };
            if h.index() == corners.len() {
                corners.push(vec![]);
            }
            corners[h.index()].push(Corner { id, from: l[(i + l.len() - 1) % l.len()].1, to: l[(i + 1) % l.len()].1 });
            ring.push(h);
        }
        rings.push(ring);
    }
    // How often the loops walk each edge one way less how often the other.
    let mut net: HashMap<(usize, usize), i32> = HashMap::new();
    for ring in &rings {
        for (i, &a) in ring.iter().enumerate() {
            for (p, q) in lay(&mut cdt, a, ring[(i + 1) % ring.len()], near, snap)? {
                *net.entry((p.index(), q.index())).or_default() += 1;
                *net.entry((q.index(), p.index())).or_default() -= 1;
            }
        }
    }
    let faces = inside(&cdt, &net)?;
    // A sliver whose points are all nearly on one line, too thin to have a triangle.
    if faces.is_empty() {
        return Err("has no area".into());
    }
    faces.into_iter().map(|t| Ok([0, 1, 2].map(|i| corner_id(&corners[t[i].index()], &cdt, t, i)))).collect()
}

/// The edge a-b as a constraint: the pieces it is in the triangulation, more than one when it
/// goes through other points.
fn lay(cdt: &mut Cdt, a: FixedVertexHandle, b: FixedVertexHandle, near: f64, snap: bool) -> Result<Vec<(FixedVertexHandle, FixedVertexHandle)>, String> {
    if a == b {
        return Ok(vec![]);
    }
    if !snap && !cdt.try_add_constraint(a, b).is_empty() && cdt.get_edge_from_neighbors(a, b).is_some() {
        return Ok(vec![(a, b)]);
    }
    let (p, q) = (cdt.vertex(a).position(), cdt.vertex(b).position());
    let (dx, dy) = (q.x - p.x, q.y - p.y);
    let l2 = dx * dx + dy * dy;
    let mut on: Vec<(f64, FixedVertexHandle)> = cdt
        .vertices()
        .filter(|v| v.fix() != a && v.fix() != b)
        .filter_map(|v| {
            let (x, y) = (v.position().x - p.x, v.position().y - p.y);
            let t = (x * dx + y * dy) / l2;
            let off = (x * dy - y * dx).abs() / l2.sqrt();
            (t > 0.0 && t < 1.0 && off <= near).then_some((t, v.fix()))
        })
        .collect();
    on.sort_by(|x, y| x.0.total_cmp(&y.0));
    let mut path = vec![a];
    path.extend(on.into_iter().map(|x| x.1));
    path.push(b);
    let steps: Vec<_> = path.windows(2).map(|w| (w[0], w[1])).collect();
    for &(p, q) in &steps {
        // It is empty when the step was a constraint already, so ask for the edge.
        cdt.try_add_constraint(p, q);
        if !cdt.exists_constraint(p, q) {
            return Err("crosses itself".into());
        }
    }
    Ok(steps)
}

/// The triangles the loops go round once, found from the outside in.
fn inside(cdt: &Cdt, net: &HashMap<(usize, usize), i32>) -> Result<Vec<[FixedVertexHandle; 3]>, String> {
    let step = |a: FixedVertexHandle, b: FixedVertexHandle| net.get(&(a.index(), b.index())).copied().unwrap_or(0);
    let mut turns: Vec<Option<i32>> = vec![None; cdt.num_all_faces()];
    let mut todo = vec![];
    for e in cdt.convex_hull() {
        // The hull's edges have the outside on their left, so the triangle is on the right.
        let e = if e.is_outer_edge() { e.rev() } else { e };
        if let Some(f) = e.face().as_inner() {
            todo.push((f.fix(), step(e.from().fix(), e.to().fix())));
        }
    }
    while let Some((f, t)) = todo.pop() {
        if turns[f.index()].is_some() {
            continue;
        }
        turns[f.index()] = Some(t);
        if !(0..=1).contains(&t) {
            return Err("has loops that overlap or go the wrong way round".into());
        }
        for e in cdt.face(f).adjacent_edges() {
            if let Some(g) = e.rev().face().as_inner() {
                todo.push((g.fix(), t - step(e.from().fix(), e.to().fix())));
            }
        }
    }
    Ok(cdt.inner_faces().filter(|f| turns[f.fix().index()] == Some(1)).map(|f| f.vertices().map(|v| v.fix())).collect())
}

/// The point number of corner `i` of triangle `t`. Several points of a face can lie in one place,
/// where it touches itself: the triangle's is the one whose loop has it on its inside.
fn corner_id(here: &[Corner], cdt: &Cdt, t: [FixedVertexHandle; 3], i: usize) -> usize {
    if here.iter().all(|c| c.id == here[0].id) {
        return here[0].id;
    }
    let at = |h: FixedVertexHandle| {
        let p = cdt.vertex(h).position();
        [p.x, p.y]
    };
    let p = at(t[i]);
    let angle = |q: [f64; 2]| (q[1] - p[1]).atan2(q[0] - p[0]);
    let turn = |from: f64, to: f64| (to - from).rem_euclid(std::f64::consts::TAU);
    let (a, b) = (at(t[(i + 1) % 3]), at(t[(i + 2) % 3]));
    // The way out of the corner, through the middle of the triangle.
    let way = angle(a) + turn(angle(a), angle(b)) / 2.0;
    here.iter()
        .map(|c| (turn(angle(c.to), angle(c.from)), turn(angle(c.to), way), c.id))
        .filter(|(wide, at, _)| at <= wide)
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .map_or(here[0].id, |x| x.2)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(points: &[V3], t: &[[usize; 3]], n: V3) -> f64 {
        t.iter().map(|t| dot(cross(sub(points[t[1]], points[t[0]]), sub(points[t[2]], points[t[0]])), n) / 2.0).sum()
    }

    /// The triangles' edges with no triangle across are the loops' edges, each once.
    fn bounds(t: &[[usize; 3]], loops: &[Vec<usize>]) -> bool {
        let mut c: HashMap<(usize, usize), i32> = HashMap::new();
        for t in t {
            for i in 0..3 {
                *c.entry((t[i], t[(i + 1) % 3])).or_default() += 1;
                *c.entry((t[(i + 1) % 3], t[i])).or_default() -= 1;
            }
        }
        for l in loops {
            for i in 0..l.len() {
                *c.entry((l[i], l[(i + 1) % l.len()])).or_default() -= 1;
                *c.entry((l[(i + 1) % l.len()], l[i])).or_default() += 1;
            }
        }
        c.values().all(|n| *n == 0)
    }

    fn plane(ps: &[[f64; 2]]) -> Vec<V3> {
        ps.iter().map(|p| [p[0], p[1], 0.0]).collect()
    }

    const UP: V3 = [0.0, 0.0, 1.0];

    #[test]
    fn a_wall_with_a_window() {
        let ps = plane(&[[0., 0.], [4., 0.], [4., 3.], [0., 3.], [1., 1.], [2., 1.], [2., 2.], [1., 2.]]);
        let loops = [vec![0, 1, 2, 3], vec![4, 7, 6, 5]];
        let t = face(&ps, &loops).unwrap();
        assert_eq!((t.len(), area(&ps, &t, UP)), (8, 11.0));
        assert!(bounds(&t, &loops));
    }

    #[test]
    fn a_point_on_a_straight_edge_stays_a_corner() {
        let ps = plane(&[[0., 0.], [1., 0.], [2., 0.], [2., 1.], [0., 1.]]);
        let loops = [vec![0, 1, 2, 3, 4]];
        let t = face(&ps, &loops).unwrap();
        assert_eq!((t.len(), area(&ps, &t, UP)), (3, 2.0));
        assert!(bounds(&t, &loops));
    }

    #[test]
    fn a_hole_may_touch_the_outline_in_a_point_or_on_an_edge() {
        // Its corner 4 is the outline's corner 0's place, a point of its own.
        let ps = plane(&[[0., 0.], [4., 0.], [4., 4.], [0., 4.], [0., 0.], [2., 1.], [1., 2.]]);
        let loops = [vec![0, 1, 2, 3], vec![4, 6, 5]];
        let t = face(&ps, &loops).unwrap();
        assert_eq!(area(&ps, &t, UP), 14.5);
        // Which of the two a triangle takes is open here: the hole's side has none.
        assert!(t.iter().flatten().all(|i| *i < 7));
        // Its corner 4 lies in the middle of the outline's bottom edge.
        let ps = plane(&[[0., 0.], [4., 0.], [4., 4.], [0., 4.], [2., 0.], [3., 1.], [1., 1.]]);
        let t = face(&ps, &[vec![0, 1, 2, 3], vec![4, 6, 5]]).unwrap();
        assert_eq!(area(&ps, &t, UP), 15.0);
    }

    #[test]
    fn two_points_in_one_place_keep_to_their_own_side() {
        // Two squares that meet in a corner, 2 for the one and 6 for the other.
        let ps = plane(&[[0., 0.], [1., 0.], [1., 1.], [0., 1.], [2., 1.], [2., 2.], [1., 1.], [1., 2.]]);
        let loops = [vec![0, 1, 2, 3], vec![6, 4, 5, 7]];
        let t = face(&ps, &loops).unwrap();
        assert_eq!(area(&ps, &t, UP), 2.0);
        assert!(bounds(&t, &loops), "{t:?}");
    }

    #[test]
    fn loops_that_bound_no_face_are_errors() {
        let ps = plane(&[[0., 0.], [2., 0.], [2., 2.], [0., 2.], [3., 1.], [5., 0.], [5., 3.], [f64::NAN, 0.]]);
        assert!(face(&ps, &[]).is_err());
        assert!(face(&ps, &[vec![0, 1]]).unwrap_err().contains("no area"));
        assert!(face(&ps, &[vec![0, 1, 2, 7]]).is_err());
        // An edge of the outline crosses another.
        assert!(face(&ps, &[vec![0, 4, 3, 1, 2]]).is_err());
        // Points on one line, which rounding gives a speck of area.
        let line: Vec<V3> = [0.0, 0.1, 0.7, 0.3].map(|x: f64| [x, x * 0.3, x / 7.0]).to_vec();
        assert!(face(&line, &[vec![0, 1, 2, 3]]).unwrap_err().contains("no area"));
        // A hole the wrong way round, and one outside the outline.
        let q = plane(&[[0., 0.], [4., 0.], [4., 4.], [0., 4.], [1., 1.], [2., 1.], [2., 2.], [5., 5.], [6., 6.], [6., 5.]]);
        assert!(face(&q, &[vec![0, 1, 2, 3], vec![4, 5, 6]]).unwrap_err().contains("wrong way"));
        assert!(face(&q, &[vec![0, 1, 2, 3], vec![7, 8, 9]]).unwrap_err().contains("wrong way"));
    }

    /// A small xorshift, so a failure repeats.
    struct Random(u64);
    impl Random {
        fn below(&mut self, n: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) % n
        }
    }

    /// The outlines of a blot of grid cells: holes, holes in a corner of the outline and
    /// pinches come up all the time. `left` picks the way at a pinch.
    fn blot(r: &mut Random, left: bool) -> (Vec<[f64; 2]>, Vec<Vec<usize>>, usize) {
        const N: usize = 9;
        let mut cells = [[false; N + 2]; N + 2];
        let mut open = vec![(5usize, 5usize)];
        let mut count = 0;
        while let Some(at) = (!open.is_empty()).then(|| r.below(open.len() as u64) as usize) {
            let (x, y) = open.swap_remove(at);
            if cells[x][y] || count > 45 {
                continue;
            }
            cells[x][y] = true;
            count += 1;
            open.extend([(x + 1, y), (x, y + 1), (x - 1, y), (x, y - 1)].into_iter().filter(|c| (1..=N).contains(&c.0) && (1..=N).contains(&c.1)));
        }
        let mut next: HashMap<(usize, usize), Vec<(usize, usize)>> = HashMap::new();
        for x in 1..=N {
            for y in 1..=N {
                if cells[x][y] {
                    let sides = [((x, y), (x + 1, y), cells[x][y - 1]), ((x + 1, y), (x + 1, y + 1), cells[x + 1][y]), ((x + 1, y + 1), (x, y + 1), cells[x][y + 1]), ((x, y + 1), (x, y), cells[x - 1][y])];
                    for (a, b, shared) in sides {
                        if !shared {
                            next.entry(a).or_default().push(b);
                        }
                    }
                }
            }
        }
        let (mut ps, mut loops) = (vec![], vec![]);
        let mut number: HashMap<(usize, usize), usize> = HashMap::new();
        while let Some(&start) = next.iter().filter(|e| !e.1.is_empty()).map(|e| e.0).min() {
            let (mut l, mut at, mut way) = (vec![], start, None::<(i64, i64)>);
            loop {
                let outs = next.get_mut(&at).unwrap();
                let turn = |b: (usize, usize)| {
                    let d = (b.0 as i64 - at.0 as i64, b.1 as i64 - at.1 as i64);
                    way.map_or(0, |w| w.0 * d.1 - w.1 * d.0)
                };
                let i = (0..outs.len()).max_by_key(|i| if left { turn(outs[*i]) } else { -turn(outs[*i]) }).unwrap();
                let b = outs.swap_remove(i);
                l.push(*number.entry(at).or_insert_with(|| {
                    ps.push([at.0 as f64, at.1 as f64]);
                    ps.len() - 1
                }));
                way = Some((b.0 as i64 - at.0 as i64, b.1 as i64 - at.1 as i64));
                at = b;
                if at == start {
                    break;
                }
            }
            loops.push(l);
        }
        (ps, loops, count)
    }

    #[test]
    fn blots_of_cells_keep_their_area_and_edges_turned_any_way() {
        for seed in 1..600u64 {
            let mut r = Random(seed * 7919);
            let (flat, mut loops, cells) = blot(&mut r, seed % 2 == 0);
            // The outline is the one with the most area; a blot walked to the right can have
            // its outline's first corner anywhere.
            let ps = plane(&flat);
            let size = |l: &Vec<usize>| newell(&ps, l)[2];
            let i = (0..loops.len()).max_by(|a, b| size(&loops[*a]).total_cmp(&size(&loops[*b]))).unwrap();
            loops.swap(0, i);
            // Any angle, scale and place: the points on a straight edge are then only nearly so.
            let (a, b) = (r.below(1000) as f64 / 150.0, r.below(1000) as f64 / 150.0);
            let scale = [0.001, 0.25, 1.0, 1000.0][r.below(4) as usize];
            let turned = |p: V3| {
                let (x, y) = (p[0] * a.cos() - p[1] * a.sin(), p[0] * a.sin() + p[1] * a.cos());
                [x, y * b.cos() - p[2] * b.sin(), y * b.sin() + p[2] * b.cos()]
            };
            let ps3: Vec<V3> = ps.iter().map(|p| turned(*p).map(|x| x * scale + 3.0)).collect();
            let t = face(&ps3, &loops).unwrap_or_else(|e| panic!("seed {seed}: {e}"));
            let got = area(&ps3, &t, turned(UP)) / (scale * scale);
            assert!((got - cells as f64).abs() < 1e-6, "seed {seed}: area {got}, not {cells}");
            assert!(bounds(&t, &loops), "seed {seed}");
            assert_eq!(t, face(&ps3, &loops).unwrap(), "the same every time");
        }
    }

    #[test]
    fn holes_that_touch_an_edge_are_cut_turned_any_way() {
        // A corner of the hole on the outline's bottom edge, a side on part of it, two holes that share
        // part of a side, and a hole with a corner on another hole's side.
        let square = [[0., 0.], [4., 0.], [4., 4.], [0., 4.]];
        // The last has a corner nearly in the place of another hole's.
        type Case<'a> = (&'a [[f64; 2]], &'a [&'a [usize]], f64);
        let cases: [Case; 5] = [
            (&[[2., 0.], [3., 1.], [1., 1.]], &[&[4, 6, 5]], 15.0),
            (&[[1., 0.], [3., 0.], [3., 1.], [1., 1.]], &[&[4, 7, 6, 5]], 14.0),
            (&[[1., 1.], [2., 1.], [2., 3.], [1., 3.], [2., 1.5], [3., 1.5], [3., 2.], [2., 2.]], &[&[4, 7, 6, 5], &[8, 11, 10, 9]], 13.5),
            (&[[1., 1.], [2., 1.], [2., 3.], [1., 3.], [2., 2.], [3., 1.5], [3., 2.5]], &[&[4, 7, 6, 5], &[8, 10, 9]], 13.5),
            (&[[1., 1.], [2., 1.], [2., 2.], [1., 2.], [2.0 + 1e-15, 2.0 - 1e-15], [3., 2.], [3., 3.], [2., 3.]], &[&[4, 7, 6, 5], &[8, 11, 10, 9]], 14.0),
        ];
        let mut bad = [0; 5];
        for (k, (more, holes, want)) in cases.iter().enumerate() {
            let ps = plane(&[&square[..], more].concat());
            let mut loops = vec![vec![0, 1, 2, 3]];
            loops.extend(holes.iter().map(|h| h.to_vec()));
            for turn in 0..500 {
                let (a, b) = (turn as f64 * 0.37, turn as f64 * 0.11);
                let turned = |p: V3| {
                    let (x, y) = (p[0] * a.cos() - p[1] * a.sin(), p[0] * a.sin() + p[1] * a.cos());
                    [x, y * b.cos() - p[2] * b.sin(), y * b.sin() + p[2] * b.cos()]
                };
                let ps: Vec<V3> = ps.iter().map(|p| turned(*p).map(|x| x + 3.0)).collect();
                match face(&ps, &loops) {
                    Ok(t) if (area(&ps, &t, turned(UP)) - want).abs() < 1e-6 && t.iter().all(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0]) => {}
                    _ => bad[k] += 1,
                }
            }
        }
        assert_eq!(bad, [0; 5], "of 500 turns each");
    }
}
