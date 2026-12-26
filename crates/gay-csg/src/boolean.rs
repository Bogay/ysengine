//! Union, subtraction and intersection of two solids of flat faces, with flat faces again as the
//! answer.
//!
//! boolmesh does the work on triangles. Faces of either solid that lie in one plane and look
//! alike get one number, every triangle carries its face's, and the triangles that come back are
//! put together by number: edges between two of a number cancel, and what is left is walked into
//! outlines and holes. So the result has few faces, and each knows which face it came from.

use crate::tri::{self, Plane, V3, dot, newell, sub};
use boolmesh::prelude::{Manifold, OpType, compute_boolean};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// How near two things must be to be the same place, against the solids' size.
const NEAR: f64 = 1e-9;
/// How far a face's points may be from its plane: the model plugin's MODEL-EPS.
const FLAT: f64 = 1e-4;

/// How near two places along an axis, or a point and another face's plane, must be to count as
/// one: ten times what the model plugin rounds to, and less for small solids.
fn same(size: f64) -> f64 {
    (size * 1e-5).min(1e-5)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Op {
    Union,
    Subtract,
    Intersect,
}

/// A solid: its points, and its faces, each an outline and then its holes, with a number for how
/// it looks. Faces join up only with faces of the same look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Solid {
    pub points: Vec<V3>,
    pub faces: Vec<Face>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Face {
    pub loops: Vec<Vec<usize>>,
    pub look: usize,
}

/// Triangles with the number of the face each came from.
#[derive(Default)]
struct Mesh {
    points: Vec<V3>,
    tris: Vec<([usize; 3], usize)>,
}

/// One plane's faces with one look.
struct Group {
    plane: Plane,
    look: usize,
}

/// The pieces of `a op b`, none when nothing is left. The error says what is wrong with a solid
/// ("the first solid is not closed"), or that no closed solid came out.
pub fn boolean(a: &Solid, b: &Solid, op: Op) -> Result<Vec<Solid>, String> {
    let frame = Frame::of(a, b);
    let solids = in_frame(&frame.put(a), &frame.put(b), op)?;
    // A point of the solids that is still there comes back as it was, to the last bit.
    let was: HashMap<[u64; 3], V3> = b.points.iter().chain(&a.points).map(|p| (frame.key(frame.to(*p)), *p)).collect();
    let back = |p: V3| was.get(&frame.key(p)).copied().unwrap_or_else(|| frame.from(p));
    let whole = |s: &Solid| s.faces.iter().all(|f| tri::face(&s.points, &f.loops).is_ok());
    let out = solids.into_iter().map(|s| {
        // A face that touches itself can come to cross itself by the little its points move here.
        // The places they were all put on have no such steps.
        let exact = Solid { points: s.points.iter().map(|p| back(*p)).collect(), faces: s.faces.clone() };
        let even = || Solid { points: s.points.iter().map(|p| frame.from(*p)).collect(), faces: s.faces };
        Some(exact).filter(&whole).or_else(|| Some(even()).filter(&whole)).ok_or_else(|| NO_SOLID.to_string())
    });
    out.collect()
}

/// Axes along the solids, and the places along each where points are. A building that stands at
/// an angle has walls that meet only up to rounding (the model plugin keeps millionths); seen
/// along its own walls, with places nearly the same made one, they meet exactly, as they do in
/// one that stands straight.
struct Frame {
    axes: [V3; 3],
    places: [Vec<f64>; 3],
    same: f64,
}

impl Frame {
    /// The axes are the largest face's normal and its longest edge, or the world's own when
    /// those already run along them.
    fn of(a: &Solid, b: &Solid) -> Self {
        let size = a.points.iter().chain(&b.points).flatten().fold(0.0f64, |m, x| m.max(x.abs()));
        let mut frame = Frame { axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]], places: Default::default(), same: same(size) };
        let unit = |v: V3| Some(dot(v, v).sqrt()).filter(|l| *l > 1e-300 && l.is_finite()).map(|l| v.map(|x| x / l));
        let len = |v: &V3| dot(*v, *v);
        let largest = |s: &Solid| {
            let of = |f: &Face| f.loops.first().map(|l| (newell(&s.points, l), edges(&f.loops[..1]).map(|(p, q)| sub(s.points[q], s.points[p])).max_by(|p, q| len(p).total_cmp(&len(q))).unwrap_or_default()));
            s.faces.iter().filter_map(of).max_by(|p, q| len(&p.0).total_cmp(&len(&q.0)))
        };
        if let Some((n, e)) = [a, b].into_iter().filter_map(largest).max_by(|p, q| len(&p.0).total_cmp(&len(&q.0))) {
            let along = |v: V3| v.iter().any(|x| x.abs() > 1.0 - 1e-15);
            let turned = unit(n).zip(unit(e)).filter(|(n, e)| !(along(*n) && along(*e)));
            if let Some((n, f)) = turned.and_then(|(n, e)| Some((n, unit(tri::cross(n, e))?))) {
                frame.axes = [tri::cross(f, n), f, n];
            }
        }
        for k in 0..3 {
            let mut all: Vec<f64> = a.points.iter().chain(&b.points).map(|p| dot(frame.axes[k], *p)).collect();
            all.sort_by(f64::total_cmp);
            all.dedup_by(|x, first| *x - *first <= frame.same);
            frame.places[k] = all;
        }
        frame
    }

    fn to(&self, p: V3) -> V3 {
        [0, 1, 2].map(|k| {
            let x = dot(self.axes[k], p);
            // The last place that isn't past it: the places are the first of each run.
            self.places[k][..self.places[k].partition_point(|at| *at <= x)].last().copied().unwrap_or(x)
        })
    }

    fn from(&self, p: V3) -> V3 {
        [0, 1, 2].map(|k| (0..3).map(|i| self.axes[i][k] * p[i]).sum())
    }

    fn put(&self, s: &Solid) -> Solid {
        Solid { points: s.points.iter().map(|p| self.to(*p)).collect(), faces: s.faces.clone() }
    }

    /// Adding 0 makes -0 the same as 0.
    fn key(&self, p: V3) -> [u64; 3] {
        p.map(|x| (x + 0.0).to_bits())
    }
}

fn in_frame(a: &Solid, b: &Solid, op: Op) -> Result<Vec<Solid>, String> {
    let size = a.points.iter().chain(&b.points).flatten().fold(0.0f64, |m, x| m.max(x.abs()));
    let mut groups = vec![];
    let ma = mesh(a, "the first solid", false, size, &mut groups)?;
    let mb = mesh(b, "the second solid", op == Op::Subtract, size, &mut groups)?;
    let m = run(&ma, &mb, op)?;
    if m.tris.is_empty() {
        return Ok(vec![]);
    }
    let s = faces(&m, &groups, size)?;
    if !closed(&s) || (volume(&s) - m.volume()).abs() > size.max(1.0).powi(3) * 1e-6 || s.faces.iter().any(|f| tri::face(&s.points, &f.loops).is_err()) {
        return Err(NO_SOLID.into());
    }
    pieces(s, size)
}

const NO_SOLID: &str = "the result is not a closed solid";

/// Is every edge walked once each way?
fn closed(s: &Solid) -> bool {
    let mut seen: BTreeSet<(usize, usize)> = BTreeSet::new();
    s.faces.iter().flat_map(|f| edges(&f.loops)).all(|e| seen.insert(e)) && seen.iter().all(|e| seen.contains(&(e.1, e.0)))
}

fn edges(loops: &[Vec<usize>]) -> impl Iterator<Item = (usize, usize)> {
    loops.iter().flat_map(|l| (0..l.len()).map(|i| (l[i], l[(i + 1) % l.len()])))
}

fn volume(s: &Solid) -> f64 {
    let origin = s.points.first().copied().unwrap_or_default();
    s.faces.iter().map(|f| f.loops.iter().map(|l| dot(newell(&s.points, l), sub(s.points[f.loops[0][0]], origin))).sum::<f64>()).sum::<f64>() / 6.0
}

impl Mesh {
    fn volume(&self) -> f64 {
        let origin = self.points.first().copied().unwrap_or_default();
        let at = |i: usize| sub(self.points[i], origin);
        self.tris.iter().map(|(t, _)| dot(at(t[0]), tri::cross(at(t[1]), at(t[2])))).sum::<f64>() / 6.0
    }
}

/// A solid's triangles, its faces numbered in `groups`. The faces of what is taken away look the
/// other way in the result, so `flipped` numbers them by the plane turned round.
fn mesh(s: &Solid, name: &str, flipped: bool, size: f64, groups: &mut Vec<Group>) -> Result<Mesh, String> {
    let wrong = |what: &str| Err(format!("{name} {what}"));
    if s.faces.is_empty() {
        return wrong("has no faces");
    }
    if s.faces.iter().any(|f| f.loops.is_empty() || f.loops.iter().any(|l| l.len() < 3)) {
        return wrong("has a face with fewer than three points");
    }
    if !closed(s) {
        return wrong("is not closed");
    }
    let v = volume(s);
    if v <= 0.0 || v.is_nan() {
        return wrong("is inside out or has no volume");
    }
    let cuts = cut(s).map_err(|(i, e)| format!("{name} has a face, {i}, that {e}"))?;
    let mut m = Mesh { points: s.points.clone(), tris: vec![] };
    let mut of = vec![];
    for (i, (f, tris)) in s.faces.iter().zip(cuts).enumerate() {
        let n = newell(&s.points, &f.loops[0]);
        let corner = s.points[f.loops[0][0]];
        let Some(plane) = Plane::new(if flipped { n.map(|x| -x) } else { n }, corner) else { return wrong(&format!("has a face, {i}, with no area")) };
        let off = |p: &Plane| f.loops.iter().flatten().fold(0.0f64, |m, &i| m.max(p.height(s.points[i]).abs()));
        if off(&plane) > FLAT {
            return wrong(&format!("has a face, {i}, that is not flat"));
        }
        let alike = |g: &Group| g.look == f.look && dot(g.plane.normal, plane.normal) > 0.9 && off(&g.plane) <= same(size);
        let g = groups.iter().position(alike).unwrap_or_else(|| {
            groups.push(Group { plane, look: f.look });
            groups.len() - 1
        });
        for t in tris {
            m.tris.push((t, g));
            of.push(i);
        }
    }
    split_shared(&mut m, &mut of);
    Ok(m)
}

type Triangles = Vec<[usize; 3]>;

/// Every face's triangles. Where a face touches one of its own edges with a corner, its
/// triangles stop there, so the face across that edge gets the corner on its outline too.
/// The error has the number of the face it is about.
fn cut(s: &Solid) -> Result<Vec<Triangles>, (usize, String)> {
    let mut loops: Vec<Vec<Vec<usize>>> = s.faces.iter().map(|f| f.loops.clone()).collect();
    let across: HashMap<(usize, usize), usize> = loops.iter().enumerate().flat_map(|(i, l)| edges(l).map(move |e| (e, i)).collect::<Vec<_>>()).collect();
    let mut out: Vec<Triangles> = vec![vec![]; loops.len()];
    let mut todo: Vec<usize> = (0..loops.len()).rev().collect();
    while let Some(i) = todo.pop() {
        out[i] = tri::face(&s.points, &loops[i]).map_err(|e| (i, e))?;
        let sides: BTreeSet<(usize, usize)> = out[i].iter().flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]).collect();
        for (a, b) in edges(&loops[i].clone()).filter(|e| !sides.contains(e)) {
            let d = sub(s.points[b], s.points[a]);
            let along = |p: usize| dot(sub(s.points[p], s.points[a]), d) / dot(d, d);
            let mut way = vec![a];
            while let Some(&at) = way.last().filter(|p| **p != b) {
                let straight = |p: usize| {
                    let off = tri::cross(sub(s.points[p], s.points[a]), d);
                    p == b || along(p) > along(at) && along(p) < 1.0 && dot(off, off) <= dot(d, d) * FLAT * FLAT
                };
                let on = sides.range((at, 0)..(at + 1, 0)).map(|e| e.1).filter(|p| straight(*p) && !sides.contains(&(*p, at)));
                let Some(next) = on.min_by(|p, q| along(*p).total_cmp(&along(*q))) else { break };
                way.push(next);
            }
            if way.last() != Some(&b) {
                continue;
            }
            let Some(&j) = across.get(&(b, a)) else { continue };
            for l in &mut loops[j] {
                if let Some(k) = (0..l.len()).find(|k| l[*k] == b && l[(k + 1) % l.len()] == a) {
                    l.splice(k + 1..k + 1, way[1..way.len() - 1].iter().rev().copied());
                    todo.push(j);
                }
            }
        }
    }
    Ok(out)
}

/// Two faces of a solid that touches itself can both be cut between the same two points, which
/// makes an edge of four triangles. The cuts get a point of their own in the middle; it goes
/// again when the triangles are put back together.
fn split_shared(m: &mut Mesh, of: &mut Vec<usize>) {
    let key = |a: usize, b: usize| (a.min(b), a.max(b));
    let mut by: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for (i, (t, _)) in m.tris.iter().enumerate() {
        (0..3).for_each(|k| by.entry(key(t[k], t[(k + 1) % 3])).or_default().push(i));
    }
    for (e, tris) in by.into_iter().filter(|e| e.1.len() > 2) {
        // The faces with two triangles here have a cut on it; an edge between faces has one each.
        let owners: BTreeSet<usize> = tris.iter().map(|i| of[*i]).collect();
        for f in owners {
            // Look again: an earlier split may have changed which triangles these are.
            let here: Vec<usize> = (0..m.tris.len()).filter(|&i| of[i] == f && (0..3).any(|k| key(m.tris[i].0[k], m.tris[i].0[(k + 1) % 3]) == e)).collect();
            if here.len() != 2 {
                continue;
            }
            let (p, q) = (m.points[e.0], m.points[e.1]);
            m.points.push([0, 1, 2].map(|k| (p[k] + q[k]) / 2.0));
            let mid = m.points.len() - 1;
            for i in here {
                let (t, g) = m.tris[i];
                let k = (0..3).find(|k| key(t[*k], t[(k + 1) % 3]) == e).unwrap_or(0);
                let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                m.tris[i].0 = [a, mid, c];
                m.tris.push(([mid, b, c], g));
                of.push(f);
            }
        }
    }
}

fn run(a: &Mesh, b: &Mesh, op: Op) -> Result<Mesh, String> {
    let op = match op {
        Op::Union => OpType::Add,
        Op::Subtract => OpType::Subtract,
        Op::Intersect => OpType::Intersect,
    };
    // Solids that go through themselves can still make the library panic. Where the build
    // unwinds that is caught here; the browser's doesn't.
    let r = std::panic::catch_unwind(|| compute_boolean(&manifold(a)?, &manifold(b)?, op)).unwrap_or_else(|_| Err(NO_SOLID.into()));
    let r = match r {
        // What it says when no triangle is left.
        Err(e) if e.starts_with("empty ") => return Ok(Mesh::default()),
        r => r.map_err(|_| NO_SOLID.to_string())?,
    };
    let mut m = Mesh { points: r.ps.iter().map(|p| [p.x, p.y, p.z]).collect(), tris: vec![] };
    for (h, v) in r.hs.as_chunks::<3>().0.iter().zip(r.vals.as_chunks::<3>().0) {
        // The number at each corner, which is the same at all three.
        let g = v[0].round();
        if v.iter().any(|x| (x - g).abs() > 1e-3) {
            return Err(NO_SOLID.into());
        }
        m.tris.push(([h[0].tail, h[1].tail, h[2].tail], g as usize));
    }
    Ok(m)
}

fn manifold(m: &Mesh) -> Result<Manifold, String> {
    let points: Vec<f64> = m.points.iter().flatten().copied().collect();
    let tris: Vec<usize> = m.tris.iter().flat_map(|t| t.0).collect();
    let numbers: Vec<f64> = m.tris.iter().flat_map(|t| [t.1 as f64; 3]).collect();
    let mut r = Manifold::new_unmerged(&points, &tris, &numbers)?;
    // The library simplifies across triangles it takes for one face. It goes by their planes,
    // which would move a border between two looks, so give it our numbers instead.
    for i in 0..r.nf {
        r.coplanar[i] = r.vals[3 * i].round() as i32;
    }
    Ok(r)
}

/// The triangles of each number put together into faces.
fn faces(m: &Mesh, groups: &[Group], size: f64) -> Result<Solid, String> {
    let near = size * NEAR;
    let place = weld(m, near);
    let tris: Vec<([usize; 3], usize)> = m.tris.iter().map(|(t, g)| (t.map(|i| place[i]), *g)).filter(|(t, _)| t[0] != t[1] && t[1] != t[2] && t[2] != t[0]).collect();
    let (on, flat) = slivers(&m.points, &tris, near);
    let mut net: BTreeMap<usize, BTreeMap<(usize, usize), i32>> = BTreeMap::new();
    for (t, g) in tris.iter().zip(flat).filter(|x| !x.1).map(|x| x.0) {
        let e = net.entry(*g).or_default();
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let mut walk = vec![a];
            match on.get(&(a.min(b), a.max(b))) {
                Some(mid) if a < b => walk.extend(mid),
                Some(mid) => walk.extend(mid.iter().rev()),
                None => {}
            }
            walk.push(b);
            for w in walk.windows(2) {
                *e.entry((w[0], w[1])).or_default() += 1;
                *e.entry((w[1], w[0])).or_default() -= 1;
            }
        }
    }
    let mut traced: BTreeMap<usize, Vec<Vec<usize>>> = BTreeMap::new();
    let mut todo: Vec<usize> = net.keys().copied().collect();
    while let Some(g) = todo.pop() {
        let group = groups.get(g).ok_or(NO_SOLID)?;
        let left = net[&g].iter().filter(|x| *x.1 > 0).flat_map(|(e, n)| (0..*n).map(move |_| *e));
        let loops = trace(left, &|i| group.plane.flat(m.points[i]))?;
        // Two points in one place, each on its way to the spike's end or back: one point.
        if let Some((one, other)) = loops.iter().find_map(|l| twins(&m.points, l, near)) {
            let name = |i: usize| if i == other { one } else { i };
            for (g, e) in &mut net {
                if e.keys().any(|(a, b)| *a == other || *b == other) {
                    let mut new: BTreeMap<(usize, usize), i32> = BTreeMap::new();
                    e.iter().filter(|((a, b), _)| name(*a) != name(*b)).for_each(|((a, b), n)| *new.entry((name(*a), name(*b))).or_default() += n);
                    *e = new;
                    todo.push(*g);
                }
            }
            todo.sort_unstable();
            todo.dedup();
            continue;
        }
        let Some((long, stop)) = loops.iter().find_map(|l| fold(&m.points, l, near)) else {
            traced.insert(g, loops);
            continue;
        };
        for (g, e) in &mut net {
            for (a, b) in [long, (long.1, long.0)] {
                let n = e.remove(&(a, b)).unwrap_or(0);
                if n != 0 {
                    for (a, b) in [(a, stop), (stop, b)] {
                        *e.entry((a, b)).or_default() += n;
                    }
                    todo.push(*g);
                }
            }
        }
        todo.sort_unstable();
        todo.dedup();
    }
    let mut out = vec![];
    for (g, loops) in traced {
        let group = &groups[g];
        let flat = |i: usize| group.plane.flat(m.points[i]);
        let (outer, holes): (Vec<_>, Vec<_>) = loops.into_iter().map(|l| (area(&l, &flat), l)).partition(|l| l.0 >= 0.0);
        let mut made: Vec<(f64, Face)> = outer.into_iter().map(|(size, l)| (size, Face { loops: vec![l], look: group.look })).collect();
        for (_, h) in holes {
            let (p, q) = (flat(h[0]), flat(h[1]));
            let mid = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
            let around = made.iter_mut().filter(|f| within(&f.1.loops[0], &flat, mid)).min_by(|a, b| a.0.total_cmp(&b.0));
            around.ok_or(NO_SOLID)?.1.loops.push(h);
        }
        out.extend(made.into_iter().map(|f| f.1));
    }
    Ok(lean(&m.points, out, near))
}

/// For each point the one it goes by: triangles with two corners in one place
/// join those.
fn weld(m: &Mesh, near: f64) -> Vec<usize> {
    let mut to: Vec<usize> = (0..m.points.len()).collect();
    fn root(to: &mut [usize], mut i: usize) -> usize {
        while to[i] != i {
            to[i] = to[to[i]];
            i = to[i];
        }
        i
    }
    for (t, _) in &m.tris {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let d = sub(m.points[a], m.points[b]);
            if dot(d, d) <= near * near {
                let (a, b) = (root(&mut to, a), root(&mut to, b));
                to[a.max(b)] = a.min(b);
            }
        }
    }
    (0..to.len()).map(|i| root(&mut to, i)).collect()
}

/// Where a loop turns back to the place it came from, by another point there: the two points.
fn twins(points: &[V3], l: &[usize], near: f64) -> Option<(usize, usize)> {
    (0..l.len()).find_map(|i| {
        let (p, r) = (l[(i + l.len() - 1) % l.len()], l[(i + 1) % l.len()]);
        let d = sub(points[p], points[r]);
        (p != r && dot(d, d) <= near * near).then_some((p.min(r), p.max(r)))
    })
}

/// Where a loop turns straight back on itself: the longer of the two edges there, and the end of
/// the shorter, which lies on it.
fn fold(points: &[V3], l: &[usize], near: f64) -> Option<((usize, usize), usize)> {
    (0..l.len()).find_map(|i| {
        let (p, q, r) = (l[(i + l.len() - 1) % l.len()], l[i], l[(i + 1) % l.len()]);
        let (d, e) = (sub(points[p], points[q]), sub(points[r], points[q]));
        let (long, short, far, stop) = if dot(d, d) > dot(e, e) { (d, e, p, r) } else { (e, d, r, p) };
        let across = tri::cross(long, short);
        let left = sub(long, short);
        let back = p != r && dot(d, e) > 0.0 && dot(across, across) <= near * near * dot(long, long) && dot(left, left) > near * near;
        back.then_some(((q, far), stop))
    })
}

/// The points on an edge, from its lower point number to the higher.
type Between = HashMap<(usize, usize), Vec<usize>>;

/// Which triangles have no width, and for the edges of those the points that lie on them, from
/// the lower point number to the higher. A triangle without width has a long side that passes
/// its third point; the face across that side has to stop there once the triangle is gone.
fn slivers(points: &[V3], tris: &[([usize; 3], usize)], near: f64) -> (Between, Vec<bool>) {
    let key = |a: usize, b: usize| (a.min(b), a.max(b));
    let sides = |t: &[usize; 3]| [key(t[0], t[1]), key(t[1], t[2]), key(t[2], t[0])];
    let flat: Vec<bool> = tris
        .iter()
        .map(|(t, _)| {
            let [a, b, c] = t.map(|i| points[i]);
            let across = tri::cross(sub(b, a), sub(c, a));
            let long = [sub(b, a), sub(c, b), sub(a, c)].map(|d| dot(d, d)).into_iter().fold(0.0, f64::max);
            dot(across, across) <= near * near * long
        })
        .collect();
    let mut by: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    for (i, (t, _)) in tris.iter().enumerate().filter(|x| flat[x.0]) {
        sides(t).into_iter().for_each(|e| by.entry(e).or_default().push(i));
    }
    let mut on = HashMap::new();
    let mut done = vec![false; tris.len()];
    for first in (0..tris.len()).filter(|i| flat[*i]) {
        // All that hang together lie on one line.
        let (mut line, mut todo) = (vec![], vec![first]);
        while let Some(i) = todo.pop() {
            if !std::mem::replace(&mut done[i], true) {
                line.push(i);
                todo.extend(sides(&tris[i].0).iter().flat_map(|e| &by[e]));
            }
        }
        let its: BTreeSet<usize> = line.iter().flat_map(|i| tris[*i].0).collect();
        for (a, b) in line.iter().flat_map(|i| sides(&tris[*i].0)) {
            let d = sub(points[b], points[a]);
            let along = |i: usize| dot(sub(points[i], points[a]), d) / dot(d, d);
            let mut mid: Vec<usize> = its.iter().copied().filter(|i| *i != a && *i != b && along(*i) > 0.0 && along(*i) < 1.0).collect();
            mid.sort_by(|p, q| along(*p).total_cmp(&along(*q)));
            on.insert((a, b), mid);
        }
    }
    (on, flat)
}

/// Edges walked into loops that pass each point once: where pieces meet in a point, the walk
/// keeps to the left, and a point met again closes a loop of its own.
fn trace(edges: impl Iterator<Item = (usize, usize)>, flat: &impl Fn(usize) -> [f64; 2]) -> Result<Vec<Vec<usize>>, String> {
    let mut outs: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    edges.for_each(|(a, b)| outs.entry(a).or_default().push(b));
    let mut loops = vec![];
    while let Some((&start, _)) = outs.first_key_value() {
        let mut l = vec![start];
        while let Some(&at) = l.last() {
            let next = outs.get_mut(&at).ok_or(NO_SOLID)?;
            let i = match l.len() {
                1 => 0,
                n => {
                    let (p, c) = (flat(l[n - 2]), flat(at));
                    let turn = |b: usize| {
                        let (d, e) = ([c[0] - p[0], c[1] - p[1]], flat(b));
                        let e = [e[0] - c[0], e[1] - c[1]];
                        (d[0] * e[1] - d[1] * e[0]).atan2(d[0] * e[0] + d[1] * e[1])
                    };
                    (0..next.len()).max_by(|a, b| turn(next[*a]).total_cmp(&turn(next[*b]))).unwrap_or(0)
                }
            };
            let b = next.swap_remove(i);
            if next.is_empty() {
                outs.remove(&at);
            }
            match l.iter().position(|x| *x == b) {
                None => l.push(b),
                Some(0) => {
                    loops.push(l);
                    break;
                }
                Some(k) => {
                    let tail = l.split_off(k + 1);
                    loops.push([b].into_iter().chain(tail).collect());
                }
            }
        }
    }
    Ok(loops)
}

fn area(l: &[usize], flat: &impl Fn(usize) -> [f64; 2]) -> f64 {
    (0..l.len()).map(|i| (flat(l[i]), flat(l[(i + 1) % l.len()]))).map(|(p, q)| p[0] * q[1] - p[1] * q[0]).sum::<f64>() / 2.0
}

fn within(l: &[usize], flat: &impl Fn(usize) -> [f64; 2], p: [f64; 2]) -> bool {
    let crossed = (0..l.len()).filter(|&i| {
        let (a, b) = (flat(l[i]), flat(l[(i + 1) % l.len()]));
        (a[1] > p[1]) != (b[1] > p[1]) && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
    });
    crossed.count() % 2 == 1
}

/// The faces without the points that only stop on a straight edge, in every loop that has them,
/// and with the points that are left renumbered.
fn lean(points: &[V3], mut faces: Vec<Face>, near: f64) -> Solid {
    let mut needed: BTreeSet<usize> = BTreeSet::new();
    for l in faces.iter().flat_map(|f| &f.loops) {
        for i in 0..l.len() {
            let (a, p, b) = (points[l[(i + l.len() - 1) % l.len()]], points[l[i]], points[l[(i + 1) % l.len()]]);
            let (d, e) = (sub(b, a), sub(p, a));
            let across = tri::cross(d, e);
            let straight = dot(across, across) <= near * near * dot(d, d) && dot(e, sub(b, p)) > 0.0;
            if !straight {
                needed.insert(l[i]);
            }
        }
    }
    for f in &mut faces {
        f.loops.iter_mut().for_each(|l| l.retain(|i| needed.contains(i)));
    }
    faces.retain(|f| f.loops[0].len() > 2);
    renumbered(points, faces)
}

fn renumbered(points: &[V3], mut faces: Vec<Face>) -> Solid {
    let mut out = vec![];
    let mut number: HashMap<usize, usize> = HashMap::new();
    for i in faces.iter_mut().flat_map(|f| &mut f.loops).flatten() {
        *i = *number.entry(*i).or_insert_with(|| {
            out.push(points[*i]);
            out.len() - 1
        });
    }
    Solid { points: out, faces }
}

/// The solid's parts that share no point, each a solid of its own; a hollow goes to the part it
/// is in. Parts without any thickness go.
fn pieces(s: Solid, size: f64) -> Result<Vec<Solid>, String> {
    let mut part: Vec<usize> = (0..s.points.len()).collect();
    loop {
        let mut changed = false;
        for f in &s.faces {
            let low = f.loops.iter().flatten().map(|i| part[*i]).min().unwrap_or(0);
            for &i in f.loops.iter().flatten() {
                changed |= part[i] != low;
                part[i] = low;
            }
        }
        if !changed {
            break;
        }
    }
    let mut parts: BTreeMap<usize, Vec<Face>> = BTreeMap::new();
    let mut order = vec![];
    for f in s.faces {
        let k = part[f.loops[0][0]];
        if !parts.contains_key(&k) {
            order.push(k);
        }
        parts.entry(k).or_default().push(f);
    }
    let (mut solid, mut hollow) = (vec![], vec![]);
    for k in order {
        let one = Solid { points: s.points.clone(), faces: parts.remove(&k).unwrap_or_default() };
        let v = volume(&one);
        // A sheet with two sides and nothing between is no part. The error of a sum over faces
        // as wide as the solid is far below this.
        let thin = size.powi(3) * 1e-12;
        if v > thin {
            solid.push((v, one));
        } else if v < -thin {
            hollow.push(one);
        }
    }
    for h in hollow {
        // Its points may touch the part round it, so ask of all of them and take the middle.
        let around = |o: &Solid| {
            let mut turns: Vec<f64> = h.faces.iter().map(|f| wound(o, h.points[f.loops[0][0]])).collect();
            turns.sort_by(f64::total_cmp);
            turns[turns.len() / 2] > 0.5
        };
        let home = solid.iter_mut().filter(|o| around(&o.1)).min_by(|a, b| a.0.total_cmp(&b.0)).ok_or(NO_SOLID)?;
        home.1.faces.extend(h.faces);
    }
    Ok(solid.into_iter().map(|(_, o)| renumbered(&o.points, o.faces)).collect())
}

/// How often the solid's surface goes round p: 1 inside, 0 outside.
fn wound(s: &Solid, p: V3) -> f64 {
    let mut sum = 0.0;
    for f in &s.faces {
        for t in tri::face(&s.points, &f.loops).unwrap_or_default() {
            let [a, b, c] = t.map(|i| sub(s.points[i], p));
            let [la, lb, lc] = [a, b, c].map(|v| dot(v, v).sqrt());
            sum += 2.0 * dot(a, tri::cross(b, c)).atan2(la * lb * lc + dot(a, b) * lc + dot(b, c) * la + dot(c, a) * lb);
        }
    }
    sum / (4.0 * std::f64::consts::PI)
}

#[cfg(test)]
#[path = "boolean_tests.rs"]
mod tests;
