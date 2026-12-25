//! The draw builder's 3D tests: meshes, billboards, 3D groups, viewports and hosted views, clips, lights.

use super::*;
use serde_json::json;

use super::tests::*;

#[test]
fn pick_meshes_through_the_camera() {
    let mut t = Cube;
    // Looking down -z from z 5: a cube at the origin is in the middle,
    // one nearer (z 2) in front of it, one to the right at x 3.
    let view = json!([
        {"rect": [0, 0, 200, 100], "id": "sky"},
        {"camera3d": [0, 0, 5], "target": [0, 0, 0], "fov": 60},
        {"mesh": "cube", "pos": [0, 0, 2], "id": "near"},
        {"mesh": "cube", "pos": [0, 0, 0], "id": "far"},
        {"mesh": "cube", "pos": [3, 0, 0], "id": "right"},
        {"mesh": "cube", "pos": [0, 0, 9], "id": "behind"},
        {"rect": [0, 0, 20, 20], "id": "hud"},
    ]);
    assert_eq!(picks_of(&mut t, view.clone(), [100.0, 50.0]), ["near", "far", "sky"]);
    assert_eq!(picks_of(&mut t, view.clone(), [10.0, 10.0]), ["hud", "sky"]);
    let right = picks_of(&mut t, view.clone(), [100.0 + 3.0 / 5.0 / (30f32.to_radians().tan()) * 50.0, 50.0]);
    assert_eq!(right, ["right", "sky"]);
    // The near cube's front face, 2.5 away, reaches about 17 px from the
    // middle; a cube behind the camera is never picked.
    assert_eq!(picks_of(&mut t, view.clone(), [100.0, 65.0]), ["near", "sky"]);
    assert_eq!(picks_of(&mut t, view, [100.0, 80.0]), ["sky"]);
}

/// A cube mesh and a 16x32 image, for 3D groups' billboards.
struct CubeAndImage;
impl Textures for CubeAndImage {
    fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
        Some((2, 16.0, 32.0))
    }
    fn mesh(&mut self, _: &str) -> Result<u32, String> {
        Ok(0)
    }
    fn mesh_bounds(&mut self, _: u32) -> Option<([f32; 3], [f32; 3])> {
        Some(([-0.5; 3], [0.5; 3]))
    }
}

/// A mesh whose node "hand" sits 2 up at rest and, with any clip, 2 up
/// and turned a quarter about y; it records the layers it was asked for.
struct Armed(Vec<String>);
impl Textures for Armed {
    fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
        None
    }
    fn mesh(&mut self, name: &str) -> Result<u32, String> {
        Ok(if name == "bot" { 7 } else { 0 })
    }
    fn mesh_rigged(&mut self, mesh: u32) -> bool {
        mesh == 7
    }
    fn posed_mesh(&mut self, mesh: u32, _: &[AnimLayer], _: bool, _: &[(&str, f32)], _: &[BonePose], _: bool) -> Result<u32, String> {
        Ok(mesh + 100)
    }
    fn mesh_nodes(&mut self, mesh: u32, layers: Option<&[AnimLayer]>, looping: bool, pose: &[BonePose], names: &[&str]) -> Result<Vec<crate::mesh::Mat4>, String> {
        assert_eq!(mesh, 7, "nodes of the file's mesh, not the posed copy");
        self.0.push(format!("{:?} {looping}", layers.map(|l| l.iter().map(|l| (l.clip, l.time)).collect::<Vec<_>>())));
        if !pose.is_empty() {
            self.0.push(format!("pose {:?}", pose.iter().map(|p| (p.node.as_ref(), p.turn.is_some())).collect::<Vec<_>>()));
        }
        names
            .iter()
            .map(|n| match *n {
                "hand" => {
                    let mut m = if layers.is_some() { crate::mesh::compose([0.0; 3], &crate::mesh::quat_matrix([0.0, std::f32::consts::FRAC_1_SQRT_2, 0.0, std::f32::consts::FRAC_1_SQRT_2]), [1.0; 3]) } else { crate::mesh::IDENTITY };
                    m[13] = 2.0;
                    Ok(m)
                }
                _ => Err(format!("attach: no node {n:?}")),
            })
            .collect()
    }
}

#[test]
fn attach_hangs_commands_on_mesh_nodes() {
    let mut t = Armed(Vec::new());
    let sword = json!({"mesh": "sword", "pos": [1, 0, 0], "id": "sword"});
    let view = json!([{"mesh": "bot", "pos": [10, 0, 0], "attach": {"hand": [sword]}}]);
    let (d, r) = draws3d(&mut t, view);
    r.unwrap();
    assert_eq!(d.len(), 2);
    // The sword: bot at x 10, hand 2 up, then the sword's own 1 along x.
    let at = |m: &crate::mesh::Mat4| [m[12], m[13], m[14]];
    assert_eq!(at(&d[1].model), [11.0, 2.0, 0.0]);
    // With a clip the hand is turned, so the sword's x goes to -z.
    let view = json!([{"mesh": "bot", "pos": [10, 0, 0], "anim": "Wave", "time": 0.5, "loop": false, "attach": {"hand": [sword]}}]);
    let (d, r) = draws3d(&mut t, view);
    r.unwrap();
    assert_eq!(d[0].mesh, 107);
    let p = at(&d[1].model);
    assert!((p[0] - 10.0).abs() < 1e-5 && (p[1] - 2.0).abs() < 1e-5 && (p[2] + 1.0).abs() < 1e-5, "{p:?}");
    assert_eq!(t.0, ["None true", "Some([(\"Wave\", 0.5)]) false"]);
    // Inside a 3D group the group moves the bot and what it holds.
    let view = json!([{"group": [{"mesh": "bot", "attach": {"hand": [sword]}}], "pos": [0, 0, 5]}]);
    assert_eq!(at(&draws3d(&mut t, view).0[1].model), [1.0, 2.0, 5.0]);
    // Unknown nodes and wrong shapes are errors; the bot still draws.
    let (d, r) = draws3d(&mut t, json!([{"mesh": "bot", "attach": {"foot": [sword]}}]));
    assert_eq!((d.len(), r.unwrap_err()), (1, "attach: no node \"foot\"".to_string()));
    let (_, r) = draws3d(&mut t, json!([{"mesh": "bot", "attach": [sword]}]));
    assert!(r.unwrap_err().contains("map of node name"));
    // Without a renderer that knows nodes: an error, not a crash.
    let (_, r) = draws3d(&mut CubeAndImage, json!([{"mesh": "bot", "attach": {"hand": [sword]}}]));
    assert!(r.is_err());
}

/// `Sheet`'s image and regions, and a cube.
struct SheetAndCube;
impl Textures for SheetAndCube {
    fn sprite(&mut self, name: &str) -> Option<(u32, f32, f32)> {
        Sheet.sprite(name)
    }
    fn region(&mut self, sheet: &str, region: &str) -> Result<Region, String> {
        Sheet.region(sheet, region)
    }
    fn mesh(&mut self, _: &str) -> Result<u32, String> {
        Ok(0)
    }
}

#[test]
fn mesh_and_billboard_repeat_and_offset() {
    let mut t = SheetAndCube;
    let draw = |t: &mut SheetAndCube, cmd: Value| {
        let mut b = Builder::new(t);
        let r = b.command(&cmd);
        (b.scene.draws.first().cloned(), r)
    };
    // Spelled as on a sprite: true, x, y (false and null: no repeat).
    for (rep, want) in [(json!(true), [true, true]), (json!("x"), [true, false]), (json!("y"), [false, true]), (json!(false), [false; 2]), (Value::Null, [false; 2])] {
        let (d, r) = draw(&mut t, json!({"mesh": "plane", "texture": "hero", "repeat": rep}));
        r.unwrap();
        assert_eq!(d.unwrap().repeat, want);
        let (d, r) = draw(&mut t, json!({"billboard": "hero", "repeat": rep}));
        r.unwrap();
        assert_eq!(d.unwrap().repeat, want);
    }
    // offset is in image pixels, so it becomes uvs over the 64 x 32 image.
    let (d, _) = draw(&mut t, json!({"mesh": "plane", "texture": "hero", "repeat": true, "offset": [16, 8]}));
    let d = d.unwrap();
    assert_eq!((d.uv_offset, d.uv_rect), ([0.25, 0.25], [0.0, 0.0, 1.0, 1.0]));
    let (d, _) = draw(&mut t, json!({"billboard": "hero", "offset": [-32, 64]}));
    assert_eq!(d.unwrap().uv_offset, [-0.5, 2.0]);
    // No offset (or no texture): none.
    assert_eq!(draw(&mut t, json!({"mesh": "plane", "texture": "hero"})).0.unwrap().uv_offset, [0.0; 2]);
    let (d, _) = draw(&mut t, json!({"mesh": "plane", "repeat": true, "offset": [3, 3]}));
    assert_eq!((d.as_ref().unwrap().repeat, d.unwrap().uv_offset), ([false; 2], [0.0; 2]));
    // Bad values are errors, as on a sprite.
    let e = draw(&mut t, json!({"mesh": "plane", "texture": "hero", "repeat": "z"})).1.unwrap_err();
    assert_eq!(e, "mesh repeat needs true, false, \"x\" or \"y\"");
    let e = draw(&mut t, json!({"billboard": "hero", "offset": [1]})).1.unwrap_err();
    assert_eq!(e, "billboard offset needs [u v]");
    // An atlas region can't repeat: drawn without it, and said. Its offset
    // is in the region's pixels.
    let (d, r) = draw(&mut t, json!({"mesh": "plane", "texture": "hero", "region": "idle", "repeat": true, "offset": [8, 0]}));
    let d = d.unwrap();
    assert_eq!((d.repeat, d.uv_offset, d.uv_rect), ([false; 2], [0.5, 0.0], [0.0, 0.0, 0.25, 1.0]));
    assert!(r.unwrap_err().contains("an atlas region can't repeat"));
    let (d, r) = draw(&mut t, json!({"billboard": "hero", "region": "idle", "repeat": "x"}));
    assert_eq!(d.unwrap().repeat, [false; 2]);
    assert!(r.unwrap_err().starts_with("billboard hero: an atlas region can't repeat"));
}

fn near3(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < 1e-5)
}

#[test]
fn group_3d_moves_meshes_and_nests() {
    use crate::mesh::{compose as m4, euler_matrix, mul, IDENTITY as I4};
    use std::f32::consts::FRAC_PI_2;
    let mut t = CubeAndImage;
    let mut b = Builder::new(&mut t);
    // Outer: moved 1 along x. Inner: turned a quarter (yaw) and doubled.
    // The mesh at [1 0 0] in the inner group's space: doubled to [2 0 0],
    // turned to [0 0 -2], moved to [1 0 -2].
    let inner = json!({"group": [{"mesh": "cube", "pos": [1, 0, 0]}], "pos": [0, 0, 0], "rot": FRAC_PI_2, "scale": 2});
    b.command(&json!({"group": [inner, {"mesh": "cube", "matrix": I4}], "pos": [1, 0, 0]})).unwrap();
    let at = |m: &crate::mesh::Mat4| [m[12], m[13], m[14]];
    assert!(near3(at(&b.scene.draws[0].model), [1.0, 0.0, -2.0]), "{:?}", b.scene.draws[0].model);
    // The same as the mesh's own transform composed under the groups'.
    let want = mul(
        &m4([1.0, 0.0, 0.0], &I4, [1.0; 3]),
        &mul(&m4([0.0; 3], &euler_matrix([0.0, FRAC_PI_2, 0.0]), [2.0; 3]), &m4([1.0, 0.0, 0.0], &I4, [1.0; 3])),
    );
    assert_eq!(b.scene.draws[0].model, want);
    // A `matrix` mesh in the outer group only.
    assert!(near3(at(&b.scene.draws[1].model), [1.0, 0.0, 0.0]));
    // A group `matrix`, and a quaternion rot, make a group 3D too.
    let mut b = Builder::new(&mut t);
    let m = m4([0.0, 5.0, 0.0], &I4, [1.0; 3]);
    b.command(&json!({"group": [{"group": [{"mesh": "cube"}], "rot": [0, 0, 0, 1]}], "matrix": m})).unwrap();
    assert!(near3(at(&b.scene.draws[0].model), [0.0, 5.0, 0.0]));
    // A mesh after the group is not moved.
    b.command(&json!({"mesh": "cube"})).unwrap();
    assert_eq!(b.scene.draws[1].model, I4);
    // Bad keys are the group's error.
    let e = Builder::new(&mut t).command(&json!({"group": [], "matrix": [1, 2]})).unwrap_err();
    assert!(e.contains("group matrix needs 16 numbers"), "{e}");
    let e = Builder::new(&mut t).command(&json!({"group": [], "pos": [0, 0, 0], "rot": [1, 2, 3, 4, 5]})).unwrap_err();
    assert!(e.starts_with("group rot needs"), "{e}");
}

#[test]
fn group_3d_moves_and_scales_billboards() {
    let mut t = CubeAndImage;
    let mut b = Builder::new(&mut t);
    let bb = json!({"billboard": "tree", "pos": [1, 0, 0], "w": 1, "pivot": [0.5, 1]});
    b.command(&json!({"group": [{"group": [bb], "rot": [0, std::f32::consts::PI, 0]}], "pos": [0, 2, 0], "scale": [2, 3, 1]})).unwrap();
    let bb = b.scene.draws[0].billboard.unwrap();
    // [1 0 0] turned half round to [-1 0 0], scaled to [-2 0 0], moved up 2.
    assert!(near3(bb.pos, [-2.0, 2.0, 0.0]), "{:?}", bb.pos);
    // 1 wide and 2 high (the image's shape), by the group's x and y scale.
    assert!((bb.size[0] - 2.0).abs() < 1e-5 && (bb.size[1] - 6.0).abs() < 1e-5, "{:?}", bb.size);
    assert_eq!(bb.pivot, [0.5, 1.0]);
    // Outside a 3D group nothing changes.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"group": [{"billboard": "tree", "pos": [1, 0, 0]}], "x": 50, "scale": 3})).unwrap();
    let bb = b.scene.draws[0].billboard.unwrap();
    assert_eq!((bb.pos, bb.size), ([1.0, 0.0, 0.0], [1.0, 2.0]));
}

#[test]
fn group_2d_is_unchanged_and_3d_leaves_2d_alone() {
    let mut t = CubeAndImage;
    // 2D groups: rot a number and scale a number or two stay 2D; they
    // move 2D shapes and never meshes.
    for g in [json!({"x": 5, "y": 7}), json!({"rot": 1.0, "scale": 2}), json!({"scale": [2, 3], "origin": [1, 1]}), json!({"pos": [4, 4]})] {
        assert!(!group_is_3d(&g), "{g}");
        let mut cmd = g.clone();
        cmd["group"] = json!([{"mesh": "cube", "pos": [1, 2, 3]}]);
        let mut b = Builder::new(&mut t);
        b.command(&cmd).unwrap();
        assert_eq!(b.scene.draws[0].model, crate::mesh::compose([1.0, 2.0, 3.0], &crate::mesh::IDENTITY, [1.0; 3]));
    }
    let mut b = Builder::new(&mut t);
    b.command(&json!({"group": [{"rect": [0, 0, 1, 1]}], "x": 10})).unwrap();
    assert_eq!(b.batches[0].verts[0].pos, [10.0, 0.0]);
    // A 3D group moves its meshes but not its 2D children.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"group": [{"rect": [0, 0, 1, 1]}], "pos": [10, 20, 30], "scale": 4, "x": 10})).unwrap();
    assert_eq!(b.batches[0].verts[0].pos, [0.0, 0.0]);
    for g in [json!({"pos": [0, 0, 0]}), json!({"scale": [1, 1, 1]}), json!({"rot": [0, 1, 0]}), json!({"matrix": crate::mesh::IDENTITY})] {
        assert!(group_is_3d(&g), "{g}");
        assert_eq!(group_transform(&g), IDENTITY);
    }
}

#[test]
fn pick_meshes_in_3d_groups() {
    let mut t = Cube;
    // The cube at the origin of a group moved 3 along x is picked where
    // a plain one at [3 0 0] is, and not in the middle.
    let view = json!([
        {"camera3d": [0, 0, 5], "target": [0, 0, 0], "fov": 60},
        {"group": [{"mesh": "cube", "id": "moved"}], "pos": [3, 0, 0]},
    ]);
    let right = [100.0 + 3.0 / 5.0 / (30f32.to_radians().tan()) * 50.0, 50.0];
    assert_eq!(picks_of(&mut t, view.clone(), right), ["moved"]);
    assert!(picks_of(&mut t, view, [100.0, 50.0]).is_empty());
}

fn hosted_one(view: Value) -> Hosted {
    let game = HostedView {
        view: std::sync::Arc::new(view.as_array().unwrap().clone()),
        before: None,
        size: (400, 200),
        scale: "fit".into(),
        background: json!("#000000"),
        error: None,
        linear: false,
    };
    Hosted::from([("g".to_string(), std::sync::Arc::new(game))])
}

#[test]
fn viewport_fit_and_camera() {
    // 400x200 into 200x200: half size, centred vertically.
    let m = viewport_transform::<&Value>([0.0, 0.0, 200.0, 200.0], (400, 200), "fit", None);
    assert_eq!(apply(m, [0.0, 0.0]), [0.0, 50.0]);
    assert_eq!(apply(m, [400.0, 200.0]), [200.0, 150.0]);
    // Zoom 2 around the rect's centre, panned 100 game pixels right.
    let cam = json!({"zoom": 2, "x": 100, "y": 0});
    let m = viewport_transform([0.0, 0.0, 200.0, 200.0], (400, 200), "fit", Some(&cam));
    assert_eq!(apply(m, [300.0, 100.0]), [100.0, 100.0]);
    assert_eq!(apply(m, [350.0, 100.0]), [150.0, 100.0]);
    // Integer only scales by whole steps (when it can); stretch fills.
    let m = viewport_transform::<&Value>([0.0, 0.0, 900.0, 500.0], (400, 200), "integer", None);
    assert_eq!((m[0], m[3]), (2.0, 2.0));
    let m = viewport_transform::<&Value>([0.0, 0.0, 100.0, 100.0], (400, 200), "integer", None);
    assert_eq!((m[0], m[3]), (0.25, 0.25));
    let m = viewport_transform::<&Value>([0.0, 0.0, 100.0, 100.0], (400, 200), "stretch", None);
    assert_eq!((m[0], m[3], m[4], m[5]), (0.25, 0.5, 0.0, 0.0));
    let inv = invert(m).unwrap();
    assert_eq!(apply(inv, [50.0, 50.0]), [200.0, 100.0]);
}

#[test]
fn a_canvas_takes_a_hosted_games_assets_by_their_scoped_names() {
    let hosted = hosted_one(json!([]));
    let mut cmds = json!([
        {"group": [{"sprite": "g:paint", "x": 1}], "clip": [0, 0, 8, 8]},
        {"mesh": "g:room", "texture": "g:wall"},
        {"sprite": "other:paint"},
        {"text": "g:paint", "font": "g:title"},
    ]);
    super::commands::scope_hosted_assets(&mut cmds, &hosted);
    let scoped = |n: &str| format!("{}{n}", scope_prefix("g"));
    assert_eq!(cmds[0]["group"][0]["sprite"], scoped("paint"));
    assert_eq!(cmds[1]["texture"], scoped("wall"));
    assert_eq!(cmds[1]["mesh"], scoped("room"));
    assert_eq!(cmds[3]["font"], scoped("title"));
    // Not a hosted game's id, and not an image's name: left as they are.
    assert_eq!(cmds[2]["sprite"], "other:paint");
    assert_eq!(cmds[3]["text"], "g:paint");
}

#[test]
fn viewports_draw_hosted_views() {
    let hosted = hosted_one(json!([{"rect": [0, 0, 400, 200], "color": "white", "id": "inner"}, {"sprite": "hero", "x": 0, "y": 0}]));
    struct T(Vec<String>);
    impl Textures for T {
        fn sprite(&mut self, name: &str) -> Option<(u32, f32, f32)> {
            self.0.push(name.to_string());
            Some((5, 8.0, 8.0))
        }
    }
    let mut t = T(Vec::new());
    let mut b = Builder::new(&mut t);
    b.hosted = hosted.clone();
    let view = json!({"group": [{"viewport": "g", "rect": [0, 0, 200, 200]}], "x": 10});
    b.command(&view).unwrap();
    // The background, the rect and the sprite, all moved into the rect.
    let pts: Vec<[f32; 2]> = b.batches.iter().flat_map(|b| b.verts.iter().map(|v| v.pos)).collect();
    assert!(pts.contains(&[10.0, 50.0]) && pts.contains(&[210.0, 150.0]), "{pts:?}");
    assert!(pts.contains(&[14.0, 54.0]), "the 8x8 sprite at half size: {pts:?}");
    drop(b);
    // Its asset names come from the hosted game's folder.
    assert_eq!(t.0, [format!("{}hero", scope_prefix("g"))]);
    // The host's own commands name its assets as "g:name" (host-asset);
    // a game it doesn't host keeps the name as it is.
    t.0.clear();
    let mut b = Builder::new(&mut t);
    b.hosted = hosted.clone();
    b.command(&json!({"sprite": "g:hero", "x": 0, "y": 0})).unwrap();
    b.command(&json!({"sprite": "other:hero", "x": 0, "y": 0})).unwrap();
    drop(b);
    assert_eq!(t.0, [format!("{}hero", scope_prefix("g")), "other:hero".to_string()]);
    // An unknown game draws nothing; a bad rect is an error.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"viewport": "nope", "rect": [0, 0, 10, 10]})).unwrap();
    assert!(b.batches.is_empty());
    assert!(b.command(&json!({"viewport": "nope"})).is_err());

    let places = viewports(&[view], &hosted);
    assert_eq!(places.len(), 1);
    assert!(places[0].contains([15.0, 100.0]) && !places[0].contains([5.0, 100.0]));
    assert_eq!(places[0].to_game([110.0, 100.0]), [200.0, 100.0]);
}

#[test]
fn a_hosted_3d_view_projects_into_the_fitted_canvas() {
    // A 400x200 game in a 200x200 rect fits at y 50..150: its 3D goes
    // there too (as in a window), not over the whole square rect.
    let hosted = hosted_one(json!([{"rect": [0, 0, 400, 200]}, {"camera3d": [0, 0, 9]}, {"mesh": "cube", "id": "m"}]));
    let mut t = Cube;
    let mut b = Builder::new(&mut t);
    b.hosted = hosted.clone();
    let cam = json!({"camera3d": [0, 0, 5], "target": [0, 0, 0]});
    b.command(&json!({"viewport": "g", "rect": [0, 0, 200, 200], "camera3d": cam})).unwrap();
    let s = &b.clipped[0];
    assert_eq!((s.clip, s.rect), (Some([0.0, 0.0, 200.0, 200.0]), Some([0.0, 50.0, 200.0, 150.0])));
    // The viewport's camera takes the game's place, so the game's sky
    // (2D before its camera) still draws behind its 3D.
    assert_eq!(s.camera.pos, [0.0, 0.0, 5.0]);
    assert_eq!((s.split, b.batches.len()), (Some(1), 1));
    drop(b);
    // A pick through it sees what it shows: the editor's camera, nearer
    // than the game's, makes the cube bigger.
    let view = vec![json!({"viewport": "g", "rect": [0, 0, 200, 200], "camera3d": [0, 0, 2]})];
    let at = |x: f32| json!({"pick": [x, 100], "tag": "t", "viewport": "g"});
    let a = pick_view_with(&mut t, &view, 1.0, (200, 200), &[at(125.0)], &hosted);
    assert_eq!(a["t"], json!(["m"]));
    let plain = vec![json!({"viewport": "g", "rect": [0, 0, 200, 200]})];
    let a = pick_view_with(&mut t, &plain, 1.0, (200, 200), &[at(125.0)], &hosted);
    assert_eq!(a["t"], json!([]));
}

/// `full-bright` shows a lit 2D group as it was drawn, and leaves the
/// host's own lit groups alone.
#[test]
fn viewport_full_bright_2d() {
    let lit = json!({"group": [{"rect": [0, 0, 10, 10]}, {"light2d": [5, 5], "radius": 20}], "ambient": "black"});
    let hosted = hosted_one(json!([lit]));
    let sets = |bright: bool| {
        let mut t = Cube;
        let mut b = Builder::new(&mut t);
        b.hosted = hosted.clone();
        b.command(&lit).unwrap();
        b.command(&json!({"viewport": "g", "rect": [0, 0, 400, 200], "full-bright": bright})).unwrap();
        b.lights.iter().map(|s| (s.ambient[0], s.lights.len())).collect::<Vec<_>>()
    };
    assert_eq!(sets(false), [(0.0, 1), (0.0, 1)]);
    assert_eq!(sets(true), [(0.0, 1), (1.0, 0)]);
}

/// A viewport's `cut-y` and `full-bright` (View3d) change only the
/// hosted game's scenes in it, and picks skip what the cut leaves out.
#[test]
fn viewport_cut_y_and_full_bright() {
    let hosted = hosted_one(json!([
        {"camera3d": [0, 10, 0], "target": [0, 0, 0], "up": [0, 0, -1], "fog": {"color": "black", "near": 1, "far": 2}},
        {"light3d": [0, -1, 0], "color": "black"},
        {"light3d": true, "pos": [0, 1, 0]},
        {"mesh": "cube", "id": "floor", "color": [1, 0, 0, 0.5]},
        {"meshes": [0, 5, 0], "mesh": "cube", "id": "roof", "colors": [[0, 0, 1, 1]]},
    ]));
    let mut t = Cube;
    let mut b = Builder::new(&mut t);
    b.hosted = hosted.clone();
    b.command(&json!({"viewport": "g", "rect": [0, 0, 400, 200]})).unwrap();
    let s = &b.clipped[0];
    assert_eq!((s.cut_y, s.points.len(), s.camera.fog.is_some(), s.draws[0].tint), (None, 1, true, [1.0, 0.0, 0.0, 0.5]));
    b.command(&json!({"viewport": "g", "rect": [0, 0, 400, 200], "cut-y": 1.5, "full-bright": true})).unwrap();
    let s = &b.clipped[1];
    assert_eq!((s.cut_y, s.points.len(), s.camera.fog, s.face_shade), (Some(1.5), 0, None, true));
    assert_eq!(s.light, View3d::full_bright_light());
    assert_eq!(s.draws.iter().map(|d| d.tint).collect::<Vec<_>>(), [[1.0, 1.0, 1.0, 0.5], [1.0; 4]], "white, alpha kept");
    assert!(b.command(&json!({"viewport": "g", "rect": [0, 0, 400, 200], "cut-y": "high"})).is_err());
    assert!(b.command(&json!({"viewport": "g", "rect": [0, 0, 400, 200], "full-bright": 1})).is_err());
    drop(b);
    // From above, the roof covers the floor; cut, the floor is picked.
    let at = json!({"pick": [200, 100], "tag": "t", "viewport": "g"});
    let pick = |extra: Value| {
        let mut port = json!({"viewport": "g", "rect": [0, 0, 400, 200]});
        port.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        pick_view_with(&mut Cube, &[port], 1.0, (400, 200), std::slice::from_ref(&at), &hosted)["t"].clone()
    };
    assert_eq!(pick(json!({})), json!(["roof", "floor"]));
    assert_eq!(pick(json!({"cut-y": 2})), json!(["floor"]));
    assert_eq!(pick(json!({"cut-y": 6})), json!(["roof", "floor"]));
    let places = viewports(&[json!({"viewport": "g", "rect": [0, 0, 1, 1], "cut-y": 2})], &hosted);
    assert_eq!(places[0].view3d, View3d { cut_y: Some(2.0), full_bright: false });
}

/// Full bright keeps a `blend: add` draw's colour: a black glow adds
/// nothing, and painted white it would cover the scene behind it.
#[test]
fn full_bright_keeps_additive_colours() {
    let hosted = hosted_one(json!([
        {"camera3d": [0, 10, 0], "target": [0, 0, 0], "up": [0, 0, -1]},
        {"mesh": "cube", "id": "floor", "color": [1, 0, 0, 1]},
        {"mesh": "cube", "id": "glow", "color": [0, 0, 0, 1], "blend": "add"},
    ]));
    let mut t = Cube;
    let mut b = Builder::new(&mut t);
    b.hosted = hosted;
    b.command(&json!({"viewport": "g", "rect": [0, 0, 400, 200], "full-bright": true})).unwrap();
    let tints: Vec<_> = b.clipped[0].draws.iter().map(|d| (d.blend, d.tint)).collect();
    assert_eq!(tints, [(Blend::Alpha, [1.0; 4]), (Blend::Add, [0.0, 0.0, 0.0, 1.0])]);
}

#[test]
fn picks_through_viewports() {
    let hosted = hosted_one(json!([
        {"rect": [0, 0, 400, 200], "id": "floor"},
        {"rect": [300, 0, 100, 100], "id": "box"},
    ]));
    let view = vec![
        json!({"rect": [0, 0, 300, 300], "id": "panel"}),
        json!({"viewport": "g", "rect": [100, 100, 200, 200], "id": "vp"}),
    ];
    let picks = [
        json!({"pick": [290, 160], "tag": "in", "viewport": "g"}),
        json!({"pick": [110, 160], "tag": "floor", "viewport": "g"}),
        json!({"pick": [50, 50], "tag": "outside", "viewport": "g"}),
        json!({"pick": [290, 160], "tag": "plain"}),
        json!({"pick": [290, 160], "tag": "other", "viewport": "nope"}),
    ];
    let a = pick_view_with(&mut NoTextures, &view, 1.0, (400, 400), &picks, &hosted);
    assert_eq!(a["in"], json!(["box", "floor"]));
    assert_eq!(a["floor"], json!(["floor"]));
    assert_eq!(a["outside"], json!([]));
    // A plain pick sees the viewport's own id, not the game's.
    assert_eq!(a["plain"], json!(["vp", "panel"]));
    assert_eq!(a["other"], json!([]));
    // The hosted game's own picks, in its own canvas.
    let own = pick_hosted(&mut NoTextures, &hosted["g"], "g", 1.0, &[json!({"pick": [350, 50]})]);
    assert_eq!(own["pick"], json!(["box", "floor"]));
}

#[test]
fn particle_questions_are_answered_beside_picks() {
    // A hosted game's system under its scoped name, as Hosts::particles gives it.
    let mut lib = gay_particles::Library::new();
    let sys = json!({"spawn": [{"rate": 20}], "init": [{"life": 1}], "output": [{"shape": "circle"}]});
    let mut systems = serde_json::Map::new();
    systems.insert(format!("{}flame", scope_prefix("g")), sys);
    lib.set(&Value::Object(systems));
    let hosted = hosted_one(json!([]));
    let view = vec![json!({"rect": [0, 0, 10, 10], "id": "r"})];
    let picks = [
        json!({"pick": "particles", "tag": "n", "particles": "g:flame", "t": 0.5, "times": [0.25, 2]}),
        json!({"pick": "particles", "tag": "lost", "particles": "g:nope"}),
        json!({"pick": [5, 5], "tag": "plain"}),
    ];
    // The hosted game's own question names its system as it does.
    let mut lib = ParticlesOnly(lib);
    let own = pick_hosted(&mut lib, &hosted["g"], "g", 1.0, &[json!({"pick": "particles", "tag": "n", "particles": "flame", "t": 0.5})]);
    assert!((10..=11).contains(&own["n"]["live"].as_u64().unwrap()), "{own}");
    let a = pick_view_with(&mut lib, &view, 1.0, (100, 100), &picks, &hosted);
    // 20 a second for a second's life: about 10 alive at 0.5, 5 at
    // 0.25, 20 once the first die.
    let n = |v: &Value| v.as_u64().unwrap();
    let (live, counts) = (n(&a["n"]["live"]), a["n"]["counts"].as_array().unwrap().clone());
    assert!((10..=11).contains(&live), "{live}");
    assert!((5..=6).contains(&n(&counts[0])) && (20..=21).contains(&n(&counts[1])), "{counts:?}");
    assert_eq!(a["n"]["peak"], counts[1]);
    assert!(a["n"]["ms"].as_f64().is_some());
    assert!(a["lost"]["error"].as_str().unwrap().contains("nope"));
    assert_eq!(a["plain"], json!(["r"]));
    // Without systems the question gets an error, not a panic.
    let none = pick_view_with(&mut NoTextures, &view, 1.0, (100, 100), &picks[..1], &hosted);
    assert!(none["n"]["error"].is_string());
}

#[test]
fn clip_hulls() {
    let sq = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
    let mut h = clip_hull(sq.clone(), Some([5.0, -5.0, 20.0, 5.0]));
    h.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    assert_eq!(h, [[5.0, 0.0], [5.0, 5.0], [10.0, 0.0], [10.0, 5.0]]);
    assert_eq!(clip_hull(sq.clone(), None), sq);
    assert!(clip_hull(sq.clone(), Some([20.0, 20.0, 30.0, 30.0])).is_empty());
    assert!(clip_hull(sq, Some([2.0, 2.0, 2.0, 8.0])).is_empty());
    // A segment and a dot go through too.
    assert_eq!(clip_hull(vec![[0.0, 5.0], [10.0, 5.0]], Some([2.0, 0.0, 4.0, 10.0])), [[2.0, 5.0], [4.0, 5.0]]);
    assert_eq!(clip_hull(vec![[3.0, 3.0]], Some([0.0, 0.0, 4.0, 4.0])), [[3.0, 3.0]]);
    assert!(clip_hull(vec![[5.0, 3.0]], Some([0.0, 0.0, 4.0, 4.0])).is_empty());
}

#[test]
fn group_clips() {
    let mut t = NoTex;
    let mut b = Builder::new(&mut t);
    b.command(&json!({"rect": [0, 0, 10, 10]})).unwrap();
    // The clip is in the group's parent space; nested clips intersect,
    // and a rotated parent clips to the box around the turned rect.
    let inner = json!({"group": [{"rect": [0, 0, 5, 5]}], "clip": [8, 0, 100, 100], "x": 3});
    b.command(&json!({"group": [{"rect": [0, 0, 5, 5]}, inner], "clip": [10, 20, 30, 40], "scale": 2})).unwrap();
    b.command(&json!({"rect": [0, 0, 10, 10]})).unwrap();
    let clips: Vec<_> = b.batches.iter().map(|b| b.clip).collect();
    assert_eq!(clips, [None, Some([10.0, 20.0, 40.0, 60.0]), Some([16.0, 20.0, 40.0, 60.0]), None]);
    assert!(b.command(&json!({"group": [], "clip": [1, 2]})).is_err());
    let mut b = Builder::new(&mut t);
    let inner = json!({"group": [{"rect": [0, 0, 1, 1]}], "clip": [0, 0, 10, 10]});
    b.command(&json!({"group": [inner], "x": 50, "rot": std::f32::consts::FRAC_PI_4})).unwrap();
    let [x0, y0, x1, y1] = b.batches[0].clip.unwrap();
    let d = 10.0 * std::f32::consts::FRAC_1_SQRT_2;
    assert!((x0 - (50.0 - d)).abs() < 1e-4 && y0.abs() < 1e-4 && (x1 - (50.0 + d)).abs() < 1e-4 && (y1 - 2.0 * d).abs() < 1e-4);
}

#[test]
fn pick_ignores_what_is_clipped_away() {
    let mut t = NoTex;
    let view = json!([
        {"rect": [0, 0, 100, 100], "id": "back"},
        {"group": [{"rect": [0, 10, 100, 10], "id": "row"}, {"rect": [0, 60, 100, 10], "id": "hidden"}],
         "clip": [10, 10, 50, 40], "x": 10, "id": "list"},
    ]);
    assert_eq!(picks_of(&mut t, view.clone(), [30.0, 15.0]), ["row", "list", "back"]);
    // Inside the row, but right of the clip; the hidden row is all outside.
    assert_eq!(picks_of(&mut t, view.clone(), [65.0, 15.0]), ["back"]);
    assert_eq!(picks_of(&mut t, view.clone(), [30.0, 65.0]), ["back"]);
    // The list's own id covers the hull of its children, cut to the clip.
    assert_eq!(picks_of(&mut t, view.clone(), [55.0, 40.0]), ["list", "back"]);
    assert_eq!(picks_of(&mut t, view, [65.0, 40.0]), ["back"]);
}

#[test]
fn clipped_groups_get_their_own_3d_scene() {
    let mut t = Cube;
    let mut b = Builder::new(&mut t);
    b.record_ids();
    let thumb = |x: i32, z: i32, id: &str| {
        json!({"group": [
            {"rect": [0, 0, 40, 40], "id": format!("{id}-bg")},
            {"camera3d": [0, 0, z], "target": [0, 0, 0]},
            {"mesh": "cube", "id": id},
            {"text": "x", "x": 0, "y": 0},
        ], "clip": [x, 10, 40, 40], "x": x, "y": 10})
    };
    let view = json!([
        {"rect": [0, 0, 200, 100]},
        {"mesh": "cube", "id": "main"},
        thumb(10, 5, "a"),
        thumb(60, 3, "b"),
        {"rect": [0, 0, 5, 5]},
    ]);
    for c in view.as_array().unwrap() {
        b.command(c).unwrap();
    }
    // The view's scene has the canvas; each thumbnail its own camera and rect.
    assert_eq!(b.scene.draws.len(), 1);
    assert_eq!((b.scene.split, b.scene.clip), (Some(1), None));
    assert_eq!(b.clipped.len(), 2);
    assert_eq!(b.clipped[0].camera.pos, [0.0, 0.0, 5.0]);
    assert_eq!(b.clipped[1].camera.pos, [0.0, 0.0, 3.0]);
    assert_eq!(b.clipped[1].clip, Some([60.0, 10.0, 100.0, 50.0]));
    // 2D after each scene starts a batch, so it draws on top.
    let splits: Vec<_> = b.clipped.iter().map(|s| s.split.unwrap()).collect();
    assert_eq!(splits, [2, 4]);
    assert_eq!(b.batches.len(), 6);
    assert!(b.scene.order < b.clipped[0].order && b.clipped[0].order < b.clipped[1].order);
    // The thumbnail's square projection lands in its rect: the cube is in
    // the middle of it, with its own background below and nothing else.
    let shapes = b.take_ids((200, 100));
    assert_eq!(pick(&shapes, [80.0, 30.0]), ["b", "b-bg"]);
    assert_eq!(pick(&shapes, [30.0, 30.0]), ["a", "a-bg"]);
    assert_eq!(pick(&shapes, [100.0, 55.0]), ["main"]);
    assert_eq!(pick(&shapes, [99.0, 49.0]), ["b-bg", "main"]);
    // The near cube in b would reach past its rect; it is cut at the edge.
    let b_hull = &shapes.iter().find(|s| s.id == "b").unwrap().hull;
    assert!(b_hull.iter().all(|p| p[0] >= 60.0 && p[0] <= 100.0 && p[1] >= 10.0 && p[1] <= 50.0));
}

#[test]
fn a_3d_view_scrolled_partly_out_is_cut_not_squeezed() {
    let mut t = Cube;
    let mut b = Builder::new(&mut t);
    b.record_ids();
    // A 100x100 thumbnail in a list clipped at y 50: only its top half shows.
    let thumb = json!({"group": [{"camera3d": [0, 0, 3]}, {"mesh": "cube", "id": "m"}], "clip": [0, 0, 100, 100]});
    b.command(&json!({"group": [thumb], "clip": [0, 0, 100, 50]})).unwrap();
    let s = &b.clipped[0];
    assert_eq!((s.clip, s.rect), (Some([0.0, 0.0, 100.0, 50.0]), Some([0.0, 0.0, 100.0, 100.0])));
    // The target lands in the middle of the whole thumbnail, on the cut.
    let p = crate::mesh::transform_point(&s.view_proj((100, 100)), [0.0, 0.0, 0.0]);
    assert!(p[0].abs() < 1e-5 && p[1].abs() < 1e-5, "{p:?}");
    let shapes = b.take_ids((100, 100));
    assert_eq!(pick(&shapes, [50.0, 45.0]), ["m"]);
    assert!(pick(&shapes, [50.0, 55.0]).is_empty());
}

#[test]
fn clipped_scene_projection() {
    let s = Scene3d { clip: Some([100.0, 0.0, 200.0, 50.0]), ..Default::default() };
    let vp = s.view_proj((200, 100));
    // The camera's target (the origin) lands in the middle of the rect.
    let p = crate::mesh::transform_point(&vp, [0.0, 0.0, 0.0]);
    assert!((p[0] - 0.5).abs() < 1e-5 && (p[1] - 0.5).abs() < 1e-5, "{p:?}");
}

/// The 3D draws a view makes, with the batch number cleared so a batch's
/// items compare with single commands.
fn draws3d(t: &mut dyn Textures, view: Value) -> (Vec<Draw3d>, Result<(), String>) {
    let mut b = Builder::new(t);
    let mut r = Ok(());
    for c in view.as_array().unwrap() {
        if let Err(e) = b.command(c) {
            r = Err(e);
        }
    }
    (b.scene.draws.into_iter().map(|d| Draw3d { batch: 0, ..d }).collect(), r)
}

fn near_draws(a: &[Draw3d], b: &[Draw3d]) {
    assert_eq!(a.len(), b.len());
    for (x, y) in a.iter().zip(b) {
        assert!(x.model.iter().zip(&y.model).all(|(p, q)| (p - q).abs() < 1e-5), "{:?} vs {:?}", x.model, y.model);
        assert_eq!(Draw3d { model: y.model, ..x.clone() }, *y);
    }
}

#[test]
fn meshes_batch_draws_like_single_meshes() {
    let mut t = SheetAndCube;
    // Per-item rots (yaws), scales (numbers) and colors, shared texture.
    let (batch, r) = draws3d(&mut t, json!([{"meshes": [0, 0, 0, 1, 2, 3], "mesh": "cube", "rots": [0.5, 1], "scales": [2, 3],
        "colors": ["red", "blue"], "texture": "hero", "region": "idle", "unlit": true}]));
    r.unwrap();
    let (singles, _) = draws3d(&mut t, json!([
        {"mesh": "cube", "pos": [0, 0, 0], "rot": 0.5, "scale": 2, "color": "red", "texture": "hero", "region": "idle", "unlit": true},
        {"mesh": "cube", "pos": [1, 2, 3], "rot": 1, "scale": 3, "color": "blue", "texture": "hero", "region": "idle", "unlit": true}]));
    near_draws(&batch, &singles);
    // [x y z] and quaternion rots, [x y z] scales; else the shared ones.
    let (batch, _) = draws3d(&mut t, json!([{"meshes": [1, 0, 0, 0, 1, 0], "mesh": "cube", "rots": [0.1, 0.2, 0.3, 0.4, 0.5, 0.6], "scales": [1, 2, 3, 4, 5, 6]},
        {"meshes": [2, 0, 0, 0, 2, 0], "mesh": "cube", "rots": [0, 0, 0, 1, 0, 0.7071, 0, 0.7071], "scale": [1, 2, 1], "color": "green"},
        {"meshes": [3, 0, 0], "mesh": "cube", "rot": [0.1, 0.2, 0.3], "scale": 4}]));
    let (singles, _) = draws3d(&mut t, json!([
        {"mesh": "cube", "pos": [1, 0, 0], "rot": [0.1, 0.2, 0.3], "scale": [1, 2, 3]},
        {"mesh": "cube", "pos": [0, 1, 0], "rot": [0.4, 0.5, 0.6], "scale": [4, 5, 6]},
        {"mesh": "cube", "pos": [2, 0, 0], "rot": [0, 0, 0, 1], "scale": [1, 2, 1], "color": "green"},
        {"mesh": "cube", "pos": [0, 2, 0], "rot": [0, 0.7071, 0, 0.7071], "scale": [1, 2, 1], "color": "green"},
        {"mesh": "cube", "pos": [3, 0, 0], "rot": [0.1, 0.2, 0.3], "scale": 4}]));
    near_draws(&batch, &singles);
    // A 3D group moves a batch as it moves single meshes.
    let g = |c: Value| json!([{"group": [c], "pos": [0, 1, 0], "rot": 0.5, "scale": 2}]);
    let (batch, _) = draws3d(&mut t, g(json!({"meshes": [1, 0, 0, 0, 0, 2], "mesh": "cube"})));
    let (singles, _) = draws3d(&mut t, json!([{"group": [{"mesh": "cube", "pos": [1, 0, 0]}, {"mesh": "cube", "pos": [0, 0, 2]}], "pos": [0, 1, 0], "rot": 0.5, "scale": 2}]));
    near_draws(&batch, &singles);
    // Each batch is numbered; single meshes are 0.
    let mut b = Builder::new(&mut t);
    for c in [json!({"meshes": [0, 0, 0, 1, 1, 1], "mesh": "cube"}), json!({"mesh": "cube"}), json!({"meshes": [0, 0, 0], "mesh": "cube"})] {
        b.command(&c).unwrap();
    }
    assert_eq!(b.scene.draws.iter().map(|d| d.batch).collect::<Vec<_>>(), [1, 1, 0, 2]);
    // An empty batch draws nothing; bad ones are errors.
    assert!(draws3d(&mut t, json!([{"meshes": [], "mesh": "cube"}])).0.is_empty());
    let err = |t: &mut SheetAndCube, c: Value| draws3d(t, json!([c])).1.unwrap_err();
    assert_eq!(err(&mut t, json!({"meshes": [0, 0, 0]})), "meshes needs mesh: name");
    assert!(err(&mut t, json!({"meshes": [0, 0, 0, 1], "mesh": "cube"})).contains("3 numbers per item"));
    assert!(err(&mut t, json!({"meshes": [0, "a", 0], "mesh": "cube"})).contains("is not a number"));
    assert_eq!(err(&mut t, json!({"meshes": [0, 0, 0, 1, 1, 1], "mesh": "cube", "rots": [1, 2, 3, 4, 5]})), "meshes: 2 items but 5 numbers in rots (1 or 3 or 4 each)");
    assert_eq!(err(&mut t, json!({"meshes": [0, 0, 0], "mesh": "cube", "scales": [1, 2]})), "meshes: 1 items but 2 numbers in scales (1 or 3 each)");
    assert_eq!(err(&mut t, json!({"meshes": [0, 0, 0], "mesh": "cube", "colors": ["red", "blue"]})), "meshes: 1 items but 2 colors");
    assert!(err(&mut t, json!({"meshes": [0, 0, 0], "mesh": "cube", "pos": [1, 1, 1]})).starts_with("meshes: no pos"));
    assert!(err(&mut t, json!({"meshes": [0, 0, 0], "mesh": "cube", "matrix": crate::mesh::IDENTITY})).starts_with("meshes: no matrix"));
    assert!(err(&mut t, json!({"meshes": [0, 0, 0], "mesh": "cube", "rot": [1, 2]})).contains("meshes rot needs"));
    assert!(err(&mut t, json!({"meshes": [0, 0, 0], "mesh": "cube", "texture": "nope"})).contains("assets/nope.png"));
    assert!(err(&mut t, json!({"meshes": [0, 0, 0], "mesh": "cube", "texture": "hero", "repeat": "z"})).contains("meshes repeat needs"));
}

#[test]
fn meshes_batch_items_are_picked_by_its_id() {
    let mut t = CubeAndImage;
    let mut b = Builder::new(&mut t);
    b.record_ids();
    b.command(&json!({"camera3d": [0, 0, 10]})).unwrap();
    b.command(&json!({"meshes": [-3, 0, 0, 3, 0, 0], "mesh": "cube", "id": "rocks"})).unwrap();
    let shapes = b.take_ids((400, 400));
    assert_eq!(shapes.len(), 2);
    assert!(shapes.iter().all(|s| s.id == "rocks"));
    // One left of the middle, one right.
    let xs: Vec<f32> = shapes.iter().map(|s| s.hull.iter().map(|p| p[0]).sum::<f32>() / s.hull.len() as f32).collect();
    assert!(xs.iter().any(|&x| x < 200.0) && xs.iter().any(|&x| x > 200.0), "{xs:?}");
}

#[test]
fn billboards_batch_draws_like_single_billboards() {
    let mut t = SheetAndCube;
    // Per-item ws, regions and colors; shared pivot, lock, flip-x, offset.
    let (batch, r) = draws3d(&mut t, json!([{"billboards": [0, 0, 0, 1, 2, 3], "billboard": "hero", "ws": [1, 2], "regions": ["idle", "run-1"],
        "colors": ["red", "blue"], "pivot": [0.5, 1], "lock": "y", "flip-x": true, "offset": [4, 0], "unlit": true, "filter": "linear"}]));
    r.unwrap();
    let one = |pos: [i32; 3], w: i32, region: &str, color: &str| {
        json!({"billboard": "hero", "pos": pos, "w": w, "region": region, "color": color,
            "pivot": [0.5, 1], "lock": "y", "flip-x": true, "offset": [4, 0], "unlit": true, "filter": "linear"})
    };
    let (singles, _) = draws3d(&mut t, json!([one([0, 0, 0], 1, "idle", "red"), one([1, 2, 3], 2, "run-1", "blue")]));
    assert_eq!(batch, singles);
    // Shared w, h, region and color; hs per item.
    let (batch, _) = draws3d(&mut t, json!([{"billboards": [0, 0, 0, 5, 0, 0], "billboard": "hero", "w": 3, "hs": [1, 2], "color": "green"},
        {"billboards": [0, 1, 0], "billboard": "hero", "region": "idle", "w": 2}]));
    let (singles, _) = draws3d(&mut t, json!([
        {"billboard": "hero", "pos": [0, 0, 0], "w": 3, "h": 1, "color": "green"},
        {"billboard": "hero", "pos": [5, 0, 0], "w": 3, "h": 2, "color": "green"},
        {"billboard": "hero", "pos": [0, 1, 0], "region": "idle", "w": 2}]));
    assert_eq!(batch, singles);
    // A 3D group moves and scales them as it does single billboards.
    let (batch, _) = draws3d(&mut t, json!([{"group": [{"billboards": [1, 0, 0, 0, 0, 1], "billboard": "hero"}], "pos": [0, 2, 0], "scale": [2, 3, 1]}]));
    let (singles, _) = draws3d(&mut t, json!([{"group": [{"billboard": "hero", "pos": [1, 0, 0]}, {"billboard": "hero", "pos": [0, 0, 1]}], "pos": [0, 2, 0], "scale": [2, 3, 1]}]));
    assert_eq!(batch, singles);
    // Bad ones are errors; per-item regions can't repeat (drawn, and said).
    let err = |t: &mut SheetAndCube, c: Value| draws3d(t, json!([c])).1.unwrap_err();
    assert_eq!(err(&mut t, json!({"billboards": [0, 0, 0]})), "billboards needs billboard: image");
    assert!(err(&mut t, json!({"billboards": [0, 0], "billboard": "hero"})).contains("3 numbers per item"));
    assert_eq!(err(&mut t, json!({"billboards": [0, 0, 0], "billboard": "hero", "ws": [1, 2]})), "billboards: 1 items but 2 ws");
    assert_eq!(err(&mut t, json!({"billboards": [0, 0, 0], "billboard": "hero", "regions": ["idle", "idle"]})), "billboards: 1 items but 2 regions");
    assert!(err(&mut t, json!({"billboards": [0, 0, 0], "billboard": "hero", "regions": ["jump"]})).contains("no region"));
    assert!(err(&mut t, json!({"billboards": [0, 0, 0], "billboard": "hero", "regions": [3]})).contains("is not a name"));
    assert!(err(&mut t, json!({"billboards": [0, 0, 0], "billboard": "hero", "lock": "x"})).contains("billboards lock needs"));
    assert!(err(&mut t, json!({"billboards": [0, 0, 0], "billboard": "hero", "pivot": [1]})).contains("billboards pivot needs"));
    assert!(err(&mut t, json!({"billboards": [0, 0, 0], "billboard": "nope"})).contains("assets/nope.png"));
    let (d, r) = draws3d(&mut t, json!([{"billboards": [0, 0, 0], "billboard": "hero", "regions": ["idle"], "repeat": true}]));
    assert_eq!(d[0].repeat, [false; 2]);
    assert!(r.unwrap_err().contains("an atlas region can't repeat"));
    assert!(draws3d(&mut t, json!([{"billboards": [], "billboard": "hero"}])).0.is_empty());
}

#[test]
fn plan_culls_what_cannot_show_and_sorts_opaque_near_to_far() {
    let mut t = CubeAndImage;
    let mut b = Builder::new(&mut t);
    let view = json!([
        {"camera3d": [0, 0, 10], "far": 50},
        {"mesh": "cube", "pos": [0, 0, -5]},                         // 0: in view, far-ish
        {"mesh": "cube", "pos": [0, 0, 20]},                         // 1: behind the camera
        {"mesh": "cube", "pos": [0, 0, -45]},                        // 2: past far (60 away)
        {"mesh": "cube", "pos": [40, 0, 0]},                         // 3: off to the side
        {"mesh": "cube", "pos": [0, 0, -39.6]},                      // 4: straddles far: kept
        {"meshes": [1, 0, 5, 0, 0, 30, -1, 0, 0], "mesh": "cube"},   // 5 6 7: a batch, its middle item behind
        {"mesh": "cube", "pos": [0, 0, 0], "color": [1, 1, 1, 0.5]}, // 8: see-through
        // 9: a 3D group moves a mesh from behind the camera into view, 10: out of it.
        {"group": [{"mesh": "cube", "pos": [0, 0, 20]}], "pos": [0, 0, -20]},
        {"group": [{"mesh": "cube"}], "pos": [0, 0, 30]},
        {"billboard": "tree", "pos": [0, 0, 0]},                     // 11
        {"billboards": [0, 0, -3, 0, 0, 40], "billboard": "tree"},   // 12 13 (13 behind)
        {"billboard": "tree", "pos": [0, 0, 5]}                      // 14
    ]);
    for c in view.as_array().unwrap() {
        b.command(c).unwrap();
    }
    let cube = DrawInfo { bounds: Some(([-0.5; 3], [0.5; 3])), see_through: false };
    let plan = |s: &Scene3d| s.plan((400, 300), |_| cube).into_iter().map(|(i, _)| i).collect::<Vec<_>>();
    // Opaque near to far, the batch together (placed by its nearest item,
    // 5 away), then the see-through mesh, then billboards far to near.
    assert_eq!(plan(&b.scene), [5, 7, 9, 0, 4, 8, 12, 11, 14]);
    // A billboard's matrix turns it to the camera.
    let s = b.scene.plan((400, 300), |_| cube);
    assert_eq!(s.last().unwrap().1, crate::mesh::billboard_matrix(&b.scene.camera, [0.0, 0.0, 5.0], [1.0, 2.0], [0.5, 0.5], false));
    // Without bounds (unknown), nothing is culled; the renderer's word on
    // see-through moves a mesh after the opaque ones.
    let all = b.scene.plan((400, 300), |d| DrawInfo { bounds: None, see_through: d.model[12] == 40.0 });
    assert_eq!(all.len(), 15);
    assert_eq!(all.iter().position(|p| p.0 == 3), Some(9));
    // A clipped scene culls by its own rect's shape: a wide strip sees
    // farther to the side than the canvas would.
    let mut wide = b.scene.clone();
    wide.draws = vec![Draw3d { model: crate::mesh::compose([9.0, 0.0, 0.0], &crate::mesh::IDENTITY, [1.0; 3]), ..b.scene.draws[0].clone() }];
    assert!(plan(&wide).is_empty());
    (wide.rect, wide.clip) = (Some([0.0, 0.0, 400.0, 50.0]), Some([0.0, 0.0, 400.0, 50.0]));
    assert_eq!(plan(&wide), [0]);
    // A scissor box (the view over the whole canvas, only the box drawn)
    // culls what is outside the box but in the view; an empty box, all.
    let mut cut = b.scene.clone();
    cut.draws = vec![b.scene.draws[0].clone(), Draw3d { model: crate::mesh::compose([3.0, 0.0, 0.0], &crate::mesh::IDENTITY, [1.0; 3]), ..b.scene.draws[0].clone() }];
    assert_eq!(plan(&cut).len(), 2);
    (cut.rect, cut.clip) = (Some([0.0, 0.0, 400.0, 300.0]), Some([150.0, 100.0, 250.0, 200.0]));
    assert_eq!(plan(&cut), [0]);
    cut.clip = Some([150.0, 100.0, 150.0, 200.0]);
    assert!(plan(&cut).is_empty());
    // Orthographic: past far along the view is culled, beside is kept.
    let mut ortho = b.scene.clone();
    ortho.camera.ortho = Some(4.0);
    assert!(!plan(&ortho).contains(&2) && !plan(&ortho).contains(&1));
}

/// `blend: add` on 3D draws (or their group) puts them after everything
/// else, in command order; `blend: alpha` in an add group opts back out.
#[test]
fn plan_draws_additive_3d_last() {
    let mut t = CubeAndImage;
    let mut b = Builder::new(&mut t);
    let view = json!([
        {"camera3d": [0, 0, 10]},
        {"mesh": "cube", "pos": [0, 0, -5], "blend": "add"},         // 0
        {"mesh": "cube", "pos": [0, 0, 0]},                          // 1
        {"billboard": "tree", "pos": [0, 0, 0], "blend": "add"},     // 2
        {"billboard": "tree", "pos": [0, 0, 1]},                     // 3
        {"group": [{"meshes": [0, 0, 1, 0, 0, 2], "mesh": "cube"},   // 4 5
                   {"billboards": [0, 0, 3], "billboard": "tree", "blend": "alpha"}], // 6
         "blend": "add"}
    ]);
    for c in view.as_array().unwrap() {
        b.command(c).unwrap();
    }
    let blends: Vec<Blend> = b.scene.draws.iter().map(|d| d.blend).collect();
    assert_eq!(blends, [Blend::Add, Blend::Alpha, Blend::Add, Blend::Alpha, Blend::Add, Blend::Add, Blend::Alpha]);
    let cube = DrawInfo { bounds: Some(([-0.5; 3], [0.5; 3])), see_through: false };
    let plan: Vec<usize> = b.scene.plan((400, 300), |_| cube).into_iter().map(|(i, _)| i).collect();
    assert_eq!(plan, [1, 3, 6, 0, 2, 4, 5]);
    let mut t = CubeAndImage;
    let mut b = Builder::new(&mut t);
    assert!(b.command(&json!({"mesh": "cube", "blend": "glow"})).unwrap_err().contains("blend is alpha or add"));
}

/// `ribbon` parses its points, widths, colours and options; 3D groups
/// move it; bad input is an error naming the key.
#[test]
fn ribbon_parses() {
    let mut t = CubeAndImage;
    let (d, r) = draws3d(&mut t, json!([{"ribbon": [0, 0, 0, 1, 0, 0], "widths": [0.5, 0.1], "colors": ["red", [0, 0, 1, 0.5]], "color": [1, 1, 1, 0.5], "blend": "add", "uv-length": 2}]));
    r.unwrap();
    let rb = d[0].ribbon.as_ref().unwrap();
    assert_eq!((rb.widths.clone(), rb.colors[1], rb.uv_length, d[0].blend, d[0].tint[3]), (vec![0.5, 0.1], [0.0, 0.0, 1.0, 0.5], Some(2.0), Blend::Add, 0.5));
    assert_eq!(d[0].mesh, RIBBON_MESH);
    let (d, _) = draws3d(&mut t, json!([{"group": [{"ribbon": [0, 0, 0, 1, 0, 0], "facing": [0, 1, 0]}], "pos": [0, 5, 0], "scale": [2, 2, 2]}]));
    let rb = d[0].ribbon.as_ref().unwrap();
    assert_eq!((rb.points[1], rb.widths[0], rb.facing), ([2.0, 5.0, 0.0], 0.4, Some([0.0, 1.0, 0.0])));
    let err = |t: &mut CubeAndImage, c: Value| draws3d(t, json!([c])).1.unwrap_err();
    assert!(err(&mut t, json!({"ribbon": [0, 0, 0]})).contains("two or more points"));
    assert!(err(&mut t, json!({"ribbon": [0, 0, 0, 1, 1]})).contains("3 numbers per item"));
    assert!(err(&mut t, json!({"ribbon": [0, 0, 0, 1, 0, 0], "widths": [1]})).contains("2 items but 1 widths"));
    assert!(err(&mut t, json!({"ribbon": [0, 0, 0, 1, 0, 0], "colors": ["red"]})).contains("2 points but 1 colors"));
    assert!(err(&mut t, json!({"ribbon": [0, 0, 0, 1, 0, 0], "facing": [0, 0, 0]})).contains("facing"));
    assert!(err(&mut t, json!({"ribbon": [0, 0, 0, 1, 0, 0], "uv-length": 0})).contains("uv-length"));
}

/// `light3d` with `pos` is a point light (moved by 3D groups, colour
/// times energy); without it, the sun as before.
#[test]
fn light3d_point_lights_parse() {
    use crate::mesh::PointLight;
    let mut t = CubeAndImage;
    let mut b = Builder::new(&mut t);
    b.command(&json!({"light3d": true, "pos": [1, 2, 3], "color": [1, 0, 0, 1], "range": 4, "energy": 2})).unwrap();
    b.command(&json!({"light3d": "lamp", "pos": [0, 1, 0]})).unwrap();
    b.command(&json!({"group": [{"light3d": null, "pos": [1, 0, 0]}], "pos": [0, 0, -5]})).unwrap();
    assert_eq!(
        b.scene.points,
        [
            PointLight { pos: [1.0, 2.0, 3.0], color: [2.0, 0.0, 0.0], range: 4.0, spot: None },
            PointLight { pos: [0.0, 1.0, 0.0], color: [1.0; 3], range: 5.0, spot: None },
            PointLight { pos: [1.0, 0.0, -5.0], color: [1.0; 3], range: 5.0, spot: None },
        ]
    );
    assert_eq!(b.scene.light, crate::mesh::Light::default(), "the sun is left alone");
    b.command(&json!({"light3d": [0, -1, 0], "ambient": "black"})).unwrap();
    assert_eq!(b.scene.light.dir, [0.0, -1.0, 0.0]);
    assert_eq!(b.scene.points.len(), 3);
    // Bad values.
    let err = |c: Value| Builder::new(&mut CubeAndImage).command(&c).unwrap_err();
    assert!(err(json!({"light3d": [0, -1], "pos": [0, 0, 0]})).contains("a direction [x y z]"));
    // The sun's shadows: off unless asked, true for the defaults, or a map of them.
    let sun = |c: Value| {
        let mut t = CubeAndImage;
        let mut b = Builder::new(&mut t);
        b.command(&c).unwrap();
        b.scene.light.shadows
    };
    assert_eq!(sun(json!({"light3d": [0, -1, 0]})), None);
    assert_eq!(sun(json!({"light3d": [0, -1, 0], "shadows": false})), None);
    assert_eq!(sun(json!({"light3d": [0, -1, 0], "shadows": true})), Some(crate::mesh::Shadows::default()));
    let some = sun(json!({"light3d": [0, -1, 0], "shadows": {"size": 1024, "distance": 15}})).unwrap();
    assert_eq!((some.size, some.distance, some.soft), (1024, 15.0, crate::mesh::Shadows::default().soft));
    assert_eq!((some.cascades, sun(json!({"light3d": [0, -1, 0], "shadows": {"cascades": 3}})).unwrap().cascades), (1, 3));
    assert!(err(json!({"light3d": [0, -1, 0], "shadows": {"cascades": 5}})).contains("cascades needs a number from 1 to 4"));
    assert!(err(json!({"light3d": [0, -1, 0], "shadows": {"size": 10}})).contains("size needs a number from 64"));
    assert!(err(json!({"light3d": [0, -1, 0], "shadows": "yes"})).contains("shadows is true or"));
    assert!(err(json!({"light3d": true, "pos": [0, 0]})).contains("pos needs [x y z]"));
    assert!(err(json!({"light3d": true, "pos": [0, 0, 0], "range": 0})).contains("range needs a number above 0"));
    assert!(err(json!({"light3d": true, "pos": [0, 0, 0], "range": "far"})).contains("range"));
    assert!(err(json!({"light3d": true, "pos": [0, 0, 0], "energy": -1})).contains("energy"));
    assert!(err(json!({"light3d": true, "pos": [0, 0, 0], "color": "nope"})).contains("bad color"));
    // In a clipped group, its own scene's.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"group": [{"light3d": true, "pos": [0, 0, 0]}], "clip": [0, 0, 10, 10]})).unwrap();
    assert!(b.scene.points.is_empty());
    assert_eq!(b.clipped[0].points.len(), 1);
}

/// A `light3d` with `pos` and a direction or a `cone` is a spot light, which
/// 3D groups turn.
#[test]
fn light3d_spot_lights_parse() {
    let spot = |c: Value| {
        let mut t = CubeAndImage;
        let mut b = Builder::new(&mut t);
        b.command(&c).unwrap();
        b.scene.points[0].spot
    };
    let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
    let s = spot(json!({"light3d": [0, 0, -2], "pos": [0, 1, 0], "cone": 1, "soft": 0.5})).unwrap();
    assert_eq!(s.dir, [0.0, 0.0, -1.0]);
    assert!(near(s.outer, 0.5f32.cos()) && near(s.inner, 0.25f32.cos()), "{s:?}");
    // A direction alone has the default cone, a cone alone shines down.
    assert!(near(spot(json!({"light3d": [1, 0, 0], "pos": [0, 1, 0]})).unwrap().outer, 0.4f32.cos()));
    assert_eq!(spot(json!({"light3d": true, "pos": [0, 1, 0], "cone": 1})).unwrap().dir, [0.0, -1.0, 0.0]);
    // No cone, or one all the way round: a point light.
    assert_eq!(spot(json!({"light3d": [1, 0, 0], "pos": [0, 1, 0], "cone": 0})), None);
    assert_eq!(spot(json!({"light3d": true, "pos": [0, 1, 0], "cone": std::f64::consts::TAU})), None);
    // A hard edge still has an inside.
    let hard = spot(json!({"light3d": true, "pos": [0, 1, 0], "cone": 1, "soft": 0})).unwrap();
    assert!(hard.inner > hard.outer);
    // A group turns it (a quarter turn around y takes -z to -x) but doesn't scale it.
    let turned = spot(json!({"group": [{"light3d": [0, 0, -1], "pos": [0, 0, 0]}], "pos": [5, 0, 0], "rot": std::f64::consts::FRAC_PI_2, "scale": 3})).unwrap();
    assert!(near(turned.dir[0], -1.0) && near(turned.dir[1], 0.0) && near(turned.dir[2], 0.0), "{turned:?}");
    let err = |c: Value| Builder::new(&mut CubeAndImage).command(&c).unwrap_err();
    assert!(err(json!({"light3d": [0, 0, 0], "pos": [0, 0, 0]})).contains("isn't 0"));
    assert!(err(json!({"light3d": true, "pos": [0, 0, 0], "cone": 7})).contains("cone needs a number from 0 to 6.28"));
    assert!(err(json!({"light3d": true, "pos": [0, 0, 0], "cone": 1, "soft": 2})).contains("soft needs a number from 0 to 1"));
}

/// More than MAX_POINT_LIGHTS: the nearest to the camera, ties in command order.
#[test]
fn point_lights_nearest_eight() {
    use crate::mesh::{nearest_points, PointLight, MAX_POINT_LIGHTS};
    let at = |x: f32, range: f32| PointLight { pos: [x, 0.0, 0.0], color: [1.0; 3], range, spot: None };
    // Twelve lights, farthest first; two pairs at the same distance.
    let mut lights: Vec<PointLight> = (0..10).rev().map(|i| at(i as f32 * 2.0 + 1.0, 1.0)).collect();
    lights.push(at(-3.0, 2.0)); // as far as x 3, and after it
    lights.push(at(-1.0, 3.0)); // as far as x 1, and after it
    let got = nearest_points(&lights, [0.0; 3]);
    assert_eq!(got.len(), MAX_POINT_LIGHTS);
    let xs: Vec<(f32, f32)> = got.iter().map(|l| (l.pos[0], l.range)).collect();
    assert_eq!(xs, [(1.0, 1.0), (-1.0, 3.0), (3.0, 1.0), (-3.0, 2.0), (5.0, 1.0), (7.0, 1.0), (9.0, 1.0), (11.0, 1.0)]);
    // Fewer: all of them. Through the scene, from its camera.
    assert_eq!(nearest_points(&lights[..3], [0.0; 3]).len(), 3);
    let mut t = CubeAndImage;
    let mut b = Builder::new(&mut t);
    b.command(&json!({"camera3d": [19, 0, 0]})).unwrap();
    for l in &lights {
        b.command(&json!({"light3d": true, "pos": l.pos, "range": l.range})).unwrap();
    }
    assert_eq!(b.scene.point_lights()[0].pos, [19.0, 0.0, 0.0]);
    assert_eq!(b.scene.point_lights().last().unwrap().pos, [5.0, 0.0, 0.0]);
}

/// camera3d's `fog: {color near far}`.
#[test]
fn camera3d_fog_parses() {
    use crate::mesh::Fog;
    let cam = |c: Value| {
        let mut t = CubeAndImage;
        let mut b = Builder::new(&mut t);
        b.command(&c).map(|_| b.scene.camera.fog)
    };
    assert_eq!(cam(json!({"camera3d": [0, 0, 5]})), Ok(None));
    assert_eq!(cam(json!({"camera3d": [0, 0, 5], "fog": null})), Ok(None));
    assert_eq!(cam(json!({"camera3d": [0, 0, 5], "fog": false})), Ok(None));
    assert_eq!(
        cam(json!({"camera3d": [0, 0, 5], "fog": {"color": "white", "near": 2, "far": 9}})),
        Ok(Some(Fog { color: [1.0; 3], near: 2.0, far: 9.0, sky: false }))
    );
    // Defaults: black, from the camera, to its far.
    assert_eq!(cam(json!({"camera3d": [0, 0, 5], "far": 40, "fog": {}})), Ok(Some(Fog { color: [0.0; 3], near: 0.0, far: 40.0, sky: false })));
    let err = |c: Value| cam(c).unwrap_err();
    assert!(err(json!({"camera3d": [0, 0, 5], "fog": [1, 2]})).contains("fog needs {color near far}"));
    assert!(err(json!({"camera3d": [0, 0, 5], "fog": {"near": 5, "far": 5}})).contains("0 <= near < far"));
    assert!(err(json!({"camera3d": [0, 0, 5], "fog": {"near": -1, "far": 5}})).contains("0 <= near < far"));
    assert!(err(json!({"camera3d": [0, 0, 5], "fog": {"far": "x"}})).contains("fog far needs a number"));
    assert!(err(json!({"camera3d": [0, 0, 5], "fog": {"color": "nope"}})).contains("fog: bad color"));
}

/// A mesh question about a hosted game's mesh by its `host-asset` name
/// (`"g:crate"` here, `"game:crate"` in the editor) answers from that
/// game's files: bounds and triangles of the real `examples/games/cubes`
/// crate, headless through `MeshFiles` mounts. A built-in mesh of the
/// hosted game answers too, and an unhosted `id:name` stays an error
/// naming the mesh, not a read of the wrong folder.
#[test]
fn mesh_questions_about_a_hosted_games_mesh() {
    let scriptyard = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/games/cubes");
    let hosted = hosted_one(json!([]));
    let mut files = MeshFiles::of_dir_with_mounts(&scriptyard.join("no-such-editor"), vec![("g".to_string(), scriptyard.clone())]);
    let view: Vec<Value> = Vec::new();
    let picks = [
        json!({"pick": "mesh", "mesh": "g:crate", "tag": "crate", "geometry": true}),
        json!({"pick": "mesh", "mesh": "g:cube", "tag": "cube"}),
        json!({"pick": "mesh", "mesh": "other:crate", "tag": "lost"}),
    ];
    let a = pick_view_with(&mut files, &view, 1.0, (100, 100), &picks, &hosted);
    // crate.obj: a unit box with slats reaching x/z +-0.52, y +-0.5.
    let lo = a["crate"]["bounds"][0].as_array().unwrap();
    let hi = a["crate"]["bounds"][1].as_array().unwrap();
    assert!((lo[0].as_f64().unwrap() + 0.52).abs() < 0.001 && lo[1] == json!(-0.5) && (hi[0].as_f64().unwrap() - 0.52).abs() < 0.001, "{}", a["crate"]["bounds"]);
    let positions = a["crate"]["geometry"]["positions"].as_array().unwrap();
    let indices = a["crate"]["geometry"]["indices"].as_array().unwrap();
    assert!(!positions.is_empty() && positions.len() % 3 == 0, "{} positions", positions.len());
    assert!(!indices.is_empty() && indices.len() % 3 == 0, "{} indices", indices.len());
    assert!(indices.iter().all(|i| (i.as_u64().unwrap() as usize) < positions.len() / 3));
    assert_eq!(a["cube"]["bounds"], json!([[-0.5, -0.5, -0.5], [0.5, 0.5, 0.5]]), "{}", a["cube"]);
    assert!(a["lost"]["error"].as_str().unwrap().contains("other:crate"), "{}", a["lost"]);
}

/// A `preload` pick without a GPU: meshes are read (a missing one fails),
/// images count as loaded, a wrong ask says why, and a hosted game's own
/// ask reads its files and answers by its own names.
#[test]
fn preload_without_a_gpu() {
    let cubes = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/games/cubes");
    let mut files = MeshFiles::of_dir_with_mounts(&cubes, vec![("g".to_string(), cubes.clone())]);
    let view: Vec<Value> = Vec::new();
    let ask = json!({"pick": "preload", "meshes": ["crate", "cube", "nope"], "images": ["x"], "tag": "t"});
    let picks = [ask.clone(), json!({"pick": "preload", "meshes": "crate", "tag": "bad"}), json!({"pick": "preload", "filter": "soft", "tag": "filter"})];
    let a = pick_view_with(&mut files, &view, 1.0, (100, 100), &picks, &Hosted::new());
    assert_eq!((&a["t"]["ready"], &a["t"]["done"], &a["t"]["total"]), (&json!(true), &json!(4), &json!(4)), "{a}");
    assert_eq!(a["t"]["failed"].as_object().unwrap().keys().collect::<Vec<_>>(), ["nope"], "{a}");
    assert_eq!(a["bad"], json!({"error": "pick preload: meshes wants a list of names"}));
    assert_eq!(a["filter"], json!({"error": "pick preload: filter is linear or nearest"}));
    let hosted = hosted_one(json!([]));
    let own = pick_hosted(&mut files, &hosted["g"], "g", 1.0, &[ask, json!({"pick": [1, 1], "tag": "p"})]);
    assert_eq!((&own["t"]["ready"], own["t"]["failed"].get("nope").is_some(), &own["p"]), (&json!(true), true, &json!([])), "{own}");
}

/// A hosted game's question about its own mesh is answered by its own
/// name (a VRM avatar reads its file this way), not taken for a point.
#[test]
fn a_hosted_game_asks_about_its_own_mesh() {
    let cubes = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/games/cubes");
    let mut files = MeshFiles::of_dir_with_mounts(&cubes, vec![("g".to_string(), cubes.clone())]);
    let hosted = hosted_one(json!([]));
    let asks = [json!({"pick": "mesh", "mesh": "crate", "tag": "c"}), json!({"pick": "mesh", "mesh": "nope", "tag": "n"})];
    let own = pick_hosted(&mut files, &hosted["g"], "g", 1.0, &asks);
    assert!(own["c"].is_object() && own["c"].get("error").is_none(), "{own}");
    assert!(own["n"]["error"].is_string(), "{own}");
}

/// camera3d's `sky` and light3d's `ambient: sky` parse; fog takes the sky
/// when it names no colour.
#[test]
fn camera3d_sky_parses() {
    let parse = |c: Value| {
        let mut t = CubeAndImage;
        let mut b = Builder::new(&mut t);
        b.command(&c).map(|_| (b.scene.camera.sky, b.scene.camera.fog.map(|f| f.sky), b.scene.light.ambient_sky))
    };
    assert_eq!(parse(json!({"camera3d": [0, 0, 5], "sky": false})), Ok((None, None, None)));
    let (sky, fog, _) = parse(json!({"camera3d": [0, 0, 5], "sky": {"top": "white"}, "fog": {}})).unwrap();
    let sky = sky.unwrap();
    assert_eq!((sky.top, sky.image), ([1.0; 3], None));
    assert_eq!(fog, Some(true), "fog with no colour fades into the sky");
    let (_, fog, _) = parse(json!({"camera3d": [0, 0, 5], "sky": {}, "fog": {"color": "red"}})).unwrap();
    assert_eq!(fog, Some(false));
    let (_, fog, _) = parse(json!({"camera3d": [0, 0, 5], "fog": {}})).unwrap();
    assert_eq!(fog, Some(false), "no sky: black fog as before");
    assert_eq!(parse(json!({"light3d": [0, -1, 0], "ambient": "sky"})).unwrap().2, Some(1.0));
    assert_eq!(parse(json!({"light3d": [0, -1, 0], "ambient": {"sky": 0.5}})).unwrap().2, Some(0.5));
    let err = |c: Value| parse(c).unwrap_err();
    assert!(err(json!({"camera3d": [0, 0, 5], "sky": 3})).contains("camera3d sky is"));
    assert!(err(json!({"camera3d": [0, 0, 5], "sky": {"top": "nope"}})).contains("sky top: bad color"));
    assert!(err(json!({"camera3d": [0, 0, 5], "sky": {"turn": "x"}})).contains("sky turn needs degrees"));
    assert!(err(json!({"camera3d": [0, 0, 5], "fog": {"color": "sky"}})).contains("needs a sky"));
    assert!(err(json!({"light3d": [0, -1, 0], "ambient": {"sky": -1}})).contains("light3d ambient is"));
}

/// A mesh drawn in its own image is split by its materials' `alphaMode`:
/// the parts that don't blend are `solid` (drawn with the opaque meshes),
/// runs alike next to each other are one draw, and `parts` keep the mark
/// per part. A draw in another image is left whole, as before.
#[test]
fn mesh_draws_split_by_alpha_mode() {
    use crate::mesh::MeshPart;
    struct Parted(Vec<MeshPart>);
    impl Textures for Parted {
        fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
            Some((2, 4.0, 4.0))
        }
        fn mesh(&mut self, _: &str) -> Result<u32, String> {
            Ok(0)
        }
        fn mesh_parts(&mut self, _: u32) -> Option<std::sync::Arc<[MeshPart]>> {
            Some(self.0.clone().into())
        }
    }
    let part = |name: &str, first, count, blend| MeshPart { name: name.into(), first, count, blend };
    let spans = |t: &mut Parted, cmd: Value| -> Vec<(Option<[u32; 2]>, bool)> {
        let (draws, r) = draws3d(t, json!([{"camera3d": [0, 0, 5]}, cmd]));
        r.unwrap();
        draws.iter().map(|d| (d.range, d.solid)).collect()
    };
    let mut t = Parted(vec![part("Face", 0, 6, false), part("Body", 6, 3, false), part("Hair", 9, 3, true), part("Iris", 12, 3, false)]);
    assert_eq!(spans(&mut t, json!({"mesh": "hero"})), [(Some([0, 9]), true), (Some([9, 3]), false), (Some([12, 3]), true)]);
    assert_eq!(spans(&mut t, json!({"mesh": "hero", "texture": "skin"})), [(None, false)], "another image: whole, as its alpha says");
    let parts = spans(&mut t, json!({"mesh": "hero", "parts": {"Hair": {"color": "red"}}}));
    assert_eq!(parts, [(Some([0, 6]), true), (Some([6, 3]), true), (Some([9, 3]), false), (Some([12, 3]), true)]);
    let mut t = Parted(vec![part("Face", 0, 6, false), part("Hair", 6, 3, false)]);
    assert_eq!(spans(&mut t, json!({"mesh": "hero"})), [(None, true)], "nothing blends: one solid draw");
    let mut t = Parted(vec![part("Glass", 0, 6, true)]);
    assert_eq!(spans(&mut t, json!({"mesh": "hero"})), [(None, false)], "all blend: one draw, as before");
    let mut t = Parted(Vec::new());
    assert_eq!(spans(&mut t, json!({"mesh": "cube"})), [(None, false)], "no materials (OBJ, built-in): as before");
}

/// A mesh's `pose` reaches the posed mesh and `attach` (a sword in a hand
/// turned from code follows it).
#[test]
fn pose_reaches_attach() {
    let mut t = Armed(Vec::new());
    let view = json!([{"mesh": "bot", "pose": {"hand": {"turn": [0, 1, 0]}}, "attach": {"hand": [{"mesh": "sword"}]}}]);
    let (draws, r) = draws3d(&mut t, view);
    r.unwrap();
    assert_eq!(draws[0].mesh, 107, "posed: a pose alone poses the mesh");
    assert_eq!(t.0, ["None true", "pose [(\"hand\", true)]"]);
    let (_, r) = draws3d(&mut t, json!([{"mesh": "bot", "pose": {"hand": 1}}]));
    assert!(r.unwrap_err().contains("mesh pose hand: give {rot turn pos scale}"));
}

/// `retarget`: the other file's clips pose this mesh (scoped as its own
/// name is), it plays none of its own, and a `pose` given goes on top.
#[test]
fn retarget_poses_the_mesh() {
    struct Re(Vec<String>);
    impl Textures for Re {
        fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
            None
        }
        fn mesh(&mut self, _: &str) -> Result<u32, String> {
            Ok(3)
        }
        fn retarget_pose(&mut self, dst: u32, how: &RetargetAsk, layers: &[AnimLayer], looping: bool) -> Result<Vec<BonePose<'static>>, String> {
            self.0.push(format!("{dst} {} {:?} {looping} {:?} {}", how.mesh, layers.iter().map(|l| (l.clip, l.time)).collect::<Vec<_>>(), how.rest, how.turn));
            Ok(vec![BonePose { node: "Hips".into(), rot: Some(crate::mesh::IDENTITY), turn: None, pos: None, scale: None }])
        }
        fn posed_mesh(&mut self, mesh: u32, layers: &[AnimLayer], _: bool, _: &[(&str, f32)], pose: &[BonePose], _: bool) -> Result<u32, String> {
            self.0.push(format!("posed {mesh} {} {:?}", layers.len(), pose.iter().map(|p| p.node.as_ref()).collect::<Vec<_>>()));
            Ok(mesh + 100)
        }
    }
    let mut t = Re(Vec::new());
    let view = json!([{"mesh": "hero", "anim": "Walk", "time": 0.5, "retarget": {"mesh": "moves", "rest": "TPose", "turn": 3}, "pose": {"Head": {"turn": 1}}}]);
    let (draws, r) = draws3d(&mut t, view);
    r.unwrap();
    assert_eq!(draws[0].mesh, 103);
    assert_eq!(t.0, ["3 moves [(\"Walk\", 0.5)] true Some(\"TPose\") 3", "posed 3 0 [\"Hips\", \"Head\"]"]);
    let (_, r) = draws3d(&mut t, json!([{"mesh": "hero", "retarget": "moves"}]));
    assert!(r.unwrap_err().contains("mesh retarget wants {mesh"));
}

/// A posed mesh gets its outline normals only when a shader that draws
/// it, the command's or a part's, reads `smooth-normal`.
#[test]
fn posed_meshes_weld_only_for_smooth_normal_shaders() {
    struct Smoothing(Vec<bool>);
    impl Textures for Smoothing {
        fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
            None
        }
        fn mesh(&mut self, _: &str) -> Result<u32, String> {
            Ok(3)
        }
        fn shader(&mut self, name: &str) -> Option<(u32, Arc<[ShaderParam]>)> {
            let id = match name {
                "hull" => 1,
                "toon" => 2,
                _ => return None,
            };
            Some((id, Vec::new().into()))
        }
        fn shader_reads_smooth(&mut self, id: u32) -> bool {
            id == 1
        }
        fn posed_mesh(&mut self, mesh: u32, _: &[AnimLayer], _: bool, _: &[(&str, f32)], _: &[BonePose], smooth: bool) -> Result<u32, String> {
            self.0.push(smooth);
            Ok(mesh + 100)
        }
    }
    let mut t = Smoothing(Vec::new());
    let bot = |extra: serde_json::Value| {
        let mut c = json!({"mesh": "bot", "anim": "Walk", "time": 0.5});
        c.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        json!([c])
    };
    for (extra, want) in [
        (json!({}), false),
        (json!({"shader": "toon", "params": {}}), false),
        (json!({"shader": "hull", "params": {}}), true),
        (json!({"shader": "nope"}), false),
        (json!({"parts": {"Body": {"shader": "toon"}}}), false),
        (json!({"parts": {"Body": {"shader": "toon"}, "Face": {"shader": "hull"}}}), true),
    ] {
        t.0.clear();
        let _ = draws3d(&mut t, bot(extra.clone()));
        assert_eq!(t.0, [want], "{extra}");
    }
}

/// Meshes named by number: "m1" is mesh 1, and so on.
struct Numbered;
impl Textures for Numbered {
    fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
        None
    }
    fn mesh(&mut self, name: &str) -> Result<u32, String> {
        name.strip_prefix('m').and_then(|n| n.parse().ok()).ok_or(format!("no mesh {name}"))
    }
}

#[test]
fn lod_draws_the_band_the_camera_is_in() {
    let mut t = Numbered;
    // Along -z from a camera at 0: one tree 5 away, one 50, one 150, one 500.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"camera3d": [0, 0, 0], "target": [0, 0, -1], "far": 1000})).unwrap();
    b.command(&json!({"meshes": [0, 0, -5, 0, 0, -50, 0, 0, -150, 0, 0, -500], "mesh": "m1", "lod": [[40, "m2"], [120, "m3"], [300, null]]})).unwrap();
    b.command(&json!({"mesh": "m1", "pos": [0, 0, -50], "lod": [[40, "m2"]]})).unwrap();
    // A band per mesh, each a batch of its own; past 300, nothing.
    assert_eq!(b.scene.draws.iter().map(|d| (d.mesh, d.batch)).collect::<Vec<_>>(),
        [(1, 1), (1, 1), (1, 1), (1, 1), (2, 2), (2, 2), (2, 2), (2, 2), (3, 3), (3, 3), (3, 3), (3, 3), (1, 0), (2, 0)]);
    let cube = DrawInfo { bounds: Some(([-0.5; 3], [0.5; 3])), see_through: false };
    let shown = |s: &Scene3d| {
        let mut v: Vec<(u32, f32)> = s.plan((400, 300), |_| cube).into_iter().map(|(i, m)| (s.draws[i].mesh, -m[14])).collect();
        v.sort_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)));
        v
    };
    assert_eq!(shown(&b.scene), [(1, 5.0), (2, 50.0), (2, 50.0), (3, 150.0)]);
    // The camera moving changes the bands: now 5, 105 and 455 away (and
    // the tree 40 away is behind it).
    b.scene.camera.pos = [0.0, 0.0, -45.0];
    b.scene.camera.target = [0.0, 0.0, -46.0];
    assert_eq!(shown(&b.scene), [(1, 50.0), (1, 50.0), (2, 150.0)]);
    // Without lod, an item draws at any distance in view.
    let mut b = Builder::new(&mut t);
    b.command(&json!({"meshes": [0, 0, -500], "mesh": "m1"})).unwrap();
    assert_eq!(b.scene.draws[0].lod, None);
}

#[test]
fn lod_takes_bands_nearest_first() {
    let err = |c: Value| draws3d(&mut Numbered, json!([c])).1.unwrap_err();
    assert!(err(json!({"mesh": "m1", "lod": [[40, "m2"], [20, "m3"]]})).contains("distances must grow: 20 after 40"));
    assert!(err(json!({"mesh": "m1", "lod": [[0, "m2"]]})).contains("lod is a list of [distance mesh]"));
    assert!(err(json!({"meshes": [0, 0, 0], "mesh": "m1", "lod": [40, "m2"]})).starts_with("meshes lod is a list"));
    assert!(err(json!({"mesh": "m1", "lod": [[40, 2]]})).contains("lod is a list"));
    assert!(err(json!({"mesh": "m1", "lod": []})).contains("1 to 7 bands"));
    assert!(err(json!({"mesh": "m1", "lod": [[40, "nope"]]})).contains("no mesh nope"));
    // nil lod is none.
    let (d, r) = draws3d(&mut Numbered, json!([{"mesh": "m1", "lod": null}]));
    r.unwrap();
    assert_eq!(d.len(), 1);
}

#[test]
fn lod_band_keeps_its_attachments_and_id() {
    let mut t = Armed(Vec::new());
    let mut b = Builder::new(&mut t);
    b.record_ids();
    b.command(&json!({"camera3d": [0, 0, 10]})).unwrap();
    b.command(&json!({"mesh": "bot", "id": "bot", "lod": [[30, "low"]], "attach": {"hand": [{"mesh": "sword"}]}})).unwrap();
    // The bot, its sword (in the bot's band), then the low mesh alone.
    let bands: Vec<(u32, f32)> = b.scene.draws.iter().map(|d| (d.mesh, d.lod.unwrap().far)).collect();
    assert_eq!(bands, [(7, 900.0), (0, 900.0), (0, f32::INFINITY)]);
    assert_eq!(b.id_meshes.len(), 1);
}

/// A viewport's own camera3d keeps the hosted game's sky (an editor's 3D
/// view shows it), unless it brings a sky of its own.
#[test]
fn viewport_camera_keeps_the_games_sky() {
    let hosted = hosted_one(json!([
        {"camera3d": [0, 1, 5], "sky": {"top": [1, 0, 0, 1]}},
        {"mesh": "cube"},
    ]));
    let mut t = Cube;
    let mut b = Builder::new(&mut t);
    b.hosted = hosted;
    b.command(&json!({"viewport": "g", "rect": [0, 0, 400, 200], "camera3d": {"camera3d": [9, 9, 9]}})).unwrap();
    b.command(&json!({"viewport": "g", "rect": [0, 0, 400, 200], "camera3d": {"camera3d": [9, 9, 9], "sky": false}})).unwrap();
    let (a, c) = (&b.clipped[0].camera, &b.clipped[1].camera);
    assert_eq!((a.pos, a.sky.is_some()), ([9.0, 9.0, 9.0], true));
    assert!(c.sky.is_none(), "its own sky: false wins");
}

#[test]
fn lod_band_without_a_rig_draws_still() {
    let mut t = Armed(Vec::new());
    // The bot is posed; its far card has no clips, so it draws as it is.
    let (d, r) = draws3d(&mut t, json!([{"mesh": "bot", "anim": "Walk", "time": 0.5, "pose": {"Head": {"turn": [0, 1, 0]}}, "lod": [[30, "card"]]}]));
    r.unwrap();
    assert_eq!(d.iter().map(|d| d.mesh).collect::<Vec<_>>(), [107, 0]);
    // The command's own mesh is always posed: a mesh with nothing to pose is still an error.
    let (_, r) = draws3d(&mut CubeAndImage, json!([{"mesh": "cube", "anim": "Walk", "lod": [[30, "card"]]}]));
    assert!(r.is_err());
}

/// A hosted view with a post or a group drawn into an image gets a frame of
/// its own, laid out on the game's canvas and drawn over the fitted canvas;
/// a view with neither is drawn in place, as before.
#[test]
fn a_hosted_view_with_posts_or_image_groups_gets_a_frame_of_its_own() {
    let view = json!([
        {"group": [{"rect": [0, 0, 400, 200], "color": "#ff0000"}], "into": "glow"},
        {"sprite": "glow", "x": 0, "y": 0},
        {"post": "bloom"},
    ]);
    let hosted = hosted_one(view);
    let mut t = Cube;
    let mut b = Builder::new(&mut t);
    (b.hosted, b.logical) = (hosted, Some((200, 200)));
    b.command(&json!({"viewport": "g", "rect": [0, 0, 200, 200]})).unwrap();
    // The image group's frame first, then the view's.
    assert_eq!(b.layers.len(), 2);
    let frame = &b.layers[1];
    assert_eq!((frame.logical, frame.posts.len()), (Some((400, 200)), 1));
    assert_eq!(b.layers[0].logical, Some((400, 200)));
    // The game's sprite reads its own image; the name is the game's, not the host's.
    assert!(frame.batches.iter().any(|x| x.texture == LAYER_TEXTURE));
    assert!(b.targets.keys().all(|k| unscope(k) == Some(("g", "glow"))), "{:?}", b.targets.keys());
    // Here the frame lies over the fitted canvas (y 50 to 150), cut by the rect.
    let quad = b.batches.last().unwrap();
    assert_eq!((quad.texture, quad.clip), (LAYER_TEXTURE + 1, Some([0.0, 0.0, 200.0, 200.0])));
    let ys: Vec<f32> = quad.verts.iter().map(|v| v.pos[1]).collect();
    assert_eq!((ys.iter().copied().fold(f32::MAX, f32::min), ys.iter().copied().fold(f32::MIN, f32::max)), (50.0, 150.0));
    drop(b);

    let mut b = Builder::new(&mut t);
    (b.hosted, b.logical) = (hosted_one(json!([{"rect": [0, 0, 400, 200]}])), Some((200, 200)));
    b.command(&json!({"viewport": "g", "rect": [0, 0, 200, 200]})).unwrap();
    assert!(b.layers.is_empty());
}

/// A viewport's `with` draws in the hosted game's scene with the host's
/// names, in place and in a frame of its own (a view with a post).
#[test]
fn viewport_with_draws_in_the_games_scene() {
    #[derive(Default)]
    struct Names(Vec<String>);
    impl Textures for Names {
        fn sprite(&mut self, _: &str) -> Option<(u32, f32, f32)> {
            None
        }
        fn mesh(&mut self, name: &str) -> Result<u32, String> {
            self.0.push(name.to_string());
            Ok(1)
        }
    }
    let own = format!("{}hero", scope_prefix("g"));
    let port = json!({"viewport": "g", "rect": [0, 0, 400, 200], "camera3d": [0, 0, 7], "with": [{"mesh": "word"}, {"mesh": "g:hero"}]});
    let scene = json!([{"camera3d": [0, 0, 5]}, {"mesh": "hero"}, {"rect": [0, 0, 9, 9]}]);
    for post in [false, true] {
        let mut view = scene.clone();
        if post {
            view.as_array_mut().unwrap().push(json!({"post": "bloom"}));
        }
        let mut t = Names::default();
        let mut b = Builder::new(&mut t);
        b.hosted = hosted_one(view);
        b.logical = Some((400, 200));
        b.command(&port).unwrap();
        let scenes = if post { &b.layers[0].scenes3d } else { &b.clipped };
        let drawn: Vec<_> = scenes.iter().filter(|s| !s.draws.is_empty()).map(|s| (s.camera.pos, s.draws.len())).collect();
        assert_eq!(drawn, [([0.0, 0.0, 7.0], 3)], "post {post}");
        let after = b.command(&json!({"mesh": "mine"}));
        assert!(after.is_ok());
        drop(b);
        assert_eq!(t.0, [own.clone(), "word".into(), own.clone(), "mine".into()], "post {post}");
    }
}

/// `between` draws a moment between the last two updates; right after a cut
/// there is no pair and the last picture shows.
#[test]
fn viewport_between_moves_what_it_draws() {
    let at = |before: Option<Value>, k: Value| {
        let mut game = (*hosted_one(json!([{"rect": [100, 0, 10, 10]}]))["g"]).clone();
        game.before = before.map(|b| std::sync::Arc::new(b.as_array().unwrap().clone()));
        let mut t = Cube;
        let mut b = Builder::new(&mut t);
        b.hosted = Hosted::from([("g".to_string(), std::sync::Arc::new(game))]);
        b.command(&json!({"viewport": "g", "rect": [0, 0, 400, 200], "between": k})).unwrap();
        // The background's six corners, then the rect's.
        b.batches.iter().flat_map(|b| &b.verts).skip(6).map(|v| v.pos[0]).fold(f32::MAX, f32::min)
    };
    let before = || Some(json!([{"rect": [0, 0, 10, 10]}]));
    assert_eq!(at(before(), json!(0.25)), 25.0);
    assert_eq!(at(before(), json!(1)), 100.0);
    assert_eq!(at(before(), Value::Null), 100.0);
    assert_eq!(at(None, json!(0.25)), 100.0);
}
