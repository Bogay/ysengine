//! The draw builder's tests: 2D commands, sprites, text, shapes, geometry and picks.

use super::*;
use super::builder::TileShape;
use serde_json::json;

#[test]
fn canvas_checks_its_fields_and_hashes_what_it_holds() {
    let mut t = NoTextures;
    let mut b = Builder::new(&mut t);
    assert!(b.command(&json!({"canvas": "c", "size": [8, 8], "draw": [{"rect": [0, 0, 1, 1]}]})).is_ok());
    assert!(b.batches.is_empty(), "draws nothing where it stands");
    for (cmd, want) in [
        (json!({"canvas": "", "size": [8, 8]}), "canvas needs a name"),
        (json!({"canvas": "c"}), "canvas c needs size"),
        (json!({"canvas": "c", "size": [0, 8]}), "canvas c needs size"),
        (json!({"canvas": "c", "size": [8, 99999]}), "canvas c needs size"),
        (json!({"canvas": "c", "size": [8, 8], "draw": {"rect": [0, 0, 1, 1]}}), "draw needs a list"),
        (json!({"canvas": "c", "size": [8, 8], "feedback": "yes"}), "canvas c: feedback is true or false"),
        (json!({"canvas": "c", "size": [8, 8], "background": "nope"}), "bad background"),
    ] {
        let e = b.command(&cmd).unwrap_err();
        assert!(e.contains(want), "{e}");
    }
    let key = |v: Value| {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        hash_node(&v, &mut h);
        std::hash::Hasher::finish(&h)
    };
    assert_eq!(key(json!([{"rect": [0, 0, 1, 1]}])), key(json!([{"rect": [0, 0, 1, 1]}])));
    assert_ne!(key(json!([{"rect": [0, 0, 1, 1]}])), key(json!([{"rect": [0, 0, 1, 2]}])));
    assert_ne!(key(json!([[1], 2])), key(json!([[1, 2]])), "lists are delimited");
    assert_ne!(key(json!(["1"])), key(json!([1])));
}

#[test]
fn colors() {
    assert_eq!(parse_srgb(&json!("#fff")), Some([1.0, 1.0, 1.0, 1.0]));
    assert_eq!(parse_srgb(&json!("#ff000080")).map(|c| (c[0], c[1])), Some((1.0, 0.0)));
    assert_eq!(parse_srgb(&json!([0.5, 0.5, 0.5])), Some([0.5, 0.5, 0.5, 1.0]));
    assert_eq!(parse_srgb(&json!("nope")), None);
    // sRGB mid-gray becomes darker in linear space
    assert!(parse_color(&json!("#808080")).unwrap()[0] < 0.25);
}

#[test]
fn malformed_color_strings_are_not_colors_and_do_not_panic() {
    let bad = ["#a\u{e9}123", "#\u{e9}\u{e9}\u{e9}", "#12345\u{e9}", "#", "#xyz", "\u{1f600}", "#\u{1f600}\u{1f600}"];
    for c in bad {
        assert_eq!(parse_srgb(&json!(c)), None, "{c}");
        assert_eq!(parse_color(&json!(c)), None, "{c}");
        let mut t = NoTex;
        let mut b = Builder::new(&mut t);
        // A bad colour on a shape draws it white, as before.
        b.command(&json!({"rect": [0, 0, 1, 1], "color": c})).unwrap();
        assert!(b.batches[0].verts.iter().all(|v| v.color == [1.0; 4]), "{c}");
        assert!(b.command(&json!({"circles": [0, 0, 1], "colors": [c]})).unwrap_err().contains("bad color"), "{c}");
    }
}

pub(super) struct NoTex;
impl Textures for NoTex {
    fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
        None
    }
}

#[test]
fn commands() {
    let mut t = NoTex;
    let mut b = Builder::new(&mut t);
    b.command(&json!({"rect": [0, 0, 10, 10]})).unwrap();
    b.command(&json!({"text": "ab", "x": 0, "y": 0})).unwrap();
    b.command(&json!({"circle": [5, 5, 3], "fill": false})).unwrap();
    assert!(b.command(&json!({"rect": [1, 2]})).is_err());
    assert!(b.command(&json!({"sprite": "missing"})).is_err());
    assert!(b.command(&json!({"bogus": 1})).is_err());
    assert_eq!(b.batches.len(), 1);
    assert_eq!(b.batches[0].verts.len(), 6 + 12 + 12 * 6);
}

pub(super) struct Sheet;
impl Textures for Sheet {
    fn sprite(&mut self, name: &str) -> Option<(u32, f32, f32)> {
        (name == "hero").then_some((2, 64.0, 32.0))
    }
    fn region(&mut self, _: &str, region: &str) -> Result<Region, String> {
        let atlas = parse_atlas(&json!({"regions": {
            "idle": [0, 0, 16, 32],
            "run-1": {"rect": [16, 0, 16, 32], "pivot": [0.25, 1]},
            "panel": {"rect": [32, 0, 30, 30], "slice": [10, 10, 10, 10]}}}))?;
        atlas.get(region).copied().ok_or_else(|| format!("no region {region:?}"))
    }
}

pub(super) fn quads_of(cmd: Value) -> Vec<([[f32; 2]; 4], [[f32; 2]; 4])> {
    let mut t = Sheet;
    let mut b = Builder::new(&mut t);
    b.command(&cmd).unwrap();
    b.batches[0].verts.chunks(6).map(|q| ([0, 1, 2, 5].map(|i| q[i].pos), [0, 1, 2, 5].map(|i| q[i].uv))).collect()
}

#[test]
fn nine_slice_pieces() {
    // A 30 px region with 10 px borders in a 100 x 50 box: 3 x 3 pieces,
    // corners kept at 10 px, the middle stretched.
    let p = sprite_pieces([32.0, 0.0, 30.0, 30.0], [100.0, 50.0], Some([10.0; 4]), false, [false; 2], [0.0; 2]).unwrap();
    assert_eq!(p.len(), 9);
    assert_eq!(p[0], ([0.0, 0.0, 10.0, 10.0], [32.0, 0.0, 10.0, 10.0]));
    assert_eq!(p[4], ([10.0, 10.0, 80.0, 30.0], [42.0, 10.0, 10.0, 10.0]));
    assert_eq!(p[8], ([90.0, 40.0, 10.0, 10.0], [52.0, 20.0, 10.0, 10.0]));
    // Tiled: the 80 px middle is 8 copies of 10 px, the 30 px one 3.
    let p = sprite_pieces([32.0, 0.0, 30.0, 30.0], [100.0, 50.0], Some([10.0; 4]), true, [false; 2], [0.0; 2]).unwrap();
    assert_eq!(p.len(), (1 + 8 + 1) * (1 + 3 + 1));
    // A box smaller than both borders scales the borders down together.
    let p = sprite_pieces([0.0, 0.0, 30.0, 30.0], [10.0, 30.0], Some([10.0, 0.0, 10.0, 0.0]), false, [false; 2], [0.0; 2]).unwrap();
    assert_eq!(p.iter().map(|q| q.0[2]).collect::<Vec<_>>(), [5.0, 5.0]);
    assert!(sprite_pieces([0.0, 0.0, 30.0, 30.0], [10.0, 10.0], Some([20.0, 0.0, 20.0, 0.0]), false, [false; 2], [0.0; 2]).is_err());
    assert!(sprite_pieces([0.0, 0.0, 30.0, 30.0], [0.0, 10.0], Some([10.0; 4]), false, [false; 2], [0.0; 2]).unwrap().is_empty());
}

#[test]
fn repeat_pieces() {
    // 16 px wide image over 40 px, scrolled by 4: 12 + 16 + 12.
    let p = sprite_pieces([0.0, 0.0, 16.0, 8.0], [40.0, 8.0], None, false, [true, false], [4.0, 0.0]).unwrap();
    assert_eq!(p.iter().map(|q| (q.0[0], q.0[2], q.1[0], q.1[2])).collect::<Vec<_>>(), [(0.0, 12.0, 4.0, 12.0), (12.0, 16.0, 0.0, 16.0), (28.0, 12.0, 0.0, 12.0)]);
    // Negative offsets wrap the same way; y stretches when only x repeats.
    let p = sprite_pieces([0.0, 0.0, 16.0, 8.0], [16.0, 20.0], None, false, [true, false], [-4.0, 0.0]).unwrap();
    assert_eq!(p.iter().map(|q| (q.0[0], q.0[2], q.0[3], q.1[0], q.1[2])).collect::<Vec<_>>(), [(0.0, 4.0, 20.0, 12.0, 4.0), (4.0, 12.0, 20.0, 0.0, 12.0)]);
    assert!(sprite_pieces([0.0, 0.0, 1.0, 1.0], [1e6, 1.0], None, false, [true, true], [0.0; 2]).is_err());
}

#[test]
fn sliced_sprite_commands() {
    // The atlas's slice applies; a region drawn at its own size looks the same.
    let q = quads_of(json!({"sprite": "hero", "region": "panel", "x": 0, "y": 0, "w": 100, "h": 50}));
    assert_eq!(q.len(), 9);
    assert_eq!(q[4].0, [[10.0, 10.0], [90.0, 10.0], [90.0, 40.0], [10.0, 40.0]]);
    assert_eq!(q[4].1, [[42.0 / 64.0, 10.0 / 32.0], [52.0 / 64.0, 10.0 / 32.0], [52.0 / 64.0, 20.0 / 32.0], [42.0 / 64.0, 20.0 / 32.0]]);
    // flip-x mirrors the layout: the art's left column lands on the right.
    let q = quads_of(json!({"sprite": "hero", "region": "panel", "x": 0, "y": 0, "w": 100, "h": 50, "flip-x": true}));
    assert_eq!(q[0].0[0], [90.0, 0.0]);
    assert_eq!(q[0].1[0], [42.0 / 64.0, 0.0]);
    // The command's slice wins over the atlas's; repeat tiles the image.
    assert_eq!(quads_of(json!({"sprite": "hero", "region": "panel", "w": 100, "h": 50, "slice": [0, 0, 0, 0]})).len(), 1);
    assert_eq!(quads_of(json!({"sprite": "hero", "w": 128, "h": 64, "repeat": true})).len(), 4);
    assert_eq!(quads_of(json!({"sprite": "hero", "w": 128, "h": 64, "repeat": "y"})).len(), 2);
    // Plain sprites are one quad, as before.
    assert_eq!(quads_of(json!({"sprite": "hero", "w": 128, "h": 64})).len(), 1);
    let mut t = Sheet;
    let mut b = Builder::new(&mut t);
    assert!(b.command(&json!({"sprite": "hero", "repeat": "z"})).is_err());
    assert!(b.command(&json!({"sprite": "hero", "slice": [1, 2]})).is_err());
    assert!(b.command(&json!({"sprite": "hero", "slice": [1, 1, 1, 1], "slice-mode": "wrap"})).is_err());
    assert!(b.command(&json!({"sprite": "hero", "slice": [1, 1, 1, 1], "slice-mode": 1})).is_err());
    assert!(b.command(&json!({"sprite": "hero", "slice": [40, 1, 40, 1]})).is_err());
    assert!(parse_atlas(&json!({"regions": {"a": {"rect": [0, 0, 1, 1], "slice": [1]}}})).is_err());
}

pub(super) fn quad_of(cmd: Value) -> (Vec<[f32; 2]>, Vec<[f32; 2]>) {
    let mut t = Sheet;
    let mut b = Builder::new(&mut t);
    b.command(&cmd).unwrap();
    let v = &b.batches[0].verts;
    // quad() emits corners 0 1 2 0 2 3: tl tr br _ _ bl
    let idx = [0, 1, 2, 5];
    (idx.iter().map(|&i| v[i].pos).collect(), idx.iter().map(|&i| v[i].uv).collect())
}

#[test]
fn sprite_filter() {
    let mut t = Sheet;
    let mut b = Builder::new(&mut t);
    let tm = |f: Value| json!({"tilemap": [[0]], "sheet": "hero", "tile": 16, "filter": f});
    b.command(&json!({"sprite": "hero"})).unwrap();
    b.command(&json!({"sprite": "hero", "filter": "nearest"})).unwrap();
    b.command(&json!({"sprite": "hero", "filter": "linear"})).unwrap();
    b.command(&tm(json!("linear"))).unwrap();
    b.command(&tm(Value::Null)).unwrap();
    // Nearest is the default; smooth and sharp draws don't share a batch.
    assert_eq!(b.batches.iter().map(|x| (x.linear, x.verts.len())).collect::<Vec<_>>(), [(false, 12), (true, 12), (false, 6)]);
    let e = b.command(&json!({"sprite": "hero", "filter": "bilinear"})).unwrap_err();
    assert!(e.contains("sprite filter needs nearest or linear"), "{e}");
    assert!(b.command(&tm(json!(1))).unwrap_err().contains("tilemap filter"));
    // config: filter: linear makes it the default; a command still says nearest.
    let mut b = Builder::new(&mut t);
    b.linear = true;
    b.command(&json!({"sprite": "hero"})).unwrap();
    b.command(&json!({"sprite": "hero", "filter": "nearest"})).unwrap();
    b.command(&json!({"rect": [0, 0, 1, 1]})).unwrap();
    assert_eq!(b.batches.iter().map(|x| x.linear).collect::<Vec<_>>(), [true, false, false], "shapes stay nearest");
}

#[test]
fn atlas_regions_flip_and_pivot() {
    assert!(parse_atlas(&json!({"regions": {"a": [1, 2, 3]}})).is_err());
    assert!(parse_atlas(&json!({"regions": {"a": {"rect": [0, 0, 1, 1], "pivot": [1]}}})).is_err());
    assert!(parse_atlas(&json!({})).is_err());

    // Whole sheet, unchanged behaviour.
    let (p, uv) = quad_of(json!({"sprite": "hero", "x": 10, "y": 20}));
    assert_eq!(p, vec![[10.0, 20.0], [74.0, 20.0], [74.0, 52.0], [10.0, 52.0]]);
    assert_eq!(uv, vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);

    // A region: its size by default, its part of the texture.
    let (p, uv) = quad_of(json!({"sprite": "hero", "region": "idle", "x": 10, "y": 20}));
    assert_eq!(p, vec![[10.0, 20.0], [26.0, 20.0], [26.0, 52.0], [10.0, 52.0]]);
    assert_eq!(uv, vec![[0.0, 0.0], [0.25, 0.0], [0.25, 1.0], [0.0, 1.0]]);

    // flip-x swaps u, flip-y swaps v.
    let (_, uv) = quad_of(json!({"sprite": "hero", "region": "idle", "flip-x": true, "flip-y": true}));
    assert_eq!(uv, vec![[0.25, 1.0], [0.0, 1.0], [0.0, 0.0], [0.25, 0.0]]);

    // The region's pivot puts its bottom, a quarter in, on x y ...
    let (p, _) = quad_of(json!({"sprite": "hero", "region": "run-1", "x": 100, "y": 100}));
    assert_eq!(p[0], [96.0, 68.0]);
    // ... mirrored when flipped, so the same pixel of the art stays on x y.
    let (p, _) = quad_of(json!({"sprite": "hero", "region": "run-1", "x": 100, "y": 100, "flip-x": true}));
    assert_eq!(p[0], [88.0, 68.0]);
    // A command's pivot overrides the region's, and rot turns around it.
    let (p, _) = quad_of(json!({"sprite": "hero", "region": "idle", "x": 0, "y": 0, "pivot": [0, 0],
                                "rot": std::f32::consts::FRAC_PI_2}));
    assert_eq!(p[0], [0.0, 0.0]);
    assert!((p[1][0]).abs() < 1e-4 && (p[1][1] - 16.0).abs() < 1e-4, "{:?}", p[1]);

    let mut t = Sheet;
    let mut b = Builder::new(&mut t);
    let e = b.command(&json!({"sprite": "hero", "region": "jump"})).unwrap_err();
    assert!(e.contains("no region \"jump\""), "{e}");
    assert!(b.command(&json!({"sprite": "hero", "pivot": [1, 2, 3]})).is_err());
    // pivot: nil (e.g. from an `if` without else) falls back to the region's, as on the web.
    let (p, _) = quad_of(json!({"sprite": "hero", "region": "run-1", "x": 100, "y": 100, "pivot": null}));
    assert_eq!(p[0], [96.0, 68.0]);
    assert!(NoTex.region("x", "y").unwrap_err().contains("assets/x.atlas.json"));

    // fit: the 64x32 sheet in a 40x40 box is 40x20, centred; a region
    // fits the same way and its pivot doesn't move it.
    let (p, _) = quad_of(json!({"sprite": "hero", "x": 0, "y": 0, "w": 40, "h": 40, "fit": true}));
    assert_eq!(p, vec![[0.0, 10.0], [40.0, 10.0], [40.0, 30.0], [0.0, 30.0]]);
    let (p, _) = quad_of(json!({"sprite": "hero", "region": "run-1", "x": 0, "y": 0, "w": 40, "h": 40, "fit": true}));
    assert_eq!(p, vec![[10.0, 0.0], [30.0, 0.0], [30.0, 40.0], [10.0, 40.0]]);
}

/// `occluder: true` adds a command's outline to its lit group, wound
/// with the inside on each edge's left; touching boxes share no edge;
/// open lines go both ways; outside a lit group it does nothing.
#[test]
fn occluder_edges() {
    let mut t = Sheet;
    let mut b = Builder::new(&mut t);
    b.command(&json!({"group": [
        {"rect": [0, 0, 10, 10], "occluder": true},
        {"rects": [20, 0, 10, 10, 30, 0, 10, 10], "occluder": true},
        {"line": [0, 20, 10, 20], "occluder": true},
        {"poly": [[0, 30], [0, 40], [10, 40]], "occluder": true},
        {"rect": [50, 50, 5, 5]},
    ], "ambient": "black", "x": 100})).unwrap();
    let e = &b.lights[0].edges;
    assert_eq!(e.len(), 4 + 6 + 2 + 3, "{e:?}");
    // The inside of every closed outline is on its edges' left.
    let left = |[ax, ay, bx, by]: [f32; 4], [px, py]: [f32; 2]| (bx - ax) * (py - ay) - (by - ay) * (px - ax) > 0.0;
    assert!(e[..4].iter().all(|&ed| left(ed, [105.0, 5.0])), "{:?}", &e[..4]);
    assert!(e[4..10].iter().all(|&ed| left(ed, [130.0, 5.0])), "{:?}", &e[4..10]);
    assert!(!e[4..10].iter().any(|&[ax, _, bx, _]| ax == 130.0 && bx == 130.0), "the shared edge is gone");
    assert_eq!(e[10], [100.0, 20.0, 110.0, 20.0]);
    assert_eq!(e[11], [110.0, 20.0, 100.0, 20.0]);
    assert!(e[12..].iter().all(|&ed| left(ed, [103.0, 37.0])), "{:?}", &e[12..]);
    // Two tiles side by side and one empty cell: one 32 x 16 outline.
    b.command(&json!({"group": [{"tilemap": [[0, 5, null]], "sheet": "hero", "tile": 16, "occluder": true}], "ambient": "black"})).unwrap();
    let e = &b.lights[1].edges;
    assert_eq!(e.len(), 6, "{e:?}");
    assert!(e.iter().all(|&ed| left(ed, [16.0, 8.0])), "{e:?}");
    let mut b = Builder::new(&mut t);
    b.command(&json!({"rect": [0, 0, 10, 10], "occluder": true})).unwrap();
    assert!(b.lights.is_empty());
    let e = b.command(&json!({"group": [{"group": [], "occluder": true}], "ambient": "black"})).unwrap_err();
    assert!(e.contains("not a group"), "{e}");
}

#[test]
fn tilemap_batches_indices_and_regions() {
    let mut t = Sheet;
    let mut b = Builder::new(&mut t);
    // The sheet is 64x32, so 16x16 tiles make 4 columns: index 5 is (16, 16).
    b.command(&json!({"tilemap": [[0, 5, null], [-1, "run-1", ""]], "sheet": "hero", "tile": 16, "size": [10, 20], "x": 100, "y": 50}))
        .unwrap();
    assert_eq!(b.batches.len(), 1);
    let v = &b.batches[0].verts;
    assert_eq!(v.len(), 3 * 6);
    let at = |q: usize| (v[q * 6].pos, v[q * 6].uv, v[q * 6 + 2].pos);
    assert_eq!(at(0), ([100.0, 50.0], [0.0, 0.0], [110.0, 70.0]));
    assert_eq!(at(1), ([110.0, 50.0], [0.25, 0.5], [120.0, 70.0]));
    assert_eq!(at(2).0, [110.0, 70.0]);
    assert!(b.command(&json!({"tilemap": [[0]], "sheet": "hero"})).is_err());
    assert!(b.command(&json!({"tilemap": [[0]], "sheet": "nope", "tile": 16})).is_err());
    assert!(b.command(&json!({"tilemap": [["missing"]], "sheet": "hero", "tile": 16})).is_err());
}

#[test]
fn tilemap_isometric_and_staggered_layouts() {
    // Cells of 32 x 16 (diamonds), tiles 16 x 16 in the sheet: a square
    // tile drawn 32 wide is 32 high, standing up out of its diamond.
    let tm = |shape: &str| json!({"tilemap": [[0, 0], [0, 0]], "sheet": "hero", "tile": 16, "size": [32, 16], "x": 100, "y": 50, "shape": shape});
    let tl = |cmd: Value| quads_of(cmd).into_iter().map(|(p, _)| (p[0], p[2])).collect::<Vec<_>>();
    // Isometric: (c, r)'s box at x + (c - r) * 16, y + (c + r) * 8, bottom on the box's bottom.
    assert_eq!(tl(tm("isometric")), vec![
        ([100.0, 34.0], [132.0, 66.0]),
        ([116.0, 42.0], [148.0, 74.0]),
        ([84.0, 42.0], [116.0, 74.0]),
        ([100.0, 50.0], [132.0, 82.0]),
    ]);
    // Staggered: odd rows half a cell right, rows 8 apart.
    assert_eq!(tl(tm("staggered")), vec![
        ([100.0, 34.0], [132.0, 66.0]),
        ([132.0, 34.0], [164.0, 66.0]),
        ([116.0, 42.0], [148.0, 74.0]),
        ([148.0, 42.0], [180.0, 74.0]),
    ]);
    // Square stays stretched to the cell.
    assert_eq!(tl(tm("square"))[3], ([132.0, 66.0], [164.0, 82.0]));
    let mut t = Sheet;
    let mut b = Builder::new(&mut t);
    let e = b.command(&tm("hex")).unwrap_err();
    assert!(e.contains("not square, isometric or staggered"), "{e}");
    assert_eq!(TileShape::Isometric.bounds([0.0, 0.0], [32.0, 16.0], 3, 2), [-16.0, 0.0, 80.0, 40.0]);
    assert_eq!(TileShape::Staggered.bounds([0.0, 0.0], [32.0, 16.0], 3, 2), [0.0, 0.0, 112.0, 24.0]);
}

#[test]
fn group_y_sort_draws_by_feet() {
    let mut t = NoTextures;
    let mut b = Builder::new(&mut t);
    let kids = json!([
        {"rect": [0, 30, 1, 1], "color": "#ff0000", "y": 30},
        {"rect": [0, 10, 1, 1], "color": "#00ff00", "feet": 10},
        {"group": [{"rect": [0, 0, 1, 1], "color": "#0000ff"}], "y": 20},
        {"rect": [0, 0, 1, 1], "color": "#ffffff"}
    ]);
    b.command(&json!({"group": kids, "y-sort": true})).unwrap();
    // White (no feet: 0), green (10), blue (20), red (30).
    let firsts: Vec<f32> = b.batches.iter().flat_map(|bt| bt.verts.chunks(6).map(|q| q[0].color[1] + 2.0 * q[0].color[2] + 4.0 * q[0].color[0])).collect();
    assert_eq!(firsts, vec![7.0, 1.0, 2.0, 4.0]);
    let mut b = Builder::new(&mut t);
    let e = b.command(&json!({"group": [], "y-sort": "yes"})).unwrap_err();
    assert!(e.contains("y-sort"), "{e}");
}

#[test]
fn tilemap_cells_by_col_and_row() {
    let mut t = Sheet;
    let mut b = Builder::new(&mut t);
    // [col row] in sheet tiles: [1 1] is the same tile as index 5 above.
    b.command(&json!({"tilemap": [[[1, 1], [3, 0]]], "sheet": "hero", "tile": 16, "x": 0, "y": 0})).unwrap();
    let v = &b.batches[0].verts;
    assert_eq!(v.len(), 2 * 6);
    assert_eq!((v[0].pos, v[0].uv), ([0.0, 0.0], [0.25, 0.5]));
    assert_eq!((v[6].pos, v[6].uv), ([16.0, 0.0], [0.75, 0.0]));
    assert!(b.command(&json!({"tilemap": [[[1, 1]]], "sheet": "hero", "size": 16})).is_err());
    assert!(b.command(&json!({"tilemap": [[[1, "x"]]], "sheet": "hero", "tile": 16})).is_err());
}

#[test]
fn tilemap_cells_flip() {
    let mut t = Sheet;
    let mut b = Builder::new(&mut t);
    // [col row flip]: 0 none, 1 X, 2 Y, 3 both. Tile [1 1] spans u 0.25..0.5, v 0.5..1.
    b.command(&json!({"tilemap": [[[1, 1, 0], [1, 1, 1], [1, 1, 2], [1, 1, 3]]], "sheet": "hero", "tile": 16, "x": 0, "y": 0}))
        .unwrap();
    let v = &b.batches[0].verts;
    assert_eq!(v.len(), 4 * 6);
    // Each quad's first and third corners (top-left, bottom-right).
    let uv = |q: usize| (v[q * 6].uv, v[q * 6 + 2].uv);
    assert_eq!(uv(0), ([0.25, 0.5], [0.5, 1.0]));
    assert_eq!(uv(1), ([0.5, 0.5], [0.25, 1.0]));
    assert_eq!(uv(2), ([0.25, 1.0], [0.5, 0.5]));
    assert_eq!(uv(3), ([0.5, 1.0], [0.25, 0.5]));
    assert_eq!(v[6].pos, [16.0, 0.0]);
    // {region, flip}: the region's rect, mirrored; without flip it matches the name cell.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"tilemap": [["run-1", {"region": "run-1"}, {"region": "run-1", "flip": 1}, {"region": ""}]], "sheet": "hero", "tile": 16, "x": 0, "y": 0}))
        .unwrap();
    let v = &b.batches[0].verts;
    assert_eq!(v.len(), 3 * 6);
    assert_eq!((v[0].uv, v[2].uv), (v[6].uv, v[8].uv));
    assert_eq!((v[12].uv, v[14].uv), ([v[2].uv[0], v[0].uv[1]], [v[0].uv[0], v[2].uv[1]]));
    assert!(b.command(&json!({"tilemap": [[[1, 1, "x"]]], "sheet": "hero", "tile": 16})).is_err());
    assert!(b.command(&json!({"tilemap": [[{"flip": 1}]], "sheet": "hero", "tile": 16})).is_err());
    assert!(b.command(&json!({"tilemap": [[{"region": "run-1", "flip": "x"}]], "sheet": "hero", "tile": 16})).is_err());
}

#[test]
fn batches_draw_like_single_commands() {
    let mut t = NoTex;
    let verts = |cmds: &[Value]| {
        let mut t = NoTex;
        let mut b = Builder::new(&mut t);
        for c in cmds {
            b.command(c).unwrap();
        }
        b.batches.iter().flat_map(|x| x.verts.iter().map(|v| (v.pos, v.color))).collect::<Vec<_>>()
    };
    let one = verts(&[json!({"rect": [0, 0, 10, 10], "color": "red"}), json!({"rect": [20, 5, 4, 4], "color": "blue"})]);
    let batch = verts(&[json!({"rects": [0, 0, 10, 10, 20, 5, 4, 4], "colors": ["red", "blue"]})]);
    assert_eq!(one, batch);
    let one = verts(&[json!({"circle": [5, 5, 3], "fill": false}), json!({"circle": [9, 9, 2], "fill": false})]);
    assert_eq!(one, verts(&[json!({"circles": [5, 5, 3, 9, 9, 2], "fill": false})]));
    let mut b = Builder::new(&mut t);
    assert!(b.command(&json!({"rects": []})).is_ok());
    assert!(b.command(&json!({"rects": [1, 2, 3]})).unwrap_err().contains("4 numbers per item"));
    assert!(b.command(&json!({"circles": [1, 2, "x"]})).unwrap_err().contains("not a number"));
    assert!(b.command(&json!({"rects": [0, 0, 1, 1], "colors": ["red", "blue"]})).unwrap_err().contains("1 items but 2 colors"));
    assert!(b.command(&json!({"circles": [0, 0, 1], "colors": ["nope"]})).unwrap_err().contains("bad color"));
}

/// A group with `ambient` is lit: its batches name its light set, which
/// holds its `light2d` lights placed by the group transforms.
#[test]
fn lit_groups_and_lights() {
    let mut t = NoTextures;
    let mut b = Builder::new(&mut t);
    b.command(&json!({"rect": [0, 0, 4, 4]})).unwrap();
    b.command(&json!({"group": [
        {"rect": [0, 0, 4, 4]},
        {"light2d": [10, 0], "radius": 20, "color": "white", "energy": 2},
        {"rect": [0, 0, 4, 4], "unlit": true},
        {"group": [{"light2d": [0, 0], "cone": 1.0, "rot": 0, "soft": 0}, {"rect": [0, 0, 1, 1]}], "unlit": true},
    ], "ambient": "black", "x": 100, "y": 50, "scale": 2, "rot": std::f32::consts::FRAC_PI_2})).unwrap();
    b.command(&json!({"text": "hud"})).unwrap();
    // The unlit rect, the unlit group's rect and the HUD share a batch.
    let lit: Vec<Option<u32>> = b.batches.iter().map(|x| x.lit).collect();
    assert_eq!(lit, [None, Some(0), None]);
    assert_eq!(b.lights.len(), 1);
    let set = &b.lights[0];
    assert_eq!(set.ambient, [0.0; 3]);
    assert_eq!(set.lights.len(), 2, "an unlit group's light still counts");
    let [p, c] = [&set.lights[0], &set.lights[1]];
    // Turned a quarter and doubled: [10 0] lands 20 below the origin.
    assert!((p.pos[0] - 100.0).abs() < 1e-4 && (p.pos[1] - 70.0).abs() < 1e-4, "{:?}", p.pos);
    assert!((p.radius - 40.0).abs() < 1e-4);
    assert_eq!((p.color, p.cone), ([2.0; 3], [-2.0, -1.0]));
    // A cone pointing along +x turns to point down.
    assert!(c.dir[0].abs() < 1e-6 && (c.dir[1] - 1.0).abs() < 1e-6, "{:?}", c.dir);
    assert!((c.cone[0] - 0.5f32.cos()).abs() < 1e-6);
    // Each lit group has its own set; the inner one's lights stay inside.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"group": [
        {"light2d": [0, 0]},
        {"group": [{"light2d": [1, 1]}, {"rect": [0, 0, 1, 1]}], "ambient": "#808080"},
        {"rect": [0, 0, 1, 1], "color": "red"},
    ], "ambient": [0.1, 0.1, 0.1]})).unwrap();
    assert_eq!(b.lights.iter().map(|s| s.lights.len()).collect::<Vec<_>>(), [1, 1]);
    assert_eq!(b.batches.iter().map(|x| x.lit).collect::<Vec<_>>(), [Some(1), Some(0)]);
    // Mistakes.
    let mut b = Builder::new(&mut t);
    let e = b.command(&json!({"light2d": [0, 0]})).unwrap_err();
    assert!(e.contains("outside a lit group"), "{e}");
    assert!(b.command(&json!({"group": [{"light2d": 3}], "ambient": "black"})).unwrap_err().contains("needs [x y]"));
    assert!(b.command(&json!({"group": [{"light2d": [0, 0], "radius": 0}], "ambient": "black"})).unwrap_err().contains("radius"));
    assert!(b.command(&json!({"group": [{"light2d": [0, 0], "color": "nope"}], "ambient": "black"})).unwrap_err().contains("bad color"));
    assert!(b.command(&json!({"group": [], "ambient": "nope"})).unwrap_err().contains("ambient"));
    let many: Vec<Value> = (0..MAX_LIGHTS + 2).map(|i| json!({"light2d": [i, 0]})).collect();
    let e = b.command(&json!({"group": many, "ambient": "black"})).unwrap_err();
    assert!(e.contains(&format!("more than {MAX_LIGHTS}")), "{e}");
    assert_eq!(b.lights.iter().map(|s| s.lights.len()).sum::<usize>(), MAX_LIGHTS);
}

/// `normal:` names a lit batch's normal map; sprites with different
/// ones (or none) don't share a batch, and outside a lit group it is
/// left out. A light's height defaults to a quarter of its radius and
/// grows with the group's scale.
#[test]
fn normal_maps() {
    struct Two;
    impl Textures for Two {
        fn sprite(&mut self, name: &str) -> Option<(u32, f32, f32)> {
            match name {
                "hero" => Some((2, 8.0, 8.0)),
                "hero-n" => Some((3, 8.0, 8.0)),
                _ => None,
            }
        }
    }
    let mut t = Two;
    let mut b = Builder::new(&mut t);
    b.command(&json!({"sprite": "hero", "normal": "hero-n"})).unwrap();
    b.command(&json!({"group": [
        {"sprite": "hero", "normal": "hero-n"},
        {"sprites": [0, 0, 8, 8], "sprite": "hero", "normal": "hero-n"},
        {"tilemap": [[0]], "sheet": "hero", "tile": 8, "normal": "hero-n"},
        {"sprite": "hero"},
        {"sprite": "hero", "normal": "hero-n", "unlit": true},
        {"light2d": [0, 0], "radius": 40},
        {"light2d": [0, 0], "radius": 40, "height": 3},
    ], "ambient": "black", "scale": 2})).unwrap();
    let got: Vec<(Option<u32>, Option<u32>, usize)> = b.batches.iter().map(|x| (x.lit, x.normal, x.verts.len())).collect();
    assert_eq!(got, [(None, None, 6), (Some(0), Some(3), 18), (Some(0), None, 6), (None, None, 6)]);
    let heights: Vec<f32> = b.lights[0].lights.iter().map(|l| l.height).collect();
    assert_eq!(heights, [20.0, 6.0]);
    // Mistakes: still drawn, flat.
    let mut b = Builder::new(&mut t);
    let e = b.command(&json!({"group": [{"sprite": "hero", "normal": "nope"}], "ambient": "black"})).unwrap_err();
    assert!(e.contains("no normal map assets/nope.png"), "{e}");
    assert_eq!(b.batches.iter().map(|x| (x.normal, x.verts.len())).collect::<Vec<_>>(), [(None, 6)]);
    assert!(b.command(&json!({"rect": [0, 0, 1, 1], "normal": "hero-n"})).unwrap_err().contains("only works on sprite"));
    assert!(b.command(&json!({"sprite": "hero", "normal": 3})).unwrap_err().contains("needs an image name"));
}

#[test]
fn sprites_batch_draws_like_single_sprites() {
    let verts = |cmds: &[Value]| {
        let mut t = Sheet;
        let mut b = Builder::new(&mut t);
        for c in cmds {
            b.command(c).unwrap();
        }
        assert!(b.batches.iter().all(|x| x.texture == 2));
        b.batches.iter().flat_map(|x| x.verts.iter().map(|v| (v.pos, v.uv, v.color))).collect::<Vec<_>>()
    };
    // Plain: x y is the top left, rot turns around the centre.
    let one = verts(&[
        json!({"sprite": "hero", "x": 0, "y": 0, "w": 10, "h": 10, "color": "red", "rot": 0.5}),
        json!({"sprite": "hero", "x": 20, "y": 5, "w": 4, "h": 8, "color": "blue", "rot": 1}),
    ]);
    let batch = verts(&[json!({"sprites": [0, 0, 10, 10, 20, 5, 4, 8], "sprite": "hero", "colors": ["red", "blue"], "rots": [0.5, 1]})]);
    assert_eq!(one, batch);
    // Regions, each with its own pivot; flips and a shared color.
    let one = verts(&[
        json!({"sprite": "hero", "region": "idle", "x": 3, "y": 4, "w": 16, "h": 32, "flip-x": true, "color": "#ff000080"}),
        json!({"sprite": "hero", "region": "run-1", "x": 50, "y": 60, "w": 8, "h": 16, "flip-x": true, "color": "#ff000080"}),
    ]);
    let batch = verts(&[json!({"sprites": [3, 4, 16, 32, 50, 60, 8, 16], "sprite": "hero", "regions": ["idle", "run-1"],
                               "flip-x": true, "color": "#ff000080"})]);
    assert_eq!(one, batch);
    // A shared region and pivot.
    let one = verts(&[json!({"sprite": "hero", "region": "run-1", "x": 1, "y": 2, "w": 4, "h": 4, "pivot": [0.5, 0.5]})]);
    let batch = verts(&[json!({"sprites": [1, 2, 4, 4], "sprite": "hero", "region": "run-1", "pivot": [0.5, 0.5]})]);
    assert_eq!(one, batch);
    // A thousand sprites are one batch.
    let mut t = Sheet;
    let mut b = Builder::new(&mut t);
    let many: Vec<f32> = (0..1000).flat_map(|i| [i as f32, 0.0, 4.0, 4.0]).collect();
    b.command(&json!({"sprites": many, "sprite": "hero"})).unwrap();
    assert_eq!((b.batches.len(), b.batches[0].verts.len()), (1, 6000));

    let mut b = Builder::new(&mut t);
    assert!(b.command(&json!({"sprites": [], "sprite": "hero"})).is_ok());
    assert!(b.command(&json!({"sprites": [0, 0, 1, 1]})).unwrap_err().contains("sprites needs sprite: name"));
    assert!(b.command(&json!({"sprites": [0, 0, 1], "sprite": "hero"})).unwrap_err().contains("4 numbers per item"));
    assert!(b.command(&json!({"sprites": [0, 0, 1, 1], "sprite": "nope"})).unwrap_err().contains("assets/nope.png"));
    let e = b.command(&json!({"sprites": [0, 0, 1, 1], "sprite": "hero", "colors": ["red", "blue"]})).unwrap_err();
    assert!(e.contains("1 items but 2 colors"), "{e}");
    let e = b.command(&json!({"sprites": [0, 0, 1, 1], "sprite": "hero", "rots": [1, 2]})).unwrap_err();
    assert!(e.contains("1 items but 2 rots"), "{e}");
    let e = b.command(&json!({"sprites": [0, 0, 1, 1], "sprite": "hero", "regions": ["idle", "idle"]})).unwrap_err();
    assert!(e.contains("1 items but 2 regions"), "{e}");
    let e = b.command(&json!({"sprites": [0, 0, 1, 1], "sprite": "hero", "regions": ["jump"]})).unwrap_err();
    assert!(e.contains("no region \"jump\""), "{e}");
    assert!(b.command(&json!({"sprites": [0, 0, 1, 1], "sprite": "hero", "filter": "x"})).is_err());
}

pub(super) struct Sparks(gay_particles::Library, f64);
impl Textures for Sparks {
    fn sprite(&mut self, name: &str) -> Option<(u32, f32, f32)> {
        (name == "hero").then_some((2, 64.0, 32.0))
    }
    fn particles(&mut self, cmd: &Value) -> Result<Vec<Value>, String> {
        self.0.expand(cmd, self.1)
    }
}

#[test]
fn particles_draw_as_batches_with_their_blends() {
    let mut lib = gay_particles::Library::new();
    lib.set(&json!({"spark": {
        "spawn": [{"burst": 10}], "init": [{"velocity": {"speed": 20}}, {"life": 1}, {"size": 4}],
        "output": [{"sprite": {"image": "hero", "size": 2}}, {"shape": {"kind": "rect", "blend": "add"}}]}}));
    let mut t = Sparks(lib, 1.0);
    let mut b = Builder::new(&mut t);
    b.command(&json!({"particles": "spark", "t": 0.5, "seed": 3, "x": 50, "y": 50, "blend": "add"})).unwrap();
    // The command's blend reaches the sprites; the rects name their own.
    assert_eq!(b.batches.iter().map(|x| (x.texture, x.blend, x.verts.len())).collect::<Vec<_>>(), vec![(2, Blend::Add, 60), (0, Blend::Add, 60)]);
    // Rects turn by their own rots.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"rects": [0, 0, 2, 2, 10, 0, 2, 2], "rots": [0, std::f64::consts::FRAC_PI_2], "colors": ["red", "blue"]})).unwrap();
    let v = &b.batches[0].verts;
    assert!((v[0].pos[0] - 0.0).abs() < 1e-4 && (v[6].pos[0] - 12.0).abs() < 1e-4, "{:?}", v[6].pos);
    assert!(b.command(&json!({"rects": [0, 0, 1, 1], "rots": [1, 2]})).unwrap_err().contains("1 items but 2 rots"));
    assert!(b.command(&json!({"particles": "nope"})).unwrap_err().contains("no particle system"));
    assert!(b.command(&json!({"particles": 3})).unwrap_err().contains("needs a system name"));
    // Quality 0 draws none; a renderer without systems draws nothing.
    t.1 = 0.0;
    let mut b = Builder::new(&mut t);
    b.command(&json!({"particles": "spark", "t": 0.5})).unwrap();
    assert!(b.batches.is_empty());
    let mut none = NoTex;
    let mut b = Builder::new(&mut none);
    b.command(&json!({"particles": "spark", "t": 0.5})).unwrap();
    assert!(b.batches.is_empty());
}

#[test]
fn blend_splits_batches_and_groups_pass_it_on() {
    let blends = |cmds: &[Value]| {
        let mut t = Sheet;
        let mut b = Builder::new(&mut t);
        for c in cmds {
            b.command(c).unwrap();
        }
        b.batches.iter().map(|x| (x.blend, x.verts.len())).collect::<Vec<_>>()
    };
    let r = json!({"rect": [0, 0, 1, 1]});
    let add = json!({"rect": [0, 0, 1, 1], "blend": "add"});
    assert_eq!(blends(&[r.clone(), r.clone()]), vec![(Blend::Alpha, 12)]);
    // A change of blend starts a batch; the same blend again joins it.
    assert_eq!(blends(&[r.clone(), add.clone(), add.clone(), r.clone()]), vec![(Blend::Alpha, 6), (Blend::Add, 12), (Blend::Alpha, 6)]);
    assert_eq!(blends(&[json!({"rect": [0, 0, 1, 1], "blend": "alpha"}), json!({"rect": [0, 0, 1, 1], "blend": null})]), vec![(Blend::Alpha, 12)]);
    // A group's blend is its children's, unless one names its own; it
    // ends with the group.
    let g = json!({"group": [r, {"rect": [0, 0, 1, 1], "blend": "alpha"}, {"group": [r]}], "blend": "add"});
    assert_eq!(blends(&[g, r.clone()]), vec![(Blend::Add, 6), (Blend::Alpha, 6), (Blend::Add, 6), (Blend::Alpha, 6)]);
    // Every kind of command takes it: batches, text, sprites, tilemaps.
    for cmd in [
        json!({"rects": [0, 0, 1, 1, 2, 2, 1, 1], "blend": "add"}),
        json!({"circles": [0, 0, 1], "blend": "add"}),
        json!({"text": "hi", "blend": "add"}),
        json!({"sprite": "hero", "blend": "add"}),
        json!({"sprites": [0, 0, 1, 1], "sprite": "hero", "blend": "add"}),
        json!({"tilemap": [[0]], "sheet": "hero", "tile": 16, "blend": "add"}),
        json!({"polyline": [[0, 0], [5, 5]], "blend": "add"}),
    ] {
        let bs = blends(std::slice::from_ref(&cmd));
        assert!(!bs.is_empty() && bs.iter().all(|&(b, _)| b == Blend::Add), "{cmd} {bs:?}");
    }
    // Inside a clipped group too, and the clip and blend both split.
    let mut t = Sheet;
    let mut b = Builder::new(&mut t);
    b.command(&json!({"group": [r, add], "clip": [0, 0, 4, 4]})).unwrap();
    assert_eq!(b.batches.iter().map(|x| (x.blend, x.clip.is_some())).collect::<Vec<_>>(), vec![(Blend::Alpha, true), (Blend::Add, true)]);
    // A bad blend skips the command (and its group) with a message.
    let e = b.command(&json!({"rect": [0, 0, 1, 1], "blend": "multiply"})).unwrap_err();
    assert!(e.contains("blend is alpha or add, not \"multiply\""), "{e}");
    assert!(b.command(&json!({"group": [], "blend": 1})).is_err());
    assert_eq!(b.batches.len(), 2);
    assert_eq!(b.blend, Blend::Alpha);
}

/// The area a set of triangles covers (they don't overlap here).
pub(super) fn tris_area(tris: impl IntoIterator<Item = [[f32; 2]; 3]>) -> f32 {
    tris.into_iter().map(|[a, b, c]| ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() / 2.0).sum()
}

pub(super) fn poly_tris(pts: &[[f32; 2]]) -> Vec<[[f32; 2]; 3]> {
    triangulate(pts).into_iter().map(|[a, b, c]| [pts[a], pts[b], pts[c]]).collect()
}

#[test]
fn triangulate_any_simple_polygon() {
    // Convex: the fan from the first point, as poly always drew.
    let square = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
    assert_eq!(triangulate(&square), [[0, 1, 2], [0, 2, 3]]);
    // An L, both ways round: n - 2 triangles covering its area, none outside.
    let ell = [[0.0, 0.0], [30.0, 0.0], [30.0, 10.0], [10.0, 10.0], [10.0, 30.0], [0.0, 30.0]];
    let mut back = ell;
    back.reverse();
    for pts in [&ell[..], &back[..]] {
        let tris = poly_tris(pts);
        assert_eq!(tris.len(), 4);
        assert!((tris_area(tris.clone()) - 500.0).abs() < 1e-3);
        assert!(!tris.iter().any(|t| tri_contains(t, [20.0, 20.0])));
    }
    // A star: ten points, eight triangles, the notches left out.
    let star: Vec<[f32; 2]> = (0..10)
        .map(|i| {
            let a = i as f32 * std::f32::consts::TAU / 10.0;
            let r = if i % 2 == 0 { 50.0 } else { 20.0 };
            [r * a.cos(), r * a.sin()]
        })
        .collect();
    let tris = poly_tris(&star);
    assert_eq!(tris.len(), 8);
    let notch = [35.0 * 0.31f32.cos(), 35.0 * 0.31f32.sin()];
    assert!(!tris.iter().any(|t| tri_contains(t, notch)));
    assert!(tris.iter().any(|t| tri_contains(t, [0.0, 0.0])));
    // Repeated points, a bow tie (crosses itself) and a flat one end.
    let dup = [[0.0, 0.0], [30.0, 0.0], [30.0, 0.0], [30.0, 10.0], [10.0, 10.0], [10.0, 30.0], [0.0, 30.0], [0.0, 0.0]];
    assert!((tris_area(poly_tris(&dup)) - 500.0).abs() < 1e-3);
    assert!(!poly_tris(&[[0.0, 0.0], [10.0, 10.0], [10.0, 0.0], [0.0, 10.0], [5.0, -3.0]]).is_empty());
    assert_eq!(triangulate(&[[0.0, 0.0], [1.0, 1.0], [2.0, 2.0]]).len(), 1);
    assert!(triangulate(&[[0.0, 0.0], [1.0, 1.0]]).is_empty());
}

pub(super) fn line_tris(pts: &[[f32; 2]], width: f32, joint: Joint, cap: Cap, closed: bool) -> Vec<[[f32; 2]; 3]> {
    polyline_pieces(pts, width, joint, cap, closed, 1.0)
        .into_iter()
        .flat_map(|q| (1..q.len() - 1).map(move |i| [q[0].0, q[i].0, q[i + 1].0]).collect::<Vec<_>>())
        .collect()
}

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
    assert_eq!(b.batches[0].verts.len(), 18);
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
fn pick_concave_polys_and_polylines() {
    let mut t = NoTex;
    let view = json!([
        {"rect": [0, 0, 200, 100], "id": "back"},
        {"poly": [[0, 0], [30, 0], [30, 10], [10, 10], [10, 30], [0, 30]], "id": "ell"},
        {"poly": [[40, 0], [70, 0], [70, 10], [50, 10], [50, 30], [40, 30]], "fill": false, "line": 2, "id": "hollow"},
        {"polyline": [[100, 10], [100, 50], [140, 50], [140, 10]], "width": 6, "id": "u"},
        {"group": [{"poly": [[0, 0], [30, 0], [30, 10], [10, 10], [10, 30], [0, 30]], "id": "moved"}], "x": 150, "y": 60, "scale": 2},
    ]);
    assert_eq!(picks_of(&mut t, view.clone(), [5.0, 5.0]), ["ell", "back"]);
    // Inside the hull, outside the L.
    assert_eq!(picks_of(&mut t, view.clone(), [20.0, 20.0]), ["back"]);
    // An outlined polygon covers its inside, not the rest of its hull.
    assert_eq!(picks_of(&mut t, view.clone(), [45.0, 20.0]), ["hollow", "back"]);
    assert_eq!(picks_of(&mut t, view.clone(), [60.0, 20.0]), ["back"]);
    // A polyline by its stroke: not the inside of the U.
    assert_eq!(picks_of(&mut t, view.clone(), [101.0, 30.0]), ["u", "back"]);
    assert_eq!(picks_of(&mut t, view.clone(), [120.0, 30.0]), ["back"]);
    assert_eq!(picks_of(&mut t, view.clone(), [120.0, 52.0]), ["u", "back"]);
    // Through a group transform.
    assert_eq!(picks_of(&mut t, view.clone(), [155.0, 95.0]), ["moved", "back"]);
    assert_eq!(picks_of(&mut t, view.clone(), [180.0, 95.0]), ["back"]);
    // Flat point lists pick the same, and a polylines batch by its strokes.
    let flat = json!([
        {"rect": [0, 0, 200, 100], "id": "back"},
        {"poly": [40, 0, 70, 0, 70, 10, 50, 10, 50, 30, 40, 30], "fill": false, "line": 2, "id": "hollow"},
        {"polylines": [[100, 10, 100, 50, 140, 50, 140, 10], [[160, 10], [190, 10]]], "width": 6, "id": "us"},
    ]);
    assert_eq!(picks_of(&mut t, flat.clone(), [45.0, 20.0]), ["hollow", "back"]);
    assert_eq!(picks_of(&mut t, flat.clone(), [60.0, 20.0]), ["back"]);
    assert_eq!(picks_of(&mut t, flat.clone(), [101.0, 30.0]), ["us", "back"]);
    assert_eq!(picks_of(&mut t, flat.clone(), [120.0, 30.0]), ["back"]);
    assert_eq!(picks_of(&mut t, flat.clone(), [175.0, 11.0]), ["us", "back"]);
}

#[test]
fn groups_transform_and_nest() {
    let mut t = NoTex;
    let mut b = Builder::new(&mut t);
    let r = json!({"rect": [0, 0, 10, 10]});
    // Offset only.
    b.command(&json!({"group": [r.clone()], "x": 5, "y": 7})).unwrap();
    assert_eq!(b.batches[0].verts[0].pos, [5.0, 7.0]);
    assert_eq!(b.batches[0].verts[2].pos, [15.0, 17.0]);
    // Scale 2 around origin (10 10): (0 0) -> (-10 -10), (10 10) stays.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"group": [r.clone()], "scale": 2, "origin": [10, 10]})).unwrap();
    assert_eq!(b.batches[0].verts[0].pos, [-10.0, -10.0]);
    assert_eq!(b.batches[0].verts[2].pos, [10.0, 10.0]);
    // Quarter turn around (0 0), nested inside an offset: (10 0) -> (0 10) -> (100 10).
    let mut b = Builder::new(&mut t);
    let inner = json!({"group": [{"line": [0, 0, 10, 0], "width": 0}], "rot": std::f32::consts::FRAC_PI_2});
    b.command(&json!({"group": [inner], "x": 100})).unwrap();
    let p = b.batches[0].verts[1].pos;
    assert!((p[0] - 100.0).abs() < 1e-4 && (p[1] - 10.0).abs() < 1e-4, "{p:?}");
    // Non-uniform scale, and the transform ends with the group.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"group": [r.clone()], "scale": [2, 3]})).unwrap();
    b.command(&r).unwrap();
    assert_eq!(b.batches[0].verts[2].pos, [20.0, 30.0]);
    assert_eq!(b.batches[0].verts[8].pos, [10.0, 10.0]);
    // A bad child is reported, and its siblings still draw.
    let mut b = Builder::new(&mut t);
    assert!(b.command(&json!({"group": [{"bogus": 1}, r]})).is_err());
    assert_eq!(b.batches[0].verts.len(), 6);
    assert!(b.command(&json!({"group": 3})).is_err());
}

/// A font whose glyphs are all 0.5em wide, 4x6 physical pixels, sitting
/// on the baseline.
pub(super) struct FakeFont(f32);
impl Textures for FakeFont {
    fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
        None
    }
    fn font(&mut self, name: &str) -> Option<(f32, f32)> {
        (name == "f").then_some((0.75, 1.5))
    }
    fn glyph(&mut self, font: &str, c: char, em_px: f32, o: f32) -> Option<Glyph> {
        self.0 = em_px;
        let image = (c != ' ').then_some(GlyphImage { texture: 7, uv: [0.0; 4], offset: [-o, -6.0 - o], size: [4.0 + 2.0 * o, 6.0 + 2.0 * o] });
        (font == "f").then_some(Glyph { advance: 0.5, image })
    }
}

#[test]
fn font_text_layout() {
    let mut t = FakeFont(0.0);
    let mut b = Builder::new(&mut t);
    b.command(&json!({"text": "a b\nc", "font": "f", "size": 20, "x": 100, "y": 10, "align": "right"})).unwrap();
    let v = &b.batches[0].verts;
    assert_eq!((b.batches[0].texture, v.len()), (7, 3 * 6));
    // Widest line "a b" is 30px, so the block starts at x 70. The first
    // baseline is at y 10 + 0.75 * 20 = 25, the next 1.5 * 20 below.
    assert_eq!(v[0].pos, [70.0, 19.0]);
    assert_eq!(v[6].pos, [90.0, 19.0]);
    assert_eq!(v[12].pos, [70.0, 49.0]);
    // At 2x the quads keep their logical size and position.
    let mut b = Builder::new(&mut t);
    b.scale = 2.0;
    b.command(&json!({"text": "a", "font": "f", "size": 20, "x": 0, "y": 0})).unwrap();
    assert_eq!((b.batches[0].verts[0].pos, b.batches[0].verts[2].pos), ([0.0, 12.0], [2.0, 15.0]));
    assert_eq!(t.0, 40.0);
    // Inside a group zoomed 2x, glyphs are rasterized at 2x too, and the
    // quads land where the zoomed text goes: baseline 15 * 2 = 30.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"group": [{"text": "a", "font": "f", "size": 20, "x": 0, "y": 0}], "scale": 2})).unwrap();
    assert_eq!((b.batches[0].verts[0].pos, b.batches[0].verts[2].pos), ([0.0, 24.0], [4.0, 30.0]));
    assert_eq!(t.0, 40.0);
    let mut b = Builder::new(&mut t);
    b.command(&json!({"group": [{"text": "a", "font": "f", "size": 20}], "scale": 0.5})).unwrap();
    assert_eq!(t.0, 10.0);
    // Rotated groups skip pixel snapping but keep the glyph's size.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"group": [{"text": "a", "font": "f", "size": 20}], "scale": 2, "rot": 0.3})).unwrap();
    let v = &b.batches[0].verts;
    let d = |i: usize, j: usize| ((v[i].pos[0] - v[j].pos[0]).powi(2) + (v[i].pos[1] - v[j].pos[1]).powi(2)).sqrt();
    assert!((d(0, 1) - 4.0).abs() < 1e-3 && (d(1, 2) - 6.0).abs() < 1e-3, "{} {}", d(0, 1), d(1, 2));
    let mut b = Builder::new(&mut t);
    assert!(b.command(&json!({"text": "a", "font": "nope"})).unwrap_err().contains("assets/nope.ttf"));
}

/// A font that shapes: every glyph is 0.5em wide, but "AV" is kerned 0.1em
/// together, and "fi" is one glyph. The builder places what `shape` says.
struct ShapingFont;
impl Textures for ShapingFont {
    fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
        None
    }
    fn font(&mut self, name: &str) -> Option<(f32, f32)> {
        (name == "f").then_some((0.75, 1.5))
    }
    fn shape(&mut self, _font: &str, line: &str, features: &[harfrust::Feature]) -> Option<Arc<Shaped>> {
        let kern = if features.is_empty() { 0.1 } else { 0.0 };
        let cs: Vec<char> = line.chars().collect();
        let mut x = 0.0;
        let mut glyphs = Vec::new();
        let mut advances = Vec::new();
        for (i, &c) in cs.iter().enumerate() {
            glyphs.push(crate::shaping::Glyph { key: GlyphKey::Id { font: 0, id: c as u16 }, x, y: 0.0 });
            let a = if c == 'A' && cs.get(i + 1) == Some(&'V') { 0.5 - kern } else { 0.5 };
            advances.push(a);
            x += a;
        }
        let n = cs.len();
        Some(Arc::new(Shaped { glyphs, advances, width: x, lefts: vec![0.0; n], widths: vec![0.0; n], rtl: vec![false; n] }))
    }
    fn shaped_glyph(&mut self, _font: &str, _key: GlyphKey, _em_px: f32, _o: f32) -> Option<GlyphImage> {
        Some(GlyphImage { texture: 7, uv: [0.0; 4], offset: [0.0, -6.0], size: [4.0, 6.0] })
    }
}

#[test]
fn font_text_places_shaped_glyphs() {
    let mut t = ShapingFont;
    let mut b = Builder::new(&mut t);
    b.command(&json!({"text": "AV", "font": "f", "size": 20, "x": 100, "y": 0, "align": "right"})).unwrap();
    let v = &b.batches[0].verts;
    // Width 0.9em = 18px, so the line starts at 82; V is at 82 + 0.4 * 20.
    assert_eq!((v[0].pos[0], v[6].pos[0]), (82.0, 90.0));
    // Features reach the shaper: "-kern" is not kerned.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"text": "AV", "font": "f", "size": 20, "features": ["-kern"]})).unwrap();
    assert_eq!(b.batches[0].verts[6].pos[0], 10.0);
    // A bad feature is an error, and so is a feature list that isn't one.
    let mut b = Builder::new(&mut t);
    assert!(b.command(&json!({"text": "A", "font": "f", "features": ["not a feature!"]})).unwrap_err().contains("features"));
    assert!(b.command(&json!({"text": "A", "font": "f", "features": "kern"})).unwrap_err().contains("features"));
    // The prelude's natives say the same of a non-name (crates/gay-core/src/text_fns.rs).
    let e = b.command(&json!({"text": "A", "font": "f", "features": ["liga", 3]})).unwrap_err();
    assert!(e.contains("text features: item 1 (3) is not a name"), "{e}");
    assert_eq!(b.command(&json!({"text": "A", "font": "f", "features": ["liga", "-kern"]})), Ok(()));
    assert_eq!(b.command(&json!({"text": "A", "font": "f", "features": null})), Ok(()));
}

#[test]
fn text_outline_and_shadow() {
    let mut t = FakeFont(0.0);
    // TTF: shadow, then outline, then the text, each a pass over the
    // whole string. The outline glyph is grown by 1.5 px each side.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"text": "ab", "font": "f", "size": 20, "x": 0, "y": 0,
                      "outline": [1.5, "red"], "shadow": [2, 3, "#00000080"]}))
        .unwrap();
    let v = &b.batches[0].verts;
    assert_eq!(v.len(), 3 * 2 * 6);
    // Shadow of the outlined "a": baseline 15 + 3, grown, x moved by 2.
    assert_eq!((v[0].pos, v[2].pos), ([2.0 - 1.5, 18.0 - 7.5], [2.0 + 5.5, 18.0 + 1.5]));
    assert!((v[0].color[3] - 128.0 / 255.0).abs() < 1e-3);
    // Outline: at the text, grown.
    assert_eq!(v[12].pos, [-1.5, 15.0 - 7.5]);
    assert_eq!(v[12].color, parse_color(&json!("red")).unwrap());
    // The text itself last, as without outline, in its own colour.
    assert_eq!((v[24].pos, v[30].pos), ([0.0, 9.0], [10.0, 9.0]));
    assert_eq!(v[24].color, [1.0; 4]);
    // At 2x the outline is grown in physical pixels: 3 px, so 1.5 logical.
    let mut b = Builder::new(&mut t);
    b.scale = 2.0;
    b.command(&json!({"text": "a", "font": "f", "size": 20, "outline": [1.5]})).unwrap();
    assert_eq!(b.batches[0].verts[0].pos, [-1.5, 12.0 - 1.5]);
    // Bitmap font: a ring of 8 copies 1 px out, the shadow under it as
    // the ring plus the centre, then the text: 9 + 8 + 1 copies.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"text": "A", "size": 1, "x": 10, "y": 10, "outline": [1, "black"], "shadow": [2, 2]})).unwrap();
    let v = &b.batches[0].verts;
    assert_eq!(v.len(), 18 * 6);
    assert_eq!(v[17 * 6].pos, [10.0, 10.0]);
    assert_eq!(v[8 * 6].pos, [12.0, 12.0]);
    // Bad shapes are errors; outline 0 is no outline.
    let mut b = Builder::new(&mut t);
    assert!(b.command(&json!({"text": "a", "outline": "red"})).unwrap_err().contains("[width color]"));
    assert!(b.command(&json!({"text": "a", "shadow": [1, "red"]})).unwrap_err().contains("[dx dy color]"));
    assert!(b.command(&json!({"text": "a", "outline": [1, "nope"]})).is_err());
    b.command(&json!({"text": "a", "outline": [0, "red"]})).unwrap();
    assert_eq!(b.batches[0].verts.len(), 6);
}

#[test]
fn text_bold_and_italic() {
    let mut t = FakeFont(0.0);
    // TTF bold: each glyph twice, the copy size/16 px to the right.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"text": "a", "font": "f", "size": 32, "bold": true})).unwrap();
    let v = &b.batches[0].verts;
    assert_eq!(v.len(), 2 * 6);
    assert_eq!(v[6].pos[0] - v[0].pos[0], 2.0);
    // TTF italic: the top edge moves right by 0.2 per pixel above the
    // baseline, the bottom by its own height above it.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"text": "a", "font": "f", "size": 20})).unwrap();
    let plain: Vec<[f32; 2]> = b.batches[0].verts.iter().map(|v| v.pos).collect();
    let mut b = Builder::new(&mut t);
    b.command(&json!({"text": "a", "font": "f", "size": 20, "italic": true})).unwrap();
    let v = &b.batches[0].verts;
    let base = 15.0;
    for (p, q) in plain.iter().zip(v.iter().map(|v| v.pos)) {
        assert_eq!(q[1], p[1]);
        assert!((q[0] - (p[0] + ITALIC_SLANT * (base - p[1]))).abs() < 1e-4, "{p:?} {q:?}");
    }
    // Bitmap: bold is a copy one font pixel right; italic slants the
    // 8px cell about its bottom.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"text": "A", "size": 2, "x": 10, "y": 10, "bold": true, "italic": true})).unwrap();
    let v = &b.batches[0].verts;
    assert_eq!(v.len(), 2 * 6);
    assert_eq!(v[0].pos, [10.0 + 0.2 * 16.0, 10.0]);
    assert_eq!(v[6].pos, [12.0 + 0.2 * 16.0, 10.0]);
}

pub(super) struct OneShader;
impl Textures for OneShader {
    fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
        None
    }
    fn shader(&mut self, name: &str) -> Option<(u32, Arc<[ShaderParam]>)> {
        let p = |name: &str, width, len, offset| ShaderParam { name: name.into(), width, len, offset, each: None };
        match name {
            "glow" => Some((1, vec![p("glow-amt", 1, 0, 0)].into())),
            "shapes" => Some((2, vec![p("pts", 3, 4, 0), p("dir", 2, 0, 16), p("ws", 1, 6, 20), p("k", 1, 0, 28)].into())),
            _ => None,
        }
    }
}

#[test]
fn shader_params_and_uv() {
    let mut t = OneShader;
    let mut b = Builder::new(&mut t);
    b.command(&json!({"rect": [0, 0, 10, 10], "shader": "glow", "params": {"glow-amt": 0.5}})).unwrap();
    assert_eq!((b.batches[0].shader, b.batches[0].params[0], b.batches[0].texture), (1, 0.5, WHITE_TEXTURE));
    let e = b.command(&json!({"rect": [0, 0, 1, 1], "shader": "glow"})).unwrap_err();
    assert!(e.contains("missing params glow-amt"), "{e}");
    let e = b.command(&json!({"rect": [0, 0, 1, 1], "shader": "glow", "params": {"glow-amt": 1, "glow-amnt": 1}})).unwrap_err();
    assert!(e.contains("unknown params glow-amnt"), "{e}");
    assert!(b.command(&json!({"rect": [0, 0, 1, 1], "shader": "nope"})).is_err());

    // An outlined circle: uv spans the whole shape, not each edge.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"circle": [50, 50, 40], "fill": false, "shader": "glow", "params": {"glow-amt": 1}}))
        .unwrap();
    let us: Vec<f32> = b.batches[0].verts.iter().map(|v| v.uv[0]).collect();
    let (lo, hi) = us.iter().fold((f32::MAX, f32::MIN), |(l, h), &u| (l.min(u), h.max(u)));
    // Spans about 0..1 (line width pokes slightly past the box) ...
    assert!(lo > -0.1 && lo < 0.1 && hi > 0.9 && hi < 1.1, "{lo} {hi}");
    // ... with vertices in between; per-edge uv would only give 0 or 1.
    assert!(us.iter().any(|u| (0.3..0.7).contains(u)));
}

/// Vector and array params land where the shader's struct has them;
/// a short array leaves the rest 0, a wrong shape is reported.
#[test]
fn shader_vector_and_array_params() {
    let mut t = OneShader;
    let mut b = Builder::new(&mut t);
    let cmd = json!({"rect": [0, 0, 10, 10], "shader": "shapes",
        "params": {"pts": [[1, 2, 3], [4, 5, 6]], "dir": [7, 8], "ws": [0.5, 0.25, 9], "k": 2}});
    b.command(&cmd).unwrap();
    let p = b.batches[0].params;
    assert_eq!(p[..8], [1.0, 2.0, 3.0, 0.0, 4.0, 5.0, 6.0, 0.0]);
    assert_eq!(p[8..16], [0.0; 8]);
    assert_eq!((p[16], p[17]), (7.0, 8.0));
    assert_eq!(p[20..26], [0.5, 0.25, 9.0, 0.0, 0.0, 0.0]);
    assert_eq!(p[28], 2.0);
    for (params, msg) in [
        (json!({"pts": [], "dir": [1, 2, 3], "ws": [], "k": 0}), "param dir needs [x y], not [1,2,3]"),
        (json!({"pts": [[1, 2]], "dir": [1, 2], "ws": [], "k": 0}), "param pts needs a list of up to 4 [x y z]"),
        (json!({"pts": [], "dir": [1, 2], "ws": [1, 2, 3, 4, 5, 6, 7], "k": 0}), "param ws needs a list of up to 6 numbers"),
        (json!({"pts": [], "dir": [1, 2], "ws": [], "k": [1]}), "param k needs a number"),
    ] {
        let e = b.command(&json!({"rect": [0, 0, 1, 1], "shader": "shapes", "params": params})).unwrap_err();
        assert!(e.contains(msg), "{e}");
    }
    // Each draw starts from zeros, not the last draw's values.
    b.command(&json!({"rect": [0, 0, 10, 10], "shader": "shapes", "params": {"pts": [], "dir": [0, 0], "ws": [], "k": 1}})).unwrap();
    assert_eq!(b.batches.last().unwrap().params[..8], [0.0; 8]);
}

#[test]
fn post_commands() {
    let mut t = OneShader;
    let mut b = Builder::new(&mut t);
    b.command(&json!({"rect": [0, 0, 10, 10]})).unwrap();
    b.command(&json!({"post": "glow", "params": {"glow-amt": 0.25}})).unwrap();
    b.command(&json!({"group": [{"post": "glow", "params": {"glow-amt": 1}}]})).unwrap();
    // Posts draw nothing themselves; they are collected in view order.
    assert_eq!(b.batches.len(), 1);
    assert_eq!(b.posts.iter().map(|p| (p.0, p.1[0])).collect::<Vec<_>>(), [(1, 0.25), (1, 1.0)]);
    assert!(b.command(&json!({"post": "nope"})).unwrap_err().contains("nope"));
    assert!(b.command(&json!({"post": "glow"})).unwrap_err().contains("missing params"));
    assert!(b.command(&json!({"post": 3})).is_err());
    // A broken name adds no pass; a missing param still runs it (with 0).
    assert_eq!(b.posts.len(), 3);
    // The next shape is back on the built-in shader.
    b.command(&json!({"rect": [0, 0, 1, 1]})).unwrap();
    assert_eq!(b.batches.last().unwrap().shader, 0);
    // With `into`, a post draws an image, which holds a place among the layers.
    b.logical = Some((10, 10));
    b.command(&json!({"post": "glow", "params": {"glow-amt": 1}, "into": {"name": "a", "size": 0.5}})).unwrap();
    assert_eq!(b.posts[3].3, Some(PostInto { slot: 0, size: 0.5 }));
    assert!(b.layers[0].by_post);
    let e = b.command(&json!({"post": "glow", "params": {"glow-amt": 1}, "into": 3})).unwrap_err();
    assert!(e.starts_with("post into needs an image name"), "{e}");
    let e = b.command(&json!({"post": "bloom", "into": "a"})).unwrap_err();
    assert!(e.contains("only a defshader's post can"), "{e}");
    assert_eq!(b.posts.len(), 4);
}

pub(super) fn picks_of(t: &mut dyn Textures, view: Value, at: [f32; 2]) -> Vec<String> {
    let view = view.as_array().unwrap().clone();
    let a = pick_view(t, &view, 1.0, (200, 100), &[json!({"pick": at, "tag": "t"})]);
    serde_json::from_value(a["t"].clone()).unwrap()
}

/// A group drawn `into` an image is not on screen, so nothing in it picks.
#[test]
fn group_into_does_not_pick() {
    let mut t = NoTex;
    let view = json!([{"rect": [0, 0, 100, 100], "id": "back"}, {"group": [{"rect": [0, 0, 100, 100], "id": "hidden"}], "into": "img"}]);
    assert_eq!(picks_of(&mut t, view, [10.0, 10.0]), ["back"]);
}

#[test]
fn ids_pick_topmost_first() {
    let mut t = NoTex;
    let view = json!([
        {"rect": [0, 0, 100, 100], "id": "back"},
        {"rect": [40, 40, 10, 10], "id": "front", "color": "red"},
        {"rect": [60, 60, 10, 10]},
        {"circle": [80, 20, 10], "id": "ring", "fill": false},
        {"line": [0, 90, 100, 90], "width": 4, "id": "line"},
        {"text": "a b", "x": 120, "y": 10, "id": "label"},
        {"group": [{"rect": [0, 0, 10, 10], "id": "child"}], "x": 150, "y": 50, "scale": 2, "id": "parent"},
        {"rect": [0, 0, 10, 10], "id": "back"},
    ]);
    assert_eq!(picks_of(&mut t, view.clone(), [45.0, 45.0]), ["front", "back"]);
    // Each id once, at its topmost: the later "back" is drawn last.
    assert_eq!(picks_of(&mut t, view.clone(), [5.0, 5.0]), ["back"]);
    assert_eq!(picks_of(&mut t, view.clone(), [65.0, 65.0]), ["back"]);
    // An outlined circle's hull is the whole disc.
    assert_eq!(picks_of(&mut t, view.clone(), [80.0, 20.0]), ["ring", "back"]);
    assert_eq!(picks_of(&mut t, view.clone(), [50.0, 91.5]), ["line", "back"]);
    assert_eq!(picks_of(&mut t, view.clone(), [50.0, 93.0]), ["back"]);
    // Text by its measured box: the space between "a" and "b" too.
    assert_eq!(picks_of(&mut t, view.clone(), [140.0, 15.0]), ["label"]);
    assert!(picks_of(&mut t, view.clone(), [170.0, 15.0]).is_empty());
    // A group's id covers its children, and comes below them.
    assert_eq!(picks_of(&mut t, view.clone(), [165.0, 65.0]), ["child", "parent"]);
    assert!(picks_of(&mut t, view.clone(), [149.0, 65.0]).is_empty());
    assert!(picks_of(&mut t, view, [300.0, 300.0]).is_empty());
}

#[test]
fn pick_rotated_sprites_and_tilemaps() {
    let mut t = Sheet;
    // A 16x32 region turned a quarter around its top-left pivot covers
    // x -32..0, y 0..16 from (100, 100).
    let view = json!([
        {"sprite": "hero", "region": "idle", "x": 100, "y": 100, "pivot": [0, 0],
         "rot": std::f32::consts::FRAC_PI_2, "id": "hero"},
        {"tilemap": [[0, null, null], [null]], "sheet": "hero", "tile": 16, "x": 0, "y": 0, "id": "map"},
    ]);
    assert_eq!(picks_of(&mut t, view.clone(), [80.0, 110.0]), ["hero"]);
    assert!(picks_of(&mut t, view.clone(), [105.0, 110.0]).is_empty());
    // The whole grid, empty cells too: 3 columns by 2 rows of 16.
    assert_eq!(picks_of(&mut t, view.clone(), [40.0, 20.0]), ["map"]);
    assert!(picks_of(&mut t, view, [50.0, 20.0]).is_empty());
}

#[test]
fn several_picks_and_bad_ones() {
    let mut t = NoTex;
    let view = vec![json!({"rect": [0, 0, 10, 10], "id": "a"})];
    let a = pick_view(&mut t, &view, 1.0, (100, 100), &[
        json!({"pick": [5, 5]}),
        json!({"pick": [50, 50], "tag": "miss"}),
        json!({"pick": "nope", "tag": "bad"}),
    ]);
    assert_eq!(a, json!({"pick": ["a"], "miss": [], "bad": []}));
    // Ids are only recorded when asked for, and only strings count.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"rect": [0, 0, 1, 1], "id": "x"})).unwrap();
    assert!(b.take_ids((10, 10)).is_empty());
    let mut b = Builder::new(&mut t);
    b.record_ids();
    b.command(&json!({"rect": [0, 0, 1, 1], "id": 3})).unwrap();
    assert!(b.take_ids((10, 10)).is_empty());
}

#[test]
fn hulls() {
    let h = convex_hull(vec![[0.0, 0.0], [10.0, 0.0], [5.0, 5.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]]);
    assert_eq!(h.len(), 4);
    assert!(hull_contains(&h, [5.0, 5.0]) && hull_contains(&h, [10.0, 5.0]));
    assert!(!hull_contains(&h, [10.5, 5.0]));
    assert!(hull_contains(&[[0.0, 0.0], [10.0, 0.0]], [5.0, 0.4]));
    assert!(!hull_contains(&[[0.0, 0.0], [10.0, 0.0]], [5.0, 1.0]));
    assert!(!hull_contains(&[], [0.0, 0.0]));
}

/// One unit cube, as the GPU's Textures would give it.
pub(super) struct Cube;
impl Textures for Cube {
    fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
        None
    }
    fn mesh(&mut self, _: &str) -> Result<u32, String> {
        Ok(0)
    }
    fn mesh_bounds(&mut self, _: u32) -> Option<([f32; 3], [f32; 3])> {
        Some(([-0.5; 3], [0.5; 3]))
    }
}

/// A group with `alpha` below 1 is one layer shown at that opacity; 1 or none
/// stays in place; 0 draws nothing; without layers the colours carry it.
#[test]
fn group_alpha_is_a_layer() {
    let rect = json!({"rect": [0, 0, 4, 4], "color": [1, 0, 0, 1]});
    let build = |cmd: Value, logical: bool| {
        let mut t = NoTex;
        let mut b = Builder::new(&mut t);
        b.logical = logical.then_some((16, 8));
        let r = b.command(&cmd);
        (b.layers.len(), b.batches.iter().map(|x| (x.texture, x.verts.iter().map(|v| v.color[3]).collect::<Vec<_>>())).collect::<Vec<_>>(), r)
    };
    let (layers, batches, r) = build(json!({"group": [rect, rect], "alpha": 0.5}), true);
    assert!(r.is_ok());
    assert_eq!(layers, 1);
    assert_eq!(batches.len(), 1);
    assert!(batches[0].0 >= LAYER_TEXTURE);
    assert!(batches[0].1.iter().all(|&a| a == 0.5), "the frame is shown at the alpha");
    for cmd in [json!({"group": [rect], "alpha": 1}), json!({"group": [rect], "alpha": 1.5}), json!({"group": [rect]}), json!({"group": [rect], "alpha": null})] {
        let (layers, batches, r) = build(cmd.clone(), true);
        assert!(r.is_ok());
        assert_eq!((layers, batches.len()), (0, 1), "{cmd}");
        assert!(batches[0].0 < LAYER_TEXTURE);
    }
    // 0 (or less) draws nothing at all.
    for a in [0.0, -1.0] {
        let (layers, batches, r) = build(json!({"group": [rect], "alpha": a}), true);
        assert!(r.is_ok() && layers == 0 && batches.is_empty());
    }
    // Nested: the inner is a layer inside the outer's.
    let (layers, batches, _) = build(json!({"group": [{"group": [rect, rect], "alpha": 0.5}], "alpha": 0.5}), true);
    assert_eq!((layers, batches.len()), (2, 1));
    // With a post it is one layer, the alpha applied to its result.
    let (layers, batches, _) = build(json!({"group": [rect, {"post": "x"}], "alpha": 0.25}), true);
    assert_eq!(layers, 1);
    assert!(batches[0].1.iter().all(|&a| a == 0.25));
    // Without layers the alpha goes into the colours inside, nested ones multiplied.
    let (layers, batches, _) = build(json!({"group": [{"group": [rect], "alpha": 0.5}, rect], "alpha": 0.5}), false);
    assert_eq!(layers, 0);
    assert!(batches.iter().flat_map(|b| &b.1).any(|&a| a == 0.25));
    assert!(batches.iter().flat_map(|b| &b.1).any(|&a| a == 0.5));
    // ...also when the group's first shape joins the batch drawn before it.
    let (_, batches, _) = build(json!({"group": [rect, {"group": [rect], "alpha": 0.5}]}), false);
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].1[..6], [1.0; 6]);
    assert!(batches[0].1[6..].iter().all(|&a| a == 0.5), "{:?}", batches[0].1);
    // A bad alpha is an error; a number past the range is clamped.
    for bad in [json!("half"), json!(true), json!([1])] {
        let e = build(json!({"group": [rect], "alpha": bad}), true).2.unwrap_err();
        assert!(e.contains("group alpha should be a number"), "{e}");
    }
    let (layers, _, r) = build(json!({"group": [rect], "alpha": 9}), true);
    assert!(r.is_ok() && layers == 0);
    // Picking walks a hidden group, so its ids stay.
    let mut t = NoTex;
    let mut b = Builder::new(&mut t);
    b.record_ids();
    b.command(&json!({"group": [{"rect": [0, 0, 4, 4], "id": "r"}], "alpha": 0})).unwrap();
    assert_eq!(b.take_ids((16, 8)).len(), 1);
}

/// Builds `cmd` as a logical-canvas view: (layers, batch alphas, 3D tint alphas, result).
fn build_alpha(cmd: Value) -> (usize, Vec<f32>, Vec<f32>, Result<(), String>) {
    let mut t = Cube;
    let mut b = Builder::new(&mut t);
    b.logical = Some((16, 8));
    let r = b.command(&cmd);
    let alphas = b.batches.iter().flat_map(|x| x.verts.iter().map(|v| v.color[3])).collect();
    (b.layers.len(), alphas, b.scene.draws.iter().map(|d| d.tint[3]).collect(), r)
}

/// A group holding 3D of the outer scene (at any depth) isn't layered: a
/// layer has no depth or sky of it. Its 3D tints carry the alpha instead.
#[test]
fn group_alpha_with_3d_is_not_layered() {
    let ghost = json!({"mesh": "cube"});
    let rect = json!({"rect": [0, 0, 4, 4], "color": [1, 0, 0, 1]});
    let scene = |g: Value| vec![json!({"camera3d": [0, 0, 5], "sky": {"top": "red"}}), json!({"mesh": "cube"}), g];
    for inner in [
        json!({"group": [ghost, rect, rect], "alpha": 0.5}),
        json!({"group": [rect, rect, {"group": [{"group": [ghost]}]}], "alpha": 0.5}),
        json!({"group": [rect, rect, {"billboard": "cube", "pos": [0, 0, 0]}], "alpha": 0.5}),
        json!({"group": [rect, rect, {"light3d": [0, -1, 0]}], "alpha": 0.5}),
    ] {
        let (layers, alphas, tints, r) = build_alpha(json!({"group": scene(inner.clone())}));
        // (The test textures have no sprite for a billboard; that is no matter here.)
        assert!(r.is_ok() || r.as_ref().is_err_and(|e| e.contains("no sprite")), "{inner}: {r:?}");
        assert_eq!(layers, 0, "{inner}");
        assert!(alphas.iter().all(|&a| a == 0.5), "{inner}: {alphas:?}");
        assert!(!tints.is_empty());
    }
    // The mesh's tint is faded; the one outside the group is not.
    let (layers, _, tints, _) = build_alpha(json!({"group": scene(json!({"group": [ghost], "alpha": 0.5}))}));
    assert_eq!(layers, 0);
    assert_eq!(tints.iter().filter(|&&a| a == 0.5).count(), 1, "{tints:?}");
    assert!(tints.iter().any(|&a| a == 1.0));
    // 3D inside a `canvas` or an `into` group has a scene of its own: still a layer.
    let canvas = json!({"canvas": "c", "size": [4, 4], "draw": [ghost]});
    let (layers, ..) = build_alpha(json!({"group": [canvas, rect, rect], "alpha": 0.5}));
    assert_eq!(layers, 1);
    let into = json!({"group": [ghost], "into": "img"});
    let (layers, ..) = build_alpha(json!({"group": [into, rect, rect], "alpha": 0.5}));
    assert_eq!(layers, 2, "the into group's own image, and the faded layer");
    // A 3D particle system (played with `pos`) draws into the scene; a 2D one doesn't.
    let fire3d = json!({"particles": "flame", "t": 1, "pos": [0, 0, 0]});
    let fire2d = json!({"particles": "flame", "t": 1, "x": 4, "y": 4});
    assert!(holds_3d(&[&json!({"group": [fire3d]})]));
    assert!(!holds_3d(&[&fire2d]));
}

/// A group of one plain rect or circle fades its colour; anything with more
/// to overlap (a shader, two shapes) is a layer.
#[test]
fn group_alpha_of_one_plain_shape_fades_the_colour() {
    for shape in [json!({"rect": [0, 0, 4, 4]}), json!({"circle": [4, 4, 3]})] {
        let (layers, alphas, ..) = build_alpha(json!({"group": [shape], "alpha": 0.5}));
        assert_eq!(layers, 0);
        assert!(!alphas.is_empty() && alphas.iter().all(|&a| a == 0.5), "{alphas:?}");
    }
    let (layers, ..) = build_alpha(json!({"group": [{"rect": [0, 0, 4, 4], "fill": false}], "alpha": 0.5}));
    assert_eq!(layers, 1);
    let (layers, ..) = build_alpha(json!({"group": [{"rect": [0, 0, 4, 4], "shader": "x"}], "alpha": 0.5}));
    assert_eq!(layers, 1);
    let (layers, ..) = build_alpha(json!({"group": [{"text": "hi", "outline": 1}], "alpha": 0.5}));
    assert_eq!(layers, 1);
    // A shape's own blend composites differently from a layer: keep the layer.
    let (layers, ..) = build_alpha(json!({"group": [{"rect": [0, 0, 4, 4], "blend": "add"}], "alpha": 0.5}));
    assert_eq!(layers, 1);
}

/// `into` ignores `alpha`, even 0 or a bad value; a hidden group still reports
/// its broken keys.
#[test]
fn group_alpha_with_into_and_errors() {
    let rect = json!({"rect": [0, 0, 4, 4]});
    for a in [json!(0), json!(0.5), json!("bad")] {
        let (layers, _, _, r) = build_alpha(json!({"group": [rect], "into": "img", "alpha": a}));
        assert!(r.is_ok(), "{a}: {r:?}");
        assert_eq!(layers, 1, "{a}: the image is made");
    }
    for bad in [json!({"blend": "nope"}), json!({"ambient": "nope"}), json!({"sky": 3}), json!({"into": 5})] {
        let mut cmd = json!({"group": [rect], "alpha": 0});
        cmd.as_object_mut().unwrap().extend(bad.as_object().unwrap().clone());
        let (layers, alphas, _, r) = build_alpha(cmd.clone());
        assert!(r.is_err(), "{cmd}");
        assert_eq!(layers, 0);
        assert!(alphas.is_empty());
    }
    // A hidden group still draws nothing, and leaves the state as it was.
    let (layers, alphas, _, r) = build_alpha(json!({"group": [{"group": [rect, rect], "alpha": 0, "x": 5, "ambient": "black"}, rect]}));
    assert!(r.is_ok() && layers == 0);
    assert_eq!(alphas.len(), 6, "only the plain rect after it");
}

/// An `unlit` alpha group inside a lit group isn't layered: its lights and
/// occluders still belong to the lit group.
#[test]
fn group_alpha_unlit_in_a_lit_group_keeps_its_lights() {
    let inner = json!({"group": [{"circle": [4, 4, 3], "occluder": true}, {"light2d": [4, 4]}, {"rect": [0, 0, 2, 2]}], "unlit": true, "alpha": 0.5});
    let mut t = NoTex;
    let mut b = Builder::new(&mut t);
    b.logical = Some((16, 8));
    let r = b.command(&json!({"group": [inner], "ambient": "black"}));
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(b.layers.len(), 0);
    assert_eq!(b.lights.len(), 1);
    assert_eq!(b.lights[0].lights.len(), 1, "the light is drawn");
    assert!(!b.lights[0].edges.is_empty(), "the occluder casts");
}

#[test]
fn feedback_canvases_are_found_wherever_they_stand() {
    let c = json!({"canvas": "c", "size": [8, 8], "feedback": true});
    assert!(has_feedback(&c));
    assert!(has_feedback(&json!({"group": [{"rect": [0, 0, 1, 1]}, c]})));
    assert!(has_feedback(&json!({"canvas": "out", "size": [8, 8], "draw": [c]})));
    assert!(!has_feedback(&json!({"canvas": "c", "size": [8, 8], "feedback": false, "draw": []})));
    assert!(!has_feedback(&json!({"rect": [0, 0, 1, 1]})));
}

#[test]
fn riders_are_sprites_along_a_path() {
    let verts = |cmds: &[Value]| {
        let mut t = Sheet;
        let mut b = Builder::new(&mut t);
        for c in cmds {
            b.command(c).unwrap();
        }
        b.batches.iter().flat_map(|x| x.verts.iter().map(|v| (v.pos, v.uv, v.color))).collect::<Vec<_>>()
    };
    // Two paths. At 25, on the first: one on the first part, one round the
    // corner, one at its stop, one past the end, and one that hasn't set off.
    let riders = json!({"riders": [[20, 100, 0, 100, 0, 7, -500, 900, 26, 100], [5, 100]],
                        "paths": [[10, 10, 30, 10, 30, 50], [[0, 0], [100, 0]]], "speeds": [1, 0.5],
                        "colors": [["red", "blue", "green", "white", "red"], ["blue"]],
                        "sprite": "hero", "region": "run-1", "pivot": [0.5, 0.5], "size": 4, "turn": true, "now": 25});
    let turn = std::f32::consts::FRAC_PI_2;
    let placed = json!({"sprites": [15, 10, 4, 4, 30, 15, 4, 4, 17, 10, 4, 4, 30, 50, 4, 4, 10, 0, 4, 4], "sprite": "hero", "region": "run-1",
                        "pivot": [0.5, 0.5], "colors": ["red", "blue", "green", "white", "blue"], "rots": [0, turn, 0, turn, 0]});
    assert_eq!(verts(&[riders]), verts(&[placed]));
    // The middle rides unless there is a pivot; each its own region, at the region's size.
    let own = json!({"riders": [[0, 9, 2, 9]], "paths": [[0, 0, 50, 0]], "sprite": "hero", "regions": [["idle", "run-1"]], "speed": 2, "now": 4});
    assert_eq!(
        verts(&[own]),
        verts(&[
            json!({"sprite": "hero", "region": "idle", "x": 8, "y": 0, "pivot": [0.5, 0.5]}),
            json!({"sprite": "hero", "region": "run-1", "x": 4, "y": 0}),
        ])
    );
    // A late start keeps its precision: f32 can't tell these apart.
    let late = json!({"riders": [[1e9, 100]], "paths": [[0, 0, 100, 0]], "sprite": "hero", "size": 2, "pivot": [0, 0], "now": 1e9 + 3.0});
    assert_eq!(verts(&[late])[0].0, [3.0, 0.0]);
    assert_eq!(verts(&[json!({"riders": [[]], "paths": [[]], "sprite": "hero", "now": 0})]), []);

    let mut t = Sheet;
    let mut b = Builder::new(&mut t);
    let mut bad = |change: Value| {
        let mut cmd = json!({"riders": [[0, 1]], "paths": [[0, 0, 1, 1]], "sprite": "hero", "now": 1});
        for (k, v) in change.as_object().unwrap() {
            cmd[k] = v.clone();
        }
        b.command(&cmd).unwrap_err()
    };
    assert!(bad(json!({"now": null})).contains("needs now"));
    assert!(bad(json!({"now": "x"})).contains("now needs a number"));
    assert!(bad(json!({"paths": null})).contains("needs paths"));
    assert!(bad(json!({"paths": []})).contains("1 lists of riders but 0 paths"));
    assert!(bad(json!({"paths": [[0, 0]]})).contains("two points"));
    assert!(bad(json!({"riders": [[0]]})).contains("a start and a stop"));
    assert!(bad(json!({"riders": [3]})).contains("a start and a stop"));
    assert!(bad(json!({"sprite": null})).contains("riders needs sprite: name"));
    assert!(bad(json!({"colors": [[]]})).contains("1 riders but 0 colors"));
    assert!(bad(json!({"regions": [["jump"]]})).contains("no region"));
}
