//! The renderer's 3D tests: meshes, lights, shadows, 3D shaders.

use super::*;

/// Post shaders read the 3D depth (`depth`, `world-at`) and the camera
/// (`screen-pos`, `cam-pos`) of the 3D they cover: the frame's, or a
/// group's own.
#[test]
fn post_reads_depth_and_camera() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-post-depth-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader deep(uv color):\n  =>: vec4(clamp((depth(uv) / 10) 0 1) 0 0 1)\n\
               defshader where(uv color):\n  p =: screen-pos([0 0 0])\n  =>: vec4(p.x p.y (p.z / 10) 1)\n\
               defshader surface(uv color):\n  w =: world-at(uv)\n  =>: vec4(w.z (cam-pos.z / 10) 0 1)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    assert!(gpu.set_shaders(&game.shaders).is_empty());
    assert_eq!(gpu.depth_shaders.len(), 2, "deep and surface read depth, where doesn't");
    use serde_json::json;
    let shot = |gpu: &mut Gpu, view: serde_json::Value| gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    // A unit cube at the origin seen from 5 along z: its front face is 4.5 away.
    let cam = json!({"camera3d": [0, 0, 5], "target": [0, 0, 0]});
    let cube = json!({"mesh": "cube", "unlit": true});
    // The frame is sRGB: a shader's 0.5 is stored as about 188.
    let srgb = |x: f32| if x <= 0.0031308 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
    let near = |got: u8, want: f32| (got as f32 - srgb(want) * 255.0).abs() <= 3.0;
    let img = shot(&mut gpu, json!([cam, cube, {"post": "deep"}]));
    assert!(near(img.get_pixel(16, 16).0[0], 0.45), "{:?}", img.get_pixel(16, 16).0);
    assert_eq!(img.get_pixel(1, 1).0[0], 255, "nothing drawn: as far as the camera sees");
    let img = shot(&mut gpu, json!([cam, cube, {"post": "where"}]));
    let c = img.get_pixel(0, 0).0;
    assert!(near(c[0], 0.5) && near(c[1], 0.5) && near(c[2], 0.5), "{c:?}");
    let img = shot(&mut gpu, json!([cam, cube, {"post": "surface"}]));
    let c = img.get_pixel(16, 16).0;
    assert!(near(c[0], 0.5) && near(c[1], 0.5), "{c:?}");
    // In a group: its own 3D; the camera given before it, moved back.
    let far_cam = json!({"camera3d": [0, 0, 8], "target": [0, 0, 0]});
    let img = shot(&mut gpu, json!([cam, {"group": [far_cam, cube, {"post": "deep"}]}]));
    assert!(near(img.get_pixel(16, 16).0[0], 0.75), "{:?}", img.get_pixel(16, 16).0);
    // A frame post with the 3D only in a group sees no depth there.
    let img = shot(&mut gpu, json!([{"group": [cam, cube, {"post": "where"}]}, {"post": "deep"}]));
    assert_eq!(img.get_pixel(16, 16).0[0], 255);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn render_to_image_at_draws_bigger() {
    let dir = std::env::temp_dir().join(format!("gay-engine-scaled-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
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
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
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
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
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
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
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
    let a = gpu.posed_mesh(id, &bent, false, &[]).unwrap();
    assert_eq!(gpu.mesh_bounds(a).map(|(lo, hi)| (lo.map(f32::round), hi.map(f32::round))), Some(([-1.0, 0.0, 0.0], [1.0, 1.0, 0.0])));
    // The same pose in the same frame is the same mesh; another is a new slot.
    assert_eq!(gpu.posed_mesh(id, &bent, false, &[]).unwrap(), a);
    let half = [AnimLayer { clip: "bend", time: 0.5, weight: 1.0, looping: None }];
    let b = gpu.posed_mesh(id, &half, true, &[]).unwrap();
    assert_ne!(a, b);
    let slots = gpu.meshes.len();
    // Next frame a new pose takes a slot in place; nothing grows.
    gpu.end_posed_frame();
    let c = gpu.posed_mesh(id, &[AnimLayer { clip: "bend", time: 0.25, weight: 1.0, looping: None }], true, &[]).unwrap();
    assert!(c == a || c == b);
    assert_eq!(gpu.meshes.len(), slots);
    // Blends and clamped (not looping) times.
    assert!(gpu.posed_mesh(id, &[AnimLayer { clip: "bend", time: 9.0, weight: 1.0, looping: None }, AnimLayer { clip: "lift", time: 2.0, weight: 1.0, looping: None }], false, &[]).is_ok());
    // A clip's own loop wins over the command's: held at the end it is
    // the pose of `bend` at 1 s; wrapped, 9 s is 0 s, the rest pose.
    let held = gpu.posed_mesh(id, &[AnimLayer { clip: "bend", time: 9.0, weight: 1.0, looping: Some(false) }], true, &[]).unwrap();
    let end = gpu.posed_mesh(id, &[AnimLayer { clip: "bend", time: 1.0, weight: 1.0, looping: None }], false, &[]).unwrap();
    assert_eq!(gpu.meshes[held as usize].bounds, gpu.meshes[end as usize].bounds);
    let e = gpu.posed_mesh(id, &[AnimLayer { clip: "wave", time: 0.0, weight: 1.0, looping: None }], true, &[]).unwrap_err();
    assert_eq!(e, "anim: no clip \"wave\" (the mesh has bend, lift)");
    // A changed file keeps its id; its old poses are not served again.
    gpu.posed_mesh(id, &bent, false, &[]).unwrap();
    gpu.invalidate_assets(&["assets/arm.glb".into()]);
    assert_eq!(gpu.mesh("arm").unwrap(), id);
    assert!(gpu.posed.iter().all(|p| p.base.is_none()), "poses of the old file forgotten");
    let again = gpu.posed_mesh(id, &bent, false, &[]).unwrap();
    assert!(gpu.meshes[again as usize].count > 0);
    let cube = gpu.mesh("cube").unwrap();
    assert!(gpu.posed_mesh(cube, &bent, true, &[]).unwrap_err().contains("no animations"));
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
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let id = gpu.mesh("face").unwrap();
    // Corner 0 moves along z with the weight: the bounds' far z is it.
    let far = |gpu: &mut Gpu, m: u32| gpu.mesh_bounds(m).unwrap().1[2];
    assert_eq!(far(&mut gpu, id), 0.5, "the file's default weight");
    let full = gpu.posed_mesh(id, &[], true, &[("Up", 1.0)]).unwrap();
    assert_eq!(far(&mut gpu, full), 1.0);
    assert_eq!(gpu.posed_mesh(id, &[], true, &[("Up", 1.0)]).unwrap(), full, "the same weights, the same posed copy");
    let rise = [AnimLayer { clip: "rise", time: 0.25, weight: 1.0, looping: None }];
    let r = gpu.posed_mesh(id, &rise, true, &[]).unwrap();
    assert_eq!(far(&mut gpu, r), 0.25, "the clip's weights");
    assert!(gpu.posed_mesh(id, &[], true, &[("Smile", 1.0)]).unwrap_err().contains("no target \"Smile\" (the mesh has Up)"));
    let cube = gpu.mesh("cube").unwrap();
    assert_eq!(gpu.posed_mesh(cube, &[], true, &[("Up", 1.0)]).unwrap_err(), "morph: this mesh has no morph targets");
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
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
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
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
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

/// A glTF file's base colour texture draws on its mesh with no `texture` named:
/// alone with its own uvs, or in an atlas beside an untextured part, which keeps
/// its base colour. `texture: false` leaves the colours only.
#[test]
fn gltf_textures_draw_on_their_mesh() {
    let dir = std::env::temp_dir().join(format!("gay-engine-gltf-tex-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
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
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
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

/// `shadows: true` on the sun: a box over a floor darkens the floor where the sun
/// can't reach it, and nowhere else; an unlit box casts nothing; off, the floor is
/// lit all over, as before.
#[test]
fn sun_shadows_fall_on_what_is_behind() {
    let dir = std::env::temp_dir().join(format!("gay-engine-shadows-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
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
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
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
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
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

/// The 3D shader's light array is MAX_POINT_LIGHTS long.
#[test]
fn shader_3d_light_array_size() {
    assert!(COMMON_3D.contains(&format!("array<PointLight, {}>", crate::mesh::MAX_POINT_LIGHTS)));
    assert_eq!(U3_FLOATS * 4, 528);
}

/// `blend: add` on 3D draws adds their colour (times alpha) over what is
/// behind, and doesn't write depth: a glow nearer the camera doesn't hide
/// another behind it, while an opaque mesh in front still does.
#[test]
fn additive_3d_draws() {
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
        eprintln!("no GPU adapter; skipping");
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
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
        eprintln!("no GPU adapter; skipping");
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

/// `shader:` on meshes, billboards and ribbons: the shader's colour is
/// lit and fogged like a texture's; mesh inputs (`world-pos`) work there
/// and make a shader mesh-only; params are per draw.
#[test]
fn defshader_on_meshes() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-mesh-shader-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader tint(uv color):\n  =>: vec4(r 0 1 1)\n\
               defshader height(uv color):\n  =>: vec4(0 step(0 world-pos.y) 0 1)\n\
               defshader facing(uv color):\n  =>: vec4(0 0 abs(dot(world-normal view-dir)) 1)\n\
               defshader eye(uv color):\n  =>: vec4(0 step(2.5 cam-pos.z) 0 1)\n\
               defshader screen(uv color):\n  =>: vec4(0 step((size.x * 0.25) xy.x) 0 1)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    assert!(gpu.set_shaders(&game.shaders).is_empty(), "mesh-only shaders are not broken");
    let shot = |gpu: &mut Gpu, cmds: serde_json::Value| {
        let mut view = vec![serde_json::json!({"camera3d": [0, 0, 3]})];
        view.extend(cmds.as_array().unwrap().iter().cloned());
        gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], &view, None).unwrap()
    };
    let cube = |shader: &str, r: f32, extra: serde_json::Value| {
        let mut c = serde_json::json!({"mesh": "cube", "unlit": true, "shader": shader, "params": {"r": r}});
        c.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        c
    };
    assert_eq!(shot(&mut gpu, serde_json::json!([cube("tint", 1.0, serde_json::json!({}))])).get_pixel(8, 8).0, [255, 0, 255, 255]);
    assert_eq!(shot(&mut gpu, serde_json::json!([cube("tint", 0.0, serde_json::json!({}))])).get_pixel(8, 8).0, [0, 0, 255, 255], "params are per draw");
    // Lit like any colour: no sun and no ambient leaves it black.
    let dark = shot(&mut gpu, serde_json::json!([{"light3d": [0, 0, -1], "color": "black", "ambient": "black"}, {"mesh": "cube", "shader": "tint", "params": {"r": 1}}]));
    assert_eq!(dark.get_pixel(8, 8).0, [0, 0, 0, 255]);
    // world-pos: green above y 0 only.
    let h = shot(&mut gpu, serde_json::json!([{"mesh": "plane", "rot": [1.5708, 0, 0], "scale": 4, "unlit": true, "shader": "height", "params": {}}]));
    assert_eq!((h.get_pixel(8, 3).0, h.get_pixel(8, 13).0), ([0, 255, 0, 255], [0, 0, 0, 255]));
    // world-normal and view-dir: a face turned to the camera is full blue.
    let f = shot(&mut gpu, serde_json::json!([{"mesh": "cube", "unlit": true, "shader": "facing", "params": {}}]));
    assert_eq!(f.get_pixel(8, 8).0, [0, 0, 255, 255]);
    // cam-pos is the scene's camera (at z 3) on meshes too.
    let e = shot(&mut gpu, serde_json::json!([{"mesh": "cube", "unlit": true, "shader": "eye", "params": {}}]));
    assert_eq!(e.get_pixel(8, 8).0, [0, 255, 0, 255]);
    // xy is the pixel's own place on the canvas, also across a floor seen
    // at a slant (it was divided per vertex, which bent it there).
    let floor = shot(&mut gpu, serde_json::json!([{"mesh": "plane", "pos": [0, -1, 0], "scale": 40, "unlit": true, "shader": "screen", "params": {}}]));
    for y in 9..16 {
        assert_eq!((floor.get_pixel(3, y).0, floor.get_pixel(4, y).0), ([0, 0, 0, 255], [0, 255, 0, 255]), "row {y}");
    }
    // Billboards and ribbons take shaders too.
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 255, 255, 255])).save(dir.join("assets/w.png")).unwrap();
    let b = shot(&mut gpu, serde_json::json!([{"billboard": "w", "w": 2, "unlit": true, "shader": "tint", "params": {"r": 1}}]));
    assert_eq!(b.get_pixel(8, 8).0, [255, 0, 255, 255]);
    let r = shot(&mut gpu, serde_json::json!([{"ribbon": [-2, 0, 0, 2, 0, 0], "width": 1, "shader": "tint", "params": {"r": 0}}]));
    assert_eq!(r.get_pixel(8, 8).0, [0, 0, 255, 255]);
    // Every shader's 3D pipelines are built on the first 3D frame, used or
    // not, so a shader's first draw later doesn't stall (#729).
    gpu.set_shaders(&serde_json::json!({}));
    assert!(gpu.set_shaders(&game.shaders).is_empty());
    shot(&mut gpu, serde_json::json!([{"mesh": "cube"}]));
    assert_eq!(gpu.three.as_ref().unwrap().shaders.len(), 5, "all five shaders are warm");
    // A mesh-only shader on a 2D shape: the built-in shader, and a problem said.
    let mut b2 = crate::draw::Builder::new(&mut gpu);
    let e = b2.command(&serde_json::json!({"rect": [0, 0, 4, 4], "shader": "height"})).unwrap_err();
    assert!(e.contains("only meshes have"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `defshader-vertex`: a mesh shader's vertex part moves vertices
/// before they are drawn, shares the shader's params, and its draws are
/// never culled (their bounds say nothing). Alone, it draws the mesh's
/// colours; a 2D shape can't use it; it can't read fragment inputs.
#[test]
fn defshader_vertex_part() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-vertex-shader-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader-vertex shift(p):\n  =>: p + vec3(dx 0 0)\n\
               defshader shift(uv color):\n  =>: vec4(r step(0 world-pos.x) 0 1)\n\
               defshader-vertex bare(p):\n  =>: p + vec3(dx 0 0)\n\
               defshader-vertex bad(p):\n  =>: p + vec3(uv.x 0 0)\n\
               defshader-vertex tiled(p):\n  =>: p + vec3(get(tile 1).x 0 0)\n\
               defshader tiled(uv color):\n  tile =: param(vec4 2)\n  =>: get(tile 0)\n\
               defshader back(uv color):\n  =>: vec4(get(off 0) 0 0 1)\n\
               defshader-vertex back(p):\n  off =: param(float 2)\n  =>: p + vec3(get(off 1) 0 0)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let problems = gpu.set_shaders(&game.shaders);
    assert!(problems.len() == 1 && problems[0].contains("shader bad: vertex part") && problems[0].contains("uv"), "{problems:?}");
    let shot = |gpu: &mut Gpu, cmd: serde_json::Value| {
        let view = vec![serde_json::json!({"camera3d": [0, 0, 3]}), cmd];
        gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], &view, None).unwrap()
    };
    // Drawn 40 units to the left, moved back by the vertex part: never
    // culled, and world-pos is where the vertex part put it (x >= 0
    // right of the middle).
    let img = shot(&mut gpu, serde_json::json!({"mesh": "cube", "pos": [-40, 0, 0], "unlit": true, "shader": "shift", "params": {"dx": 40, "r": 1}}));
    assert_eq!((img.get_pixel(6, 8).0, img.get_pixel(10, 8).0), ([255, 0, 0, 255], [255, 255, 0, 255]));
    // Params are shared by both parts and per draw.
    let img = shot(&mut gpu, serde_json::json!({"mesh": "cube", "unlit": true, "shader": "shift", "params": {"dx": 40, "r": 0}}));
    assert_eq!(img.get_pixel(8, 8).0, [0, 0, 0, 255], "moved out of sight");
    // A param declared in one part counts in the other, whichever
    // part comes first.
    let img = shot(&mut gpu, serde_json::json!({"mesh": "cube", "pos": [-40, 0, 0], "unlit": true, "shader": "tiled", "params": {"tile": [[0, 1, 0, 1], [40, 0, 0, 0]]}}));
    assert_eq!(img.get_pixel(8, 8).0, [0, 255, 0, 255]);
    let img = shot(&mut gpu, serde_json::json!({"mesh": "cube", "pos": [-40, 0, 0], "unlit": true, "shader": "back", "params": {"off": [1, 40]}}));
    assert_eq!(img.get_pixel(8, 8).0, [255, 0, 0, 255]);
    // A vertex part alone: the mesh's own colour.
    let img = shot(&mut gpu, serde_json::json!({"mesh": "cube", "pos": [-40, 0, 0], "unlit": true, "color": [0, 0, 1, 1], "shader": "bare", "params": {"dx": 40}}));
    assert_eq!(img.get_pixel(8, 8).0, [0, 0, 255, 255]);
    let mut b2 = crate::draw::Builder::new(&mut gpu);
    let e = b2.command(&serde_json::json!({"rect": [0, 0, 4, 4], "shader": "bare", "params": {"dx": 1}})).unwrap_err();
    assert!(e.contains("vertex part"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn group_clips_and_clipped_3d() {
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
        eprintln!("no GPU adapter; skipping");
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
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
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
