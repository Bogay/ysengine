//! The renderer's 3D tests: meshes, lights, shadows, 3D shaders.

use super::*;

#[test]
fn render_to_image_at_draws_bigger() {
    let dir = std::env::temp_dir().join(format!("gay-engine-scaled-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    // A 4 x 2 canvas at 3x: a 1 px wide bar covers 3 image pixels, in any scaling mode.
    let view = serde_json::json!([{"rect": [1, 0, 1, 2], "color": [1, 0, 0, 1]}]);
    for scaling in [Scaling::Fit, Scaling::Integer] {
        gpu.scaling = scaling;
        let img = gpu.render_to_image_at((4, 2), (12, 6), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        assert_eq!(img.dimensions(), (12, 6));
        let row: Vec<u8> = (0..12).map(|x| img.get_pixel(x, 3).0[0]).collect();
        assert_eq!(row, [0, 0, 0, 255, 255, 255, 0, 0, 0, 0, 0, 0], "{scaling:?}");
        assert_eq!(gpu.scaling, scaling, "the scaling mode is put back");
    }
    // A size the canvas doesn't fit by a whole number fills the image all the same.
    gpu.scaling = Scaling::Integer;
    let full = serde_json::json!([{"rect": [0, 0, 4, 2], "color": [0, 1, 0, 1]}]);
    let img = gpu.render_to_image_at((4, 2), (6, 3), [0.0, 0.0, 0.0, 1.0], full.as_array().unwrap(), None).unwrap();
    assert!(img.pixels().all(|p| p.0 == [0, 255, 0, 255]));
    // Too big for the GPU's texture or read-back limit: an error, not a panic.
    let side = gpu.device.limits().max_texture_dimension_2d;
    assert!(gpu.render_to_image_at((4, 2), (side, side), [0.0; 4], full.as_array().unwrap(), None).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn meshes_depth_and_layers() {
    let dir = std::env::temp_dir().join(format!("gay-engine-3d-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("quad.obj"), "v -1 -1 0\nv 1 -1 0\nv 1 1 0\nv -1 1 0\nf 1 2 3 4\n").unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let view = serde_json::json!([
        {"rect": [0, 0, 32, 32], "color": [1, 0, 0, 1]},
        {"camera3d": [0, 0, 5], "target": [0, 0, 0]},
        // Near and small first, far and big second: depth, not order, decides.
        {"mesh": "cube", "color": [0, 1, 0, 1], "unlit": true},
        {"mesh": "cube", "pos": [0, 0, -3], "scale": 3, "color": [0, 0, 1, 1], "unlit": true},
        {"mesh": "quad", "pos": [0, 0, -20], "scale": 100, "color": [1, 1, 0, 1], "unlit": true},
        {"mesh": "nope"},
        {"rect": [0, 0, 4, 4], "color": [1, 1, 1, 1]}
    ]);
    let img = gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    assert_eq!(img.get_pixel(16, 16).0, [0, 255, 0, 255], "near cube in front");
    assert_eq!(img.get_pixel(21, 16).0, [0, 0, 255, 255], "far cube around it");
    assert_eq!(img.get_pixel(28, 28).0, [255, 255, 0, 255], "OBJ quad behind both");
    assert_eq!(img.get_pixel(1, 1).0, [255, 255, 255, 255], "2D after 3D is a HUD");
    let mut b = draw::Builder::new(&mut gpu);
    let e = b.command(&serde_json::json!({"mesh": "nope"})).unwrap_err();
    assert!(e.contains("nope.glb"), "{e}");
    // Without the quad, the 2D drawn before the scene shows behind it.
    let view = serde_json::json!([
        {"rect": [0, 0, 32, 32], "color": [1, 0, 0, 1]},
        {"camera3d": [0, 0, 5]},
        {"mesh": "cube", "pos": [0, 0, 0], "unlit": true, "color": [0, 1, 0, 1]},
        {"light3d": [0, 0, -1], "ambient": "black"},
        {"mesh": "plane", "pos": [0, 0, 1], "scale": 2, "rot": [1.5707964, 0, 0], "color": [1, 1, 1, 1]}
    ]);
    let img = gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    assert_eq!(img.get_pixel(1, 1).0, [255, 0, 0, 255]);
    // A plane turned to face the camera, lit head on by the sun: full white.
    assert_eq!(img.get_pixel(16, 16).0, [255, 255, 255, 255]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn made_meshes_draw_by_name_and_replace() {
    let dir = std::env::temp_dir().join(format!("gay-engine-made-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    // A triangle in the XY plane facing the camera, left of the middle, no normals.
    let tri = |x: f32| {
        serde_json::json!({"mesh-make": "tri", "positions": [x, -1, 0, x + 3.0, -1, 0, x, 2, 0], "indices": [0, 1, 2]})
    };
    let draw = |gpu: &mut Gpu| {
        let view = serde_json::json!([
            {"camera3d": [0, 0, 5], "target": [0, 0, 0]},
            {"mesh": "tri", "color": [0, 1, 0, 1], "unlit": true}
        ]);
        gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
    };
    // Before it is made, the name is no mesh (and that is remembered).
    let _ = draw(&mut gpu);
    gpu.mesh_effect(&tri(-3.0));
    let id = gpu.mesh("tri").unwrap();
    assert_eq!(gpu.mesh_bounds(id), Some(([-3.0, -1.0, 0.0], [0.0, 2.0, 0.0])));
    let img = draw(&mut gpu);
    assert_eq!(img.get_pixel(10, 16).0, [0, 255, 0, 255], "the made mesh shows");
    assert_eq!(img.get_pixel(28, 16).0, [0, 0, 0, 255], "and only where it is");
    // The same name again replaces it, in the same slot.
    gpu.mesh_effect(&tri(0.0));
    assert_eq!(gpu.mesh("tri").unwrap(), id);
    assert_eq!(gpu.meshes.len(), 1, "no new slot");
    let img = draw(&mut gpu);
    assert_eq!(img.get_pixel(10, 16).0, [0, 0, 0, 255], "the old triangle is gone");
    assert_eq!(img.get_pixel(22, 16).0, [0, 255, 0, 255], "the new one shows");
    // A file change elsewhere (or a reload of another asset) keeps it.
    gpu.invalidate_assets(&["assets/other".to_string()]);
    assert_eq!(gpu.mesh("tri").unwrap(), id);
    // So does a code reload (which forgets every asset), and it still draws.
    gpu.reload_assets();
    let id = gpu.mesh("tri").unwrap();
    assert_eq!(draw(&mut gpu).get_pixel(22, 16).0, [0, 255, 0, 255], "kept over a reload");
    // Bad data changes nothing; free removes it.
    gpu.mesh_effect(&serde_json::json!({"mesh-make": "tri", "positions": [0, 0, 0], "indices": [0, 0, 5]}));
    assert_eq!(gpu.mesh("tri").unwrap(), id);
    gpu.mesh_effect(&serde_json::json!({"mesh-free": "tri"}));
    assert!(gpu.mesh("tri").is_err());
    gpu.mesh_effect(&tri(0.0));
    assert_eq!(gpu.mesh("tri").unwrap(), id, "a freed slot is reused");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn animated_meshes_pose_per_frame_and_reuse_slots() {
    use draw::{AnimLayer, Textures};
    let dir = std::env::temp_dir().join(format!("gay-engine-rig-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("arm.glb"), crate::mesh::rig::rigged()).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    // The triangle (0 0) (1 0) (0 2) bends at y 1 to (0 0) (1 0) (-1 1):
    // only then is any of it left of x 0, the middle of the image.
    let draw = |gpu: &mut Gpu, arm: serde_json::Value| {
        let view = serde_json::json!([{"camera3d": [0, 0.5, 6], "target": [0, 0.5, 0]}, arm]);
        let img = gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        (0..16).flat_map(|x| (0..32).map(move |y| (x, y))).filter(|&(x, y)| img.get_pixel(x, y).0[1] > 0).count()
    };
    let arm = |time: f32, looping: bool| serde_json::json!({"mesh": "arm", "color": [0, 1, 0, 1], "unlit": true, "anim": "bend", "time": time, "loop": looping});
    assert_eq!(draw(&mut gpu, serde_json::json!({"mesh": "arm", "color": [0, 1, 0, 1], "unlit": true})), 0, "at rest");
    assert!(draw(&mut gpu, arm(0.9, true)) > 0, "bent");
    // Times wrap: 3 s into the 1 s clip is its start, the rest pose,
    // unless it doesn't loop: then it stays at the end.
    assert_eq!(draw(&mut gpu, arm(3.0, true)), 0, "wrapped");
    assert!(draw(&mut gpu, arm(3.0, false)) > 0, "held at the end");
    let id = gpu.mesh("arm").unwrap();
    let bent = [AnimLayer { clip: "bend", time: 1.0, weight: 1.0, looping: None }];
    let a = gpu.posed_mesh(id, &bent, false, &[], &[], true).unwrap();
    assert_eq!(gpu.mesh_bounds(a).map(|(lo, hi)| (lo.map(f32::round), hi.map(f32::round))), Some(([-1.0, 0.0, 0.0], [1.0, 1.0, 0.0])));
    // The same pose in the same frame is the same mesh; another is a new slot.
    assert_eq!(gpu.posed_mesh(id, &bent, false, &[], &[], true).unwrap(), a);
    let half = [AnimLayer { clip: "bend", time: 0.5, weight: 1.0, looping: None }];
    let b = gpu.posed_mesh(id, &half, true, &[], &[], true).unwrap();
    assert_ne!(a, b);
    let slots = gpu.meshes.len();
    // Next frame a new pose takes a slot in place; nothing grows.
    gpu.end_posed_frame();
    let c = gpu.posed_mesh(id, &[AnimLayer { clip: "bend", time: 0.25, weight: 1.0, looping: None }], true, &[], &[], true).unwrap();
    assert!(c == a || c == b);
    assert_eq!(gpu.meshes.len(), slots);
    // Blends and clamped (not looping) times.
    assert!(gpu.posed_mesh(id, &[AnimLayer { clip: "bend", time: 9.0, weight: 1.0, looping: None }, AnimLayer { clip: "lift", time: 2.0, weight: 1.0, looping: None }], false, &[], &[], true).is_ok());
    // A clip's own loop wins over the command's: held at the end it is
    // the pose of `bend` at 1 s; wrapped, 9 s is 0 s, the rest pose.
    let held = gpu.posed_mesh(id, &[AnimLayer { clip: "bend", time: 9.0, weight: 1.0, looping: Some(false) }], true, &[], &[], true).unwrap();
    let end = gpu.posed_mesh(id, &[AnimLayer { clip: "bend", time: 1.0, weight: 1.0, looping: None }], false, &[], &[], true).unwrap();
    assert_eq!(gpu.meshes[held as usize].bounds, gpu.meshes[end as usize].bounds);
    // Posed without outline normals, then drawn by a shader that reads
    // them: the same slot is posed again with them, and kept so after.
    gpu.end_posed_frame();
    gpu.end_posed_frame();
    let quarter = [AnimLayer { clip: "bend", time: 0.75, weight: 1.0, looping: None }];
    let plain = gpu.posed_mesh(id, &quarter, true, &[], &[], false).unwrap();
    assert!(gpu.posed.iter().any(|p| p.id == plain && !p.smooth));
    assert_eq!(gpu.posed_mesh(id, &quarter, true, &[], &[], true).unwrap(), plain);
    assert!(gpu.posed.iter().any(|p| p.id == plain && p.smooth));
    assert_eq!(gpu.posed_mesh(id, &quarter, true, &[], &[], false).unwrap(), plain);
    assert!(gpu.posed.iter().any(|p| p.id == plain && p.smooth), "a welded pose serves a plain draw");
    // The next frame poses with them at once, though the plain draw comes first.
    gpu.end_posed_frame();
    let next = gpu.posed_mesh(id, &half, true, &[], &[], false).unwrap();
    assert!(gpu.posed.iter().any(|p| p.id == next && p.smooth));
    let e = gpu.posed_mesh(id, &[AnimLayer { clip: "wave", time: 0.0, weight: 1.0, looping: None }], true, &[], &[], true).unwrap_err();
    assert_eq!(e, "anim: no clip \"wave\" (the mesh has bend, lift)");
    // A changed file keeps its id; its old poses are not served again.
    gpu.posed_mesh(id, &bent, false, &[], &[], true).unwrap();
    gpu.invalidate_assets(&["assets/arm.glb".into()]);
    assert_eq!(gpu.mesh("arm").unwrap(), id);
    assert!(gpu.posed.iter().all(|p| p.base.is_none()), "poses of the old file forgotten");
    let again = gpu.posed_mesh(id, &bent, false, &[], &[], true).unwrap();
    assert!(gpu.meshes[again as usize].count > 0);
    let cube = gpu.mesh("cube").unwrap();
    assert!(gpu.posed_mesh(cube, &bent, true, &[], &[], true).unwrap_err().contains("no animations"));
    // A pose from code is part of what a posed copy is: the same pose is
    // the same copy, another is another, and turning joint 1 a quarter at
    // rest makes the bend clip's end.
    let turn = |z: f32| vec![draw::BonePose { node: "node-1".into(), rot: Some(crate::mesh::euler_matrix([0.0, 0.0, z])), turn: None, pos: None, scale: None }];
    let by_code = gpu.posed_mesh(id, &[], true, &[], &turn(std::f32::consts::FRAC_PI_2), true).unwrap();
    assert_eq!(gpu.posed_mesh(id, &[], true, &[], &turn(std::f32::consts::FRAC_PI_2), true).unwrap(), by_code);
    assert_ne!(gpu.posed_mesh(id, &[], true, &[], &turn(0.3), true).unwrap(), by_code);
    let b = gpu.meshes[by_code as usize].bounds;
    assert_eq!((b.0.map(f32::round), b.1.map(f32::round)), ([-1.0, 0.0, 0.0], [1.0, 1.0, 0.0]), "as the bent pose above");
    let ask = |extra: serde_json::Value| {
        let mut a = serde_json::json!({"pick": "mesh", "mesh": "arm"});
        a.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        a
    };
    let nodes = ["node-0", "node-1", "node-2"];
    assert_eq!(gpu.mesh_info(&ask(serde_json::json!({}))).unwrap(), serde_json::json!({"anims": {"bend": 1.0, "lift": 2.0}, "bounds": [[0.0, 0.0, 0.0], [1.0, 2.0, 0.0]], "nodes": nodes, "morphs": []}));
    // Joints at a pose: lifted at 2 s, joint 1 is 3 up.
    let j = gpu.mesh_info(&ask(serde_json::json!({"joints": ["node-1"], "anim": "lift", "time": 2.0, "loop": false}))).unwrap();
    assert_eq!(j["joints"]["node-1"].as_array().unwrap()[12..15], [serde_json::json!(0.0), serde_json::json!(3.0), serde_json::json!(0.0)]);
    let e = gpu.mesh_info(&ask(serde_json::json!({"joints": ["hand"]}))).unwrap_err();
    assert!(e.contains("no node \"hand\" (nodes: node-0, node-1, node-2)"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn morph_targets_pose_by_name_and_clip() {
    use draw::{AnimLayer, Textures};
    let dir = std::env::temp_dir().join(format!("gay-engine-morph-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("face.glb"), crate::mesh::rig::morphed()).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let id = gpu.mesh("face").unwrap();
    // Corner 0 moves along z with the weight: the bounds' far z is it.
    let far = |gpu: &mut Gpu, m: u32| gpu.mesh_bounds(m).unwrap().1[2];
    assert_eq!(far(&mut gpu, id), 0.5, "the file's default weight");
    let full = gpu.posed_mesh(id, &[], true, &[("Up", 1.0)], &[], true).unwrap();
    assert_eq!(far(&mut gpu, full), 1.0);
    assert_eq!(gpu.posed_mesh(id, &[], true, &[("Up", 1.0)], &[], true).unwrap(), full, "the same weights, the same posed copy");
    let rise = [AnimLayer { clip: "rise", time: 0.25, weight: 1.0, looping: None }];
    let r = gpu.posed_mesh(id, &rise, true, &[], &[], true).unwrap();
    assert_eq!(far(&mut gpu, r), 0.25, "the clip's weights");
    assert!(gpu.posed_mesh(id, &[], true, &[("Smile", 1.0)], &[], true).unwrap_err().contains("no target \"Smile\" (the mesh has Up)"));
    let cube = gpu.mesh("cube").unwrap();
    assert_eq!(gpu.posed_mesh(cube, &[], true, &[("Up", 1.0)], &[], true).unwrap_err(), "morph: this mesh has no morph targets");
    let info = gpu.mesh_info(&serde_json::json!({"pick": "mesh", "mesh": "face"})).unwrap();
    assert_eq!(info["morphs"], serde_json::json!(["Up"]));
    assert_eq!(info["anims"], serde_json::json!({"rise": 1.0}));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn textured_meshes_and_billboards() {
    let dir = std::env::temp_dir().join(format!("gay-engine-tex3d-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // 2x2: red and blue on top, clear below.
    let mut img = image::RgbaImage::new(2, 2);
    img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
    img.put_pixel(1, 0, image::Rgba([0, 0, 255, 255]));
    img.save(dir.join("rb.png")).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let (red, blue, black) = ([255, 0, 0, 255], [0, 0, 255, 255], [0, 0, 0, 255]);
    let shoot = |gpu: &mut Gpu, view: serde_json::Value| gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    // A made quad with uvs over the whole image: the top half shows it.
    gpu.mesh_effect(&serde_json::json!({
        "mesh-make": "q", "positions": [-1, -1, 0, 1, -1, 0, 1, 1, 0, -1, 1, 0],
        "uvs": [0, 1, 1, 1, 1, 0, 0, 0], "indices": [0, 1, 2, 0, 2, 3]
    }));
    let img = {
        let view = serde_json::json!([{"camera3d": [0, 0, 5]}, {"mesh": "q", "texture": "rb", "unlit": true}]);
        gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
    };
    assert_eq!(img.get_pixel(12, 12).0, red, "top left");
    assert_eq!(img.get_pixel(19, 12).0, blue, "top right");
    assert_eq!(img.get_pixel(12, 20).0, black, "clear texels show the background");
    // Without a texture the mesh keeps its colour.
    let view = serde_json::json!([{"camera3d": [0, 0, 5]}, {"mesh": "q", "color": [0, 1, 0, 1], "unlit": true}]);
    let img = gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    assert_eq!(img.get_pixel(12, 20).0, [0, 255, 0, 255]);
    // A billboard 2 x 2 at the origin, seen head on and from the side.
    for cam in [[0, 0, 5], [5, 0, 5]] {
        let view = serde_json::json!([{"camera3d": cam, "target": [0, 0, 0]}, {"billboard": "rb", "pos": [0, 0, 0], "w": 2, "unlit": true}]);
        let img = gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        let count = |c: [u8; 4]| img.pixels().filter(|p| p.0 == c).count();
        let dist = if cam[0] == 0 { 5.0 } else { 50f32.sqrt() };
        let side = (2.0 / (dist * 30f32.to_radians().tan() * 2.0) * 32.0) / 2.0;
        let want = (side * side) as usize;
        assert!(count(red) + 12 >= want && count(blue) + 12 >= want, "camera {cam:?}: {} red {} blue, want about {want}", count(red), count(blue));
        assert!(count(red) < want * 2, "camera {cam:?}: not stretched");
    }
    // Behind a cube it is hidden; in front of it, it is not. A locked one stays upright.
    let wall = |z: f32| serde_json::json!([
        {"camera3d": [0, 0, 8]},
        {"billboard": "rb", "pos": [0, 0, z], "w": 2, "unlit": true},
        {"mesh": "cube", "scale": 3, "color": [0, 1, 0, 1], "unlit": true}
    ]);
    assert_eq!(shoot(&mut gpu, wall(-3.0)).get_pixel(13, 13).0, [0, 255, 0, 255], "behind the cube");
    assert_eq!(shoot(&mut gpu, wall(3.0)).get_pixel(13, 13).0, red, "in front of the cube");
    let tilted = serde_json::json!([
        {"camera3d": [0, 8, 8], "target": [0, 0, 0]},
        {"billboard": "rb", "pos": [0, 0, 0], "w": 2, "lock": "y", "pivot": [0.5, 1], "unlit": true}
    ]);
    let img = shoot(&mut gpu, tilted);
    // Standing on the origin, so it rises above the middle, not below.
    assert!(img.get_pixel(16, 17).0 == black || img.get_pixel(16, 22).0 == black);
    let mut b = draw::Builder::new(&mut gpu);
    assert!(b.command(&serde_json::json!({"billboard": "rb", "lock": "x"})).unwrap_err().contains("lock"));
    assert!(b.command(&serde_json::json!({"mesh": "cube", "texture": "nope"})).unwrap_err().contains("nope.png"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `repeat` wraps a mesh's uvs outside 0..1 around the image (without
/// it they take the edge pixels), along the axes named; `offset` (image
/// pixels) moves the image across the mesh, for billboards too.
#[test]
fn mesh_texture_repeat_and_offset() {
    let dir = std::env::temp_dir().join(format!("gay-engine-repeat3d-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // 2x1: red then blue.
    let mut img = image::RgbaImage::new(2, 1);
    img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
    img.put_pixel(1, 0, image::Rgba([0, 0, 255, 255]));
    img.save(dir.join("rb.png")).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let (r, b) = ([255, 0, 0, 255], [0, 0, 255, 255]);
    // A quad whose u runs 0..2 left to right (v 0..1).
    gpu.mesh_effect(&serde_json::json!({
        "mesh-make": "q", "positions": [-1, -1, 0, 1, -1, 0, 1, 1, 0, -1, 1, 0],
        "uvs": [0, 1, 2, 1, 2, 0, 0, 0], "indices": [0, 1, 2, 0, 2, 3]
    }));
    // Its four quarters across the middle row (the quad is about 22 px wide).
    let row = |gpu: &mut Gpu, extra: serde_json::Value| {
        let mut mesh = serde_json::json!({"mesh": "q", "texture": "rb", "unlit": true});
        mesh.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let view = serde_json::json!([{"camera3d": [0, 0, 2.5]}, mesh]);
        let img = gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        [7, 13, 18, 24].map(|x| img.get_pixel(x, 16).0)
    };
    assert_eq!(row(&mut gpu, serde_json::json!({})), [r, b, b, b], "clamped: the edge pixel");
    assert_eq!(row(&mut gpu, serde_json::json!({"repeat": true})), [r, b, r, b], "tiled twice");
    assert_eq!(row(&mut gpu, serde_json::json!({"repeat": "x"})), [r, b, r, b]);
    assert_eq!(row(&mut gpu, serde_json::json!({"repeat": "y"})), [r, b, b, b], "only v repeats");
    assert_eq!(row(&mut gpu, serde_json::json!({"repeat": true, "offset": [1, 0]})), [b, r, b, r], "scrolled one pixel");
    assert_eq!(row(&mut gpu, serde_json::json!({"repeat": true, "offset": [-3, 0]})), [b, r, b, r], "wrapping either way");
    assert_eq!(row(&mut gpu, serde_json::json!({"repeat": true, "filter": "linear"}))[0][0] > 128, true, "smooth and tiled");
    // A billboard (uvs 0..1) scrolled half its width: blue then red when
    // it repeats, blue then the edge (blue) when it doesn't.
    let board = |gpu: &mut Gpu, repeat: bool| {
        let view = serde_json::json!([{"camera3d": [0, 0, 5]}, {"billboard": "rb", "w": 2, "h": 2, "offset": [1, 0], "repeat": repeat, "unlit": true}]);
        let img = gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        [12, 19].map(|x| img.get_pixel(x, 16).0)
    };
    assert_eq!(board(&mut gpu, true), [b, r]);
    assert_eq!(board(&mut gpu, false), [b, b]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `one.gltf`, a quad over x -2..0 whose image is red on the left and green on
/// the right, and `two.gltf`, the same with an untextured blue one over x 0..2.
fn write_quads(dir: &std::path::Path) {
    std::fs::create_dir_all(dir).unwrap();
    let mut img = image::RgbaImage::new(2, 1);
    img.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
    img.put_pixel(1, 0, image::Rgba([0, 255, 0, 255]));
    img.save(dir.join("rg.png")).unwrap();
    // Two quads facing +z: A over x -2..0 (u 0..1 left to right), B over x 0..2.
    let mut bin = Vec::new();
    for x0 in [-2.0f32, 0.0] {
        for [x, y] in [[0.0, -1.0], [2.0, -1.0], [2.0, 1.0], [0.0, 1.0]] {
            bin.extend([x0 + x, y, 0.0].iter().flat_map(|f| f.to_le_bytes()));
        }
    }
    for uv in [[0.0f32, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]] {
        bin.extend(uv.iter().flat_map(|f| f.to_le_bytes()));
    }
    for i in [0u16, 1, 2, 0, 2, 3] {
        bin.extend(i.to_le_bytes());
    }
    std::fs::write(dir.join("quads.bin"), &bin).unwrap();
    let prim = |pos: u32, mat: u32| serde_json::json!({"attributes": {"POSITION": pos, "TEXCOORD_0": 2}, "indices": 3, "material": mat});
    let gltf = |prims: Vec<serde_json::Value>| {
        serde_json::json!({
            "asset": {"version": "2.0"},
            "meshes": [{"primitives": prims}],
            "materials": [
                {"pbrMetallicRoughness": {"baseColorTexture": {"index": 0}}},
                {"pbrMetallicRoughness": {"baseColorFactor": [0, 0, 1, 1]}}
            ],
            "textures": [{"source": 0}],
            "images": [{"uri": "rg.png"}],
            "buffers": [{"uri": "quads.bin", "byteLength": bin.len()}],
            "bufferViews": [
                {"buffer": 0, "byteLength": 48},
                {"buffer": 0, "byteOffset": 48, "byteLength": 48},
                {"buffer": 0, "byteOffset": 96, "byteLength": 32},
                {"buffer": 0, "byteOffset": 128, "byteLength": 12}
            ],
            "accessors": [
                {"bufferView": 0, "componentType": 5126, "count": 4, "type": "VEC3"},
                {"bufferView": 1, "componentType": 5126, "count": 4, "type": "VEC3"},
                {"bufferView": 2, "componentType": 5126, "count": 4, "type": "VEC2"},
                {"bufferView": 3, "componentType": 5123, "count": 6, "type": "SCALAR"}
            ]
        })
    };
    std::fs::write(dir.join("one.gltf"), gltf(vec![prim(0, 0)]).to_string()).unwrap();
    std::fs::write(dir.join("two.gltf"), gltf(vec![prim(0, 0), prim(1, 1)]).to_string()).unwrap();
}

/// A glTF file's base colour texture draws on its mesh with no `texture` named:
/// alone with its own uvs, or in an atlas beside an untextured part, which keeps
/// its base colour. `texture: false` leaves the colours only.
#[test]
fn gltf_textures_draw_on_their_mesh() {
    let dir = std::env::temp_dir().join(format!("gay-engine-gltf-tex-{}", std::process::id()));
    write_quads(&dir);
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    // From z 5 (fov 60, 64 x 32): x -1.5 is about pixel 24, -0.5 pixel 29, 1 pixel 37.
    let shoot = |gpu: &mut Gpu, mesh: &str, extra: serde_json::Value| {
        // Nearest: a 2-pixel image drawn smooth blends its two halves (and wraps).
        let mut m = serde_json::json!({"mesh": mesh, "unlit": true, "filter": "nearest"});
        m.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let view = serde_json::json!([{"camera3d": [0, 0, 5], "target": [0, 0, 0]}, m]);
        gpu.render_to_image((64, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
    };
    let near = |p: image::Rgba<u8>, c: [u8; 3]| (0..3).all(|k| p.0[k].abs_diff(c[k]) < 40);
    let one = shoot(&mut gpu, "one", serde_json::json!({}));
    assert!(near(*one.get_pixel(24, 16), [255, 0, 0]), "left of the image: {:?}", one.get_pixel(24, 16));
    assert!(near(*one.get_pixel(29, 16), [0, 255, 0]), "right of it: {:?}", one.get_pixel(29, 16));
    let two = shoot(&mut gpu, "two", serde_json::json!({}));
    assert!(near(*two.get_pixel(24, 16), [255, 0, 0]), "atlas, left: {:?}", two.get_pixel(24, 16));
    assert!(near(*two.get_pixel(29, 16), [0, 255, 0]), "atlas, right: {:?}", two.get_pixel(29, 16));
    assert!(near(*two.get_pixel(37, 16), [0, 0, 255]), "the untextured part keeps its colour: {:?}", two.get_pixel(37, 16));
    let bare = shoot(&mut gpu, "two", serde_json::json!({"texture": false}));
    assert!(near(*bare.get_pixel(24, 16), [255, 255, 255]), "texture false: {:?}", bare.get_pixel(24, 16));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `preload` pick loads files before a view draws them: all at once
/// headless, on a thread in a live window. `mesh-free` then takes the
/// buffers and the file's own image back, and the name can load again.
#[test]
fn preload_and_free_mesh_files() {
    let dir = std::env::temp_dir().join(format!("gay-engine-preload-{}", std::process::id()));
    write_quads(&dir);
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let ask = [serde_json::json!({"pick": "preload", "tag": "t", "meshes": ["one", "two", "nope"], "images": ["rg", "gone"]})];
    let none: [serde_json::Value; 0] = [];
    let preload = |gpu: &mut Gpu| gpu.pick(&none, (64, 32), &ask)["t"].clone();
    let loaded = |gpu: &Gpu, name: &str| match gpu.mesh_names.get(name) {
        Some(Ok(id)) => gpu.meshes[*id as usize].buffers.is_some(),
        _ => false,
    };
    let check = |a: &serde_json::Value| {
        assert_eq!((&a["ready"], &a["done"], &a["total"]), (&serde_json::json!(true), &serde_json::json!(5), &serde_json::json!(5)), "{a}");
        assert_eq!(a["failed"].as_object().unwrap().len(), 2, "{a}");
        assert!(a["failed"]["nope"].as_str().unwrap().contains("no mesh") && a["failed"]["gone"].as_str().unwrap().contains("gone.png"), "{a}");
    };
    // Headless: one ask loads everything, the mesh's image and its smooth copy too.
    check(&preload(&mut gpu));
    assert!(loaded(&gpu, "one") && loaded(&gpu, "two"));
    let image = gpu.by_name["one#texture"].unwrap();
    assert!(matches!(gpu.textures[image as usize].smooth, Some(Some(_))), "drawn smoothly without more work");
    // Freed: the buffers, the image and its CPU copy are gone; drawing it loads it again.
    let (meshes, textures) = (gpu.meshes.len(), gpu.textures.len());
    gpu.mesh_effect(&serde_json::json!({"mesh-free": "one"}));
    assert!(!loaded(&gpu, "one") && !gpu.by_name.contains_key("one#texture") && !gpu.net_images.contains_key("one#texture"));
    assert_eq!(gpu.textures[image as usize].w, 1.0, "a stand-in in the image's slot");
    for _ in 0..3 {
        check(&preload(&mut gpu));
        gpu.mesh_effect(&serde_json::json!({"mesh-free": "one"}));
    }
    let view = serde_json::json!([{"camera3d": [0, 0, 5], "target": [0, 0, 0]}, {"mesh": "one", "unlit": true, "filter": "nearest"}]);
    let img = gpu.render_to_image((64, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    assert!(img.get_pixel(24, 16).0[0] > 200, "{:?}", img.get_pixel(24, 16));
    assert_eq!((gpu.meshes.len(), gpu.textures.len()), (meshes, textures), "the slots are used again");
    // A live window: the first ask answers before the files are read.
    gpu.clear_assets();
    gpu.load_in_background();
    let first = preload(&mut gpu);
    assert_eq!((&first["ready"], &first["total"]), (&serde_json::json!(false), &serde_json::json!(5)), "{first}");
    // Freed while it is read: what the thread brings is dropped, and the next ask reads it again.
    gpu.free_mesh("two");
    let start = std::time::Instant::now();
    let last = loop {
        let a = preload(&mut gpu);
        if a["ready"] == true {
            break a;
        }
        assert!(start.elapsed().as_secs() < 30, "never ready: {a}");
        std::thread::sleep(std::time::Duration::from_millis(1));
    };
    check(&last);
    assert!(loaded(&gpu, "one") && loaded(&gpu, "two"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `shadows: true` on the sun: a box over a floor darkens the floor where the sun
/// can't reach it, and nowhere else; an unlit box casts nothing; off, the floor is
/// lit all over, as before.
#[test]
fn sun_shadows_fall_on_what_is_behind() {
    let dir = std::env::temp_dir().join(format!("gay-engine-shadows-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    // From straight above (about 5.8 units either side of the middle), the sun slanting
    // down toward +x, so the box at height 2 shadows the floor 2 units to its right
    // (about pixel 22).
    let shoot = |gpu: &mut Gpu, shadows: bool, unlit: bool| {
        let view = serde_json::json!([
            {"camera3d": [0, 10, 0], "target": [0, 0, 0], "up": [0, 0, -1]},
            {"light3d": [1, -1, 0], "color": "white", "ambient": "black", "shadows": shadows},
            {"mesh": "plane", "scale": 20, "color": "white"},
            {"mesh": "cube", "pos": [0, 2, 0], "scale": 1.2, "color": "red", "unlit": unlit},
        ]);
        gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
    };
    let lit = shoot(&mut gpu, false, false);
    let shade = shoot(&mut gpu, true, false);
    let (under, off) = (shade.get_pixel(22, 16).0, shade.get_pixel(8, 16).0);
    assert!(lit.get_pixel(22, 16).0[0] > 150, "no shadows: lit all over");
    assert!(under[0] < 20, "in the box's shadow: {under:?}");
    assert_eq!(off, lit.get_pixel(8, 16).0, "out of it, as without shadows");
    assert!(shade.get_pixel(22, 4).0[0] > 150, "beside the shadow, lit");
    assert!(shoot(&mut gpu, true, true).get_pixel(22, 16).0[0] > 150, "an unlit box casts none");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `cascades` keeps shadows near the camera sharp while far ones show: a box close by
/// and one 200 units off both shadow the floor, from 2, 3 and 4 maps, where one map of
/// the same size and distance loses the small one near the camera.
#[test]
fn shadow_cascades_reach_near_and_far() {
    let dir = std::env::temp_dir().join(format!("gay-engine-cascades-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    // Looking along -z from 6 up, the sun slanting toward +x: each box, floating as high
    // as it is wide, shadows the floor to its right.
    let shoot = |gpu: &mut Gpu, shadows: serde_json::Value| {
        let view = serde_json::json!([
            {"camera3d": [0, 6, 0], "target": [0, 4, -10], "far": 1000},
            {"light3d": [1, -1, 0], "color": "white", "ambient": "black", "shadows": shadows},
            {"mesh": "plane", "scale": 2000, "color": "white"},
            {"mesh": "cube", "pos": [-0.9, 0.9, -12], "scale": 0.6, "color": "red"},
            {"mesh": "cube", "pos": [-90, 90, -200], "scale": 60, "color": "red"},
        ]);
        gpu.render_to_image((640, 360), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
    };
    // How dark the two shadows' middles are: the floor points (0, 0, -12) and (0, 0, -200).
    let cam = crate::mesh::Camera { pos: [0.0, 6.0, 0.0], target: [0.0, 4.0, -10.0], far: 1000.0, ..Default::default() };
    let vp = cam.view_proj(160.0 / 90.0);
    let at = |img: &image::RgbaImage, p: [f32; 3]| {
        let q = crate::mesh::transform_point(&vp, p);
        img.get_pixel(((q[0] * 0.5 + 0.5) * 640.0) as u32, ((0.5 - q[1] * 0.5) * 360.0) as u32).0[0]
    };
    let (near, far) = ([0.0, 0.0, -12.0], [0.0, 0.0, -200.0]);
    let lit = shoot(&mut gpu, serde_json::json!(false));
    assert!(at(&lit, near) > 150 && at(&lit, far) > 150);
    let short = shoot(&mut gpu, serde_json::json!({"size": 1024}));
    assert!(at(&short, near) < 60 && at(&short, far) > 150, "one map up to 40: {} {}", at(&short, near), at(&short, far));
    let one = shoot(&mut gpu, serde_json::json!({"size": 1024, "distance": 400}));
    assert!(at(&one, near) > 100 && at(&one, far) < 60, "one map up to 400: {} {}", at(&one, near), at(&one, far));
    for cascades in [2, 3, 4] {
        let img = shoot(&mut gpu, serde_json::json!({"size": 1024, "distance": 400, "cascades": cascades}));
        let (a, b) = (at(&img, near), at(&img, far));
        assert!(b < 60 && a < 60, "{cascades} maps: {a} {b}");
        assert!(at(&img, [3.0, 0.0, -12.0]) > 150 && at(&img, [100.0, 0.0, -200.0]) > 150, "beside them, lit");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `light3d` with `pos` lights a floor near it and nothing past its
/// `range`; `unlit` ignores it; camera3d's `fog` blends far pixels into
/// its colour. Lights out of reach and fog past everything change nothing.
#[test]
fn point_lights_and_fog() {
    let dir = std::env::temp_dir().join(format!("gay-engine-lights3d-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut img = image::RgbaImage::new(1, 1);
    img.put_pixel(0, 0, image::Rgba([255, 255, 255, 255]));
    img.save(dir.join("white.png")).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let shoot = |gpu: &mut Gpu, view: serde_json::Value| gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    let black = [0, 0, 0, 255];
    // A white floor seen from straight above (about 5.8 units either side
    // of the middle), in the dark: no sun, no ambient.
    let floor = |extra: Vec<serde_json::Value>, unlit: bool| {
        let mut v = vec![
            serde_json::json!({"camera3d": [0, 10, 0], "target": [0, 0, 0], "up": [0, 0, -1]}),
            serde_json::json!({"light3d": [0, -1, 0], "color": "black", "ambient": "black"}),
            serde_json::json!({"mesh": "plane", "scale": 20, "unlit": unlit, "color": if unlit { "gray" } else { "white" }}),
        ];
        v.extend(extra);
        serde_json::Value::Array(v)
    };
    let lamp = serde_json::json!({"light3d": true, "pos": [-3, 0.5, 0], "range": 2});
    let dark = shoot(&mut gpu, floor(vec![], false));
    assert!(dark.pixels().all(|p| p.0 == black), "no light at all");
    let lit = shoot(&mut gpu, floor(vec![lamp.clone()], false));
    // Under the lamp (x -3 is about pixel 8): (1 - 0.5 / 2)^2 = 0.56 of white.
    let under = lit.get_pixel(8, 16).0;
    assert!(under[0] > 150 && under[0] == under[1] && under[1] == under[2], "under the lamp: {under:?}");
    // Brighter under it than a little way off, and dark past its range.
    assert!(lit.get_pixel(8, 16).0[0] > lit.get_pixel(11, 16).0[0]);
    for x in 14..32 {
        assert_eq!(lit.get_pixel(x, 16).0, black, "x {x} is past the range");
    }
    // Its colour and energy; a group moves it (here to x +3, about pixel 24).
    let red = serde_json::json!({"group": [{"light3d": true, "pos": [-3, 0.5, 0], "range": 2, "color": [1, 0, 0, 1], "energy": 0.5}], "pos": [6, 0, 0]});
    let img = shoot(&mut gpu, floor(vec![red], false));
    let p = img.get_pixel(24, 16).0;
    assert!(p[0] > 80 && p[0] < under[0] && p[1] == 0 && p[2] == 0, "a dimmer red lamp on the right: {p:?}");
    assert_eq!(img.get_pixel(8, 16).0, black);
    // Unlit meshes ignore it.
    assert_eq!(shoot(&mut gpu, floor(vec![lamp.clone()], true)), shoot(&mut gpu, floor(vec![], true)));
    // A lamp out of reach of the floor, or fog past everything: the very same pixels.
    let sun = |extra: Vec<serde_json::Value>| {
        let fog = if extra.is_empty() { serde_json::Value::Null } else { serde_json::json!({"near": 500, "far": 900, "color": "red"}) };
        let mut v = vec![
            serde_json::json!({"camera3d": [2, 3, 5], "target": [0, 0, 0], "fog": fog}),
            serde_json::json!({"light3d": [-1, -2, -1], "ambient": "#404050"}),
            serde_json::json!({"mesh": "cube", "color": "yellow"}),
            serde_json::json!({"mesh": "sphere", "pos": [1, 0, 1], "color": [0.3, 0.6, 0.9, 1]}),
            serde_json::json!({"billboard": "white", "pos": [-1, 1, 0]}),
        ];
        v.extend(extra);
        serde_json::Value::Array(v)
    };
    let plain = shoot(&mut gpu, sun(vec![]));
    assert!(plain.pixels().any(|p| p.0 != black));
    let far_lamp = serde_json::json!({"light3d": true, "pos": [0, 50, 0], "range": 3, "energy": 4});
    assert!(shoot(&mut gpu, sun(vec![far_lamp])) == plain, "out of reach and fog past everything");
    // Fog: a near cube keeps its colour, a far billboard is all fog and a
    // cube between is part fog, lit or not.
    let foggy = serde_json::json!([
        {"camera3d": [0, 0, 5], "target": [0, 0, 0], "fog": {"color": [0, 0, 1, 1], "near": 5, "far": 20}},
        {"mesh": "cube", "pos": [0, 0, 2], "color": [0, 1, 0, 1], "unlit": true},
        {"billboard": "white", "pos": [-10, 0, -25], "w": 6, "unlit": true},
        {"mesh": "cube", "pos": [3, 0, -7.5], "unlit": true}
    ]);
    let img = shoot(&mut gpu, foggy);
    assert_eq!(img.get_pixel(16, 16).0, [0, 255, 0, 255], "near: no fog");
    assert_eq!(img.get_pixel(7, 16).0, [0, 0, 255, 255], "far: all fog");
    let mid = img.get_pixel(23, 16).0;
    assert!(mid[0] > 120 && mid[0] < 235 && mid[0] == mid[1] && mid[2] == 255, "between: half fog {mid:?}");
    assert_eq!(img.get_pixel(2, 2).0, black, "the background is not fogged");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A viewport's `cut-y` leaves out pixels above it (a wall through the
/// cut keeps its lower part) and `full-bright` lights with the default
/// sun, white tints and no lamps or fog (draw::View3d).
#[test]
fn viewport_cut_y_and_full_bright() {
    let dir = std::env::temp_dir().join(format!("gay-engine-view3d-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    gpu.mount("g", dir.clone());
    // Seen from above: a dark, foggy, red-tinted floor under a blue ceiling
    // at y 3 (in front of the fog), and a green wall from y 0 to 6 on the right.
    let game = serde_json::json!([
        {"camera3d": [0, 10, 0], "target": [0, 0, 0], "up": [0, 0, -1], "fog": {"color": "black", "near": 8, "far": 9}},
        {"light3d": [0, -1, 0], "color": "black", "ambient": "black"},
        {"light3d": true, "pos": [0, 1, 0], "color": "red"},
        {"mesh": "plane", "scale": 20, "color": [1, 0, 0, 1]},
        {"mesh": "plane", "pos": [0, 3, 0], "scale": 20, "color": [0, 0, 1, 1], "unlit": true},
        {"mesh": "cube", "pos": [4, 3, 0], "scale": [2, 6, 2], "color": [0, 1, 0, 1], "unlit": true},
        // A red-tinted crate's top at y 1, top middle.
        {"mesh": "cube", "pos": [0, 0.5, -3], "scale": [2, 1, 2], "color": [1, 0, 0, 1]},
    ]);
    gpu.hosted = draw::Hosted::from([(
        "g".to_string(),
        std::sync::Arc::new(draw::HostedView {
            view: game.as_array().unwrap().clone(),
            size: (32, 32),
            scale: "fit".into(),
            background: serde_json::json!("#000000"),
            error: None,
            linear: false,
        }),
    )]);
    let shoot = |gpu: &mut Gpu, extra: serde_json::Value| {
        let mut port = serde_json::json!({"viewport": "g", "rect": [0, 0, 32, 32]});
        port.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], &[port], None).unwrap()
    };
    let blue = [0, 0, 255, 255];
    let plain = shoot(&mut gpu, serde_json::json!({}));
    assert_eq!(plain.get_pixel(8, 16).0, blue, "the ceiling hides the level");
    assert!(shoot(&mut gpu, serde_json::json!({"cut-y": null, "full-bright": false})) == plain, "off: the same pixels");
    let cut = shoot(&mut gpu, serde_json::json!({"cut-y": 2}));
    assert_eq!(cut.get_pixel(8, 16).0, [0, 0, 0, 255], "cut: the dark, foggy floor shows");
    let both = shoot(&mut gpu, serde_json::json!({"cut-y": 2, "full-bright": true}));
    assert_eq!(both.get_pixel(28, 16).0, [255; 4], "the wall's lower part through the cut: unlit, its tint white, no fog");
    let floor = both.get_pixel(8, 16).0;
    assert!(floor[0] > 60 && floor[0] == floor[1] && floor[1] == floor[2], "full bright: a plain grey floor {floor:?}");
    let top = both.get_pixel(16, 6).0;
    assert!(top[0] > floor[0] + 10 && top[0] == top[1] && top[1] == top[2], "full bright: a crate's top lighter than the floor {top:?} {floor:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `camera3d`'s `clip` plane: only its front side is drawn, cut through a
/// mesh that crosses it, and a mesh wholly behind it is left out.
#[test]
fn camera_clip_plane() {
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let shoot = |gpu: &mut Gpu, clip: serde_json::Value| {
        let view = serde_json::json!([
            {"camera3d": [0, 0, 5], "target": [0, 0, 0], "clip": clip},
            {"mesh": "cube", "color": [0, 1, 0, 1], "unlit": true},
            {"mesh": "cube", "pos": [-3, 0, 0], "color": [1, 0, 0, 1], "unlit": true}
        ]);
        gpu.render_to_image((64, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
    };
    let all = shoot(&mut gpu, serde_json::Value::Null);
    assert_eq!(all.get_pixel(30, 16).0, [0, 255, 0, 255], "no clip: the cube's left half");
    assert_eq!(all.get_pixel(10, 16).0, [255, 0, 0, 255], "no clip: the red cube on the left");
    // Keep x >= 0 (a normal not of unit length, made one): the green cube
    // is cut down its middle, the red one is wholly behind the plane.
    let cut = shoot(&mut gpu, serde_json::json!([2, 0, 0, 0]));
    assert_eq!(cut.get_pixel(30, 16).0, [0, 0, 0, 255], "the cube's left half is cut away");
    assert_eq!(cut.get_pixel(34, 16).0, [0, 255, 0, 255], "its right half stays");
    assert_eq!(cut.get_pixel(10, 16).0, [0, 0, 0, 255], "the red cube is behind the plane");
    let mut b = draw::Builder::new(&mut gpu);
    for bad in [serde_json::json!([0, 0, 0, 1]), serde_json::json!([1, 0, 0]), serde_json::json!("x")] {
        let e = b.command(&serde_json::json!({"camera3d": [0, 0, 5], "clip": bad})).unwrap_err();
        assert!(e.contains("camera3d clip"), "{e}");
    }
}

/// The 3D shader's light array is MAX_POINT_LIGHTS long.
#[test]
fn shader_3d_light_array_size() {
    assert!(COMMON_3D.contains(&format!("array<PointLight, {}>", crate::mesh::MAX_POINT_LIGHTS)));
    assert_eq!(U3_FLOATS * 4, 960);
}

/// `blend: add` on 3D draws adds their colour (times alpha) over what is
/// behind, and doesn't write depth: a glow nearer the camera doesn't hide
/// another behind it, while an opaque mesh in front still does.
#[test]
fn additive_3d_draws() {
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let px = |gpu: &mut Gpu, cmds: serde_json::Value| {
        let mut view = vec![serde_json::json!({"rect": [0, 0, 16, 16], "color": [1, 0, 0, 1]}), serde_json::json!({"camera3d": [0, 0, 3]})];
        view.extend(cmds.as_array().unwrap().iter().cloned());
        gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], &view, None).unwrap().get_pixel(8, 8).0
    };
    let green = |z: f32, blend: &str| serde_json::json!({"mesh": "cube", "pos": [0, 0, z], "color": [0, 1, 0, 1], "unlit": true, "blend": blend});
    let blue = |z: f32, blend: &str| serde_json::json!({"mesh": "cube", "pos": [0, 0, z], "color": [0, 0, 1, 1], "unlit": true, "blend": blend});
    assert_eq!(px(&mut gpu, serde_json::json!([green(0.0, "alpha")])), [0, 255, 0, 255], "alpha covers");
    assert_eq!(px(&mut gpu, serde_json::json!([green(0.0, "add")])), [255, 255, 0, 255], "add adds to the 2D behind");
    // Two glows: the nearer one drawn first doesn't hide the farther one.
    assert_eq!(px(&mut gpu, serde_json::json!([green(1.0, "add"), blue(-1.0, "add")])), [255, 255, 255, 255]);
    // An opaque mesh in front hides a glow behind it, whatever the command order.
    assert_eq!(px(&mut gpu, serde_json::json!([green(-1.0, "add"), blue(1.0, "alpha")])), [0, 0, 255, 255]);
    // Half alpha adds half (in linear light: 188 in sRGB), and a group's
    // blend reaches its meshes. A flat plane seen from above: a closed
    // mesh adds each face the ray passes, back faces included.
    let view = serde_json::json!([
        {"rect": [0, 0, 16, 16], "color": [1, 0, 0, 1]},
        {"camera3d": [0, 3, 0], "target": [0, 0, 0], "up": [0, 0, -1]},
        {"group": [{"mesh": "plane", "color": [0, 1, 0, 0.5], "unlit": true}], "blend": "add"}
    ]);
    let half = gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap().get_pixel(8, 8).0;
    assert_eq!((half[0], half[2]), (255, 0));
    assert!((186..=189).contains(&half[1]), "{half:?}");
}

/// A `ribbon` draws a strip turned to the camera, with per-point
/// colours, hidden behind opaque meshes, and added with `blend: add`.
#[test]
fn ribbons_draw() {
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let shot = |gpu: &mut Gpu, cmds: serde_json::Value| {
        let mut view = vec![serde_json::json!({"camera3d": [0, 0, 5]})];
        view.extend(cmds.as_array().unwrap().iter().cloned());
        gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], &view, None).unwrap()
    };
    // Left half red, right half blue, one unit tall across the middle.
    let ribbon = serde_json::json!({"ribbon": [-2, 0, 0, 0, 0, 0, 2, 0, 0], "width": 1, "colors": ["red", "red", "blue"]});
    let img = shot(&mut gpu, serde_json::json!([ribbon]));
    let (l, r) = (img.get_pixel(6, 16).0, img.get_pixel(25, 16).0);
    assert!(l[0] > 200 && l[2] < 60, "{l:?}");
    assert!(r[2] > 150 && r[0] < 120, "{r:?}");
    assert_eq!(img.get_pixel(16, 2).0, [0, 0, 0, 255], "nothing far above it");
    // A cube in front hides it; added, it brightens what's behind.
    let hide = shot(&mut gpu, serde_json::json!([{"mesh": "cube", "pos": [-1, 0, 1], "color": [0, 1, 0, 1], "unlit": true}, ribbon]));
    assert_eq!(hide.get_pixel(10, 16).0, [0, 255, 0, 255]);
    let add = shot(&mut gpu, serde_json::json!([{"mesh": "plane", "rot": [1.5708, 0, 0], "scale": 10, "pos": [0, 0, -1], "color": [0, 1, 0, 1], "unlit": true},
        {"ribbon": [-2, 0, 0, 2, 0, 0], "width": 1, "color": [1, 0, 0, 1], "blend": "add"}]));
    assert_eq!(add.get_pixel(16, 16).0, [255, 255, 0, 255]);
}

#[test]
fn group_clips_and_clipped_3d() {
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let (red, green, blue, white) = ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [255, 255, 255, 255]);
    let view = serde_json::json!([
        // A full red rect cut to the left half's top quarter.
        {"group": [{"rect": [0, 0, 64, 32], "color": [1, 0, 0, 1]}], "clip": [0, 0, 32, 8]},
        // A cube filling the screen in the view's scene, and a clipped
        // group on the right with its own camera, far back: its square
        // view shows a small cube in the middle of its rect.
        {"camera3d": [0, 0, 1.2]},
        {"mesh": "cube", "color": [0, 1, 0, 1], "unlit": true},
        {"group": [
            {"rect": [0, 0, 32, 32], "color": [1, 1, 1, 1]},
            {"camera3d": [0, 0, 6]},
            {"mesh": "cube", "color": [0, 0, 1, 1], "unlit": true}
        ], "clip": [32, 0, 32, 32], "x": 32},
    ]);
    let img = gpu.render_to_image((64, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    assert_eq!(img.get_pixel(1, 1).0, red, "inside the clip");
    assert_eq!(img.get_pixel(20, 12).0, green, "below the clip: the view's cube");
    assert_eq!(img.get_pixel(48, 16).0, blue, "the clipped scene's cube, in the middle of its rect");
    assert_eq!(img.get_pixel(34, 2).0, white, "its own 2D behind it, over the view's scene");
    assert_eq!(img.get_pixel(30, 16).0, green, "the clipped group draws nothing left of its rect");
}

/// A group's `scissor` cuts only the pixels: its 3D keeps the place and
/// shape it has without it (a `clip` would give it a view of its own), on
/// screen and drawn `into` an image, and a mesh wholly outside the box is
/// culled.
#[test]
fn group_scissor_cuts_pixels_not_the_view() {
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let scene = serde_json::json!([
        {"camera3d": [0, 0, 4]},
        {"mesh": "cube", "scale": [6, 1, 1], "color": [0, 0, 1, 1], "unlit": true}
    ]);
    let shot = |gpu: &mut Gpu, view: serde_json::Value| gpu.render_to_image((64, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    let plain = shot(&mut gpu, serde_json::json!([{"group": scene.clone()}]));
    let cut = shot(&mut gpu, serde_json::json!([{"group": scene.clone(), "scissor": [24, 0, 16, 32]}]));
    let into = shot(&mut gpu, serde_json::json!([
        {"group": scene.clone(), "scissor": [24, 0, 16, 32], "into": "view"},
        {"sprite": "view"}
    ]));
    let (blue, black) = ([0, 0, 255, 255], [0, 0, 0, 255]);
    for (x, y) in [(26, 16), (32, 16), (38, 16), (32, 2)] {
        assert_eq!(cut.get_pixel(x, y).0, plain.get_pixel(x, y).0, "inside the box: as without it at {x},{y}");
        assert_eq!(into.get_pixel(x, y).0, plain.get_pixel(x, y).0, "drawn into an image: the same at {x},{y}");
    }
    assert_eq!(plain.get_pixel(10, 16).0, blue, "the long bar reaches the left");
    assert_eq!(cut.get_pixel(10, 16).0, black, "outside the box: nothing");
    assert_eq!(into.get_pixel(10, 16).0, black, "outside the box in the image: clear");
    let mut b = draw::Builder::new(&mut gpu);
    let e = b.command(&serde_json::json!({"group": [], "clip": [0, 0, 1, 1], "scissor": [0, 0, 1, 1]})).unwrap_err();
    assert!(e.contains("both clip and scissor"), "{e}");
    assert!(b.command(&serde_json::json!({"group": [], "scissor": [0, 0]})).unwrap_err().contains("group scissor needs"));
}

/// A group drawn `into` an image is drawn only when something drawn reads
/// it: not when nothing names it, nor when only a mesh the camera doesn't
/// see wears it, nor when only such an unread image draws it.
#[test]
fn unread_into_images_are_not_drawn() {
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let frame = |gpu: &mut Gpu, at: f32, deeper: bool| {
        let mut view = vec![serde_json::json!({"camera3d": [0, 0, 5]})];
        if deeper {
            // `inner` is read only by `outer`'s mesh, inside `outer`'s view.
            view.push(serde_json::json!({"group": [{"rect": [0, 0, 64, 32], "color": [0, 0, 1, 1]}], "into": "inner"}));
            view.push(serde_json::json!({"group": [{"camera3d": [0, 0, 5]}, {"mesh": "cube", "scale": 8, "texture": "inner", "unlit": true}], "into": "outer"}));
        } else {
            view.push(serde_json::json!({"group": [{"rect": [0, 0, 64, 32], "color": [0, 0, 1, 1]}], "into": "outer"}));
        }
        view.push(serde_json::json!({"mesh": "cube", "pos": [at, 0, 0], "texture": "outer", "unlit": true}));
        let img = gpu.render_to_image((64, 32), [0.0, 0.0, 0.0, 1.0], &view, None).unwrap();
        (gpu.layer_pool.len(), img.get_pixel(32, 16).0)
    };
    assert_eq!(frame(&mut gpu, 0.0, false), (1, [0, 0, 255, 255]), "a cube in view wears the image: drawn");
    assert_eq!(frame(&mut gpu, 50.0, false).0, 0, "the only cube that wears it is out of view: not drawn");
    assert_eq!(frame(&mut gpu, 0.0, true), (2, [0, 0, 255, 255]), "both views drawn, the inner one through the outer");
    assert_eq!(frame(&mut gpu, 50.0, true).0, 0, "the outer view unread, so is the inner one");
    gpu.render_to_image((64, 32), [0.0; 4], &[serde_json::json!({"group": [{"rect": [0, 0, 4, 4]}], "into": "lost"})], None).unwrap();
    assert_eq!(gpu.layer_pool.len(), 0, "nothing names it: not drawn");
}

/// A mesh wearing an `into` image casts no sun shadow (the image may be see-through),
/// in the camera's view or, its image then not drawn, out of it.
#[test]
fn a_mesh_with_an_unread_into_image_casts_no_shadow() {
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    // As in `sun_shadows_fall_on_what_is_behind`, with the box behind the camera: it
    // is at height 12, over x -10, so its shadow falls in the middle of the floor.
    let mut shoot = |texture: Option<&str>| {
        let mut cube = serde_json::json!({"mesh": "cube", "pos": [-12, 12, 0], "scale": 4});
        if let Some(t) = texture {
            cube["texture"] = t.into();
        }
        let view = serde_json::json!([
            {"group": [{"rect": [0, 0, 32, 32], "color": "white"}], "into": "worn"},
            {"camera3d": [0, 10, 0], "target": [0, 0, 0], "up": [0, 0, -1]},
            {"light3d": [1, -1, 0], "color": "white", "ambient": "black", "shadows": true},
            {"mesh": "plane", "scale": 20, "color": "white"},
            cube,
        ]);
        gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap().get_pixel(16, 16).0[0]
    };
    let plain = shoot(None);
    assert!(plain < 20, "a plain box out of view casts its shadow: {plain}");
    let worn = shoot(Some("worn"));
    assert!(worn > 150, "one wearing the image doesn't: {worn}");
}

/// `meshes` and `billboards` batches draw the same pixels as the single
/// commands they stand for, with culling and the near-to-far order in
/// play (some items behind the camera, overlapping cubes in any order).
#[test]
fn mesh_and_billboard_batches_draw_like_single_commands() {
    let dir = std::env::temp_dir().join(format!("gay-engine-batch3d-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // 4x4: a red tree with clear corners, and a soft-edged copy.
    let mut tree = image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 30, 30, 255]));
    for (x, y) in [(0, 0), (3, 0), (0, 3), (3, 3)] {
        tree.put_pixel(x, y, image::Rgba([0, 0, 0, 0]));
    }
    tree.save(dir.join("tree.png")).unwrap();
    let mut soft = tree.clone();
    soft.put_pixel(1, 0, image::Rgba([30, 200, 30, 128]));
    soft.save(dir.join("soft.png")).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let pos = [[-2.0, 0.0, 0.0], [0.0, 0.5, -1.0], [0.4, 0.0, 0.5], [0.0, 0.0, 9.0], [2.0, -0.5, -3.0], [1.0, 1.0, 0.0]];
    let flat: Vec<f64> = pos.iter().flatten().copied().collect();
    let (rots, colors) = ([0.3, 1.0, 2.0, 0.0, 0.7, 1.5], ["red", "green", "blue", "white", "yellow", "#ff8000"]);
    let cam = serde_json::json!({"camera3d": [1, 2, 6], "target": [0, 0, 0]});
    let shot = |gpu: &mut Gpu, view: Vec<serde_json::Value>| {
        let mut v = vec![cam.clone()];
        v.extend(view);
        gpu.render_to_image((96, 64), [0.1, 0.1, 0.2, 1.0], &v, None).unwrap()
    };
    let singles: Vec<serde_json::Value> = (0..pos.len())
        .map(|i| serde_json::json!({"mesh": "cube", "pos": pos[i], "rot": rots[i], "scale": 1.2, "color": colors[i], "texture": "tree"}))
        .chain((0..pos.len()).map(|i| serde_json::json!({"billboard": "soft", "pos": pos[i], "w": 0.8, "pivot": [0.5, 1], "color": colors[i]})))
        .collect();
    let batches = vec![
        serde_json::json!({"meshes": flat, "mesh": "cube", "rots": rots, "scale": 1.2, "colors": colors, "texture": "tree"}),
        serde_json::json!({"billboards": flat, "billboard": "soft", "w": 0.8, "pivot": [0.5, 1], "colors": colors}),
    ];
    let one = shot(&mut gpu, singles.clone());
    assert_eq!(one, shot(&mut gpu, batches), "batches draw as the single commands do");
    // Opaque meshes in the other order: the depth buffer decides, the same pixels.
    let mut reversed = singles[..pos.len()].to_vec();
    reversed.reverse();
    reversed.extend_from_slice(&singles[pos.len()..]);
    assert_eq!(one, shot(&mut gpu, reversed), "opaque order doesn't change pixels");
    assert_ne!(one, shot(&mut gpu, vec![]), "something was drawn");
    let _ = std::fs::remove_dir_all(&dir);
}

/// camera3d's `sky`: a gradient (top up, horizon ahead, bottom down) or an
/// equirectangular image (its middle straight ahead, `turn` moves it)
/// covers the 2D behind the scene; fog without a colour fades into it, and
/// `ambient: sky` lights with it.
#[test]
fn sky_gradient_image_fog_and_ambient() {
    let dir = std::env::temp_dir().join(format!("gay-engine-sky-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // 8 x 4: the middle quarter (straight ahead) red, the rest blue.
    let mut img = image::RgbaImage::from_pixel(8, 4, image::Rgba([0, 0, 255, 255]));
    for y in 0..4 {
        for x in 3..5 {
            img.put_pixel(x, y, image::Rgba([255, 0, 0, 255]));
        }
    }
    img.save(dir.join("sky.png")).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let mut shoot = |cmds: serde_json::Value| {
        let mut view = vec![serde_json::json!({"rect": [0, 0, 32, 32], "color": "white"})];
        view.extend(cmds.as_array().unwrap().iter().cloned());
        gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], &view, None).unwrap()
    };
    let cam = |sky: serde_json::Value| serde_json::json!({"camera3d": [0, 0, 0], "target": [0, 0, -1], "fov": 90, "sky": sky});
    // The gradient, with nothing else in the scene.
    let img = shoot(serde_json::json!([cam(serde_json::json!({"top": [0, 0, 1, 1], "horizon": [0, 1, 0, 1], "bottom": [1, 0, 0, 1]}))]));
    let [r, g, b, _] = img.get_pixel(16, 0).0;
    assert!(b > g && r == 0, "up is toward the top: {:?}", [r, g, b]);
    let [r, g, b, _] = img.get_pixel(16, 31).0;
    assert!(r > g && b == 0, "down is toward the bottom: {:?}", [r, g, b]);
    let [r, g, b, _] = img.get_pixel(0, 16).0;
    assert!(g > 200 && r < 120 && b < 120, "ahead at the edge is the horizon: {:?}", [r, g, b]);
    // The image: red ahead; turned half round, blue.
    assert_eq!(shoot(serde_json::json!([cam(serde_json::json!("sky"))])).get_pixel(16, 16).0, [255, 0, 0, 255]);
    assert_eq!(shoot(serde_json::json!([cam(serde_json::json!({"image": "sky", "turn": 180}))])).get_pixel(16, 16).0, [0, 0, 255, 255]);
    // Fog without a colour: a white cube past the fog's far is the sky's colour.
    let green = serde_json::json!({"top": [0, 1, 0, 1], "horizon": [0, 1, 0, 1], "bottom": [0, 1, 0, 1]});
    let mut fogged = cam(green.clone());
    fogged["fog"] = serde_json::json!({"near": 0, "far": 1});
    let cube = serde_json::json!({"mesh": "cube", "pos": [0, 0, -5], "unlit": true});
    assert_eq!(shoot(serde_json::json!([fogged, cube])).get_pixel(16, 16).0, [0, 255, 0, 255]);
    // `ambient: sky` (no sun): a white plane facing the camera takes the sky's green.
    let plane = serde_json::json!({"mesh": "plane", "pos": [0, 0, -2], "scale": 4, "rot": [1.5707964, 0, 0]});
    let lit = |ambient: serde_json::Value| {
        serde_json::json!([cam(serde_json::json!({"top": [0, 1, 0, 1], "horizon": [0, 1, 0, 1], "bottom": [0, 0, 0, 1]})), {"light3d": [0, 0, -1], "color": "black", "ambient": ambient}, plane])
    };
    assert_eq!(shoot(lit(serde_json::json!("sky"))).get_pixel(16, 16).0, [0, 255, 0, 255]);
    assert_eq!(shoot(lit(serde_json::json!("black"))).get_pixel(16, 16).0, [0, 0, 0, 255]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A shader that is as it was keeps its pipelines when the table changes
/// around it (a hosted game opens or closes) and under another name; one
/// that changed doesn't, and neither does any after an HDR switch.
#[test]
fn unchanged_shaders_keep_their_pipelines() {
    let _one = gpu_test_lock();
    let dir = std::env::temp_dir();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle()), None, None, dir)) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    use serde_json::json;
    let solid = |c: &str| json!({"wgsl": format!("  return vec4<f32>({c}, 1.0);\n"), "params": []});
    let (red, green) = (solid("1.0, 0.0, 0.0"), solid("0.0, 1.0, 0.0"));
    // Draws a cube with `name`, its back faces left out, so its `culled` pipeline is made too.
    let draw = |gpu: &mut Gpu, name: &str| {
        let view = json!([{"camera3d": [0, 0, 2]}, {"mesh": "cube", "unlit": true, "shader": name, "cull": "back"}]);
        gpu.render_to_image((8, 8), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap().get_pixel(4, 4).0
    };
    type Made = ([wgpu::RenderPipeline; 2], [wgpu::RenderPipeline; 2], wgpu::RenderPipeline);
    let made = |gpu: &Gpu, name: &str| -> Made {
        let id = gpu.shader_names[name].0;
        let t = gpu.three.as_ref().unwrap();
        (gpu.pipelines[id as usize].clone(), t.shaders[&id].clone(), t.culled[&(Some(id), 0, draw::Cull::Back)].clone())
    };
    assert!(gpu.set_shaders(&json!({"m": red})).is_empty());
    assert_eq!(draw(&mut gpu, "m"), [255, 0, 0, 255]);
    let first = made(&gpu, "m");
    // Another shader sorts before it, so its id moves, and a broken one joins.
    assert_eq!(gpu.set_shaders(&json!({"a": green, "bad": {"error": "no"}, "m": red})), ["shader bad: no"]);
    assert_eq!(gpu.shader_names["m"].0, 2);
    assert!(made(&gpu, "m") == first, "kept before anything is drawn again");
    assert_eq!((draw(&mut gpu, "a"), draw(&mut gpu, "m")), ([0, 255, 0, 255], [255, 0, 0, 255]));
    let second = made(&gpu, "a");
    // `a` closes, `m` has its code now.
    assert!(gpu.set_shaders(&json!({"m": green})).is_empty());
    assert!(made(&gpu, "m") == second);
    assert_eq!(draw(&mut gpu, "m"), [0, 255, 0, 255]);
    // Edited: made again.
    assert!(gpu.set_shaders(&json!({"m": red})).is_empty());
    assert_eq!(draw(&mut gpu, "m"), [255, 0, 0, 255]);
    assert!(made(&gpu, "m") != second && made(&gpu, "m") != first);
    // Another format: made again, and back.
    if gpu.set_hdr(true).is_none() {
        assert_eq!(draw(&mut gpu, "m"), [255, 0, 0, 255]);
        gpu.set_hdr(false);
        assert_eq!(draw(&mut gpu, "m"), [255, 0, 0, 255]);
    }
}
