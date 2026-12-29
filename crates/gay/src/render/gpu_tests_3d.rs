//! The renderer's (crates/gay-render) 3D tests: meshes, lights, shadows, 3D shaders.
//! These open a game, so they live in the engine; the rest are in
//! crates/gay-render/src/gpu/.

use gay_render::gpu::*;

/// Post shaders read the 3D depth (`depth`, `world-at`) and the camera
/// (`screen-pos`, `cam-pos`) of the 3D they cover: the frame's, or a
/// group's own.
#[test]
fn post_reads_depth_and_camera() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-post-depth-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader deep(uv color):\n  =>: vec4(clamp((depth(uv) / 10) 0 1) 0 0 1)\n\
               defshader where(uv color):\n  p =: screen-pos([0 0 0])\n  =>: vec4(p.x p.y (p.z / 10) 1)\n\
               defshader surface(uv color):\n  w =: world-at(uv)\n  =>: vec4(w.z (cam-pos.z / 10) 0 1)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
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

/// `shader:` on meshes, billboards and ribbons: the shader's colour is
/// lit and fogged like a texture's; mesh inputs (`world-pos`) work there
/// and make a shader mesh-only; params are per draw.
#[test]
fn defshader_on_meshes() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-mesh-shader-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader tint(uv color):\n  =>: vec4(r 0 1 1)\n\
               defshader height(uv color):\n  =>: vec4(0 step(0 world-pos.y) 0 1)\n\
               defshader facing(uv color):\n  =>: vec4(0 0 abs(dot(world-normal view-dir)) 1)\n\
               defshader eye(uv color):\n  =>: vec4(0 step(2.5 cam-pos.z) 0 1)\n\
               defshader screen(uv color):\n  =>: vec4(0 step((size.x * 0.25) xy.x) 0 1)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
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
    assert_eq!(gpu.mesh_shader_count(), 5, "all five shaders are warm");
    // A mesh-only shader on a 2D shape: the built-in shader, and a problem said.
    let mut b2 = gay_render::draw::Builder::new(&mut gpu);
    let e = b2.command(&serde_json::json!({"rect": [0, 0, 4, 4], "shader": "height"})).unwrap_err();
    assert!(e.contains("only meshes have"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `parts:` on a mesh draws each material its own way: its own shader and
/// params, colour, unlit, or hidden; the rest as the command says, on plain
/// and skinned (posed) meshes. Unknown names are reported, the rest drawn.
#[test]
fn mesh_parts_by_material() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-mesh-parts-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("assets/sq.glb"), gay_render::mesh::rig::two_parts(false)).unwrap();
    std::fs::write(dir.join("assets/sqr.glb"), gay_render::mesh::rig::two_parts(true)).unwrap();
    let src = "!ys-0\ndefshader solid(uv color):\n  =>: vec4(r g 0 1)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    assert!(gpu.set_shaders(&game.shaders).is_empty());
    use serde_json::json;
    // Left half (Skin) and right half (Hair) of the square, at x 4 and 12.
    let row = |gpu: &mut Gpu, cmd: serde_json::Value| {
        let view = json!([{"camera3d": [0, 0, 2.4]}, cmd]);
        let img = gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        (img.get_pixel(4, 8).0, img.get_pixel(12, 8).0)
    };
    for mesh in ["sq", "sqr"] {
        let base = json!({"mesh": mesh, "unlit": true, "shader": "solid", "params": {"r": 1, "g": 0}});
        assert_eq!(row(&mut gpu, base.clone()), ([255, 0, 0, 255], [255, 0, 0, 255]), "{mesh}: one shader for all");
        let mut c = base.clone();
        c["parts"] = json!({"Hair": {"params": {"r": 0, "g": 1}}});
        assert_eq!(row(&mut gpu, c), ([255, 0, 0, 255], [0, 255, 0, 255]), "{mesh}: params alone keep the shader");
        let mut c = base.clone();
        c["parts"] = json!({"Skin": {"shader": null, "color": [0, 0, 1, 1]}, "Hair": {"hide": true}});
        assert_eq!(row(&mut gpu, c), ([0, 0, 255, 255], [0, 0, 0, 255]), "{mesh}: built-in shader, colour; hidden");
    }
    // Posed (anim on a skinned mesh) keeps its parts.
    let posed = json!({"mesh": "sqr", "unlit": true, "anim": "idle", "time": 0.5, "shader": "solid", "params": {"r": 1, "g": 0}, "parts": {"Skin": {"hide": true}}});
    assert_eq!(row(&mut gpu, posed), ([0, 0, 0, 255], [255, 0, 0, 255]));
    // Unknown names and bad parts: reported, the rest drawn.
    let mut b = gay_render::draw::Builder::new(&mut gpu);
    b.logical = Some((16, 16));
    let e = b.command(&json!({"mesh": "sq", "parts": {"Hat": {"hide": true}}})).unwrap_err();
    assert!(e.contains("no material \"Hat\" (it has Hair, Skin)"), "{e}");
    let e = b.command(&json!({"mesh": "cube", "parts": {"Hat": {"hide": true}}})).unwrap_err();
    assert!(e.contains("no materials"), "{e}");
    let e = b.command(&json!({"mesh": "sq", "parts": {"Hair": {"params": {"r": 1}}}})).unwrap_err();
    assert!(e.contains("params without a shader"), "{e}");
    let e = b.command(&json!({"mesh": "sq", "parts": [1]})).unwrap_err();
    assert!(e.contains("map of material name"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `cull: back | front` leaves faces out (a mirroring scale swaps which),
/// and a vertex part reads its vertex's world-normal, color and uv: with
/// both, a mesh drawn again pushed out along its normals with its front
/// faces left out is an outline around it (an inverted hull).
#[test]
fn mesh_cull_and_vertex_inputs() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-mesh-cull-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader side(uv color):\n  =>: vec4((1 - step(0 dot(world-normal view-dir))) step(0 dot(world-normal view-dir)) 0 1)\n\
               defshader-vertex hull(p):\n  =>: p + (world-normal * w)\n\
               defshader hull(uv color):\n  =>: vec4(0 1 0 1)\n\
               defshader-vertex by-color(p):\n  =>: p + vec3((color.r * dx) (uv.x * 0) 0)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let problems = gpu.set_shaders(&game.shaders);
    assert!(problems.is_empty(), "{problems:?}");
    use serde_json::json;
    let shot = |gpu: &mut Gpu, cmds: serde_json::Value| {
        let mut view = vec![json!({"camera3d": [0, 0, 3]})];
        view.extend(cmds.as_array().unwrap().iter().cloned());
        gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], &view, None).unwrap()
    };
    // Green where a front face shows, red where a back face does.
    let cube = |cull: &str, scale: [f32; 3]| json!([{"mesh": "cube", "unlit": true, "shader": "side", "params": {}, "cull": cull, "scale": scale}]);
    let mid = |gpu: &mut Gpu, cmds| shot(gpu, cmds).get_pixel(16, 16).0;
    assert_eq!(mid(&mut gpu, cube("none", [1.0; 3])), [0, 255, 0, 255]);
    assert_eq!(mid(&mut gpu, cube("back", [1.0; 3])), [0, 255, 0, 255]);
    assert_eq!(mid(&mut gpu, cube("front", [1.0; 3])), [255, 0, 0, 255], "the far side, from inside");
    assert_eq!(mid(&mut gpu, cube("back", [-1.0, 1.0, 1.0])), [0, 255, 0, 255], "mirrored: still the near side");
    assert_eq!(mid(&mut gpu, cube("front", [-1.0, 1.0, 1.0])), [255, 0, 0, 255]);
    // An outline: the sphere, then the same sphere pushed out along its
    // normals with its front faces left out. The middle is the sphere, a
    // ring around it the hull.
    let ball = json!({"mesh": "sphere", "unlit": true, "color": [0, 0, 1, 1]});
    let hull = |cull: &str| json!({"mesh": "sphere", "unlit": true, "shader": "hull", "params": {"w": 0.15}, "cull": cull});
    let img = shot(&mut gpu, json!([ball, hull("front")]));
    assert_eq!(img.get_pixel(16, 16).0, [0, 0, 255, 255], "the sphere shows through");
    let ring = (0..32).map(|x| img.get_pixel(x, 16).0).filter(|p| *p == [0, 255, 0, 255]).count();
    assert!(ring >= 2, "a ring of hull on both sides: {ring}");
    assert_eq!(shot(&mut gpu, json!([ball, hull("none")])).get_pixel(16, 16).0, [0, 255, 0, 255], "uncut, the hull covers it");
    // The vertex colour (times the draw's) reaches the vertex part: red 1
    // moves it back from 40 to the left.
    let img = shot(&mut gpu, json!([{"mesh": "cube", "pos": [-40, 0, 0], "unlit": true, "color": [1, 0, 0, 1], "shader": "by-color", "params": {"dx": 40}}]));
    assert_eq!(img.get_pixel(16, 16).0, [255, 0, 0, 255]);
    // A bad cull is refused.
    let mut b = gay_render::draw::Builder::new(&mut gpu);
    let e = b.command(&json!({"mesh": "cube", "cull": "sideways"})).unwrap_err();
    assert!(e.contains("cull is back, front or none"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An inverted-hull outline pushed out along `smooth-normal` keeps a cube's
/// faces joined; along the per-face `world-normal` they come apart at the
/// edges and corners and the background shows through between them.
#[test]
fn smooth_normal_outline_has_no_gaps_on_a_cube() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-smooth-normal-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader-vertex per-face(p):\n  =>: p + (world-normal * 0.25)\n\
               defshader per-face(uv color):\n  =>: vec4(0 1 0 1)\n\
               defshader-vertex smoothed(p):\n  =>: p + (smooth-normal * 0.25)\n\
               defshader smoothed(uv color):\n  =>: vec4(0 1 0 1)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let problems = gpu.set_shaders(&game.shaders);
    assert!(problems.is_empty(), "{problems:?}");
    // Only the shader whose vertex part reads it makes posed meshes weld.
    use gay_render::draw::Textures;
    let reads = |gpu: &mut Gpu, name: &str| gpu.shader(name).is_some_and(|(id, _)| gpu.shader_reads_smooth(id));
    assert!(reads(&mut gpu, "smoothed"));
    assert!(!reads(&mut gpu, "per-face"));
    use serde_json::json;
    // Only the hull, seen from outside with its front faces left out: the
    // far faces. Black pixels in the middle of the cube's silhouette are gaps.
    let gaps = |gpu: &mut Gpu, shader: &str| {
        let view = vec![
            json!({"camera3d": [0, 0, 3]}),
            json!({"mesh": "cube", "unlit": true, "shader": shader, "params": {}, "cull": "front", "rot": [0.6, 0.7, 0.0]}),
        ];
        let img = gpu.render_to_image((64, 64), [0.0, 0.0, 0.0, 1.0], &view, None).unwrap();
        let mut n = 0;
        let mut green = 0;
        for y in 0..64u32 {
            for x in 0..64u32 {
                let p = img.get_pixel(x, y).0;
                if p[1] > 128 {
                    green += 1;
                }
                let (dx, dy) = (x as i32 - 32, y as i32 - 32);
                if dx * dx + dy * dy <= 12 * 12 && p[1] < 128 {
                    n += 1;
                }
            }
        }
        assert!(green > 300, "{shader}: the hull shows ({green} pixels)");
        n
    };
    let smooth = gaps(&mut gpu, "smoothed");
    let flat = gaps(&mut gpu, "per-face");
    assert_eq!(smooth, 0, "no gap with the smoothed normal");
    assert!(flat > 0, "per-face normals leave gaps ({flat}), or this test shows nothing");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Mesh shaders read the scene's sun: `sun-dir` (the way to it),
/// `sun-color`, `ambient` and `sunlit` (past shadows); an `unlit` mesh
/// whose shader reads them casts the sun's shadow, since it lights itself.
#[test]
fn mesh_shaders_read_the_sun() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-mesh-sun-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader sun-col(uv color):\n  =>: vec4(sun-color 1)\n\
               defshader facing(uv color):\n  =>: vec4(max(dot(world-normal sun-dir) 0) 0 0 1)\n\
               defshader amb(uv color):\n  =>: vec4(ambient 1)\n\
               defshader shade(uv color):\n  =>: vec4(sunlit sunlit sunlit 1)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    assert!(gpu.set_shaders(&game.shaders).is_empty());
    use serde_json::json;
    let shot = |gpu: &mut Gpu, cmds: serde_json::Value| {
        gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], cmds.as_array().unwrap(), None).unwrap()
    };
    let cube = |sh: &str| json!({"mesh": "cube", "unlit": true, "shader": sh, "params": {}});
    let front = |gpu: &mut Gpu, light: serde_json::Value, sh: &str| shot(gpu, json!([{"camera3d": [0, 0, 3]}, light, cube(sh)])).get_pixel(16, 16).0;
    // Light travelling -z: the sun is toward +z, where the camera and the cube's near face are.
    assert_eq!(front(&mut gpu, json!({"light3d": [0, 0, -1], "color": [1, 0, 0]}), "sun-col"), [255, 0, 0, 255]);
    assert_eq!(front(&mut gpu, json!({"light3d": [0, 0, -1]}), "facing"), [255, 0, 0, 255]);
    assert_eq!(front(&mut gpu, json!({"light3d": [0, 0, 1]}), "facing"), [0, 0, 0, 255], "lit from behind");
    assert_eq!(front(&mut gpu, json!({"light3d": [0, 0, -1], "ambient": [0, 1, 0]}), "amb"), [0, 255, 0, 255]);
    // From above: a floor showing `sunlit`, a cube up at the left, the sun
    // slanting to the right, so the cube's shadow falls right of the middle.
    let scene = |caster: serde_json::Value| {
        json!([
            {"camera3d": [0, 5, 0.001], "target": [0, 0, 0]},
            {"light3d": [1, -1, 0], "shadows": true},
            {"mesh": "plane", "scale": 10, "unlit": true, "shader": "shade", "params": {}},
            caster
        ])
    };
    let row = |img: &image::RgbaImage| (0..32).map(|x| img.get_pixel(x, 16).0[0]).collect::<Vec<u8>>();
    let lit_caster = row(&shot(&mut gpu, scene(json!({"mesh": "cube", "pos": [-0.5, 1, 0], "scale": 0.5, "unlit": true, "shader": "shade", "params": {}}))));
    let plain_unlit = row(&shot(&mut gpu, scene(json!({"mesh": "cube", "pos": [-0.5, 1, 0], "scale": 0.5, "unlit": true}))));
    assert!(lit_caster[19] < 60 && lit_caster[28] > 200, "the shadow, then sun: {lit_caster:?}");
    assert!(plain_unlit[19] > 200, "a plain unlit cube casts none: {plain_unlit:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Mesh shaders read the camera's sky in any direction, sharp or blurred
/// (`sky`, the ambient light without one), and all the light on the surface
/// (`scene-light`): an `unlit` mesh lit by its shader is the plain lit mesh.
#[test]
fn mesh_shaders_read_the_sky_and_the_light() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-mesh-sky-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    // A panorama of black and white stripes.
    image::RgbaImage::from_fn(128, 64, |x, _| image::Rgba(if x / 4 % 2 == 0 { [255; 4] } else { [0, 0, 0, 255] })).save(dir.join("assets/stripes.png")).unwrap();
    let src = "!ys-0\ndefshader toward(uv color):\n  dir =: param(vec3)\n  =>: vec4(sky(dir) 1)\n\
               defshader blurred(uv color):\n  =>: vec4(sky(reflect((view-dir * -1) world-normal) blur) 1)\n\
               defshader lit(uv color):\n  =>: vec4((color.rgb * scene-light) color.a)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    assert_eq!(gpu.set_shaders(&game.shaders), Vec::<String>::new());
    use serde_json::json;
    let mut shot = |cmds: serde_json::Value| gpu.render_to_image((64, 64), [0.0, 0.0, 0.0, 1.0], cmds.as_array().unwrap(), None).unwrap();
    let mut toward = |cam: serde_json::Value, dir: [f32; 3]| {
        let cube = json!({"mesh": "cube", "unlit": true, "shader": "toward", "params": {"dir": dir}});
        shot(json!([cam, {"light3d": [0, 0, -1], "ambient": [0, 1, 1]}, cube])).get_pixel(32, 32).0
    };
    let gradient = json!({"camera3d": [0, 0, 3], "sky": {"top": [1, 0, 0], "horizon": [0, 1, 0], "bottom": [0, 0, 1]}});
    assert_eq!(toward(gradient.clone(), [0.0, 2.0, 0.0]), [255, 0, 0, 255], "any length");
    assert_eq!(toward(gradient.clone(), [0.0, -1.0, 0.0]), [0, 0, 255, 255]);
    assert_eq!(toward(gradient, [1.0, 0.0, 0.0]), [0, 255, 0, 255]);
    assert_eq!(toward(json!({"camera3d": [0, 0, 3]}), [0.0, 1.0, 0.0]), [0, 255, 255, 255], "no sky: the ambient light");
    let mut spread = |blur: f32| {
        let ball = json!({"mesh": "sphere", "scale": 2, "unlit": true, "shader": "blurred", "params": {"blur": blur}});
        let img = shot(json!([{"camera3d": [0, 0, 3], "sky": "stripes"}, ball]));
        let row: Vec<u8> = (22..42).map(|x| img.get_pixel(x, 32).0[0]).collect();
        row.iter().max().unwrap() - row.iter().min().unwrap()
    };
    assert!(spread(0.0) > 200 && spread(1.0) < 40, "sharp {} and blurred {}", spread(0.0), spread(1.0));
    let mut lit = |own: bool| {
        let mut ball = json!({"mesh": "sphere", "scale": 2, "color": [0.8, 0.5, 0.3, 1]});
        if own {
            ball.as_object_mut().unwrap().extend(json!({"unlit": true, "shader": "lit", "params": {}}).as_object().unwrap().clone());
        }
        shot(json!([
            {"camera3d": [0, 0, 3]},
            {"light3d": [-1, -1, -1], "shadows": true, "color": [0.5, 0.5, 0.4]},
            {"light3d": true, "pos": [1.5, 0, 1.5], "color": [0, 0.4, 0.6]},
            {"light3d": [0, -1, 0], "pos": [0, 2, 0], "cone": 0.6, "color": [0.5, 0, 0]},
            ball,
            {"mesh": "cube", "pos": [0.6, 1.2, 0.9], "scale": 0.3}
        ]))
    };
    let (own, plain) = (lit(true), lit(false));
    let most = own.as_raw().iter().zip(plain.as_raw()).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
    assert!(most <= 1, "its own light and the engine's differ by {most}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `defshader-vertex`: a mesh shader's vertex part moves vertices
/// before they are drawn, shares the shader's params, and its draws are
/// never culled (their bounds say nothing). Alone, it draws the mesh's
/// colours; a 2D shape can't use it; it can't read fragment inputs.
#[test]
fn defshader_vertex_part() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-vertex-shader-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader-vertex shift(p):\n  =>: p + vec3(dx 0 0)\n\
               defshader shift(uv color):\n  =>: vec4(r step(0 world-pos.x) 0 1)\n\
               defshader-vertex bare(p):\n  =>: p + vec3(dx 0 0)\n\
               defshader-vertex bad(p):\n  =>: p + vec3(view-dir.x 0 0)\n\
               defshader-vertex tiled(p):\n  =>: p + vec3(get(tile 1).x 0 0)\n\
               defshader tiled(uv color):\n  tile =: param(vec4 2)\n  =>: get(tile 0)\n\
               defshader back(uv color):\n  =>: vec4(get(off 0) 0 0 1)\n\
               defshader-vertex back(p):\n  off =: param(float 2)\n  =>: p + vec3(get(off 1) 0 0)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let problems = gpu.set_shaders(&game.shaders);
    assert!(problems.len() == 1 && problems[0].contains("shader bad: vertex part") && problems[0].contains("view-dir"), "{problems:?}");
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
    let mut b2 = gay_render::draw::Builder::new(&mut gpu);
    let e = b2.command(&serde_json::json!({"rect": [0, 0, 4, 4], "shader": "bare", "params": {"dx": 1}})).unwrap_err();
    assert!(e.contains("vertex part"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `param(float each)`: each item of a batch has its own value, in both
/// parts of a shader; a value for all (or a single mesh's) is shared.
#[test]
fn batch_items_have_their_own_params() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-each-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 255, 255, 255])).save(dir.join("assets/dot.png")).unwrap();
    let src = "!ys-0\ndefshader-vertex lift(p):\n  up =: param(float each)\n  =>: p + vec3(0 up 0)\n\
               defshader lift(uv color):\n  tint =: param(vec3 each)\n  =>: vec4((tint * k * step(-100 up)) 1)\n\
               defshader flat(uv color):\n  tint =: param(vec3 each)\n  =>: vec4(tint 1)\n\
               defshader much(uv color):\n  a =: param(vec4 each)\n  b =: param(vec3 each)\n  c =: param(vec2 each)\n  =>: vec4(c.x b.x a.x 1)\n\
               defshader full(uv color):\n  a =: param(vec3 each)\n  b =: param(float each)\n  c =: param(vec4 each)\n  =>: vec4(b a.z c.w 1)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let problems = gpu.set_shaders(&game.shaders);
    assert!(problems.len() == 1 && problems[0].contains("much") && problems[0].contains("more than 8 floats"), "{problems:?}");
    use serde_json::json;
    let shot = |gpu: &mut Gpu, cmd: serde_json::Value| {
        let view = [json!({"camera3d": [0, 0, 8], "ortho": 4}), cmd];
        let img = gpu.render_to_image((32, 16), [0.0, 0.0, 0.0, 1.0], &view, None).unwrap();
        // The middles of the left and right items, and of their places one unit up.
        [(8, 8), (24, 8), (8, 4), (24, 4)].map(|(x, y)| { let p = img.get_pixel(x, y).0; [p[0], p[1], p[2]] })
    };
    let (red, green, blue, none) = ([255, 0, 0], [0, 255, 0], [0, 0, 255], [0, 0, 0]);
    let batch = |params: serde_json::Value| json!({"meshes": [-2, 0, 0, 2, 0, 0], "mesh": "cube", "unlit": true, "shader": "lift", "params": params});
    // Each its own lift (vertex part) and tint (fragment part), k shared.
    let got = shot(&mut gpu, batch(json!({"up": [0, 1], "tint": [1, 0, 0, 0, 1, 0], "k": 1})));
    assert_eq!(got, [red, none, none, green]);
    // Vectors as lists; one lift for all.
    let got = shot(&mut gpu, batch(json!({"up": 1, "tint": [[1, 0, 0], [0, 0, 1]], "k": 1})));
    assert_eq!(got, [none, none, red, blue]);
    // Nothing listed: the shared values reach every item.
    let got = shot(&mut gpu, batch(json!({"up": 0, "tint": [0, 1, 0], "k": 1})));
    assert_eq!(got, [green, green, none, none]);
    // Billboards, drawn farthest first, keep theirs; so does a culled mesh batch.
    let got = shot(&mut gpu, json!({"billboards": [-2, 0, 1, 2, 0, 0], "billboard": "dot", "unlit": true, "shader": "flat", "params": {"tint": [1, 0, 0, 0, 0, 1]}}));
    assert_eq!(got, [red, blue, none, none]);
    let mut culled = batch(json!({"up": [1, 0], "tint": [1, 0, 0, 0, 1, 0], "k": 1}));
    culled["cull"] = json!("back");
    assert_eq!(shot(&mut gpu, culled), [none, green, red, none]);
    // A param behind a vector in the same vec4, and the second vec4.
    let got = shot(&mut gpu, json!({"meshes": [-2, 0, 0, 2, 0, 0], "mesh": "cube", "unlit": true, "shader": "full",
        "params": {"a": [0, 0, 1, 0, 0, 0], "b": [0, 1], "c": [0, 0, 0, 0, 0, 0, 0, 1]}}));
    assert_eq!(got, [green, [255, 0, 255], none, none]);
    // A single mesh and a 2D shape: a plain value.
    let got = shot(&mut gpu, json!({"mesh": "cube", "pos": [2, 0, 0], "unlit": true, "shader": "lift", "params": {"up": 1, "tint": [0, 0, 1], "k": 1}}));
    assert_eq!(got, [none, none, none, blue]);
    let got = shot(&mut gpu, json!({"rect": [0, 0, 16, 16], "shader": "flat", "params": {"tint": [1, 0, 0]}}));
    assert_eq!(got, [red, none, red, none]);
    let mut b = gay_render::draw::Builder::new(&mut gpu);
    let mut err = |cmd| b.command(&cmd).unwrap_err();
    let e = err(batch(json!({"up": [0, 1, 2], "tint": [1, 0, 0], "k": 1})));
    assert!(e.contains("2 items but 3 numbers in param up (1 each)"), "{e}");
    let e = err(batch(json!({"up": [0, "x"], "tint": [1, 0, 0], "k": 1})));
    assert!(e.contains("param up needs a number for each item"), "{e}");
    let e = err(batch(json!({"up": 0, "tint": [1, 0, 0], "k": [1, 2]})));
    assert!(e.contains("param k needs a number"), "{e}");
    let e = err(json!({"mesh": "cube", "shader": "lift", "params": {"up": [0, 1], "tint": [1, 0, 0], "k": 1}}));
    assert!(e.contains("param up needs a number"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `image("name" uv)` in a vertex part moves vertices by an image: a canvas,
/// one that reads its own last picture, or a file. The two parts share the
/// shader's image slots, a name in both taking one.
#[test]
fn vertex_parts_read_images() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-vertex-images-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255])).save(dir.join("assets/red.png")).unwrap();
    let src = "!ys-0\ndefshader-vertex push(p):\n  =>: p + vec3((image(\"map\" uv).r * dx) 0 0)\n\
               defshader-vertex file(p):\n  =>: p + vec3((image(\"red\" uv).r * dx) 0 0)\n\
               defshader-vertex both(p):\n  =>: p + vec3((image(\"map\" uv).r * image(\"red\" uv).r * dx) 0 0)\n\
               defshader both(uv color):\n  =>: image(\"tint\" uv) + (image(\"map\" uv) * 0)\n\
               defshader-vertex five(p):\n  =>: p + image(\"d\" uv).xyz + image(\"e\" uv).xyz\n\
               defshader five(uv color):\n  =>: image(\"a\" uv) + image(\"b\" uv) + image(\"c\" uv)\n\
               defshader-vertex own(p):\n  =>: p + sample(uv).xyz\n\
               defshader grow(uv color):\n  =>: vec4((image(\"map\" uv).r + 0.5) 0 0 1)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let (ok, problems) = compile_shaders(&game.shaders);
    assert_eq!(ok.iter().find(|s| s.name == "both").unwrap().images, ["tint", "map", "red"], "one list, one slot a name");
    assert!(problems.len() == 2, "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("five") && p.contains("at most 4 images")), "{problems:?}");
    assert!(problems.iter().any(|p| p.contains("own") && p.contains("can't read the mesh's own texture")), "{problems:?}");
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    gpu.set_shaders(&game.shaders);
    use serde_json::json;
    // A cube 40 units to the left, which shows only when it is moved back.
    let mut middle = |tick: u64, canvases: serde_json::Value, shader: &str, dx: f32| {
        gpu.tick = tick;
        let mut view = canvases.as_array().unwrap().clone();
        view.push(json!({"camera3d": [0, 0, 3]}));
        view.push(json!({"mesh": "cube", "pos": [-40, 0, 0], "unlit": true, "color": [0, 0, 1, 1], "shader": shader, "params": {"dx": dx}}));
        gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], &view, None).unwrap().get_pixel(8, 8).0
    };
    let canvas = |name: &str, color: [f32; 4]| json!({"canvas": name, "size": [4, 4], "draw": [{"rect": [0, 0, 4, 4], "color": color}]});
    let (red, black, green) = (canvas("map", [1.0, 0.0, 0.0, 1.0]), canvas("map", [0.0, 0.0, 0.0, 1.0]), canvas("tint", [0.0, 1.0, 0.0, 1.0]));
    assert_eq!(middle(1, json!([red]), "push", 40.0), [0, 0, 255, 255], "moved by the canvas");
    assert_eq!(middle(2, json!([black]), "push", 40.0), [0, 0, 0, 255], "a black map moves nothing");
    assert_eq!(middle(3, json!([]), "file", 40.0), [0, 0, 255, 255], "moved by a file");
    assert_eq!(middle(4, json!([green, red]), "both", 40.0), [0, 255, 0, 255], "each part reads its own images");
    // A feedback canvas: half red after one tick, all red after two.
    let sim = json!([{"canvas": "map", "size": [4, 4], "feedback": true, "draw": [{"rect": [0, 0, 4, 4], "shader": "grow", "params": {}}]}]);
    assert_eq!(middle(5, sim.clone(), "push", 40.0), [0, 0, 0, 255], "halfway");
    assert_eq!(middle(6, sim, "push", 40.0), [0, 0, 255, 255], "a tick on");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `image("name" uv)` in a shader reads the image through its mip chain: a
/// 1 px checker on a small mesh averages to grey (in linear light) instead
/// of aliasing into black and white.
#[test]
fn shader_images_are_mipmapped() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-image-mips-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    let checker = image::RgbaImage::from_fn(128, 128, |x, y| if (x + y) % 2 == 0 { image::Rgba([255, 255, 255, 255]) } else { image::Rgba([0, 0, 0, 255]) });
    checker.save(dir.join("assets/chk.png")).unwrap();
    let src = "!ys-0\ndefshader fine(uv color):\n  =>: image(\"chk\" uv)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    assert!(gpu.set_shaders(&game.shaders).is_empty());
    // A 128 px image on a plane about 16 px wide: 8 texels per pixel.
    let view = serde_json::json!([
        {"camera3d": [0, 0, 3]},
        {"mesh": "plane", "rot": [1.5708, 0, 0], "scale": 1, "unlit": true, "shader": "fine", "params": {}}
    ]);
    let img = gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    // Half the light is white: 0.5 linear is about 188 in sRGB (not 128, which averaging the sRGB values gives).
    for (x, y) in [(6, 6), (8, 8), (9, 7), (7, 9)] {
        let p = img.get_pixel(x, y).0;
        assert!(p[..3].iter().all(|&c| c.abs_diff(188) <= 12), "({x}, {y}): {p:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `depth(uv)` in a mesh shader reads the opaque meshes' depth (not the
/// shader's own meshes'), so a shield plane glows where it cuts into a cube
/// and stays dark elsewhere. `uv` is the screen's, `xy / size`; a shader
/// drawn with no opaque mesh behind it reads the camera's far distance.
#[test]
fn mesh_shader_reads_opaque_depth() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-mesh-depth-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\n\
               defshader shield(uv color):\n  p =: screen-pos(world-pos)\n  d =: abs((depth((xy / size)) - p.z))\n  g =: (1 - clamp((d / 0.3) 0 1))\n  =>: vec4(g g g 1)\n\
               defshader far(uv color):\n  =>: vec4((depth((xy / size)) / 1000) 0 0 1)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    assert!(gpu.set_shaders(&game.shaders).is_empty());
    let shot = |gpu: &mut Gpu, view: serde_json::Value| gpu.render_to_image((64, 64), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    use serde_json::json;
    let cam = json!({"camera3d": [0, 3, 5], "target": [0, 0, 0]});
    let cube = json!({"mesh": "cube", "unlit": true, "tint": [0, 0, 1, 1]});
    let shield = json!({"mesh": "plane", "scale": 4, "unlit": true, "shader": "shield", "params": {}});
    let img = shot(&mut gpu, json!([cam, cube, shield]));
    // The plane cuts the cube at mid-height. In front of the cube it shows
    // just below the cube's front edge, where the cube's face is close behind it.
    let glow = (30..45).map(|y| img.get_pixel(32, y).0[0]).max().unwrap();
    assert!(glow > 100, "the plane glows where it meets the cube: {glow}");
    assert_eq!(img.get_pixel(32, 42).0, [0, 0, 0, 255], "dark where the opaque depth is far from the plane");
    assert_eq!(img.get_pixel(32, 30).0, [255, 255, 255, 255], "the cube is drawn as before");
    // Depth is the cube's front face (about 5 away) in front of it, the far
    // distance (1000) with nothing opaque there; the plane's own is not seen.
    let seen = shot(&mut gpu, json!([cam, cube, {"mesh": "plane", "scale": 4, "unlit": true, "shader": "far", "params": {}}]));
    let red = |y: u32| seen.get_pixel(32, y).0[0];
    assert!(red(37) < 40 && red(42) == 255, "{} {}", red(37), red(42));
    // No opaque mesh at all: far everywhere, so no glow.
    let alone = shot(&mut gpu, json!([cam, shield]));
    assert!((0..64).all(|y| alone.get_pixel(32, y).0 == [0, 0, 0, 255]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `fog: false` on a mesh or group leaves the camera's fog off that draw
/// (a mesh's own value wins over its group's); `sky: false` on a group
/// drawn `into` an image leaves the sky out of it, so it is clear where no
/// mesh is.
#[test]
fn fog_and_sky_off_per_draw_or_group() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-fog-off-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    use serde_json::json;
    let shot = |gpu: &mut Gpu, view: serde_json::Value| gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    let (red, green) = ([255, 0, 0, 255], [0, 255, 0, 255]);
    // Cubes 14 away, past the fog's far end (10): on the left, right, and
    // (in the second row of cases) far apart in height.
    let cam = json!({"camera3d": [0, 0, 5], "target": [0, 0, 0], "fog": {"near": 1, "far": 10, "color": [1, 0, 0, 1]}});
    let cube = |x: f32, extra: serde_json::Value| {
        let mut c = json!({"mesh": "cube", "pos": [x, 0, -9], "scale": 3, "unlit": true, "color": [0, 1, 0, 1]});
        c.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        c
    };
    let img = shot(&mut gpu, json!([cam, cube(-3.0, json!({})), cube(3.0, json!({"fog": false}))]));
    assert_eq!(img.get_pixel(10, 16).0, red, "fogged: faded into the fog colour");
    assert_eq!(img.get_pixel(22, 16).0, green, "fog: false keeps its colour");
    // A group's fog: false reaches its meshes; a mesh's own fog: true wins.
    let img = shot(&mut gpu, json!([cam, {"group": [cube(-3.0, json!({"fog": true})), cube(3.0, json!({}))], "fog": false}]));
    assert_eq!(img.get_pixel(10, 16).0, red, "its own fog: true wins");
    assert_eq!(img.get_pixel(22, 16).0, green, "the group's fog: false");
    // Instanced: one `meshes` command, fog: false for all.
    let meshes = |extra: serde_json::Value| {
        let mut c = json!({"meshes": [-3, 0, -9, 3, 0, -9], "mesh": "cube", "scale": 3, "unlit": true, "color": [0, 1, 0, 1]});
        c.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        c
    };
    let img = shot(&mut gpu, json!([cam, meshes(json!({}))]));
    assert_eq!((img.get_pixel(10, 16).0, img.get_pixel(22, 16).0), (red, red));
    let img = shot(&mut gpu, json!([cam, meshes(json!({"fog": false}))]));
    assert_eq!((img.get_pixel(10, 16).0, img.get_pixel(22, 16).0), (green, green));
    // A bad value is refused.
    let mut b = gay_render::draw::Builder::new(&mut gpu);
    let e = b.command(&json!({"mesh": "cube", "fog": "no"})).unwrap_err();
    assert!(e.contains("fog on a mesh or group"), "{e}");
    let e = b.command(&json!({"group": [], "sky": true})).unwrap_err();
    assert!(e.contains("group sky is false"), "{e}");
    drop(b);

    // A group into an image: its camera's sky fills the image, unless the group says sky: false.
    let sky = json!({"camera3d": [0, 0, 5], "target": [0, 0, 0], "sky": {"top": [1, 0, 0, 1], "horizon": [1, 0, 0, 1], "bottom": [1, 0, 0, 1]}});
    let tiny = json!({"mesh": "cube", "scale": 0.5, "unlit": true, "color": [0, 1, 0, 1]});
    let mut into = |extra: serde_json::Value| {
        let mut g = json!({"group": [sky, tiny], "into": "data"});
        g.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        shot(&mut gpu, json!([g, {"sprite": "data"}]))
    };
    let with_sky = into(json!({}));
    assert_eq!(with_sky.get_pixel(2, 2).0, red, "the sky is in the image");
    assert_eq!(with_sky.get_pixel(16, 16).0, green);
    let no_sky = into(json!({"sky": false}));
    assert_eq!(no_sky.get_pixel(2, 2).0, [0, 0, 0, 255], "clear where no mesh is");
    assert_eq!(no_sky.get_pixel(16, 16).0, green, "the mesh still draws");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A glTF material's `alphaMode` says what its image's alpha does: OPAQUE
/// (the default) ignores it, MASK cuts it at `alphaCutoff`, BLEND blends
/// it. The image here is white at alpha 0.5 all over, on black.
#[test]
fn mesh_alpha_modes() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-mesh-alpha-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    let mut png = Vec::new();
    image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 255, 255, 128])).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    use serde_json::json;
    let files = [
        ("opaque-blend", [json!({}), json!({"alphaMode": "BLEND"})]),
        ("mask", [json!({"alphaMode": "MASK", "alphaCutoff": 0.6}), json!({"alphaMode": "MASK", "alphaCutoff": 0.4})]),
    ];
    for (name, mats) in &files {
        std::fs::write(dir.join(format!("assets/{name}.glb")), gay_render::mesh::rig::two_parts_textured(&png, mats.clone())).unwrap();
    }
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    // Left half (material 0) and right half (material 1) of the square.
    let mut row = |mesh: &str| {
        let view = json!([{"camera3d": [0, 0, 2.4]}, {"mesh": mesh, "unlit": true}]);
        let img = gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        (img.get_pixel(4, 8).0[0], img.get_pixel(12, 8).0[0])
    };
    let (opaque, blend) = row("opaque-blend");
    assert_eq!(opaque, 255, "OPAQUE ignores the image's alpha");
    assert!((100..=200).contains(&blend), "BLEND blends it: {blend}");
    assert_eq!(row("mask"), (0, 255), "MASK: 0.5 is under a 0.6 cutoff and over a 0.4 one");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The postfx plugin's `ao` (plugins/postfx) darkens the floor beside a step, and leaves the
/// open floor, the picture's edges, what no mesh covers and thick fog as they are.
#[test]
fn postfx_ao_darkens_corners() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-postfx-ao-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // The view is only the posts; the test draws the world they go over.
    let src = "!ys-0\ndefn config(): hash-map(\"requires\" [\"postfx\"])\ndefn init(env): hash-map()\ndefn update(s i): s\n\
               defn view(s): postfx/posts({\"ao\" {\"radius\" 1 \"strength\" 3}})\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    assert_eq!(gpu.set_shaders(&game.shaders), Vec::<String>::new());
    use serde_json::json;
    let posts: Vec<serde_json::Value> = game.view.nodes().map(gay_render::node::Node::to_json).collect();
    let mut shot = |ao: bool, fog: bool, (w, h): (u32, u32)| {
        let mut world = vec![
            json!({"camera3d": [0, 10, 0], "target": [0, 0, 0], "up": [0, 0, -1], "ortho": h as f64 / 16.0}),
            json!({"mesh": "plane", "scale": [6, 1, 20], "unlit": true, "color": "white"}),
            json!({"mesh": "cube", "pos": [-2, 0.15, 0], "scale": [2, 0.3, 20], "unlit": true, "color": "white"}),
        ];
        if fog {
            world[0]["fog"] = json!({"color": "white", "near": 1, "far": 5});
        }
        if ao {
            world.extend(posts.iter().cloned());
        }
        let view = json!([{"rect": [0, 0, w, h], "color": [1, 0, 0, 1]}, {"group": world}]);
        gpu.render_to_image((w, h), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
    };
    let (plain, ao) = (shot(false, false, (128, 128)), shot(true, false, (128, 128)));
    let at = |img: &image::RgbaImage, x: u32, y: u32| img.get_pixel(x, y).0;
    // 16 pixels a unit: the box ends at pixel 48, the floor at 112.
    for y in [0, 64, 127] {
        assert_eq!(at(&plain, 49, y), [255; 4]);
        assert!(at(&ao, 49, y)[0] < 225, "beside the step at y {y}: {:?}", at(&ao, 49, y));
        assert_eq!(at(&ao, 90, y), [255; 4], "the open floor at y {y}");
        assert_eq!(at(&ao, 32, y), [255; 4], "the top of the step at y {y}");
        assert_eq!(at(&ao, 120, y), [255, 0, 0, 255], "past the floor at y {y}");
    }
    assert_eq!(at(&shot(true, true, (128, 128)), 49, 64), [255; 4], "no shade in thick fog");
    // At odd sizes the half-size image's pixels aren't two by two: a normal
    // read from one depth pixel twice would draw lines over the open floor.
    for (w, h) in [(641, 361), (643, 363)] {
        let (plain, ao) = (shot(false, false, (w, h)), shot(true, false, (w, h)));
        // The box ends one unit left of the middle, the floor three right of it.
        let mid = w / 2;
        let row: Vec<u8> = (mid - 20..mid + 10).map(|x| at(&ao, x, h / 2)[0]).collect();
        assert!(row[4] < 225, "beside the step at {w}x{h}: {row:?}");
        for y in 0..h {
            for x in (mid + 10..mid + 40).chain(mid - 46..mid - 20) {
                assert_eq!(at(&ao, x, y), at(&plain, x, y), "flat ground at {x} {y} of {w}x{h}");
            }
        }
    }
}

/// A post reads the sun and the fog of the 3D under it: `sunlit-at` and `fog-at` at a
/// world point, `sun-dir`, `sun-color` and `sun-range`; without shadows all of it is
/// lit, and another scene's shadows drawn later don't end up in it.
#[test]
fn posts_read_the_sun_and_the_fog() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-post-sun-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\n\
        defshader over(uv color):\n  p =: world-at(uv)\n  =>: vec4(sunlit-at((p + [0 0.1 0])) fog-at(p) (sun-range / 100) 1)\n\
        defshader point(uv color):\n  p =: param(vec3)\n  =>: vec4(sunlit-at(p) sun-dir.y sun-color.g 1)\n\
        defshader warn(uv color):\n  =>: vec4(sunlit-at(world-pos) fog-at(world-pos) (sun-range / 100) 1)\n\
        defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    assert_eq!(gpu.set_shaders(&game.shaders), Vec::<String>::new());
    use serde_json::{Value, json};
    // From straight above, 4 pixels a unit; the sun slants down toward +x, so the box at
    // height 2 shades the floor two units to its right (about pixel 24).
    let world = |shadows: Value, floor: Value| {
        vec![
            json!({"camera3d": [0, 10, 0], "target": [0, 0, 0], "up": [0, 0, -1], "ortho": 8, "fog": {"near": 0, "far": 20}}),
            json!({"light3d": [1, -1, 0], "color": "#00ff00", "ambient": "black", "shadows": shadows}),
            json!({"mesh": "plane", "scale": 20, "shader": floor["shader"], "unlit": floor["unlit"]}),
            json!({"mesh": "cube", "pos": [0, 2, 0], "scale": 1.2, "color": "red"}),
        ]
    };
    let mut shot = |mut view: Vec<Value>, post: Value, grouped: bool, more: Vec<Value>| {
        view.extend(more);
        view.push(post);
        let view = if grouped { json!([{"group": view}]) } else { json!(view) };
        gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
    };
    let at = |img: &image::RgbaImage, x: u32| img.get_pixel(x, 16).0;
    let near = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= 3);
    // 0.51 (the fog), 0.4 and 0.707 in sRGB.
    let (half, forty, seventy) = (190, 170, 218);
    let on = json!({"distance": 40});
    for grouped in [true, false] {
        let img = shot(world(on.clone(), json!({})), json!({"post": "over"}), grouped, vec![]);
        assert!(near(at(&img, 24), [0, half, forty, 255]), "in the shadow: {:?}", at(&img, 24));
        let sun = at(&img, 4);
        assert!(sun[0] == 255 && sun[2].abs_diff(forty) <= 3, "in the sun: {sun:?}");
        // No shadows: lit, and a reach of 0.
        let img = shot(world(json!(false), json!({})), json!({"post": "over"}), grouped, vec![]);
        assert!(near(at(&img, 24), [255, half, 0, 255]), "without shadows: {:?}", at(&img, 24));
        // A post that reads no depth sees the sun too.
        for (x, lit) in [(2.0, 0), (-2.0, 255)] {
            let img = shot(world(on.clone(), json!({})), json!({"post": "point", "params": {"p": [x, 0.1, 0]}}), grouped, vec![]);
            assert!(near(at(&img, 1), [lit, seventy, 255, 255]), "at {x}: {:?}", at(&img, 1));
        }
        // A second scene, in a clipped group, with its box and so its shadow elsewhere.
        let mut other = world(on.clone(), json!({}));
        other[3] = json!({"mesh": "cube", "pos": [-4, 2, 0], "scale": 1.2});
        let more = vec![json!({"group": other, "clip": [0, 0, 4, 4]})];
        let img = shot(world(on.clone(), json!({})), json!({"post": "over"}), grouped, more);
        assert!(near(at(&img, 24), [0, half, forty, 255]), "beside another scene: {:?}", at(&img, 24));
        assert_eq!(at(&img, 8)[0], 255, "the other scene's shadow isn't in it");
    }
    // The same names on a mesh, seen without its post.
    let img = shot(world(on, json!({"shader": "warn", "unlit": true})), json!({"rect": [0, 0, 1, 1]}), false, vec![]);
    assert!(at(&img, 24)[0] < 5 && at(&img, 4)[0] > 150, "on a mesh: {:?} {:?}", at(&img, 24), at(&img, 4));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The postfx plugin's `fxaa` (plugins/postfx) gives a slanted edge steps in between, also
/// where the picture ends in nothing, and leaves flat surfaces as they are.
#[test]
fn postfx_fxaa_smooths_edges() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-postfx-fxaa-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefn config(): hash-map(\"requires\" [\"postfx\"])\ndefn init(env): hash-map()\ndefn update(s i): s\n\
               defn view(s): postfx/posts({\"fxaa\" true})\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    assert_eq!(gpu.set_shaders(&game.shaders), Vec::<String>::new());
    use serde_json::json;
    let posts: Vec<serde_json::Value> = game.view.nodes().map(gay_render::node::Node::to_json).collect();
    let mut shot = |smooth: bool, color: &str| {
        let mut world = vec![
            json!({"camera3d": [0, 0, 10], "target": [0, 0, 0], "ortho": 8}),
            json!({"mesh": "cube", "rot": [0, 0, 0.1], "scale": [4, 4, 1], "unlit": true, "color": color}),
        ];
        if smooth {
            world.extend(posts.iter().cloned());
        }
        let view = json!([{"rect": [0, 0, 128, 128], "color": [1, 1, 1, 1]}, {"group": world}]);
        gpu.render_to_image((128, 128), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
    };
    for color in ["black", "red"] {
        let (plain, smooth) = (shot(false, color), shot(true, color));
        let flat = [*plain.get_pixel(64, 64), *plain.get_pixel(5, 5)];
        let between = |img: &image::RgbaImage| img.pixels().filter(|p| !flat.contains(p)).count();
        assert_eq!(between(&plain), 0, "{color}: hard edges without it");
        // Four edges of 64 pixels, most of them blended.
        assert!(between(&smooth) > 120, "{color}: {} pixels in between", between(&smooth));
        for (x, y) in [(64, 64), (40, 64), (64, 88), (5, 5), (120, 64)] {
            assert_eq!(smooth.get_pixel(x, y), plain.get_pixel(x, y), "{color}: flat at {x} {y}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The postfx plugin's `shafts` light the air the sun reaches, not the air in a shadow, and
/// change nothing without shadows or where the picture is empty.
#[test]
fn postfx_shafts_light_the_sunny_air() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-postfx-shafts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefn config(): hash-map(\"requires\" [\"postfx\"])\ndefn init(env): hash-map()\ndefn update(s i): s\n\
               defn view(s): postfx/posts({\"shafts\" {\"power\" 3}})\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    assert_eq!(gpu.set_shaders(&game.shaders), Vec::<String>::new());
    use serde_json::{Value, json};
    let posts: Vec<Value> = game.view.nodes().map(gay_render::node::Node::to_json).collect();
    // Toward a grey wall, whose top is at the picture's middle. The sun shines straight down,
    // and a roof over the right half keeps it out.
    let mut shot = |shafts: bool, shadows: Value| {
        let mut world = vec![
            json!({"camera3d": [0, 0, 8], "target": [0, 0, -8], "fov": 60}),
            json!({"light3d": [0, -1, 0], "shadows": shadows}),
            json!({"mesh": "cube", "pos": [0, -20, -8], "scale": [60, 40, 1], "unlit": true, "color": "#404040"}),
            json!({"mesh": "cube", "pos": [19.5, 12, 0], "scale": [40, 0.5, 40]}),
        ];
        if shafts {
            world.extend(posts.iter().cloned());
        }
        let view = json!([{"rect": [0, 0, 128, 128], "color": [1, 0, 0, 1]}, {"group": world}]);
        gpu.render_to_image((128, 128), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
    };
    let on = json!({"distance": 40});
    let (plain, lit) = (shot(false, on.clone()), shot(true, on));
    let red = |img: &image::RgbaImage, x: u32, y: u32| img.get_pixel(x, y).0[0];
    assert_eq!((red(&plain, 20, 90), red(&plain, 108, 90)), (64, 64), "the wall");
    assert!(red(&lit, 20, 90) > 100, "the sunny side: {}", red(&lit, 20, 90));
    assert!(red(&lit, 108, 90) < 67, "under the roof: {}", red(&lit, 108, 90));
    assert_eq!(lit.get_pixel(20, 40).0, [255, 0, 0, 255], "over the wall is nothing");
    assert_eq!(shot(true, json!(false)), plain, "without shadows");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The postfx plugin's `dof` keeps an edge at the focus hard and blurs one behind it and one in
/// front of it, whether the focus is a distance or a point.
#[test]
fn postfx_dof_blurs_what_is_out_of_focus() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-postfx-dof-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefn config(): hash-map(\"requires\" [\"postfx\"])\ndefn init(env): hash-map()\ndefn update(s i): s\n\
               defn view(s): vec(concat(postfx/posts({\"dof\" {\"focus\" 10 \"blur\" 0.05}}) postfx/posts({\"dof\" {\"focus\" [3 2 0] \"blur\" 0.05}})))\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    assert_eq!(gpu.set_shaders(&game.shaders), Vec::<String>::new());
    use serde_json::json;
    let posts: Vec<serde_json::Value> = game.view.nodes().map(gay_render::node::Node::to_json).collect();
    let (by_distance, by_point) = posts.split_at(posts.len() / 2);
    // A black card over the left half of a white wall. The camera is 10 from the origin; `z` moves
    // the card, and it and the wall are flat on, so each has one depth.
    let mut shot = |z: f64, wall: f64, posts: &[serde_json::Value]| {
        let mut world = vec![
            json!({"camera3d": [0, 0, 10], "target": [0, 0, 0], "ortho": 8}),
            json!({"mesh": "cube", "pos": [0, 0, wall - 0.05], "scale": [20, 20, 0.1], "unlit": true, "color": "white"}),
            json!({"mesh": "cube", "pos": [-5, 0, z - 0.05], "scale": [10, 20, 0.1], "unlit": true, "color": "black"}),
        ];
        world.extend(posts.iter().cloned());
        gpu.render_to_image((128, 128), [0.0, 0.0, 0.0, 1.0], &[json!({"group": world})], None).unwrap()
    };
    let greys = |img: &image::RgbaImage| (0..128).filter(|&x| !matches!(img.get_pixel(x, 64).0[0], 0..=2 | 253..=255)).count();
    assert_eq!(greys(&shot(0.0, -0.2, &[])), 0, "a hard edge without it");
    for posts in [by_distance, by_point] {
        assert!(greys(&shot(0.0, -0.2, posts)) <= 1, "at the focus: {}", greys(&shot(0.0, -0.2, posts)));
        assert!(greys(&shot(-29.9, -30.0, posts)) >= 5, "far behind it: {}", greys(&shot(-29.9, -30.0, posts)));
        let near = shot(6.0, 0.0, posts);
        // The card in front spreads over the sharp wall.
        assert!(near.get_pixel(66, 64).0[0] < 225, "beside the near card: {:?}", near.get_pixel(66, 64));
        assert_eq!(near.get_pixel(100, 64).0, [255; 4], "the open wall");
        assert_eq!(near.get_pixel(20, 64).0, [0, 0, 0, 255], "the middle of the card");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The atmosphere plugin's sky is blue by day and redder where a low sun stands, the sun shows in
/// it, and what is far fades into it while what is near doesn't.
#[test]
fn atmosphere_follows_the_sun() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = gay_test_tmp::dir().join(format!("gay-engine-atmosphere-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // A group for each height of the sun, which stands ahead, over a black wall near on the left and
    // one far on the right.
    let src = "!ys-0\ndefn config(): hash-map(\"requires\" [\"atmosphere\"])\ndefn init(env): hash-map()\ndefn update(s i): s\n\
               WORLD =: vector({\"camera3d\" [0 0 0] \"target\" [0 0 -1] \"fov\" 60 \"far\" 500}\n\
               \x20 {\"mesh\" \"cube\" \"pos\" [-3 -5 -5] \"scale\" [6 10 0.1] \"unlit\" true \"color\" \"black\"}\n\
               \x20 {\"mesh\" \"cube\" \"pos\" [200 -200 -300] \"scale\" [400 400 1] \"unlit\" true \"color\" \"black\"})\n\
               defn view(s): mapv(\\(hash-map(\"group\" atmosphere/scene(WORLD hash-map(\"height\" _ \"haze\" 0.005)))) [60 10 -40])\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    assert_eq!(gpu.set_shaders(&game.shaders), Vec::<String>::new());
    let groups: Vec<serde_json::Value> = game.view.nodes().map(gay_render::node::Node::to_json).collect();
    let mut shot = |i: usize| gpu.render_to_image((256, 256), [0.0, 0.0, 0.0, 1.0], &groups[i..=i], None).unwrap();
    let (day, low, night) = (shot(0), shot(1), shot(2));
    let at = |img: &image::RgbaImage, x: u32, y: u32| img.get_pixel(x, y).0.map(i32::from);
    let blue = |[r, _, b, _]: [i32; 4]| b - r;
    assert!(blue(at(&day, 20, 10)) > 60, "a blue sky by day: {:?}", at(&day, 20, 10));
    // 10 degrees up with a view of 60: 39 pixels over the middle.
    assert_eq!(at(&low, 128, 89), [255; 4], "the sun");
    assert!(blue(at(&low, 128, 120)) < blue(at(&low, 20, 10)), "warmer under it: {:?}", at(&low, 128, 120));
    assert!(at(&night, 20, 100)[2] < 90, "dark at night: {:?}", at(&night, 20, 100));
    for (name, img) in [("day", &day), ("low", &low)] {
        let (near, far) = (at(img, 60, 200), at(img, 200, 150));
        assert!(near[2] < 60, "{name}: the near wall stays dark: {near:?}");
        assert!(far[2] > 100 && blue(far) > 0, "{name}: the far one fades, blue first: {far:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
