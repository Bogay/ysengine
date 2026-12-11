//! The geometry, on plain Rust data: a mesh as flat attribute lists with
//! triangle indices, as the `mesh-make` effect takes it. No YS here, so it is
//! tested on its own.

use std::collections::{BTreeMap, HashMap};

/// A triangle mesh: `positions` x y z per vertex, `indices` three per
/// triangle. The other attributes are per vertex too, or empty.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub positions: Vec<f64>,
    pub normals: Vec<f64>,
    pub colors: Vec<f64>,
    pub uvs: Vec<f64>,
    pub indices: Vec<usize>,
}

/// Floats per vertex of each attribute, in the order `Mesh` lists them.
const WIDTHS: [usize; 4] = [3, 3, 4, 2];

pub type V3 = [f64; 3];

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn scale(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn len(a: V3) -> f64 {
    dot(a, a).sqrt()
}

impl Mesh {
    pub fn vertex_count(&self) -> usize {
        self.positions.len() / 3
    }

    pub fn pos(&self, i: usize) -> V3 {
        [self.positions[3 * i], self.positions[3 * i + 1], self.positions[3 * i + 2]]
    }

    fn attrs(&self) -> [&Vec<f64>; 4] {
        [&self.positions, &self.normals, &self.colors, &self.uvs]
    }

    fn attrs_mut(&mut self) -> [&mut Vec<f64>; 4] {
        [&mut self.positions, &mut self.normals, &mut self.colors, &mut self.uvs]
    }

    /// Which attributes this mesh has (positions always).
    fn has(&self) -> [bool; 4] {
        let a = self.attrs();
        [true, !a[1].is_empty(), !a[2].is_empty(), !a[3].is_empty()]
    }

    /// Check the lists fit together. Returns a message for the first problem.
    pub fn check(&self) -> Result<(), String> {
        if !self.positions.len().is_multiple_of(3) {
            return Err("positions is not a multiple of 3 long".into());
        }
        let n = self.vertex_count();
        for (k, (a, w)) in self.attrs().iter().zip(WIDTHS).enumerate().skip(1) {
            if !a.is_empty() && a.len() != n * w {
                return Err(format!("{} has {} numbers, want {} ({} per vertex)", ["", "normals", "colors", "uvs"][k], a.len(), n * w, w));
            }
        }
        if !self.indices.len().is_multiple_of(3) {
            return Err("indices is not a multiple of 3 long".into());
        }
        if let Some(i) = self.indices.iter().find(|i| **i >= n) {
            return Err(format!("index {i} is past the {n} vertices"));
        }
        Ok(())
    }
}

/// Builds a mesh vertex by vertex, keeping only the attributes `has` names.
struct Builder {
    m: Mesh,
    has: [bool; 4],
}

impl Builder {
    fn new(has: [bool; 4]) -> Builder {
        Builder { m: Mesh::default(), has }
    }

    fn push(&mut self, attrs: [&[f64]; 4]) -> usize {
        let i = self.m.vertex_count();
        let has = self.has;
        for (k, dst) in self.m.attrs_mut().into_iter().enumerate() {
            if has[k] {
                dst.extend_from_slice(attrs[k]);
            }
        }
        i
    }
}

/// Vertex `i`'s attributes, each as a slice (empty where the mesh has none).
fn vertex(m: &Mesh, i: usize) -> [Vec<f64>; 4] {
    let mut out: [Vec<f64>; 4] = Default::default();
    for (k, a) in m.attrs().iter().enumerate() {
        if !a.is_empty() {
            out[k] = a[i * WIDTHS[k]..(i + 1) * WIDTHS[k]].to_vec();
        }
    }
    out
}

fn lerp(a: &[f64], b: &[f64], t: f64) -> Vec<f64> {
    a.iter().zip(b).map(|(x, y)| x + (y - x) * t).collect()
}

/// A plane: points with `dot(n, p) == d` are on it; `n` has length 1.
#[derive(Clone, Copy, Debug)]
pub struct Plane {
    pub n: V3,
    pub d: f64,
}

impl Plane {
    pub fn new(point: V3, normal: V3) -> Option<Plane> {
        let l = len(normal);
        (l > 1e-12).then(|| {
            let n = scale(normal, 1.0 / l);
            Plane { n, d: dot(n, point) }
        })
    }

    fn dist(&self, p: V3) -> f64 {
        dot(self.n, p) - self.d
    }
}

/// How a cut cap is coloured and textured.
#[derive(Clone, Debug)]
pub struct CapLook {
    /// The cap's vertex colour, when the mesh has colours.
    pub color: [f64; 4],
    /// Cap uvs are the plane coordinates times this.
    pub uv_scale: f64,
}

impl Default for CapLook {
    fn default() -> CapLook {
        CapLook { color: [1.0, 1.0, 1.0, 1.0], uv_scale: 1.0 }
    }
}

/// One side of a cut, being built: the mesh and, for each source vertex
/// and each cut edge, its index in it.
struct Side {
    b: Builder,
    from_vertex: HashMap<usize, usize>,
    from_edge: HashMap<(usize, usize), usize>,
}

impl Side {
    fn new(has: [bool; 4]) -> Side {
        Side { b: Builder::new(has), from_vertex: HashMap::new(), from_edge: HashMap::new() }
    }

    fn vertex(&mut self, m: &Mesh, i: usize) -> usize {
        if let Some(&j) = self.from_vertex.get(&i) {
            return j;
        }
        let v = vertex(m, i);
        let j = self.b.push([&v[0], &v[1], &v[2], &v[3]]);
        self.from_vertex.insert(i, j);
        j
    }

    fn edge(&mut self, m: &Mesh, a: usize, b: usize, t: f64) -> usize {
        let key = (a.min(b), a.max(b));
        if let Some(&j) = self.from_edge.get(&key) {
            return j;
        }
        let (va, vb) = (vertex(m, a), vertex(m, b));
        let mixed: Vec<Vec<f64>> = (0..4).map(|k| lerp(&va[k], &vb[k], t)).collect();
        let j = self.b.push([&mixed[0], &mixed[1], &mixed[2], &mixed[3]]);
        self.from_edge.insert(key, j);
        j
    }
}

/// A point of a clipped triangle: a source vertex, or where edge (a, b) meets the plane.
#[derive(Clone, Copy)]
enum Pt {
    V(usize),
    E(usize, usize, f64),
}

/// Cut `m` by `plane`. Returns (front, back): the parts on the side the
/// normal points to, and the other. Where the cut goes through closed
/// surfaces, each part gets a flat cap over the hole, facing out of it.
pub fn slice(m: &Mesh, plane: Plane, cap: Option<&CapLook>) -> (Mesh, Mesh) {
    let n = m.vertex_count();
    // Distances, with points very near the plane put on it, so slivers don't appear.
    let size = (0..n).map(|i| len(m.pos(i))).fold(1.0, f64::max);
    let eps = 1e-9 * size;
    let dist: Vec<f64> = (0..n)
        .map(|i| {
            let d = plane.dist(m.pos(i));
            if d.abs() <= eps { 0.0 } else { d }
        })
        .collect();
    let has = m.has();
    let (mut front, mut back) = (Side::new(has), Side::new(has));
    let mut segments: Vec<(V3, V3)> = Vec::new();
    for t in m.indices.chunks_exact(3) {
        let tri = [t[0], t[1], t[2]];
        let ds = tri.map(|i| dist[i]);
        // An edge lying in the plane is part of the cut, though the triangle is all on one side.
        let on: Vec<usize> = (0..3).filter(|k| ds[*k] == 0.0).collect();
        if on.len() == 2 {
            segments.push((m.pos(tri[on[0]]), m.pos(tri[on[1]])));
        }
        if ds.iter().all(|d| *d >= 0.0) && ds.iter().any(|d| *d > 0.0) {
            push_tri(&mut front, m, &tri.map(Pt::V));
            continue;
        }
        if ds.iter().all(|d| *d <= 0.0) && ds.iter().any(|d| *d < 0.0) {
            push_tri(&mut back, m, &tri.map(Pt::V));
            continue;
        }
        if ds.iter().all(|d| *d == 0.0) {
            // A triangle lying in the plane: it belongs to whichever side it faces away from.
            let (a, b, c) = (m.pos(tri[0]), m.pos(tri[1]), m.pos(tri[2]));
            let side = if dot(cross(sub(b, a), sub(c, a)), plane.n) < 0.0 { &mut front } else { &mut back };
            push_tri(side, m, &tri.map(Pt::V));
            continue;
        }
        // It straddles: clip it against each side.
        let mut f_poly = Vec::new();
        let mut b_poly = Vec::new();
        let mut cut = Vec::new();
        for k in 0..3 {
            let (i, j) = (tri[k], tri[(k + 1) % 3]);
            let (di, dj) = (dist[i], dist[j]);
            if di >= 0.0 {
                f_poly.push(Pt::V(i));
            }
            if di <= 0.0 {
                b_poly.push(Pt::V(i));
            }
            if di == 0.0 {
                cut.push(m.pos(i));
            }
            if (di > 0.0 && dj < 0.0) || (di < 0.0 && dj > 0.0) {
                // From the lower index, so the triangle on the other side of this edge gets the
                // very same t and point, and the cut's segments join up exactly.
                let (lo, hi) = (i.min(j), i.max(j));
                let t = dist[lo] / (dist[lo] - dist[hi]);
                let p = Pt::E(lo, hi, t);
                f_poly.push(p);
                b_poly.push(p);
                cut.push(lerp(&m.pos(lo), &m.pos(hi), t).try_into().unwrap());
            }
        }
        for (side, poly) in [(&mut front, &f_poly), (&mut back, &b_poly)] {
            for k in 1..poly.len().saturating_sub(1) {
                push_tri(side, m, &[poly[0], poly[k], poly[k + 1]]);
            }
        }
        if cut.len() == 2 {
            segments.push((cut[0], cut[1]));
        }
    }
    if let Some(look) = cap {
        for lp in loops(&segments, eps.max(1e-12) * 1e3) {
            add_cap(&mut front.b, &lp, plane, look, true);
            add_cap(&mut back.b, &lp, plane, look, false);
        }
    }
    (front.b.m, back.b.m)
}

fn push_tri(side: &mut Side, m: &Mesh, pts: &[Pt; 3]) {
    let idx = pts.map(|p| match p {
        Pt::V(i) => side.vertex(m, i),
        Pt::E(a, b, t) => {
            // Keyed by the edge whichever way round it was walked, so t is from the lower index.
            let (lo, hi, t) = if a < b { (a, b, t) } else { (b, a, 1.0 - t) };
            side.edge(m, lo, hi, t)
        }
    });
    if idx[0] != idx[1] && idx[1] != idx[2] && idx[0] != idx[2] {
        side.b.m.indices.extend(idx);
    }
}

/// Join cut segments into closed loops, welding ends closer than `tol`.
/// Open chains (the edge of an open surface) are left out: there is no hole to cap.
fn loops(segments: &[(V3, V3)], tol: f64) -> Vec<Vec<V3>> {
    let q = |p: V3| -> (i64, i64, i64) { ((p[0] / tol).round() as i64, (p[1] / tol).round() as i64, (p[2] / tol).round() as i64) };
    let mut points: BTreeMap<(i64, i64, i64), V3> = BTreeMap::new();
    let mut next: BTreeMap<(i64, i64, i64), Vec<(i64, i64, i64)>> = BTreeMap::new();
    for (a, b) in segments {
        let (ka, kb) = (q(*a), q(*b));
        if ka == kb {
            continue;
        }
        points.entry(ka).or_insert(*a);
        points.entry(kb).or_insert(*b);
        next.entry(ka).or_default().push(kb);
        next.entry(kb).or_default().push(ka);
    }
    let mut used: std::collections::BTreeSet<((i64, i64, i64), (i64, i64, i64))> = Default::default();
    let mut out = Vec::new();
    let starts: Vec<_> = next.keys().copied().collect();
    for start in starts {
        let mut path = vec![start];
        let mut cur = start;
        let mut closed = false;
        while let Some(&nb) = next[&cur].iter().find(|nb| !used.contains(&(cur.min(**nb), cur.max(**nb)))) {
            used.insert((cur.min(nb), cur.max(nb)));
            if nb == start {
                closed = true;
                break;
            }
            path.push(nb);
            cur = nb;
        }
        if closed && path.len() >= 3 {
            out.push(path.iter().map(|k| points[k]).collect());
        }
    }
    out
}

/// Two unit vectors across the plane, so (u, v, n) is right handed.
fn basis(n: V3) -> (V3, V3) {
    let a = if n[0].abs() < 0.9 { [1.0, 0.0, 0.0] } else { [0.0, 1.0, 0.0] };
    let u = cross(a, n);
    let u = scale(u, 1.0 / len(u));
    (u, cross(n, u))
}

/// Cover the loop with triangles facing `-n` (on the front part, whose hole looks back
/// along the normal) or `n` (the back part), wound counter-clockwise seen from outside.
fn add_cap(b: &mut Builder, lp: &[V3], plane: Plane, look: &CapLook, front: bool) {
    let (u, v) = basis(plane.n);
    let flat: Vec<[f64; 2]> = lp.iter().map(|p| [dot(*p, u), dot(*p, v)]).collect();
    let Some(tris) = ear_clip(&flat) else { return };
    let normal = if front { scale(plane.n, -1.0) } else { plane.n };
    let base = b.m.vertex_count();
    for (p, f) in lp.iter().zip(&flat) {
        let uv = [f[0] * look.uv_scale, f[1] * look.uv_scale];
        b.push([p, &normal, &look.color, &uv]);
    }
    // ear_clip winds counter-clockwise in (u, v), which faces +n.
    for t in tris {
        let t = if front { [t[0], t[2], t[1]] } else { t };
        b.m.indices.extend(t.map(|i| base + i));
    }
}

fn area2(p: &[[f64; 2]]) -> f64 {
    let n = p.len();
    (0..n).map(|i| p[i][0] * p[(i + 1) % n][1] - p[(i + 1) % n][0] * p[i][1]).sum()
}

/// Triangulate a simple polygon (no holes) by clipping ears. Triangles come
/// counter-clockwise whichever way the polygon runs. None if it is degenerate.
pub fn ear_clip(poly: &[[f64; 2]]) -> Option<Vec<[usize; 3]>> {
    if poly.len() < 3 {
        return None;
    }
    let mut idx: Vec<usize> = (0..poly.len()).collect();
    if area2(poly) < 0.0 {
        idx.reverse();
    }
    let cross2 = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let inside = |p: [f64; 2], a: [f64; 2], b: [f64; 2], c: [f64; 2]| cross2(a, b, p) >= 0.0 && cross2(b, c, p) >= 0.0 && cross2(c, a, p) >= 0.0;
    let mut out = Vec::new();
    let mut guard = 0;
    while idx.len() > 3 {
        guard += 1;
        if guard > 4 * poly.len() * poly.len() {
            break;
        }
        let n = idx.len();
        let mut clipped = false;
        for k in 0..n {
            let (ia, ib, ic) = (idx[(k + n - 1) % n], idx[k], idx[(k + 1) % n]);
            let (a, b, c) = (poly[ia], poly[ib], poly[ic]);
            if cross2(a, b, c) <= 0.0 {
                continue;
            }
            let blocked = idx.iter().any(|&j| j != ia && j != ib && j != ic && poly[j] != a && poly[j] != b && poly[j] != c && inside(poly[j], a, b, c));
            if blocked {
                continue;
            }
            out.push([ia, ib, ic]);
            idx.remove(k);
            clipped = true;
            break;
        }
        if !clipped {
            // Nothing convex left that is an ear (a self-touching loop): fan the rest.
            for k in 1..idx.len() - 1 {
                out.push([idx[0], idx[k], idx[k + 1]]);
            }
            idx.truncate(2);
        }
    }
    if idx.len() == 3 {
        out.push([idx[0], idx[1], idx[2]]);
    }
    (!out.is_empty()).then_some(out)
}

/// Split a mesh into the parts that share no vertex position.
pub fn islands(m: &Mesh) -> Vec<Mesh> {
    let n = m.vertex_count();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let union = |p: &mut Vec<usize>, a: usize, b: usize| {
        let (ra, rb) = (find(p, a), find(p, b));
        if ra != rb {
            let (lo, hi) = (ra.min(rb), ra.max(rb));
            p[hi] = lo;
        }
    };
    // Vertices at one position are one (a mesh with split normals or uvs keeps them apart).
    let mut at: BTreeMap<[u64; 3], usize> = BTreeMap::new();
    for i in 0..n {
        let k = m.pos(i).map(f64::to_bits);
        match at.get(&k) {
            Some(&j) => union(&mut parent, i, j),
            None => {
                at.insert(k, i);
            }
        }
    }
    for t in m.indices.chunks_exact(3) {
        union(&mut parent, t[0], t[1]);
        union(&mut parent, t[1], t[2]);
    }
    let mut groups: BTreeMap<usize, Vec<[usize; 3]>> = BTreeMap::new();
    for t in m.indices.chunks_exact(3) {
        let r = find(&mut parent, t[0]);
        groups.entry(r).or_default().push([t[0], t[1], t[2]]);
    }
    groups
        .into_values()
        .map(|tris| {
            let mut b = Builder::new(m.has());
            let mut map = HashMap::new();
            for t in tris {
                for i in t {
                    let j = *map.entry(i).or_insert_with(|| {
                        let v = vertex(m, i);
                        b.push([&v[0], &v[1], &v[2], &v[3]])
                    });
                    b.m.indices.push(j);
                }
            }
            b.m
        })
        .collect()
}

/// The centre of a mesh: of its volume when it is closed and has one, else
/// of its surface, else of its points.
pub fn center(m: &Mesh) -> V3 {
    let (mut vol, mut cv) = (0.0, [0.0; 3]);
    let (mut area, mut ca) = (0.0, [0.0; 3]);
    for t in m.indices.chunks_exact(3) {
        let (a, b, c) = (m.pos(t[0]), m.pos(t[1]), m.pos(t[2]));
        let v = dot(a, cross(b, c)) / 6.0;
        vol += v;
        let a2 = len(cross(sub(b, a), sub(c, a))) / 2.0;
        area += a2;
        for k in 0..3 {
            cv[k] += v * (a[k] + b[k] + c[k]) / 4.0;
            ca[k] += a2 * (a[k] + b[k] + c[k]) / 3.0;
        }
    }
    let size = (0..m.vertex_count()).map(|i| len(m.pos(i))).fold(1.0, f64::max);
    if vol.abs() > 1e-9 * size * size * size {
        return scale(cv, 1.0 / vol);
    }
    if area > 1e-12 * size * size {
        return scale(ca, 1.0 / area);
    }
    let n = m.vertex_count().max(1) as f64;
    let mut c = [0.0; 3];
    for i in 0..m.vertex_count() {
        let p = m.pos(i);
        for k in 0..3 {
            c[k] += p[k] / n;
        }
    }
    c
}

/// The mesh moved by `-by`.
pub fn moved(m: &Mesh, by: V3) -> Mesh {
    let mut out = m.clone();
    for p in out.positions.chunks_exact_mut(3) {
        for k in 0..3 {
            p[k] -= by[k];
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit cube from 0 to 1, closed, wound counter-clockwise from outside.
    fn cube() -> Mesh {
        let p = [[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.], [0., 0., 1.], [1., 0., 1.], [1., 1., 1.], [0., 1., 1.]];
        let f: [[usize; 4]; 6] = [[0, 3, 2, 1], [4, 5, 6, 7], [0, 1, 5, 4], [2, 3, 7, 6], [1, 2, 6, 5], [0, 4, 7, 3]];
        let mut m = Mesh::default();
        for v in p {
            m.positions.extend(v);
        }
        for q in f {
            m.indices.extend([q[0], q[1], q[2], q[0], q[2], q[3]]);
        }
        m
    }

    fn volume(m: &Mesh) -> f64 {
        m.indices.chunks_exact(3).map(|t| dot(m.pos(t[0]), cross(m.pos(t[1]), m.pos(t[2]))) / 6.0).sum()
    }

    #[test]
    fn a_cube_cut_in_two_gives_two_closed_halves() {
        let c = cube();
        assert!((volume(&c) - 1.0).abs() < 1e-12, "the test cube faces out");
        let plane = Plane::new([0.3, 0.0, 0.0], [1.0, 0.0, 0.0]).unwrap();
        let (f, b) = slice(&c, plane, Some(&CapLook::default()));
        assert!((volume(&f) - 0.7).abs() < 1e-9, "{}", volume(&f));
        assert!((volume(&b) - 0.3).abs() < 1e-9, "{}", volume(&b));
        assert!(f.check().is_ok() && b.check().is_ok());
        assert!((0..f.vertex_count()).all(|i| f.pos(i)[0] >= 0.3 - 1e-12));
        assert!((0..b.vertex_count()).all(|i| b.pos(i)[0] <= 0.3 + 1e-12));
        // The pieces' centres are in the middle of each.
        let (cf, cb) = (center(&f), center(&b));
        assert!((cf[0] - 0.65).abs() < 1e-9 && (cb[0] - 0.15).abs() < 1e-9, "{cf:?} {cb:?}");
    }

    #[test]
    fn a_cut_along_the_mesh_edges_is_capped_too() {
        // x = 0.5 runs along vertices of this box: the cut goes along edges, through no triangle.
        let mut m = cube();
        let mut b = moved(&cube(), [-1.0, 0.0, 0.0]);
        let base = m.vertex_count();
        m.positions.append(&mut b.positions);
        m.indices.extend(b.indices.iter().map(|i| i + base));
        // Drop the two inner faces at x = 1: one 2 x 1 x 1 box, with a ring of vertices round its middle.
        let tris: Vec<usize> = m.indices.chunks_exact(3).filter(|t| !t.iter().all(|i| m.pos(*i)[0] == 1.0)).flatten().copied().collect();
        m.indices = tris;
        assert!((volume(&m) - 2.0).abs() < 1e-12);
        let (f, b) = slice(&m, Plane::new([1.0, 0.0, 0.0], [1.0, 0.0, 0.0]).unwrap(), Some(&CapLook::default()));
        assert!((volume(&f) - 1.0).abs() < 1e-9 && (volume(&b) - 1.0).abs() < 1e-9, "{} {}", volume(&f), volume(&b));
    }

    #[test]
    fn a_slanted_cut_keeps_the_volume() {
        let c = cube();
        let plane = Plane::new([0.5, 0.5, 0.5], [1.0, 2.0, 0.5]).unwrap();
        let (f, b) = slice(&c, plane, Some(&CapLook::default()));
        assert!((volume(&f) + volume(&b) - 1.0).abs() < 1e-9);
        assert!(volume(&f) > 0.1 && volume(&b) > 0.1);
    }

    #[test]
    fn without_caps_the_halves_are_open_and_a_miss_is_all_on_one_side() {
        let plane = Plane::new([0.5, 0.0, 0.0], [1.0, 0.0, 0.0]).unwrap();
        let (f, b) = slice(&cube(), plane, None);
        let (fc, bc) = slice(&cube(), plane, Some(&CapLook::default()));
        assert!(fc.indices.len() > f.indices.len() && bc.indices.len() > b.indices.len(), "caps add triangles");
        let (f, b) = slice(&cube(), Plane::new([5.0, 0.0, 0.0], [1.0, 0.0, 0.0]).unwrap(), Some(&CapLook::default()));
        assert!(f.indices.is_empty());
        assert_eq!(b.indices.len(), 36);
    }

    #[test]
    fn uvs_and_colours_follow_the_cut() {
        let mut m = Mesh::default();
        m.positions = vec![0., 0., 0., 2., 0., 0., 0., 2., 0.];
        m.uvs = vec![0., 0., 1., 0., 0., 1.];
        m.colors = vec![1., 0., 0., 1., 0., 0., 1., 1., 0., 0., 1., 1.];
        m.indices = vec![0, 1, 2];
        let (f, b) = slice(&m, Plane::new([1.0, 0.0, 0.0], [1.0, 0.0, 0.0]).unwrap(), Some(&CapLook::default()));
        assert!(f.check().is_ok() && b.check().is_ok());
        // The cut point on the bottom edge is halfway: uv u = 0.5, colour half red half blue.
        let at = (0..f.vertex_count()).find(|i| f.pos(*i) == [1.0, 0.0, 0.0]).unwrap();
        assert_eq!(&f.uvs[2 * at..2 * at + 2], &[0.5, 0.0]);
        assert_eq!(&f.colors[4 * at..4 * at + 4], &[0.5, 0.0, 0.5, 1.0]);
        assert_eq!(b.indices.len(), 6, "a quad on the near side");
    }

    #[test]
    fn islands_split_separate_parts() {
        let mut two = cube();
        let other = moved(&cube(), [-3.0, 0.0, 0.0]);
        let base = two.vertex_count();
        two.positions.extend(&other.positions);
        two.indices.extend(other.indices.iter().map(|i| i + base));
        let parts = islands(&two);
        assert_eq!(parts.len(), 2);
        assert!(parts.iter().all(|p| p.indices.len() == 36 && p.vertex_count() == 8));
        assert_eq!(islands(&cube()).len(), 1);
    }

    #[test]
    fn ear_clipping_a_concave_polygon() {
        let l = [[0., 0.], [2., 0.], [2., 1.], [1., 1.], [1., 2.], [0., 2.]];
        let t = ear_clip(&l).unwrap();
        assert_eq!(t.len(), 4);
        let a: f64 = t.iter().map(|t| area2(&[l[t[0]], l[t[1]], l[t[2]]]) / 2.0).sum();
        assert!((a - 3.0).abs() < 1e-12);
        let mut r = l;
        r.reverse();
        assert!(ear_clip(&r).unwrap().iter().all(|t| area2(&[r[t[0]], r[t[1]], r[t[2]]]) > 0.0));
    }
}
