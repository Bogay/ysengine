//! The draw builder's line tests: polylines, outlines, flat lists of points.

use super::tests::*;
use super::*;
use serde_json::{Value, json};

#[test]
fn polyline_pieces_joints_and_caps() {
    let (m, b, r) = (Joint::Miter, Joint::Bevel, Joint::Round);
    // One segment: a 10 x 4 box, longer by the square caps, rounder by round ones.
    let seg = [[0.0, 0.0], [10.0, 0.0]];
    assert!((tris_area(line_tris(&seg, 4.0, m, Cap::Butt, false)) - 40.0).abs() < 1e-3);
    assert!((tris_area(line_tris(&seg, 4.0, m, Cap::Square, false)) - 56.0).abs() < 1e-3);
    let round = tris_area(line_tris(&seg, 4.0, m, Cap::Round, false));
    assert!(round > 40.0 + 11.9 && round < 40.0 + 4.0 * std::f32::consts::PI);
    // A right angle: the miter fills the corner square, the bevel half of it.
    let corner = [[0.0, 0.0], [20.0, 0.0], [20.0, 20.0]];
    assert!((tris_area(line_tris(&corner, 4.0, m, Cap::Butt, false)) - 4.0 * 40.0).abs() < 1e-3);
    assert!((tris_area(line_tris(&corner, 4.0, b, Cap::Butt, false)) - (4.0 * 40.0 - 2.0)).abs() < 1e-3);
    let rounded = tris_area(line_tris(&corner, 4.0, r, Cap::Butt, false));
    assert!(rounded > 158.0 && rounded < 160.0 - 4.0 + std::f32::consts::PI);
    // A sharp turn is cut to a bevel past the miter limit.
    let sharp = [[0.0, 0.0], [20.0, 0.0], [0.0, 1.0]];
    let far = line_tris(&sharp, 4.0, m, Cap::Butt, false).iter().flatten().map(|p| p[0]).fold(f32::MIN, f32::max);
    assert!(far < 20.0 + 2.0 * MITER_LIMIT);
    // Closed: a ring around a square, every corner mitred.
    let sq = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]];
    assert!((tris_area(line_tris(&sq, 2.0, m, Cap::Round, true)) - (144.0 - 64.0)).abs() < 1e-2);
    // Each corner takes its own point's color index; repeated points count once.
    let pieces = polyline_pieces(&[[0.0, 0.0], [0.0, 0.0], [10.0, 0.0]], 2.0, m, Cap::Butt, false, 1.0);
    assert_eq!(pieces.len(), 1);
    assert_eq!(pieces[0].iter().map(|c| c.1).collect::<Vec<_>>(), [0, 2, 2, 0]);
    assert!(polyline_pieces(&[[1.0, 1.0], [1.0, 1.0]], 2.0, m, Cap::Round, false, 1.0).is_empty());
    assert!(polyline_pieces(&seg, 0.0, m, Cap::Round, false, 1.0).is_empty());
    // Back on itself: nothing breaks.
    assert!(!line_tris(&[[0.0, 0.0], [10.0, 0.0], [0.0, 0.0]], 2.0, r, Cap::Butt, false).is_empty());
}

#[test]
fn polyline_command() {
    let mut t = NoTex;
    let mut b = Builder::new(&mut t);
    b.command(&json!({"polyline": [[0, 0], [10, 0], [10, 10]], "width": 2, "colors": ["red", "blue", "#00ff00"]})).unwrap();
    let verts: Vec<_> = b.batches.iter().flat_map(|x| x.verts.iter()).collect();
    let mut colors: Vec<[f32; 4]> = verts.iter().map(|v| v.color).collect();
    colors.dedup();
    colors.sort_by(|a, b| a.partial_cmp(b).unwrap());
    colors.dedup();
    assert_eq!(colors.len(), 3);
    let err = |c: Value| Builder::new(&mut NoTex).command(&c).unwrap_err();
    assert!(err(json!({"polyline": [[0, 0], [1, 1]], "colors": ["red"]})).contains("2 points but 1 colors"));
    assert!(err(json!({"polyline": [[0, 0], [1, 1]], "joint": "sharp"})).contains("miter, round or bevel"));
    assert!(err(json!({"polyline": [[0, 0], [1, 1]], "cap": 3})).contains("butt, square or round"));
    assert!(err(json!({"polyline": [[0, 0], 4]})).contains("is not [x y]"));
    assert!(err(json!({"polyline": 3})).contains("polyline needs"));
    // A poly's `line` is its outline width, not a line command.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"poly": [[0, 0], [10, 0], [0, 10]], "fill": false, "line": 3})).unwrap();
    // A quad and a corner for each of its sides.
    assert_eq!(b.batches[0].verts.len(), 36);
}

/// How many of the triangles drawn hold `p`.
fn layers_at(b: &Builder, p: [f32; 2]) -> usize {
    let side = |a: [f32; 2], c: [f32; 2]| (c[0] - a[0]) * (p[1] - a[1]) - (c[1] - a[1]) * (p[0] - a[0]);
    let holds = |t: &[Vertex; 3]| {
        let s = [side(t[0].pos, t[1].pos), side(t[1].pos, t[2].pos), side(t[2].pos, t[0].pos)];
        s.iter().all(|&x| x > 0.0) || s.iter().all(|&x| x < 0.0)
    };
    b.batches.iter().flat_map(|x| x.verts.as_chunks::<3>().0).filter(|t| holds(t)).count()
}

#[test]
fn outlines_have_whole_corners() {
    // Every point of an outline is drawn once: no notch at a corner, and
    // nothing twice, which a translucent colour would show.
    let mut t = NoTex;
    let mut b = Builder::new(&mut t);
    b.command(&json!({"rect": [10, 10, 40, 30], "fill": false, "line": 6})).unwrap();
    for p in [[7.3, 7.6], [52.7, 7.6], [52.6, 42.7], [7.4, 42.6], [12.6, 12.3], [30.3, 9.1], [30.3, 7.2], [8.2, 25.1]] {
        assert_eq!(layers_at(&b, p), 1, "{p:?}");
    }
    for p in [[6.9, 6.8], [13.2, 13.3], [30.1, 25.2]] {
        assert_eq!(layers_at(&b, p), 0, "{p:?}");
    }
    // Turned, from its far corner, and thinner than its line.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"rect": [50, 40, -40, -30], "rot": 1.5707964, "fill": false, "line": 6})).unwrap();
    assert_eq!([[12.3, 2.4], [47.7, 47.6], [30.1, 25.2], [8.1, 25.2]].map(|p| layers_at(&b, p)), [1, 1, 0, 0]);
    let mut b = Builder::new(&mut t);
    b.command(&json!({"rect": [10, 10, 40, 4], "fill": false, "line": 6})).unwrap();
    assert_eq!([[30.3, 7.4], [30.3, 12.1], [52.6, 16.7]].map(|p| layers_at(&b, p)), [1, 1, 1]);
    let mut b = Builder::new(&mut t);
    b.command(&json!({"circle": [50, 50, 30], "fill": false, "line": 14, "color": "#ffffff80"})).unwrap();
    for i in 0..360 {
        let (s, c) = (i as f32 * 0.0175 + 0.003).sin_cos();
        for r in [23.2f32, 30.1, 36.7] {
            assert_eq!(layers_at(&b, [50.0 + r * c, 50.0 + r * s]), 1, "{i} {r}");
        }
        for r in [20.0f32, 22.7, 37.1] {
            assert_eq!(layers_at(&b, [50.0 + r * c, 50.0 + r * s]), 0, "{i} {r}");
        }
    }
    // A line wider than the circle leaves no hole.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"circle": [50, 50, 3], "fill": false, "line": 10})).unwrap();
    assert_eq!([layers_at(&b, [50.4, 50.3]), layers_at(&b, [57.2, 50.4])], [1, 1]);
}

#[test]
fn flat_point_lists() {
    let verts = |cmds: &[Value]| {
        let mut t = NoTex;
        let mut b = Builder::new(&mut t);
        for c in cmds {
            b.command(c).unwrap();
        }
        b.batches.iter().flat_map(|x| x.verts.iter().map(|v| (v.pos, v.color))).collect::<Vec<_>>()
    };
    // A flat list draws the same as its pairs.
    let star = json!([[0, 0], [10, 0], [10, 10], [5, 4], [0, 10]]);
    let flat = json!([0, 0, 10, 0, 10, 10, 5, 4, 0, 10]);
    for extra in [json!({}), json!({"fill": false, "line": 3})] {
        let with = |pts: &Value| {
            let mut c = extra.clone();
            c["poly"] = pts.clone();
            c
        };
        assert_eq!(verts(&[with(&star)]), verts(&[with(&flat)]));
    }
    let style = json!({"width": 3, "joint": "round", "cap": "square", "colors": ["red", "blue", "#0f0", "white", "black"]});
    let line = |pts: &Value| {
        let mut c = style.clone();
        c["polyline"] = pts.clone();
        c
    };
    assert_eq!(verts(&[line(&star)]), verts(&[line(&flat)]));
    // polylines: one command for many lines of one style, a color each.
    let many = verts(&[json!({"polylines": [[0, 0, 10, 0], [[0, 5], [10, 5], [10, 9]]], "width": 2, "closed": true, "colors": ["red", "blue"]})]);
    let each = verts(&[
        json!({"polyline": [0, 0, 10, 0], "width": 2, "closed": true, "color": "red"}),
        json!({"polyline": [[0, 5], [10, 5], [10, 9]], "width": 2, "closed": true, "color": "blue"}),
    ]);
    assert_eq!(many, each);
    assert!(verts(&[json!({"polylines": []})]).is_empty());
    let err = |c: Value| Builder::new(&mut NoTex).command(&c).unwrap_err();
    assert!(err(json!({"poly": [0, 0, 10, 0, 10]})).contains("poly needs x y pairs of numbers, got 5 numbers"));
    assert!(err(json!({"polyline": [0, 0, 1]})).contains("got 3 numbers"));
    assert!(err(json!({"polyline": [0, 0, "a", 1]})).contains("\"a\" is not a number"));
    assert!(err(json!({"polylines": [[0, 0, 1, 1]], "colors": ["red", "blue"]})).contains("1 lines but 2 colors"));
    assert!(err(json!({"polylines": [[0, 0, 1]]})).contains("polylines needs x y pairs"));
    assert!(err(json!({"polylines": [[0, 0, 1, 1]], "cap": "x"})).contains("polylines cap is"));
    assert!(err(json!({"polylines": 4})).contains("polylines needs a list"));
}

#[test]
fn lines_under_a_pixel_fade_instead_of_breaking() {
    let mut t = NoTex;
    let mut look = |scale: f32, cmd: Value| {
        let mut b = Builder::new(&mut t);
        b.scale = scale;
        b.command(&cmd).unwrap();
        let v: Vec<_> = b.batches.iter().flat_map(|x| x.verts.iter().map(|v| (v.pos[1], v.color[3]))).collect();
        let (lo, hi) = v.iter().fold((f32::MAX, f32::MIN), |(l, h), p| (l.min(p.0), h.max(p.0)));
        (hi - lo, v[0].1)
    };
    let close = |(w, a): (f32, f32), (w2, a2): (f32, f32)| (w - w2).abs() < 1e-4 && (a - a2).abs() < 1e-4;
    let line = |w: f32| json!({"line": [0, 5, 20, 5], "width": w, "color": "#ffffff"});
    // A quarter of a pixel wide: a pixel, a quarter as strong.
    assert!(close(look(1.0, line(0.25)), (1.0, 0.25)));
    // In a window twice as big it is half a pixel, and a pixel is 0.5 units.
    assert!(close(look(2.0, line(0.25)), (0.5, 0.5)));
    // A pixel or more keeps its width and colour.
    assert!(close(look(1.0, line(1.0)), (1.0, 1.0)));
    assert!(close(look(4.0, line(0.25)), (0.25, 1.0)));
    // A group's scale counts, and so do the other lines and outlines.
    assert!(close(look(1.0, json!({"group": [line(1.0)], "scale": 0.5})), (1.0, 0.5)));
    assert!(close(look(1.0, json!({"polyline": [0, 5, 20, 5], "width": 0.5})), (1.0, 0.5)));
    assert!(close(look(1.0, json!({"rect": [0, 0, 20, 10], "fill": false, "line": 0.5})), (11.0, 0.5)));
    assert!(close(look(1.0, json!({"circle": [20, 20, 10], "fill": false, "line": 0.5})), (21.0, 0.5)));
    assert!(close(look(1.0, json!({"circle": [20, 20, 10], "line": 0.5})), (20.0, 1.0)));
}

/// What `cmd` draws, at a zoom of 1.
fn draw<'a>(t: &'a mut NoTex, cmd: &Value) -> Builder<'a> {
    let mut b = Builder::new(t);
    b.command(cmd).unwrap();
    b
}

fn verts(cmd: Value) -> Vec<([f32; 2], [f32; 4], [f32; 2])> {
    draw(&mut NoTex, &cmd).batches.iter().flat_map(|x| x.verts.iter().map(|v| (v.pos, v.color, v.uv))).collect()
}

#[test]
fn arcs_are_pies_filled_and_bands_outlined() {
    // From the right a quarter turn clockwise, which is down and to the right.
    let q = std::f32::consts::FRAC_PI_2;
    let at = |c: Value, ps: &[[f32; 2]]| ps.iter().map(|&p| layers_at(&draw(&mut NoTex, &c), p)).collect::<Vec<_>>();
    let ps = [[60.1, 60.3], [77.2, 77.4], [69.1, 69.3], [40.1, 60.3], [60.1, 40.3]];
    assert_eq!(at(json!({"circle": [50, 50, 30], "arc": [0, q]}), &ps), [1, 0, 1, 0, 0]);
    let band = json!({"circle": [50, 50, 30], "arc": [0, q], "fill": false, "line": 8});
    assert_eq!(at(band.clone(), &ps), [0, 0, 1, 0, 0]);
    // Backwards is the same part; a turn or more, and 6.2832, is a whole circle.
    let mut back = band.clone();
    back["arc"] = json!([q, 0]);
    assert_eq!(at(back, &ps), [0, 0, 1, 0, 0]);
    let whole = verts(json!({"circle": [50, 50, 30]}));
    for to in [std::f32::consts::TAU, 6.2832, 9.0, -7.0] {
        assert_eq!(verts(json!({"circle": [50, 50, 30], "arc": [0, to]})), whole);
    }
    // No arc draws nothing, round caps too.
    assert!(verts(json!({"circle": [50, 50, 30], "arc": [1, 1]})).is_empty());
    assert!(verts(json!({"circle": [50, 50, 30], "arc": [1, 1], "fill": false, "cap": "round"})).is_empty());
    // A cap reaches past the end.
    let past = [80.1, 47.2];
    assert_eq!(at(band.clone(), &[past]), [0]);
    let mut round = band;
    round["cap"] = json!("round");
    assert_eq!(at(round, &[past]), [1]);
    // As an arc grows its other points stay where they are.
    let (a, b) = (arc_turns((0.3, 1.0), 40), arc_turns((0.3, 1.3), 40));
    assert_eq!(a[..a.len() - 1], b[..a.len() - 1]);
    // `circles`: one arc for all, or one each.
    let two = |k: &str, v: Value| verts(json!({"circles": [50, 50, 30, 150, 50, 30], k: v}));
    assert_eq!(two("arc", json!([0, 1])), two("arcs", json!([0, 1, 0, 1])));
    let mut t = NoTex;
    let mut err = |c: Value| Builder::new(&mut t).command(&c).unwrap_err();
    assert!(err(json!({"circles": [0, 0, 1, 5, 5, 1], "arcs": [0, 1]})).contains("2 items but 1 arcs"));
    assert!(err(json!({"circle": [0, 0, 1], "arc": 2})).contains("arc is [from to] in radians, not 2"));
}

#[test]
fn dashes_follow_the_line() {
    let pts = |v: Vec<Vec<Along>>| v.into_iter().map(|d| d.into_iter().map(|p| p.0).collect::<Vec<_>>()).collect::<Vec<_>>();
    let dash = |on: f32, off: f32, offset: f32| Dash { on, off, offset };
    let line = [[0.0, 0.0], [20.0, 0.0]];
    assert_eq!(pts(dashes(&line, dash(6.0, 4.0, 0.0), 1.0, false).unwrap()), [[[0.0, 0.0], [6.0, 0.0]], [[10.0, 0.0], [16.0, 0.0]]]);
    // The offset moves them on; what comes in at the start is cut there.
    assert_eq!(pts(dashes(&line, dash(6.0, 4.0, 7.0), 1.0, false).unwrap()), [[[0.0, 0.0], [3.0, 0.0]], [[7.0, 0.0], [13.0, 0.0]], [[17.0, 0.0], [20.0, 0.0]]]);
    assert_eq!(dashes(&line, dash(6.0, 4.0, -3.0), 1.0, false), dashes(&line, dash(6.0, 4.0, 7.0), 1.0, false));
    // Round a corner in one piece.
    let bent = [[0.0, 0.0], [4.0, 0.0], [4.0, 9.0]];
    assert_eq!(pts(dashes(&bent, dash(6.0, 40.0, 0.0), 1.0, false).unwrap()), [[[0.0, 0.0], [4.0, 0.0], [4.0, 2.0]]]);
    // A closed line takes whole dashes: 40 round, so 4 of 10, not 3 and a bit of 11.
    let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
    let all = dashes(&square, dash(5.5, 5.5, 0.0), 1.0, true).unwrap();
    assert_eq!(all.len(), 4);
    assert_eq!(all[1][0].0, [10.0, 0.0]);
    // One over the seam goes on through the first point.
    let over = pts(dashes(&square, dash(5.0, 5.0, 7.0), 1.0, true).unwrap()).pop().unwrap();
    assert_eq!((over[0], over[over.len() - 1]), ([0.0, 3.0], [2.0, 0.0]));
    assert!(over.contains(&[0.0, 0.0]));
    // Nothing to cut, and too much of it.
    assert!(dashes(&[[1.0, 1.0], [1.0, 1.0]], dash(5.0, 5.0, 0.0), 1.0, false).unwrap().is_empty());
    assert!(dashes(&line, dash(0.001, 0.001, 0.0), 1.0, false).unwrap_err().contains("more than 4096 dashes"));
}

#[test]
fn a_poly_of_two_points_is_a_line_as_wide_as_it_says() {
    let v = verts(json!({"poly": [0, 10, 20, 10], "line": 6}));
    assert!(v.iter().all(|(p, ..)| p[1] == 7.0 || p[1] == 13.0) && v.len() == 6, "{v:?}");
}

#[test]
fn dash_command() {
    let at = |c: &Value, ps: &[[f32; 2]]| ps.iter().map(|&p| layers_at(&draw(&mut NoTex, c), p)).collect::<Vec<_>>();
    let line = json!({"line": [0, 10, 40, 10], "width": 4, "dash": [6, 4]});
    assert_eq!(at(&line, &[[3.1, 10.3], [8.1, 10.3], [13.1, 10.3]]), [1, 0, 1]);
    // Dots: dashes of no length with a round cap, and nothing without one.
    let mut dots = json!({"line": [0, 10, 40, 10], "width": 4, "dash": [0, 10], "cap": "round"});
    assert!(at(&dots, &[[11.3, 10.6], [15.1, 10.3]]) == [1, 0]);
    dots["cap"] = json!("butt");
    assert!(verts(dots).is_empty());
    // Every outline takes them; a filled shape has none.
    for c in [json!({"rect": [0, 0, 40, 20]}), json!({"rects": [0, 0, 40, 20]}), json!({"circle": [20, 20, 15]}), json!({"circles": [20, 20, 15]}), json!({"poly": [0, 0, 40, 0, 20, 30]}), json!({"circle": [20, 20, 15], "arc": [0, 2]})] {
        let with = |fill: bool, dash: bool| {
            let mut c = c.clone();
            c["fill"] = json!(fill);
            if dash {
                c["dash"] = json!([3, 3]);
            }
            verts(c)
        };
        assert_ne!(with(false, true), with(false, false), "{c}");
        assert_eq!(with(true, true), with(true, false), "{c}");
    }
    // The colours blend along the line as they do without dashes.
    let v = verts(json!({"polyline": [0, 0, 40, 0], "colors": ["#000", "#fff"], "dash": [10, 10]}));
    for (p, c, _) in &v {
        assert!((c[0] - p[0] / 40.0).abs() < 1e-3, "{p:?} {c:?}");
    }
    // An arc's shadow is the arc's: a quarter pie, not the whole circle.
    let edges = |c: Value| {
        let mut none = NoTex;
        let mut b = Builder::new(&mut none);
        b.command(&json!({"group": [c], "ambient": "black"})).unwrap();
        b.lights[0].edges.len()
    };
    let (pie, disc) = (edges(json!({"circle": [50, 50, 30], "arc": [0, 1.5708], "occluder": true})), edges(json!({"circle": [50, 50, 30], "occluder": true})));
    assert!(pie < disc / 2, "{pie} {disc}");
    // A click on a gap is a click on the line, and one inside an arc's band isn't.
    let mut t = NoTex;
    let view = json!([
        {"rect": [0, 0, 100, 100], "id": "back"},
        {"line": [0, 10, 40, 10], "width": 4, "dash": [6, 4], "id": "line"},
        {"circle": [60, 60, 30], "arc": [0, 3.1416], "fill": false, "line": 6, "id": "arc"},
    ]);
    let mut b = Builder::new(&mut t);
    b.record_ids();
    view.as_array().unwrap().iter().for_each(|c| b.command(c).unwrap());
    let shapes = b.take_ids((100, 100));
    assert_eq!([[8.0, 10.0], [60.0, 90.0], [60.0, 70.0]].map(|p| pick(&shapes, p)[0].clone()), ["line", "arc", "back"]);
    let mut err = |c: Value| Builder::new(&mut t).command(&c).unwrap_err();
    assert!(err(json!({"line": [0, 0, 9, 0], "dash": 4})).contains("dash is [on off]"));
    assert!(err(json!({"line": [0, 0, 9, 0], "dash": [4, 0]})).contains("above 0"));
}
