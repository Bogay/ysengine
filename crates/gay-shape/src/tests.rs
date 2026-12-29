use super::blend::{self, Op};
use super::build::{self, Skin, Stop};
use super::place::{self, Place};
use gay_plugin::mesh::{Mesh, V3, cross, dot, sub};
use std::f64::consts::PI;

const TUBE: Skin = Skin { closed: true, looped: false, caps: true };

/// The volume a mesh holds: right only when it is closed, and more than 0 when its faces look out.
fn volume(m: &Mesh) -> f64 {
    m.indices.as_chunks::<3>().0.iter().map(|t| t.map(|i| m.pos(i))).map(|[a, b, c]| dot(a, cross(b, c)) / 6.0).sum()
}

/// Every edge is walked once each way: no gaps, and no face the wrong way round.
fn closed(m: &Mesh) -> bool {
    let key = |i: usize| m.pos(i).map(|x| (x * 1e6).round() as i64);
    let mut edges = std::collections::HashMap::new();
    for t in m.indices.as_chunks::<3>().0 {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            *edges.entry((key(a), key(b))).or_insert(0) += 1;
            *edges.entry((key(b), key(a))).or_insert(0) -= 1;
        }
    }
    !m.indices.is_empty() && edges.values().all(|n| *n == 0)
}

fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-6 * b.abs().max(1.0), "{a} is not {b}");
}

/// The normals point the way the faces do.
fn normals_look_out(m: &Mesh) {
    for t in m.indices.as_chunks::<3>().0 {
        let [a, b, c] = t.map(|i| m.pos(i));
        let n = cross(sub(b, a), sub(c, a));
        for &i in t {
            let own = [m.normals[3 * i], m.normals[3 * i + 1], m.normals[3 * i + 2]];
            near(dot(own, own), 1.0);
            assert!(dot(own, n) > 0.0);
        }
    }
}

fn whole(m: &Mesh, holds: f64) {
    m.check().unwrap();
    assert!(closed(m));
    normals_look_out(m);
    near(volume(m), holds);
}

fn stops(path: &[V3]) -> Vec<Stop> {
    path.iter().map(|at| Stop { at: *at, size: [1.0; 2] }).collect()
}

/// The area of a regular polygon with its corners r from the middle.
fn polygon(sides: usize, r: f64) -> f64 {
    sides as f64 * r * r * (2.0 * PI / sides as f64).sin() / 2.0
}

#[test]
fn a_lathe_makes_closed_solids() {
    let m = build::lathe(&[[0.0, 1.0], [2.0, 1.0]], 12, true).unwrap().mesh(50.0);
    whole(&m, 2.0 * polygon(12, 1.0));
    // A cone, and a line that begins and ends on the axis.
    whole(&build::lathe(&[[0.0, 1.0], [3.0, 0.0]], 8, true).unwrap().mesh(50.0), polygon(8, 1.0));
    whole(&build::lathe(&[[-1.0, 0.0], [0.0, 1.0], [1.0, 0.0]], 8, true).unwrap().mesh(50.0), polygon(8, 1.0) * 2.0 / 3.0);
    assert!(!closed(&build::lathe(&[[0.0, 1.0], [2.0, 1.0]], 12, false).unwrap().mesh(50.0)));
}

#[test]
fn a_crease_keeps_its_edge_and_gentler_bends_are_smooth() {
    let sides = |crease| build::lathe(&[[0.0, 1.0], [2.0, 1.0]], 8, false).unwrap().mesh(crease).vertex_count();
    // Smooth: two rings, and the seam's second u. Sharp at 45 degrees: four corners a side.
    assert_eq!((sides(50.0), sides(45.0), sides(44.0)), (18, 18, 32));
}

#[test]
fn a_sweep_keeps_its_width_round_corners() {
    let square = [[-0.5, -0.5], [0.5, -0.5], [0.5, 0.5], [-0.5, 0.5]];
    // An L of square rod: 3 and 2 long down its middle.
    let l = build::sweep(&stops(&[[0.0; 3], [3.0, 0.0, 0.0], [3.0, 0.0, 2.0]]), &square, None, TUBE).unwrap().mesh(50.0);
    whole(&l, 5.0);
    // Straight up, clockwise outlines, repeated points.
    let mut back = square;
    back.reverse();
    whole(&build::sweep(&stops(&[[0.0; 3], [0.0, 2.0, 0.0], [0.0, 2.0, 0.0], [0.0, 4.0, 0.0]]), &back, None, TUBE).unwrap().mesh(50.0), 4.0);
    assert!(build::sweep(&stops(&[[0.0; 3], [0.0; 3]]), &square, None, TUBE).is_err());
}

#[test]
fn a_loop_meets_itself() {
    // Not flat, so that an untwisted section comes back turned.
    let path: Vec<V3> = (0..24).map(|i| 2.0 * PI * i as f64 / 24.0).map(|a| [3.0 * a.cos(), (2.0 * a).sin(), 3.0 * a.sin()]).collect();
    let square = [[-0.2, -0.2], [0.2, -0.2], [0.2, 0.2], [-0.2, 0.2]];
    let how = Skin { looped: true, ..TUBE };
    let m = build::sweep(&stops(&path), &square, None, how).unwrap().mesh(50.0);
    assert!(closed(&m) && volume(&m) > 0.0);
    // Along its corners no edge is far longer than the path's: the last piece isn't wrung.
    let rings = build::sweep(&stops(&path), &square, None, how).unwrap().points;
    let edge = |i: usize| dot(sub(rings[(i + 4) % rings.len()], rings[i]), sub(rings[(i + 4) % rings.len()], rings[i])).sqrt();
    assert!((0..rings.len()).all(|i| edge(i) < 1.3), "a twist");
}

#[test]
fn a_strip_faces_up() {
    let how = Skin { closed: false, looped: false, caps: true };
    let m = build::sweep(&stops(&[[0.0; 3], [0.0, 0.0, -4.0]]), &[[-1.0, 0.0], [1.0, 0.0]], Some([0.0, 1.0, 0.0]), how).unwrap().mesh(50.0);
    assert_eq!((m.vertex_count(), &m.normals[..3]), (4, &[0.0, 1.0, 0.0][..]));
}

#[test]
fn an_extrusion_has_holes_and_bevels() {
    let square = |r: f64| vec![[-r, -r], [r, -r], [r, r], [-r, r]];
    whole(&build::extrude(&[square(1.0)], 2.0, 0.0, 1).unwrap().mesh(50.0), 8.0);
    // Whichever way the loops go round.
    let mut hole = square(0.5);
    for _ in 0..2 {
        whole(&build::extrude(&[square(1.0), hole.clone()], 2.0, 0.0, 1).unwrap().mesh(50.0), 6.0);
        hole.reverse();
    }
    // Each bevel is a frustum: bases 2 and 1.8 wide, 0.1 high.
    let frustum = 0.1 / 3.0 * (4.0 + 3.24 + 3.6);
    whole(&build::extrude(&[square(1.0)], 2.0, 0.1, 1).unwrap().mesh(50.0), 4.0 * 1.8 + 2.0 * frustum);
    let m = build::extrude(&[square(1.0), square(0.5)], 2.0, 0.1, 4).unwrap().mesh(50.0);
    assert!(closed(&m));
    // Too wide for the outline, and for the wall left by the hole.
    assert!(build::extrude(&[square(1.0)], 4.0, 1.0, 1).is_err());
    assert!(build::extrude(&[square(1.0), square(0.9)], 4.0, 0.2, 1).is_err());
    assert!(build::extrude(&[vec![[0.0; 2]; 3]], 1.0, 0.0, 1).is_err());
}

#[test]
fn moving_keeps_outside_out() {
    let start = build::lathe(&[[0.0, 1.0], [2.0, 0.5]], 9, true).unwrap().mesh(50.0);
    let v = volume(&start);
    for scale in [[1.0; 3], [-1.0, 1.0, 1.0], [2.0, -1.0, -3.0]] {
        let mut m = start.clone();
        Place { at: [5.0, 1.0, 2.0], rot: place::euler([0.3, 1.2, -0.7]), scale }.apply(&mut m);
        whole(&m, v * (scale[0] * scale[1] * scale[2]).abs());
    }
    // A quaternion and the same turn as a yaw.
    let half = 0.4f64;
    let (a, b) = (place::quaternion([0.0, half.sin(), 0.0, half.cos()]), place::euler([0.0, 2.0 * half, 0.0]));
    a.iter().flatten().zip(b.iter().flatten()).for_each(|(a, b)| near(*a, *b));
}

#[test]
fn joined_meshes_get_what_the_others_have() {
    let full = build::lathe(&[[0.0, 1.0], [2.0, 1.0]], 4, true).unwrap().mesh(50.0);
    let bare = Mesh { positions: vec![0., 0., 0., 1., 0., 0., 0., 1., 0., 1., 1., 0.], indices: vec![0, 1, 2, 2, 1, 3], ..Mesh::default() };
    let m = place::join(vec![full.clone(), bare]);
    m.check().unwrap();
    assert_eq!(m.vertex_count(), full.vertex_count() + 6);
    assert_eq!(&m.normals[m.normals.len() - 3..], &[0.0, 0.0, 1.0]);
    assert!(m.colors.is_empty());
    assert_eq!(place::join(vec![]), Mesh::default());
}

#[test]
fn normals_of_a_tube_point_straight_away_from_its_axis() {
    let tube = build::sweep(&stops(&[[0.0; 3], [0.0, 1.0, 0.0]]), &build::circle(1.0, 8), None, TUBE).unwrap().mesh(50.0);
    let mut sides = 0;
    for (p, n) in tube.positions.as_chunks::<3>().0.iter().zip(tube.normals.as_chunks::<3>().0) {
        // Those of the lids look up and down.
        if n[1].abs() < 0.5 {
            sides += 1;
            for (p, n) in p.iter().zip(n).step_by(2) {
                near(*p, *n);
            }
        }
    }
    assert!(sides >= 16);
}

#[test]
fn many_cones_tip_on_tip_take_no_time() {
    let profile: Vec<[f64; 2]> = (0..700).map(|i| [f64::from(i % 4), if i % 4 == 0 { 0.0 } else { 1.0 }]).collect();
    let started = std::time::Instant::now();
    build::lathe(&profile, 256, true).unwrap().mesh(50.0).check().unwrap();
    assert!(started.elapsed().as_secs() < 20);
}

#[test]
fn a_twisted_side_bends_alike_on_both_sides() {
    // A hull whose bow is one upright edge, port and starboard the same.
    let rib = |x: f64, low: f64, high: f64, foot: f64, half: f64| vec![[x, high, half], [x, low, foot], [x, low, -foot], [x, high, -half]];
    let rings = [rib(0.0, 0.0, 0.5, 0.15, 0.45), rib(0.6, 0.25, 0.75, 0.0, 0.0)];
    let mut out = super::faces::Faces::default();
    build::skin(&mut out, &rings, Skin { closed: false, looped: false, caps: false }).unwrap();
    let m = out.mesh(0.0);
    let faces = |mirror: f64| -> std::collections::BTreeSet<Vec<[i64; 3]>> {
        let place = |i: usize| m.pos(i).map(|x| (x * 1e6).round() as i64);
        let turned = |[x, y, z]: [i64; 3]| [x, y, (z as f64 * mirror) as i64];
        m.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let mut t: Vec<_> = t.iter().map(|&i| turned(place(i))).collect();
                t.sort_unstable();
                t
            })
            // The two sides, not the bottom.
            .filter(|t| t.iter().any(|p| p[1] >= 500_000))
            .collect()
    };
    assert_eq!(faces(1.0), faces(-1.0));
}

fn blended(op: &Op, cell: f64) -> Mesh {
    let m = blend::mesh(op, Some(cell), usize::MAX).unwrap();
    m.check().unwrap();
    assert!(closed(&m));
    m
}

fn moved(at: V3, op: Op) -> Op {
    Op::Place(Place { at, ..Place::default() }, Box::new(op))
}

fn about(a: f64, b: f64, part: f64) {
    assert!((a - b).abs() < b * part, "{a} is not about {b}");
}

#[test]
fn blended_solids_hold_what_they_should() {
    about(volume(&blended(&Op::Sphere(1.0), 0.1)), PI * 4.0 / 3.0, 0.02);
    about(volume(&blended(&Op::Box([0.5, 1.0, 0.25]), 0.05)), 1.0, 0.03);
    about(volume(&blended(&Op::Capsule([0.0; 3], 0.5, [0.0, 2.0, 0.0], 0.5), 0.1)), PI * (0.5 + 1.0 / 6.0), 0.02);
    about(volume(&blended(&Op::Scale([2.0, 1.0, 0.5], Box::new(Op::Sphere(1.0))), 0.08)), PI * 4.0 / 3.0, 0.03);
    // Turned about z, a box lies down.
    let lying = Op::Place(Place { rot: place::euler([0.0, 0.0, PI / 2.0]), ..Place::default() }, Box::new(Op::Box([0.5, 1.0, 0.25])));
    let m = blended(&lying, 0.05);
    about(volume(&m), 1.0, 0.03);
    about(m.positions.iter().step_by(3).copied().fold(0.0, f64::max), 1.0, 0.03);
    let half = Op::Subtract(0.0, Box::new(Op::Sphere(1.0)), Box::new(moved([0.0, 2.0, 0.0], Op::Box([2.0; 3]))));
    about(volume(&blended(&half, 0.05)), PI * 2.0 / 3.0, 0.02);
    let lens = Op::Intersect(0.0, vec![Op::Sphere(1.0), moved([1.0, 0.0, 0.0], Op::Sphere(1.0))]);
    about(volume(&blended(&lens, 0.04)), PI * 5.0 / 12.0, 0.03);
}

#[test]
fn a_turned_intersection_that_grows_fits_in_the_grid() {
    let common = Op::Intersect(0.0, vec![Op::Box([1.0, 4.0, 1.0]), Op::Box([4.0, 1.0, 1.0])]);
    let turned = Op::Place(Place { rot: place::euler([0.0, 0.0, PI / 4.0]), ..Place::default() }, Box::new(common));
    let grown = Op::Round(1.0, Box::new(turned));
    for cell in [0.08, 0.25] {
        blended(&grown, cell);
    }
}

#[test]
fn a_seam_melts_and_a_ball_is_round() {
    let two = |k| Op::Union(k, vec![Op::Sphere(1.0), moved([1.6, 0.0, 0.0], Op::Sphere(1.0))]);
    let (sharp, melted) = (blended(&two(0.0), 0.08), blended(&two(0.5), 0.08));
    assert!(volume(&melted) > volume(&sharp) * 1.02);
    // Many in one place swell more than two do, and still fit in the grid.
    blended(&Op::Union(0.8, (0..12).map(|_| Op::Sphere(0.5)).collect()), 0.07);
    let ball = blended(&Op::Sphere(1.0), 0.2);
    for (p, n) in ball.positions.as_chunks::<3>().0.iter().zip(ball.normals.as_chunks::<3>().0) {
        assert!((dot(*p, *p).sqrt() - 1.0).abs() < 1e-3 && dot(*p, *n) > 0.999);
    }
}

#[test]
fn colours_melt_too_and_a_fine_cell_is_an_error() {
    let ball = |x: f64, c| moved([x, 0.0, 0.0], Op::Color(c, Box::new(Op::Sphere(1.0))));
    let m = blended(&Op::Union(0.6, vec![ball(0.0, [1.0, 0.0, 0.0, 1.0]), ball(1.4, [0.0, 0.0, 1.0, 1.0])]), 0.1);
    let reds: Vec<f64> = m.colors.iter().step_by(4).copied().collect();
    assert!(reds.contains(&1.0) && reds.contains(&0.0) && reds.iter().any(|r| (0.3..0.7).contains(r)));
    assert!(blend::mesh(&Op::Sphere(1.0), Some(1e-3), 1_000_000).is_err());
    assert!(blend::mesh(&Op::Sphere(1e200), Some(1e-200), 1_000_000).is_err());
    assert!(blend::mesh(&Op::Sphere(0.0), None, 1_000_000).is_err());
    // Two that don't touch have nothing in common.
    assert!(blended_nothing(&Op::Intersect(0.0, vec![Op::Sphere(1.0), moved([9.0, 0.0, 0.0], Op::Sphere(1.0))])));
}

fn blended_nothing(op: &Op) -> bool {
    blend::mesh(op, Some(0.1), usize::MAX).unwrap().indices.is_empty()
}
