//! Booleans checked by volume, by counting cells and by points inside or outside.

use super::*;
use std::collections::BTreeMap;

fn prism(base: &[[f64; 2]], z: [f64; 2], look: usize) -> Solid {
    let n = base.len();
    let mut points: Vec<V3> = vec![];
    for z in z {
        points.extend(base.iter().map(|p| [p[0], p[1], z]));
    }
    let mut loops: Vec<Vec<usize>> = vec![(0..n).rev().collect(), (n..2 * n).collect()];
    loops.extend((0..n).map(|i| vec![i, (i + 1) % n, n + (i + 1) % n, n + i]));
    Solid { points, faces: loops.into_iter().map(|l| Face { loops: vec![l], look }).collect() }
}

fn cube(lo: V3, hi: V3, look: usize) -> Solid {
    prism(&[[lo[0], lo[1]], [hi[0], lo[1]], [hi[0], hi[1]], [lo[0], hi[1]]], [lo[2], hi[2]], look)
}

fn round(x: f64, y: f64, r: f64, sides: usize, z: [f64; 2], look: usize) -> Solid {
    let base: Vec<_> = (0..sides).map(|i| i as f64 * std::f64::consts::TAU / sides as f64).map(|a| [x + r * a.cos(), y + r * a.sin()]).collect();
    prism(&base, z, look)
}

/// Two solids as one, to be the first of the next boolean.
fn together(all: &[Solid]) -> Solid {
    let mut out = Solid::default();
    for s in all {
        let from = out.points.len();
        out.points.extend(&s.points);
        out.faces.extend(s.faces.iter().map(|f| Face { loops: f.loops.iter().map(|l| l.iter().map(|i| i + from).collect()).collect(), look: f.look }));
    }
    out
}

/// Pieces, faces, points and volume in thousandths.
fn sum(r: &[Solid]) -> (usize, usize, usize, i64) {
    let v: f64 = r.iter().map(volume).sum();
    (r.len(), r.iter().map(|s| s.faces.len()).sum(), r.iter().map(|s| s.points.len()).sum(), (v * 1000.0).round() as i64)
}

/// A wall 8 long, 0.25 thick and 3 high.
fn wall() -> Solid {
    cube([0., 0., 0.], [8., 0.25, 3.], 0)
}

#[test]
fn doors_windows_and_corners() {
    use Op::*;
    let unit = cube([0.; 3], [2.; 3], 0);
    let cases = [
        ("a window", wall(), cube([1., -1., 1.], [2., 1., 2.], 0), Subtract, (1, 10, 16, 5750)),
        ("a window as deep as the wall", wall(), cube([1., 0., 1.], [2., 0.25, 2.], 0), Subtract, (1, 10, 16, 5750)),
        ("a door down to the floor", wall(), cube([1., -1., 0.], [2., 1., 2.], 0), Subtract, (1, 10, 16, 5500)),
        ("a door cut past the floor", wall(), cube([1., -1., -1.], [2., 1., 2.], 0), Subtract, (1, 10, 16, 5500)),
        ("a corner of two walls", wall(), cube([7.75, 0., 0.], [8., 6., 3.], 0), Union, (1, 8, 12, 10313)),
        ("two walls that cross", wall(), cube([4., -3., 0.], [4.25, 3., 3.], 0), Union, (1, 14, 24, 10313)),
        ("two cubes partly over each other", unit.clone(), cube([1.; 3], [3.; 3], 0), Union, (1, 12, 20, 15000)),
        ("what both have", unit.clone(), cube([1.; 3], [3.; 3], 0), Intersect, (1, 6, 8, 1000)),
        ("faces that meet in part", unit.clone(), cube([2., 1., 1.], [3., 3., 3.], 0), Union, (1, 12, 18, 12000)),
        ("a wall in two", wall(), cube([3., -1., -1.], [4., 1., 4.], 0), Subtract, (2, 12, 16, 5250)),
        ("apart", unit.clone(), cube([5.; 3], [6.; 3], 0), Union, (2, 12, 16, 9000)),
        ("only an edge in common", unit.clone(), cube([2., 2., 0.], [3., 3., 2.], 0), Union, (2, 12, 16, 10000)),
        ("only a point in common", unit.clone(), cube([2.; 3], [3.; 3], 0), Union, (2, 12, 16, 9000)),
        ("nothing in common", unit.clone(), cube([2., 0., 0.], [3., 2., 2.], 0), Intersect, (0, 0, 0, 0)),
        ("nothing left", unit.clone(), cube([-1.; 3], [3.; 3], 0), Subtract, (0, 0, 0, 0)),
        ("itself taken away", unit.clone(), unit.clone(), Subtract, (0, 0, 0, 0)),
        ("a hollow stays in its solid", cube([0.; 3], [3.; 3], 0), cube([1.; 3], [2.; 3], 0), Subtract, (1, 12, 16, 26000)),
        ("one inside the other", unit.clone(), cube([0.5; 3], [1.; 3], 0), Union, (1, 6, 8, 8000)),
    ];
    for (name, a, b, op, want) in cases {
        assert_eq!(boolean(&a, &b, op).map(|r| sum(&r)), Ok(want), "{name}");
    }
    let r = boolean(&wall(), &round(4., 0., 0.5, 24, [-1., 4.], 0), Op::Subtract).unwrap();
    assert_eq!(r.len(), 2, "a round pillar cuts the wall in two");
}

#[test]
fn looks_keep_their_borders() {
    // The top is two faces of one plane with different looks; a pit across the border.
    let two = boolean(&cube([0.; 3], [1., 2., 1.], 1), &cube([1., 0., 0.], [2., 2., 1.], 2), Op::Union).unwrap();
    assert_eq!(sum(&two), (1, 10, 12, 4000));
    let r = boolean(&two[0], &cube([0.5, 0.5, 0.5], [1.5, 1.5, 2.], 3), Op::Subtract).unwrap();
    assert_eq!((r.len(), volume(&r[0])), (1, 3.5));
    let area = |look: usize| -> f64 {
        r[0].faces.iter().filter(|f| f.look == look).flat_map(|f| &f.loops).map(|l| newell(&r[0].points, l)[2] / 2.0).filter(|a| *a != 0.0).sum()
    };
    // Tops less floors: each half has 2 - 0.5 on top and 2 below. The pit's floor is the cutter's.
    assert_eq!((area(1), area(2), area(3)), (-0.5, -0.5, 1.0));
    let walls = |look: usize| r[0].faces.iter().filter(|f| f.look == look).count();
    assert_eq!((walls(1), walls(2), walls(3)), (5, 5, 5));
}

#[test]
fn what_is_wrong_with_a_solid_is_said() {
    let (a, b) = (wall(), cube([1., -1., 1.], [2., 1., 2.], 0));
    let mut open = a.clone();
    open.faces.pop();
    let mut turned = a.clone();
    turned.faces.iter_mut().for_each(|f| f.loops[0].reverse());
    let mut bent = a.clone();
    bent.points[6][2] += 1.0;
    for (s, want) in [(open, "is not closed"), (turned, "is inside out or has no volume"), (bent, "that is not flat"), (Solid::default(), "has no faces")] {
        let e = boolean(&s, &b, Op::Subtract).unwrap_err();
        assert!(e.starts_with("the first solid ") && e.ends_with(want), "{e}");
        assert!(boolean(&b, &s, Op::Union).unwrap_err().starts_with("the second solid "));
    }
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
    fn unit(&mut self) -> f64 {
        self.below(100_003) as f64 / 100_003.0
    }
}

/// Boxes on a grid put in and taken out one after another, so faces, edges and corners meet all
/// the time. Every step's volume is the cells'.
#[test]
fn runs_of_boxes_on_a_grid_keep_the_cells_volume() {
    const N: usize = 12;
    let mut steps = 0;
    let mut wrong: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    for seed in 0..runs(150) {
        let mut r = Random(seed * 7919 + 12345);
        let mut cells = vec![false; N * N * N];
        // Every third run is turned, so what should meet does so only up to rounding, and half of
        // those have millionths, as the model plugin keeps them.
        let (sin, cos) = if seed % 3 == 2 { (0.3 + seed as f64).sin_cos() } else { (0.0, 1.0) };
        let mut now: Option<Solid> = None;
        for step in 0..15 {
            let lo = [0; 3].map(|_| r.below(N as u64 - 2) as usize);
            let hi = lo.map(|x| (x + 1 + r.below(6) as usize).min(N));
            let mut b = cube(lo.map(|x| x as f64 * 0.25), hi.map(|x| x as f64 * 0.25), (seed % 2) as usize * step);
            for [x, y, z] in &mut b.points {
                (*x, *y) = (*x * cos - *y * sin, *x * sin + *y * cos);
                (*y, *z) = (*y * cos - *z * sin, *y * sin + *z * cos);
                if seed % 6 == 5 {
                    [x, y, z].into_iter().for_each(|v| *v = (*v * 1e6).round() / 1e6);
                }
            }
            let op = if step < 3 || r.below(5) < 3 { Op::Union } else { Op::Subtract };
            for x in lo[0]..hi[0] {
                for y in lo[1]..hi[1] {
                    cells[(x * N + y) * N + lo[2]..(x * N + y) * N + hi[2]].fill(op == Op::Union);
                }
            }
            let Some(a) = now.take() else {
                now = (op == Op::Union).then_some(b);
                continue;
            };
            steps += 1;
            let want = cells.iter().filter(|c| **c).count() as f64 / 64.0;
            match boolean(&a, &b, op) {
                Err(e) => {
                    wrong.entry(e).or_default().push(seed);
                    break;
                }
                Ok(got) if (got.iter().map(volume).sum::<f64>() - want).abs() > if seed % 6 == 5 { 1e-3 } else { 1e-9 } => {
                    wrong.entry("volume".into()).or_default().push(seed);
                    break;
                }
                Ok(got) => now = (!got.is_empty()).then(|| together(&got)),
            }
        }
    }
    assert!(wrong.is_empty(), "{steps} steps: {wrong:?}");
}

/// Boxes and round pillars at any angle, one after another: points in the result are the ones
/// in the solids.
#[test]
fn turned_solids_hold_the_points_they_should() {
    let mut wrong = vec![];
    for seed in 0..runs(60) {
        let mut r = Random(seed * 104_729 + 77);
        (0..5).for_each(|_| _ = r.below(2));
        let mut make = |look: usize| {
            let s = if r.below(2) == 0 { round(r.unit(), r.unit(), 0.3 + r.unit(), 16, [-r.unit() - 0.1, r.unit() + 0.1], look) } else { cube([0; 3].map(|_| -r.unit() - 0.1), [0; 3].map(|_| r.unit() + 0.1), look) };
            let (a, b, at) = (r.unit() * 6.0, r.unit() * 6.0, [r.unit() * 2.0, r.unit() * 2.0, r.unit() * 2.0]);
            let turn = |p: V3| {
                let (x, z) = (p[0] * a.cos() - p[2] * a.sin(), p[0] * a.sin() + p[2] * a.cos());
                [x * b.cos() - p[1] * b.sin() + at[0], x * b.sin() + p[1] * b.cos() + at[1], z + at[2]]
            };
            (Solid { points: s.points.iter().map(|p| turn(*p)).collect(), faces: s.faces }, r.below(3))
        };
        let mut now = make(0).0;
        for step in 1..9 {
            let (b, op) = make(step);
            let op = [Op::Union, Op::Subtract, Op::Union][op as usize];
            let got = match boolean(&now, &b, op) {
                Ok(got) => together(&got),
                Err(e) => {
                    wrong.push((seed, step, e));
                    break;
                }
            };
            let mut dots = Random(seed + 1);
            for _ in 0..40 {
                let p = [0; 3].map(|_| dots.unit() * 4.0 - 1.0);
                let (x, y) = (wound(&now, p) > 0.5, wound(&b, p) > 0.5);
                if (wound(&got, p) > 0.5) != if op == Op::Union { x || y } else { x && !y } {
                    wrong.push((seed, step, format!("{p:?}")));
                }
            }
            if got.faces.is_empty() {
                break;
            }
            now = got;
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

/// Meshes that go through themselves: any answer or error, but the library doesn't panic, which
/// would stop a browser page.
#[test]
fn solids_that_cross_themselves_do_not_panic() {
    let mut panics = vec![];
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| ()));
    for seed in 0..runs(1000) {
        let mut r = Random(seed * 32_452_843 + 5);
        (0..5).for_each(|_| _ = r.below(2));
        let mut make = || {
            let s = if r.below(2) == 0 { cube([0.; 3], [1.; 3], 0) } else { round(0.5, 0.5, 0.5, 12, [0., 1.], 0) };
            let kind = r.below(4);
            let mut m = Mesh { points: s.points.clone(), tris: vec![] };
            for (i, f) in s.faces.iter().enumerate() {
                m.tris.extend(tri::face(&s.points, &f.loops).unwrap().into_iter().map(|t| (t, i)));
            }
            for x in m.points.iter_mut().flatten() {
                *x += match kind {
                    0 => r.unit() * 2.0 - 1.0,
                    1 => (r.below(5) as f64 - 2.0) * 0.25,
                    2 => (r.below(3) as f64 - 1.0) * 1e-9,
                    _ => if r.below(4) == 0 { 1e6 } else { 0.0 },
                };
            }
            m
        };
        let (a, b) = (make(), make());
        for op in [OpType::Add, OpType::Subtract, OpType::Intersect] {
            // Not `run`, which catches the panics.
            if std::panic::catch_unwind(|| compute_boolean(&manifold(&a)?, &manifold(&b)?, op)).is_err() {
                panics.push(seed);
            }
        }
    }
    std::panic::set_hook(hook);
    assert!(panics.is_empty(), "{panics:?}");
}

/// How many runs of a random test: `CSG_RUNS=20` makes it 20 times as many.
fn runs(n: u64) -> u64 {
    n * std::env::var("CSG_RUNS").ok().and_then(|x| x.parse().ok()).unwrap_or(1)
}

/// The solids of a file: a line `p x y z` for each point, a line `f look outline / hole ...` for
/// each face, and `end` after each solid.
fn solids(text: &str) -> Vec<Solid> {
    let mut out = vec![Solid::default()];
    for line in text.lines() {
        let last = out.len() - 1;
        let s = &mut out[last];
        match line.split_once(' ') {
            Some(("p", at)) => {
                let xs: Vec<f64> = at.split(' ').map(|x| x.parse().unwrap()).collect();
                s.points.push([xs[0], xs[1], xs[2]]);
            }
            Some((_, face)) => {
                let (look, loops) = face.split_once(' ').unwrap();
                let loops = loops.split(" / ").map(|l| l.split(' ').map(|i| i.parse().unwrap()).collect()).collect();
                s.faces.push(Face { loops, look: look.parse().unwrap() });
            }
            None => out.push(Solid::default()),
        }
    }
    out
}

/// Two holes of a turned wall meet in a corner, which has a point for each. With one filled
/// again, the other's outline ran out to the filled one's corner and back.
#[test]
fn a_hole_filled_beside_one_that_touches_it() {
    let s = solids(include_str!("../testdata/touching-holes.txt"));
    let got = boolean(&s[0], &s[1], Op::Union).unwrap();
    assert_eq!(got.len(), 1);
    assert!((volume(&got[0]) - volume(&s[0]) - volume(&s[1])).abs() < 1e-5);
    for f in &got[0].faces {
        assert!(tri::face(&got[0].points, &f.loops).is_ok(), "{f:?}");
        assert!(f.loops.iter().all(|l| twins(&got[0].points, l, 1e-5).is_none()), "{f:?}");
    }
}
