//! Solids that melt together: a signed distance field of a few simple solids, and the mesh of its
//! surface by surface nets (one vertex in each cell of a grid that the surface goes through).

use crate::faces::{add, len, scale, unit};
use crate::place::Place;
use gay_plugin::mesh::{Mesh, V3, cross, dot, sub};
use std::collections::HashMap;

/// A colour, red, green, blue and alpha.
pub type Color = [f64; 4];

pub const WHITE: Color = [1.0; 4];

pub enum Op {
    Sphere(f64),
    /// Half its size.
    Box(V3),
    /// From a point with a radius to another.
    Capsule(V3, f64, V3, f64),
    /// All of them, melted over about this many metres.
    Union(f64, Vec<Op>),
    /// Where they all overlap.
    Intersect(f64, Vec<Op>),
    /// The first without the second.
    Subtract(f64, Box<Op>, Box<Op>),
    /// Turned and moved.
    Place(Place, Box<Op>),
    Scale(V3, Box<Op>),
    Round(f64, Box<Op>),
    Color(Color, Box<Op>),
}

/// How far a point is from the surface (less than 0 inside), and the colour there.
type Sample = (f64, Color);

fn smaller(a: Sample, b: Sample, k: f64) -> Sample {
    if k <= 0.0 {
        return if a.0 < b.0 { a } else { b };
    }
    let h = (0.5 + 0.5 * (b.0 - a.0) / k).clamp(0.0, 1.0);
    let mix = |x: f64, y: f64| y + (x - y) * h;
    (mix(a.0, b.0) - k * h * (1.0 - h), std::array::from_fn(|i| mix(a.1[i], b.1[i])))
}

fn larger(a: Sample, b: Sample, k: f64) -> Sample {
    let (d, color) = smaller((-a.0, a.1), (-b.0, b.1), k);
    (-d, color)
}

/// A box, and how many times farther than it says a point can be from the surface.
struct Bounds {
    low: V3,
    high: V3,
    slack: f64,
}

impl Bounds {
    fn grown(self, by: f64) -> Bounds {
        let by = by * self.slack;
        Bounds { low: self.low.map(|x| x - by), high: self.high.map(|x| x + by), ..self }
    }

    fn with(self, other: &Bounds, low: fn(f64, f64) -> f64, high: fn(f64, f64) -> f64) -> Bounds {
        Bounds {
            low: std::array::from_fn(|i| low(self.low[i], other.low[i])),
            high: std::array::from_fn(|i| high(self.high[i], other.high[i])),
            slack: self.slack.max(other.slack),
        }
    }
}

impl Op {
    /// How many solids and operations it has.
    pub fn count(&self) -> usize {
        1 + match self {
            Op::Sphere(_) | Op::Box(_) | Op::Capsule(..) => 0,
            Op::Union(_, all) | Op::Intersect(_, all) => all.iter().map(Op::count).sum(),
            Op::Subtract(_, a, b) => a.count() + b.count(),
            Op::Place(_, a) | Op::Scale(_, a) | Op::Round(_, a) | Op::Color(_, a) => a.count(),
        }
    }

    pub fn has_color(&self) -> bool {
        match self {
            Op::Sphere(_) | Op::Box(_) | Op::Capsule(..) => false,
            Op::Union(_, all) | Op::Intersect(_, all) => all.iter().any(Op::has_color),
            Op::Subtract(_, a, b) => a.has_color() || b.has_color(),
            Op::Place(_, a) | Op::Scale(_, a) | Op::Round(_, a) => a.has_color(),
            Op::Color(..) => true,
        }
    }

    /// The distance never grows faster than the way to p does, which `sample` counts on.
    fn at(&self, p: V3, color: Color) -> Sample {
        match self {
            Op::Sphere(r) => (len(p) - r, color),
            Op::Box(half) => {
                let q: V3 = std::array::from_fn(|i| p[i].abs() - half[i]);
                (len(q.map(|x| x.max(0.0))) + q[0].max(q[1]).max(q[2]).min(0.0), color)
            }
            Op::Capsule(a, r, b, s) => {
                let (pa, ba) = (sub(p, *a), sub(*b, *a));
                let long = dot(ba, ba);
                let h = if long > 0.0 { (dot(pa, ba) / long).clamp(0.0, 1.0) } else { 0.0 };
                let steep = if long > 0.0 { (r - s) * (r - s) / long } else { 0.0 };
                ((len(sub(pa, scale(ba, h))) - (r + (s - r) * h)) / (1.0 + steep).sqrt(), color)
            }
            Op::Union(k, all) => all.iter().map(|a| a.at(p, color)).reduce(|a, b| smaller(a, b, *k)).unwrap_or((f64::MAX, color)),
            Op::Intersect(k, all) => all.iter().map(|a| a.at(p, color)).reduce(|a, b| larger(a, b, *k)).unwrap_or((f64::MAX, color)),
            Op::Subtract(k, a, b) => {
                // The cut has the colour of what is cut.
                let a = a.at(p, color);
                (larger(a, (-b.at(p, color).0, a.1), *k).0, a.1)
            }
            Op::Place(place, a) => a.at(place.back(p), color),
            Op::Scale(by, a) => {
                let (d, color) = a.at(std::array::from_fn(|i| p[i] / by[i]), color);
                (d * by[0].min(by[1]).min(by[2]), color)
            }
            Op::Round(r, a) => {
                let (d, color) = a.at(p, color);
                (d - r, color)
            }
            Op::Color(color, a) => a.at(p, *color),
        }
    }

    /// A box that holds the solid.
    fn bounds(&self) -> Bounds {
        let all = |all: &[Op], low: fn(f64, f64) -> f64, high: fn(f64, f64) -> f64| {
            let nothing = Bounds { low: [0.0; 3], high: [0.0; 3], slack: 1.0 };
            all.iter().map(Op::bounds).reduce(|a, b| a.with(&b, low, high)).unwrap_or(nothing)
        };
        match self {
            Op::Sphere(r) => Bounds { low: [-r; 3], high: [*r; 3], slack: 1.0 },
            Op::Box(half) => Bounds { low: half.map(|x| -x), high: *half, slack: 1.0 },
            Op::Capsule(a, r, b, s) => {
                let wide = r.max(*s);
                let long = len(sub(*b, *a));
                Bounds {
                    low: std::array::from_fn(|i| a[i].min(b[i]) - wide),
                    high: std::array::from_fn(|i| a[i].max(b[i]) + wide),
                    slack: if long > 0.0 { len([1.0, (r - s) / long, 0.0]) } else { 1.0 },
                }
            }
            // Each solid more swells the seam by up to a quarter of k, and all together by k at most.
            Op::Union(k, ops) => all(ops, f64::min, f64::max).grown(k.max(0.0) * ((ops.len().max(1) - 1) as f64 / 4.0).min(1.0)),
            // Outside the box in common a point can stick out by as much along each axis.
            Op::Intersect(_, ops) => {
                let b = all(ops, f64::max, f64::min);
                Bounds { slack: b.slack * 3f64.sqrt(), ..b }
            }
            Op::Subtract(_, a, _) | Op::Color(_, a) => a.bounds(),
            Op::Place(place, a) => {
                let b = a.bounds();
                let corner = |i: usize| place.there(std::array::from_fn(|k| if i >> k & 1 == 0 { b.low[k] } else { b.high[k] }));
                let corners: [V3; 8] = std::array::from_fn(corner);
                Bounds {
                    low: std::array::from_fn(|i| corners.iter().fold(f64::MAX, |m, c| m.min(c[i]))),
                    high: std::array::from_fn(|i| corners.iter().fold(f64::MIN, |m, c| m.max(c[i]))),
                    ..b
                }
            }
            Op::Scale(by, a) => {
                let b = a.bounds();
                let (least, most) = (by[0].min(by[1]).min(by[2]), by[0].max(by[1]).max(by[2]));
                Bounds { low: std::array::from_fn(|i| b.low[i] * by[i]), high: std::array::from_fn(|i| b.high[i] * by[i]), slack: b.slack * most / least }
            }
            Op::Round(r, a) => a.bounds().grown(r.max(0.0)),
        }
    }
}

/// Points of the grid that are looked at together, along each axis.
const BLOCK: usize = 8;

/// The points of the grid a solid is looked at, and how far each is from its surface.
struct Grid {
    low: V3,
    cell: f64,
    n: [usize; 3],
    far: Vec<f32>,
}

impl Grid {
    fn id(&self, x: usize, y: usize, z: usize) -> usize {
        (z * self.n[1] + y) * self.n[0] + x
    }

    fn point(&self, x: usize, y: usize, z: usize) -> V3 {
        add(self.low, [x as f64 * self.cell, y as f64 * self.cell, z as f64 * self.cell])
    }

    fn inside(&self, x: usize, y: usize, z: usize) -> bool {
        self.far[self.id(x, y, z)] < 0.0
    }
}

/// The most points of a grid, for the memory it takes.
const MOST_POINTS: f64 = 4e6;

/// The grid's points a cell of this size takes, or why it can't be. `most` is for the points times
/// the solid's parts, which is what the time goes by.
fn grid(op: &Op, cell: Option<f64>, most: usize) -> Result<Grid, String> {
    let bounds = op.bounds();
    let size: V3 = std::array::from_fn(|i| (bounds.high[i] - bounds.low[i]).max(0.0));
    let cell = cell.unwrap_or_else(|| size[0].max(size[1]).max(size[2]) / 32.0);
    if cell.is_nan() || cell <= 0.0 || !cell.is_finite() {
        return Err("the shape has no size".into());
    }
    // Room for a cell outside the surface on every side.
    let n = size.map(|x| (x / cell).ceil() + 4.0);
    let points = n[0] * n[1] * n[2];
    if points.is_nan() || points > MOST_POINTS {
        return Err(format!("cells of {cell} make {points:.0} points, more than {MOST_POINTS}: take a larger cell"));
    }
    if points * op.count() as f64 > most as f64 {
        return Err(format!("cells of {cell} make {points:.0} points for {} solids and operations, together more than {most}: take a larger cell", op.count()));
    }
    let n = n.map(|x| x as usize);
    Ok(Grid { low: bounds.low.map(|x| x - cell * 1.5), cell, n, far: vec![0.0; n[0] * n[1] * n[2]] })
}

fn sample(op: &Op, grid: &mut Grid) {
    let n = grid.n;
    // Where the middle of a block is farther from the surface than its corners are from the
    // middle, the whole block lies on one side.
    let reach = BLOCK as f64 / 2.0 * grid.cell * 1.733;
    for bz in (0..n[2]).step_by(BLOCK) {
        for by in (0..n[1]).step_by(BLOCK) {
            for bx in (0..n[0]).step_by(BLOCK) {
                let middle = add(grid.point(bx, by, bz), [BLOCK as f64 / 2.0 * grid.cell; 3]);
                let far = op.at(middle, WHITE).0;
                let skip = far.abs() > reach;
                for z in bz..(bz + BLOCK).min(n[2]) {
                    for y in by..(by + BLOCK).min(n[1]) {
                        for x in bx..(bx + BLOCK).min(n[0]) {
                            let i = grid.id(x, y, z);
                            grid.far[i] = if skip { far } else { op.at(grid.point(x, y, z), WHITE).0 } as f32;
                        }
                    }
                }
            }
        }
    }
}

/// The way out of the solid at p.
fn outward(op: &Op, p: V3, step: f64) -> V3 {
    unit(std::array::from_fn(|i| {
        let (mut a, mut b) = (p, p);
        a[i] -= step;
        b[i] += step;
        op.at(b, WHITE).0 - op.at(a, WHITE).0
    }))
}

/// Where the surface goes through a cell: the middle of where it cuts the cell's edges, then
/// drawn onto it. None where it doesn't.
fn vertex(op: &Op, grid: &Grid, [x, y, z]: [usize; 3]) -> Option<(V3, V3)> {
    let corner: [f64; 8] = std::array::from_fn(|k| f64::from(grid.far[grid.id(x + (k & 1), y + (k >> 1 & 1), z + (k >> 2))]));
    let (mut sum, mut cuts) = ([0.0; 3], 0.0);
    for a in 0..8usize {
        for axis in 0..3 {
            let b = a | 1 << axis;
            if b == a || (corner[a] < 0.0) == (corner[b] < 0.0) {
                continue;
            }
            let mut p = [(a & 1) as f64, (a >> 1 & 1) as f64, (a >> 2) as f64];
            p[axis] += corner[a] / (corner[a] - corner[b]);
            sum = add(sum, p);
            cuts += 1.0;
        }
    }
    if cuts == 0.0 {
        return None;
    }
    let p = add(grid.point(x, y, z), scale(sum, grid.cell / cuts));
    let (step, most) = (grid.cell * 0.1, grid.cell * 0.5);
    // The way out as the corners have it is near enough to find the surface by.
    let way = unit(std::array::from_fn(|axis| (0..8).map(|k| if k >> axis & 1 == 1 { corner[k] } else { -corner[k] }).sum()));
    let p = sub(p, scale(way, op.at(p, WHITE).0.clamp(-most, most)));
    Some((p, outward(op, p, step)))
}

/// The mesh of the solid's surface, in cells of `cell` metres. The uvs are metres seen from the
/// side that a triangle looks to most.
pub fn mesh(op: &Op, cell: Option<f64>, most: usize) -> Result<Mesh, String> {
    let mut grid = grid(op, cell, most)?;
    sample(op, &mut grid);
    let [nx, ny, nz] = grid.n;
    let mut points: Vec<(V3, V3)> = vec![];
    let mut of_cell: Vec<u32> = vec![0; grid.far.len()];
    for z in 0..nz - 1 {
        for y in 0..ny - 1 {
            for x in 0..nx - 1 {
                if let Some(p) = vertex(op, &grid, [x, y, z]) {
                    of_cell[grid.id(x, y, z)] = points.len() as u32;
                    points.push(p);
                }
            }
        }
    }
    // A quad round each edge of the grid that the surface cuts, of the four cells about it.
    let mut triangles: Vec<[usize; 3]> = vec![];
    for z in 1..nz - 1 {
        for y in 1..ny - 1 {
            for x in 1..nx - 1 {
                let inside = grid.inside(x, y, z);
                let around = [
                    (grid.inside(x + 1, y, z), [(x, y - 1, z - 1), (x, y, z - 1), (x, y, z), (x, y - 1, z)]),
                    (grid.inside(x, y + 1, z), [(x - 1, y, z - 1), (x - 1, y, z), (x, y, z), (x, y, z - 1)]),
                    (grid.inside(x, y, z + 1), [(x - 1, y - 1, z), (x, y - 1, z), (x, y, z), (x - 1, y, z)]),
                ];
                for (next, cells) in around {
                    if inside == next {
                        continue;
                    }
                    let mut q = cells.map(|(x, y, z)| of_cell[grid.id(x, y, z)] as usize);
                    if !inside {
                        q.reverse();
                    }
                    triangles.push([q[0], q[1], q[2]]);
                    triangles.push([q[0], q[2], q[3]]);
                }
            }
        }
    }
    let colored = op.has_color();
    let mut out = Mesh::default();
    // A vertex for each side that its triangles are seen from.
    let mut made: HashMap<(usize, usize), usize> = HashMap::new();
    for t in &triangles {
        let [a, b, c] = t.map(|i| points[i].0);
        let n = cross(sub(b, a), sub(c, a)).map(f64::abs);
        let side = if n[1] >= n[0] && n[1] >= n[2] { 1 } else if n[0] >= n[2] { 0 } else { 2 };
        for &i in t {
            let vertex = *made.entry((i, side)).or_insert_with(|| {
                let (p, normal) = points[i];
                let [x, y, z] = sub(p, grid.low);
                out.positions.extend(p);
                out.normals.extend(normal);
                out.uvs.extend([[z, y], [x, z], [x, y]][side]);
                if colored {
                    out.colors.extend(op.at(p, WHITE).1);
                }
                out.vertex_count() - 1
            });
            out.indices.push(vertex);
        }
    }
    Ok(out)
}
