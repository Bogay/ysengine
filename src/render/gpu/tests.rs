//! The renderer's tests: 2D drawing, shaders, post passes, images and fonts.

use super::*;

#[test]
fn overlay_wraps_at_spaces() {
    assert_eq!(wrap("", 10), vec![""]);
    assert_eq!(wrap("one two three four", 10), vec!["one two", "three four"]);
    assert_eq!(wrap("  ab cd", 10), vec!["  ab cd"]);
    assert_eq!(wrap("abcdefghijklmnop", 10), vec!["abcdefghij", "klmnop"]);
}

/// Every shader in src/testdata/shaders.ys converts to valid WGSL, and the
/// bad-* ones are reported without stopping the game from loading.
#[test]
fn defshader_cases() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-shaders-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ys"), include_str!("../../testdata/shaders.ys")).unwrap();
    let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let (ok, problems) = compile_shaders(&game.shaders);
    let mut good: Vec<&str> = ok.iter().map(|s| s.name.as_str()).collect();
    good.sort();
    assert_eq!(
        good,
        [
            "array-params",
            "booleans",
            "branch-let",
            "equality",
            "helper-fn",
            "hyphen-param",
            "loop-early",
            "loop-sum",
            "misc",
            "name-clash",
            "negate",
            "rebind",
            "vector-params"
        ],
        "problems: {problems:#?}"
    );
    assert_eq!(problems.len(), 14, "{problems:#?}");
    for (bad, msg) in [
        ("bad-two-arg-if", "needs a then and an else"),
        ("bad-string", "strings are not allowed"),
        ("bad-unknown-fn", "sinn"),
        ("bad-namespaced", "unknown function str/join"),
        ("bad-recursive", "shader fn loops-itself calls itself"),
        ("bad-helper-free-name", "unknown name strength in shader fn free-name"),
        ("bad-helper-arity", "shader fn sq takes 1 argument(s), not 2"),
        ("bad-loop-count", "loops over range(n) or range(a b), with whole numbers"),
        ("bad-loop-long", "at most 1024 times"),
        ("bad-reduced-outside", "reduced is allowed only"),
        ("bad-param-type", "param takes a type"),
        ("bad-whole-array", "pts is an array param"),
        ("bad-index-range", "index 4 is outside an array param of 4"),
        ("bad-too-many-floats", "parameters take 57 floats, more than 56"),
    ] {
        let p = problems.iter().find(|p| p.starts_with(&format!("shader {bad}:"))).expect(bad);
        assert!(p.contains(msg), "{p}");
    }
    let hp = ok.iter().find(|s| s.name == "hyphen-param").unwrap();
    assert_eq!(hp.params.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["glow-amt"]);
    // Biggest alignment first: the arrays' vec4s, then vectors, then floats.
    let ap = ok.iter().find(|s| s.name == "array-params").unwrap();
    let lay: Vec<_> = ap.params.iter().map(|p| (p.name.as_str(), p.width, p.len, p.offset)).collect();
    assert_eq!(lay, [("pts", 2, 4, 0), ("ws", 1, 6, 16), ("n", 1, 0, 24)]);
    let vp = ok.iter().find(|s| s.name == "vector-params").unwrap();
    let lay: Vec<_> = vp.params.iter().map(|p| (p.name.as_str(), p.offset)).collect();
    assert_eq!(lay, [("tint", 0), ("at", 4), ("k", 6)]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn viewport_modes() {
    // 1100x650 holding 160x90: fit scales by 6.875, integer by 6.
    let [x, y, w, h] = viewport((1100, 650), (160, 90), Scaling::Fit);
    assert_eq!((x, w, h), (0.0, 1100.0, 618.75));
    assert!((y - 15.625).abs() < 1e-3);
    assert_eq!(viewport((1100, 650), (160, 90), Scaling::Integer), [70.0, 55.0, 960.0, 540.0]);
    assert_eq!(viewport((1100, 650), (160, 90), Scaling::Stretch), [0.0, 0.0, 1100.0, 650.0]);
    // Odd leftovers round down to whole pixels.
    assert_eq!(viewport((161, 91), (160, 90), Scaling::Integer), [0.0, 0.0, 160.0, 90.0]);
    // Smaller than the canvas: integer falls back to fit.
    assert_eq!(viewport((80, 45), (160, 90), Scaling::Integer), [0.0, 0.0, 80.0, 45.0]);
    assert_eq!(Scaling::parse("pixel-perfect"), Some(Scaling::Integer));
    assert_eq!(Scaling::parse("zoom"), None);
}

#[test]
fn resizable_sizes() {
    // Integer: the biggest whole zoom that still shows 160x90, the rest is extra world.
    assert_eq!(resized_logical((1100, 650), (160, 90), Scaling::Integer, 1.0), (183, 108));
    assert_eq!(resized_logical((1280, 720), (160, 90), Scaling::Integer, 2.0), (160, 90));
    assert_eq!(resized_logical((100, 50), (160, 90), Scaling::Integer, 1.0), (100, 50));
    // Otherwise one logical pixel per display point.
    assert_eq!(resized_logical((1600, 900), (800, 600), Scaling::Fit, 2.0), (800, 450));
    assert_eq!(resized_logical((0, 0), (800, 600), Scaling::Fit, 1.0), (1, 1));
    // content-scale multiplies the display's factor: 1.5 on a 1x display.
    assert_eq!(resized_logical((1200, 720), (800, 600), Scaling::Fit, 1.5), (800, 480));
}

/// A shader with a helper, a loop and vector and array params draws
/// what the CPU works out from the same values.
#[test]
fn shader_loops_and_array_params() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-shader-arrays-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader-fn half(x): x * 0.5\n\
               defshader sum(uv color):\n  vs =: param(float 6)\n  c =: param(vec3)\n  s =:\n    reduce _ 0 range(6):\n      \
               fn(acc i):\n        if (i > 3):\n          reduced: acc\n          else: acc + vs.$i\n  =>: vec4((c * half(s)) 1)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    assert_eq!(gpu.set_shaders(&game.shaders), Vec::<String>::new());
    // 0.4 + 0.2 + 0.2 + 0.2, stopping before the fifth: 1.0, halved
    // (0.5 and 0.25, which the sRGB target stores as 187 and 137).
    let view = serde_json::json!([{"rect": [0, 0, 4, 4], "shader": "sum",
        "params": {"vs": [0.4, 0.2, 0.2, 0.2, 5, 5], "c": [1, 0.5, 0]}}]);
    let img = gpu.render_to_image((4, 4), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    let [r, g, b, _] = img.get_pixel(1, 1).0;
    assert!(r.abs_diff(187) <= 2 && g.abs_diff(137) <= 2 && b == 0, "{:?}", img.get_pixel(1, 1).0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The sdf package draws a shape where its CPU distance says it is:
/// every pixel 2 pixels inside is filled, every one 2 outside is not.
/// Between them the shapes use every op, and each is drawn a second time
/// with other numbers through the same shader.
#[test]
fn sdf_package_gpu_matches_cpu() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-sdf-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // (shader name, shape, the same structure with other numbers)
    let shapes = [
        (
            "blob",
            r#"+["smooth-union" 6 ["move" 20 30 ["rotate" 0.5 ["box" 24 12]]] ["subtract" ["move" 44 24 ["circle" 14]] ["move" 50 20 ["circle" 6]]] ["move" 30 50 ["ring" 3 ["triangle" -10 0 10 0 0 -12]]]]"#,
            r#"+["smooth-union" 10 ["move" 24 26 ["rotate" -1.2 ["box" 30 10]]] ["subtract" ["move" 40 30 ["circle" 16]] ["move" 36 34 ["circle" 5]]] ["move" 26 48 ["ring" 5 ["triangle" 12 0 -10 4 2 -14]]]]"#,
        ),
        (
            "rest",
            r#"+["move" 32 32 ["union" ["smooth-subtract" 4 ["scale" 1.5 ["round" 2 ["box" 16 12]]] ["circle" 5]] ["smooth-intersect" 3 ["move" -14 -14 ["circle" 11]] ["move" -10 -10 ["box" 16 16]]] ["intersect" ["move" 14 14 ["circle" 10]] ["move" 18 14 ["circle" 10]]] ["round" 4 ["segment" -22 20 -8 8]]]]"#,
            r#"+["move" 30 34 ["union" ["smooth-subtract" 2 ["scale" 0.8 ["round" 4 ["box" 20 24]]] ["circle" 7]] ["smooth-intersect" 6 ["move" -12 -16 ["circle" 12]] ["move" -16 -12 ["box" 14 18]]] ["intersect" ["move" 16 12 ["circle" 12]] ["move" 12 16 ["circle" 9]]] ["round" 3 ["segment" -24 24 -10 6]]]]"#,
        ),
    ];
    let mut src = String::from("!ys-0\ndefn config()::\n  requires: [sdf]\n");
    for (i, (name, shape, other)) in shapes.iter().enumerate() {
        src += &format!("shape-{i} =: {shape}\nother-{i} =: {other}\nname-{i} =: sdf-define(\"{name}\" shape-{i})\n");
    }
    src += "defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    assert_eq!(gpu.set_shaders(&game.shaders), Vec::<String>::new());
    for (i, (name, _, _)) in shapes.iter().enumerate() {
        for var in ["shape", "other"] {
            let cmd = game.eval(&format!("!ys-0\n=>: sdf-draw(\"{name}\" {var}-{i} {{\"color\" \"#fff\"}})\n")).unwrap();
            let dist = game
                .eval(&format!(
                    "!ys-0\n=>: mapv(fn([y] mapv(fn([x] sdf-distance({var}-{i} [(x + 0.5) (y + 0.5)])) range(64))) range(64))\n"
                ))
                .unwrap();
            let img = gpu.render_to_image((64, 64), [0.0, 0.0, 0.0, 1.0], &[cmd], None).unwrap();
            let (mut inside, mut wrong) = (0, Vec::new());
            for y in 0..64u32 {
                for x in 0..64u32 {
                    let d = dist[y as usize][x as usize].as_f64().unwrap();
                    let r = img.get_pixel(x, y).0[0];
                    // The antialiased edge is about a pixel wide each way.
                    inside += (d < -2.0) as u32;
                    if (d < -2.0 && r < 250) || (d > 2.0 && r > 5) {
                        wrong.push((x, y, d, r));
                    }
                }
            }
            assert!(inside > 300, "{var}-{i} covers {inside} pixels");
            assert_eq!(wrong, [], "pixels the GPU and CPU disagree on in {var}-{i}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `post` runs a shader over the finished frame; two chain in order.
#[test]
fn post_passes() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-post-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader invert(uv color):\n  c =: sample(uv)\n  =>: vec4((1 - c.rgb) 1)\n\
               defshader left(uv color):\n  c =: sample(uv)\n  =>: if((uv.x < 0.5) c vec4(0 0 1 1))\n\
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
    let red = serde_json::json!({"rect": [0, 0, 8, 4], "color": [1, 0, 0, 1]});
    let px = |gpu: &mut Gpu, view: serde_json::Value| {
        let img = gpu.render_to_image((8, 4), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        (img.get_pixel(1, 1).0, img.get_pixel(6, 1).0)
    };
    assert_eq!(px(&mut gpu, serde_json::json!([red])), ([255, 0, 0, 255], [255, 0, 0, 255]));
    let inv = serde_json::json!({"post": "invert"});
    assert_eq!(px(&mut gpu, serde_json::json!([red, inv])), ([0, 255, 255, 255], [0, 255, 255, 255]));
    // invert, then keep the left half: order matters, and passes ping-pong.
    let left = serde_json::json!({"post": "left"});
    assert_eq!(px(&mut gpu, serde_json::json!([red, inv, left])), ([0, 255, 255, 255], [0, 0, 255, 255]));
    assert_eq!(px(&mut gpu, serde_json::json!([red, left, inv, inv])), ([255, 0, 0, 255], [0, 0, 255, 255]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A `post` among a group's own commands covers that group alone (drawn
/// into a layer, then over what is below); inside a canvas, the canvas.
/// `hdr`: frames keep colours past white (a tone map then shows them
/// apart), look the same otherwise, and canvases still copy out.
#[test]
fn hdr_frame_keeps_colours_past_white() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    if !gpu.hdr_ok {
        eprintln!("no 16-bit float drawing; skipping");
        return;
    }
    use serde_json::json;
    let shot = |gpu: &mut Gpu, view: serde_json::Value| gpu.render_to_image((16, 8), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    // Left: a plain grey and a half-see-through red; right: a red past white.
    let view = |post: serde_json::Value| {
        let mut v = vec![
            json!({"rect": [0, 0, 4, 8], "color": [0.5, 0.5, 0.5, 1]}),
            json!({"rect": [4, 0, 4, 8], "color": [1, 0, 0, 0.5]}),
            json!({"rect": [8, 0, 8, 8], "color": [1.5, 0, 0, 1]}),
            json!({"canvas": "c", "size": [2, 2], "draw": [{"rect": [0, 0, 2, 2], "color": [0.5, 0.25, 1, 1]}]}),
        ];
        v.extend(post.as_array().unwrap().iter().cloned());
        json!(v)
    };
    let ldr = shot(&mut gpu, view(json!([])));
    let ldr_canvas = { let c = gpu.canvas_copy("c").unwrap(); c.buf.slice(..).map_async(wgpu::MapMode::Read, |_| {}); gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap(); c.png().unwrap() };
    let ldr_tone = shot(&mut gpu, view(json!([{"post": "tonemap"}])));
    assert!(gpu.set_hdr(true).is_none());
    assert!(gpu.set_hdr(true).is_none(), "asking again changes nothing");
    let hdr = shot(&mut gpu, view(json!([])));
    let hdr_canvas = { let c = gpu.canvas_copy("c").unwrap(); assert!(c.half); c.buf.slice(..).map_async(wgpu::MapMode::Read, |_| {}); gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap(); c.png().unwrap() };
    let hdr_tone = shot(&mut gpu, view(json!([{"post": "tonemap"}])));
    let close = |a: [u8; 4], b: [u8; 4]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 1);
    for (x, y) in [(1, 1), (5, 1), (12, 4)] {
        assert!(close(hdr.get_pixel(x, y).0, ldr.get_pixel(x, y).0), "({x}, {y}): {:?} vs {:?}", hdr.get_pixel(x, y), ldr.get_pixel(x, y));
    }
    let px = |png: &[u8]| image::load_from_memory(png).unwrap().to_rgba8().get_pixel(0, 0).0;
    assert!(close(px(&hdr_canvas), px(&ldr_canvas)), "{:?} vs {:?}", px(&hdr_canvas), px(&ldr_canvas));
    // Through the tone map: in 8 bits the bright red was clipped to 1
    // first, so it comes out dimmer than the HDR one.
    let (l, h) = (ldr_tone.get_pixel(12, 4).0[0], hdr_tone.get_pixel(12, 4).0[0]);
    assert!(h > l + 10, "hdr {h} vs 8-bit {l}");
    assert!(h < 255, "the tone map rolls off below white");
    assert!(close(hdr_tone.get_pixel(1, 1).0, ldr_tone.get_pixel(1, 1).0), "grey maps the same either way");
    // And back to 8 bits.
    gpu.set_hdr(false);
    assert_eq!(shot(&mut gpu, view(json!([]))), ldr);
}

/// A group `into` a named image draws nothing where it stands; later
/// commands draw the image by name (sprites, meshes), with the group's
/// own posts run over it, at a share of the size if asked.
#[test]
fn group_into_draws_a_named_image() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-into-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader invert(uv color):\n  c =: sample(uv)\n  =>: vec4((vec3(c.a c.a c.a) - c.rgb) c.a)\n\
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
    use serde_json::json;
    let shot = |gpu: &mut Gpu, view: serde_json::Value| {
        let img = gpu.render_to_image((16, 8), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        (0..16).map(|x| img.get_pixel(x, 2).0).collect::<Vec<_>>()
    };
    let red = json!({"rect": [0, 0, 4, 8], "color": [1, 0, 0, 1]});
    // Not drawn where it stands; the sprite shows it moved 8 px right.
    let row = shot(&mut gpu, json!([{"group": [red], "into": "glow"}, {"sprite": "glow", "x": 8, "y": 0}]));
    assert_eq!(row[1], [0, 0, 0, 255], "the group itself draws nothing");
    assert_eq!(row[9], [255, 0, 0, 255], "the image, drawn by name");
    assert_eq!(row[13], [0, 0, 0, 255], "clear past what the group drew");
    // See-through colour comes out as it would drawn in place.
    let half = json!({"rect": [0, 0, 4, 8], "color": [1, 0, 0, 0.5]});
    let direct = shot(&mut gpu, json!([half]));
    let row = shot(&mut gpu, json!([{"group": [half], "into": "glow"}, {"sprite": "glow"}]));
    assert_eq!(row[1], direct[1]);
    // So does a half see-through sprite of an opaque image.
    let row = shot(&mut gpu, json!([{"group": [red], "into": "glow"}, {"sprite": "glow", "color": [1, 1, 1, 0.5]}]));
    assert_eq!(row[1], direct[1]);
    // Its posts run over the image.
    let row = shot(&mut gpu, json!([{"group": [red, {"post": "invert"}], "into": "glow"}, {"sprite": "glow"}]));
    assert_eq!(row[1], [0, 255, 255, 255]);
    // At half size it still covers the canvas when drawn.
    let row = shot(&mut gpu, json!([{"group": [red], "into": {"name": "glow", "size": 0.5}}, {"sprite": "glow"}]));
    assert_eq!((row[1], row[12]), ([255, 0, 0, 255], [0, 0, 0, 255]));
    // A mesh can wear it.
    let img = gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], json!([
        {"group": [{"rect": [0, 0, 16, 16], "color": [0, 1, 0, 1]}], "into": "skin"},
        {"camera3d": [0, 0, 3]}, {"mesh": "cube", "texture": "skin", "unlit": true}
    ]).as_array().unwrap(), None).unwrap();
    assert_eq!(img.get_pixel(8, 8).0, [0, 255, 0, 255]);
    // Without a group drawn into it this frame, the name is an asset again.
    let mut b = crate::draw::Builder::new(&mut gpu);
    b.logical = Some((16, 8));
    assert!(b.command(&json!({"sprite": "glow"})).is_err(), "no such image");
    assert!(b.command(&json!({"group": [], "into": {"size": 0.5}})).is_err(), "into needs a name");
    assert!(b.command(&json!({"group": [], "into": {"name": "x", "size": "big"}})).is_err());
}

/// Shaders read images by name: a post composing a group drawn `into`
/// an image over the frame, a shape reading a canvas; a name with no
/// image reads clear and says so.
#[test]
fn shaders_read_images_by_name() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-images-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader compose(uv color):\n  base =: sample(uv)\n  g =: image(\"glow\" uv)\n  =>: vec4((base.rgb + (g.rgb * k)) 1)\n\
               defshader pic(uv color):\n  =>: image(\"pic\" uv) * color\n\
               defshader two(uv color):\n  =>: image(\"a\" uv) + image(\"b\" uv) + image(\"a\" uv)\n\
               defshader five(uv color):\n  =>: image(\"a\" uv) + image(\"b\" uv) + image(\"c\" uv) + image(\"d\" uv) + image(\"e\" uv)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let (ok, problems) = compile_shaders(&game.shaders);
    assert_eq!(ok.iter().find(|s| s.name == "two").unwrap().images, ["a", "b"], "one slot a name");
    assert!(problems.iter().any(|p| p.contains("five") && p.contains("at most 4 images")), "{problems:?}");
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    gpu.set_shaders(&game.shaders);
    use serde_json::json;
    let shot = |gpu: &mut Gpu, view: serde_json::Value| {
        let img = gpu.render_to_image((16, 8), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        (0..16).map(|x| img.get_pixel(x, 2).0).collect::<Vec<_>>()
    };
    // Red on the left in the frame; blue on the right only in "glow",
    // added over the frame by the post.
    let row = shot(&mut gpu, json!([
        {"rect": [0, 0, 8, 8], "color": [1, 0, 0, 1]},
        {"group": [{"rect": [8, 0, 8, 8], "color": [0, 0, 1, 1]}], "into": "glow"},
        {"post": "compose", "params": {"k": 1}}
    ]));
    assert_eq!((row[2], row[12]), ([255, 0, 0, 255], [0, 0, 255, 255]));
    let row = shot(&mut gpu, json!([
        {"group": [{"rect": [8, 0, 8, 8], "color": [0, 0, 1, 1]}], "into": "glow"},
        {"post": "compose", "params": {"k": 0}}
    ]));
    assert_eq!(row[12], [0, 0, 0, 255], "params still work");
    // A shape reading a canvas, tinted.
    let row = shot(&mut gpu, json!([
        {"canvas": "pic", "size": [2, 2], "draw": [{"rect": [0, 0, 2, 2], "color": [0, 1, 0, 1]}]},
        {"rect": [0, 0, 16, 8], "shader": "pic", "params": {}, "color": [1, 1, 1, 1]}
    ]));
    assert_eq!(row[5], [0, 255, 0, 255]);
    // No such image: clear, and a message.
    let mut b = crate::draw::Builder::new(&mut gpu);
    b.logical = Some((16, 8));
    let e = b.command(&json!({"post": "compose", "params": {"k": 1}})).unwrap_err();
    assert!(e.contains("no image glow"), "{e}");
    assert_eq!(b.posts.len(), 1, "it still runs");
    let row = shot(&mut gpu, json!([{"rect": [0, 0, 8, 8], "color": [1, 0, 0, 1]}, {"post": "compose", "params": {"k": 1}}]));
    assert_eq!((row[2], row[12]), ([255, 0, 0, 255], [0, 0, 0, 255]));
    // Meshes can't read images by name.
    assert!(gpu.shader_works(gpu.shader_names["pic"].0, true).is_err());
}

/// `defshader-glsl`: GLSL in a Shadertoy-style wrapper becomes a 2D
/// shader with parameters and images; broken ones are reported with the
/// game's own line numbers.
#[test]
fn glsl_shaders() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-glsl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ys"), include_str!("../../testdata/glsl.ys")).unwrap();
    let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let (ok, problems) = compile_shaders(&game.shaders);
    let mut good: Vec<&str> = ok.iter().map(|s| s.name.as_str()).collect();
    good.sort();
    assert_eq!(good, ["chan", "chan1", "comments", "comments2", "coords", "named", "nochan", "solid", "swap", "tinted"], "problems: {problems:#?}");
    for (bad, msg) in [
        ("bad-syntax", "line 2, column 22: Unknown variable: nope"),
        ("bad-no-main", "defines void mainImage"),
        ("bad-float-array", "line 1: uniform float ws[4]: a float array isn't supported"),
        ("bad-int", "line 1: uniform int mode: parameters are floats"),
        ("bad-five", "at most 4 images, not 5"),
        ("bad-type", "defshader-glsl takes a GLSL source string"),
        ("bad-vec2-array", "line 1: uniform vec2 pts[3]: a vec2 array isn't supported"),
        ("bad-init", "line 1: uniform float k = 1.0;: a parameter takes no starting value"),
        ("bad-channel", "line 1: iChannel0 reads an image given in channels:"),
        ("bad-mixed", "line 1: uniform float a;: put a uniform on a line of its own"),
        ("bad-block", "line 1: uniform Things: a uniform block isn't supported"),
        // Columns count characters: the caret sits under `nope`.
        ("bad-wide", "line 2, column 31: Unknown variable: nope\n 2 |     /* 中文 */ fragColor = vec4(nope, 1.0);\n   |                               ^^^^"),
    ] {
        let p = problems.iter().find(|p| p.starts_with(&format!("shader {bad}:"))).expect(bad);
        assert!(p.contains(msg), "{p}");
    }
    assert_eq!(problems.len(), 12, "{problems:#?}");
    // The game's uniforms are laid out as a defshader's params are.
    let t = ok.iter().find(|s| s.name == "tinted").unwrap();
    let lay: Vec<_> = t.params.iter().map(|p| (p.name.as_str(), p.width, p.len, p.offset)).collect();
    assert_eq!(lay, [("pts", 4, 3, 0), ("tint", 3, 0, 12), ("at", 2, 0, 16), ("k", 1, 0, 18), ("unused", 1, 0, 19)]);
    assert_eq!(ok.iter().find(|s| s.name == "chan").unwrap().images, ["pic"]);
    assert_eq!(ok.iter().find(|s| s.name == "named").unwrap().images, ["pic"]);
    assert_eq!(ok.iter().find(|s| s.name == "chan1").unwrap().images, ["pic"], "channels: one name");
    // Comments don't hide or make parameters; two uniforms share a line.
    let c = ok.iter().find(|s| s.name == "comments").unwrap();
    let mut names: Vec<_> = c.params.iter().map(|p| p.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["a", "b", "speed"]);
    // A uniform line blanked inside a comment keeps the comment open or closed.
    let c = ok.iter().find(|s| s.name == "comments2").unwrap();
    let mut names: Vec<_> = c.params.iter().map(|p| p.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["a", "b", "c"]);
    assert!(ok.iter().find(|s| s.name == "nochan").unwrap().images.is_empty(), "channels: with nothing is none");
    assert!(ok.iter().all(|s| s.wgsl3d.is_err()), "GLSL shaders draw 2D only");

    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    assert_eq!(gpu.set_shaders(&game.shaders).len(), 12);
    use serde_json::json;
    let shot = |gpu: &mut Gpu, view: serde_json::Value| gpu.render_to_image((16, 8), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    // The vertex colour comes through as iColor.
    let img = shot(&mut gpu, json!([{"rect": [0, 0, 16, 8], "shader": "solid", "params": {}, "color": [1, 1, 1, 1]}]));
    assert_eq!(img.get_pixel(3, 3).0, [255, 0, 0, 255]);
    // Params land where the shader reads them.
    for (unused, want) in [(0, [255, 0, 255, 255]), (1, [255, 255, 255, 255])] {
        let img = shot(&mut gpu, json!([{"rect": [0, 0, 16, 8], "shader": "tinted", "color": [1, 1, 1, 1],
            "params": {"tint": [2, 0, 0], "k": 0.5, "pts": [[0, 0, 0, 0], [0, 0, 1, 0]], "at": [0, 1], "unused": unused}}]));
        assert_eq!(img.get_pixel(3, 3).0, want, "tint * k + pts[1] + at * unused");
    }
    // fragCoord starts at the bottom left, as on Shadertoy.
    let img = shot(&mut gpu, json!([{"rect": [0, 0, 16, 8], "shader": "coords", "params": {}, "color": [1, 1, 1, 1]}]));
    assert_eq!((img.get_pixel(2, 1).0, img.get_pixel(13, 6).0), ([0, 255, 0, 255], [255, 0, 0, 255]));
    // A post reads the frame through iTexture.
    let img = shot(&mut gpu, json!([{"rect": [0, 0, 16, 8], "color": [1, 0, 0, 1]}, {"post": "swap", "params": {}}]));
    assert_eq!(img.get_pixel(5, 5).0, [0, 0, 255, 255]);
    // Images by uniform sampler2D name and by channel: a canvas.
    let pic = json!({"canvas": "pic", "size": [2, 2], "draw": [{"rect": [0, 0, 2, 2], "color": [0, 1, 0, 1]}]});
    let img = shot(&mut gpu, json!([pic, {"rect": [0, 0, 16, 8], "shader": "named", "params": {}, "color": [1, 1, 1, 1]}]));
    assert_eq!(img.get_pixel(5, 5).0, [0, 255, 0, 255]);
    let img = shot(&mut gpu, json!([pic, {"rect": [0, 0, 16, 8], "shader": "chan", "params": {}, "color": [1, 1, 1, 1]}]));
    assert_eq!(img.get_pixel(5, 5).0, [0, 255, 0, 255], "textureSize reads 2: times 1");
    // Meshes refuse a GLSL shader, saying why.
    let e = gpu.shader_works(gpu.shader_names["solid"].0, true).unwrap_err();
    assert!(e.contains("GLSL"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn post_in_group_covers_the_group() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-layer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader shift(uv color):\n  =>: sample(uv - vec2((4 / size.x) 0))\n\
               defshader same(uv color):\n  =>: sample(uv)\n\
               defshader invert(uv color):\n  c =: sample(uv)\n  =>: vec4((vec3(c.a c.a c.a) - c.rgb) c.a)\n\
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
    use serde_json::json;
    let shot = |gpu: &mut Gpu, view: serde_json::Value| gpu.render_to_image((16, 8), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    let red = json!({"rect": [0, 0, 16, 8], "color": [1, 0, 0, 1]});
    // Clear of the left edge: a shifted read clamps to the edge texel.
    let blue = json!({"rect": [2, 0, 2, 4], "color": [0, 0, 1, 1]});
    let hud = json!({"rect": [12, 6, 4, 2], "color": [0, 1, 0, 1]});
    // The group's square moves 4 px right; the red below and the HUD after it stay.
    let img = shot(&mut gpu, json!([red, {"group": [blue, {"post": "shift"}]}, hud, {"rect": [0, 4, 4, 4], "color": [1, 1, 1, 1]}]));
    assert_eq!(img.get_pixel(1, 1).0, [255, 0, 0, 255], "red shows where the square was");
    assert_eq!(img.get_pixel(3, 1).0, [255, 0, 0, 255]);
    assert_eq!(img.get_pixel(6, 1).0, [0, 0, 255, 255], "the square, moved");
    assert_eq!(img.get_pixel(13, 7).0, [0, 255, 0, 255]);
    assert_eq!(img.get_pixel(1, 5).0, [255, 255, 255, 255], "after the group: not moved");
    // A clipped group's post stays inside the clip.
    let img = shot(&mut gpu, json!([red, {"group": [blue, {"post": "shift"}], "clip": [0, 0, 7, 4]}]));
    assert_eq!(img.get_pixel(6, 1).0, [0, 0, 255, 255]);
    assert_eq!(img.get_pixel(7, 1).0, [255, 0, 0, 255], "cut at the clip");
    // A see-through draw in a layer ends up as it would without one.
    let half = json!({"rect": [0, 0, 8, 8], "color": [0, 0, 1, 0.5]});
    let plain = shot(&mut gpu, json!([red, half]));
    let layered = shot(&mut gpu, json!([red, {"group": [half, {"post": "same"}]}]));
    let (a, b) = (plain.get_pixel(2, 2).0, layered.get_pixel(2, 2).0);
    assert!(a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2), "{a:?} {b:?}");
    // So does a group that adds (`blend: add`).
    let plain = shot(&mut gpu, json!([red, {"group": [half], "blend": "add"}]));
    let layered = shot(&mut gpu, json!([red, {"group": [half, {"post": "same"}], "blend": "add"}]));
    let (a, b) = (plain.get_pixel(2, 2).0, layered.get_pixel(2, 2).0);
    assert!(a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 2), "{a:?} {b:?}");
    assert_eq!(layered.get_pixel(12, 2).0, [255, 0, 0, 255]);
    // Layers nest: the inner group's post runs, then the outer's over both.
    let inner = json!({"group": [blue, {"post": "shift"}]});
    let img = shot(&mut gpu, json!([red, {"group": [inner, {"rect": [2, 4, 2, 4], "color": [1, 1, 1, 1]}, {"post": "shift"}]}]));
    assert_eq!(img.get_pixel(10, 1).0, [0, 0, 255, 255], "moved twice");
    assert_eq!(img.get_pixel(6, 5).0, [255, 255, 255, 255], "moved once");
    assert_eq!(img.get_pixel(1, 5).0, [255, 0, 0, 255]);
    // Two passes in a layer chain; posts after the view cover it all, layers included.
    let img = shot(&mut gpu, json!([red, {"group": [blue, {"post": "shift"}, {"post": "shift"}]}, {"post": "invert"}]));
    assert_eq!(img.get_pixel(10, 1).0, [255, 255, 0, 255]);
    assert_eq!(img.get_pixel(1, 1).0, [0, 255, 255, 255]);
    // Bloom in a group glows round that group's bright parts only, and
    // the layer stays see-through.
    let white = |x: i32| json!({"rect": [x, 2, 2, 2], "color": [1, 1, 1, 1]});
    let dark = json!({"rect": [0, 0, 16, 8], "color": [0, 0, 0.2, 1]});
    let glowing = json!({"group": [white(2), {"post": "bloom"}]});
    let alone = shot(&mut gpu, json!([dark, glowing]));
    let img = shot(&mut gpu, json!([dark, white(12), glowing]));
    assert!(img.get_pixel(1, 3).0[0] > 20, "{:?}", img.get_pixel(1, 3).0);
    assert_eq!(img.get_pixel(11, 3).0, alone.get_pixel(11, 3).0, "no glow from the square outside the group");
    assert!(img.get_pixel(15, 7).0[2] >= 51, "{:?}", img.get_pixel(15, 7).0);
    // 3D in a group uses the camera given before it.
    let cam = json!({"camera3d": [0, 0, 5], "target": [0, 0, 0]});
    let cube = json!({"mesh": "cube", "color": [0, 1, 0, 1], "unlit": true});
    let img = shot(&mut gpu, json!([cam, {"group": [cube, {"post": "same"}]}]));
    assert_eq!(img.get_pixel(8, 4).0, [0, 255, 0, 255]);
    // Inside a canvas a post covers the canvas.
    let canvas = json!({"canvas": "c", "size": [16, 8], "background": [1, 0, 0, 1], "draw": [blue, {"post": "invert"}]});
    let img = shot(&mut gpu, json!([canvas, {"sprite": "c", "x": 0, "y": 0, "w": 16, "h": 8}]));
    assert_eq!(img.get_pixel(3, 1).0, [255, 255, 0, 255]);
    assert_eq!(img.get_pixel(9, 1).0, [0, 255, 255, 255]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn invert4_inverts() {
    let c = crate::mesh::Camera { pos: [1.0, 2.0, 7.0], ..Default::default() };
    let m = c.view_proj(1.5);
    let i = invert4(&m).unwrap();
    let p = crate::mesh::mul(&i, &m);
    for (k, v) in p.iter().enumerate() {
        let want = if k % 5 == 0 { 1.0 } else { 0.0 };
        assert!((v - want).abs() < 1e-4, "{p:?}");
    }
    assert!(invert4(&[0.0; 16]).is_none());
}

/// The built-in `post: bloom` spreads light past what is brighter than
/// its threshold, leaves dim parts and far pixels alone, chains with
/// other passes and gives way to a game's own defshader of that name.
#[test]
fn bloom_post() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let instance = instance();
    let dir = std::env::temp_dir().join(format!("gay-engine-bloom-{}", std::process::id()));
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let white = serde_json::json!({"rect": [24, 24, 16, 16], "color": "#ffffff"});
    let grey = serde_json::json!({"rect": [0, 60, 64, 4], "color": "#606060"});
    let bloom = serde_json::json!({"post": "bloom"});
    let shot = |gpu: &mut Gpu, view: serde_json::Value| {
        gpu.render_to_image((64, 64), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
    };
    let plain = shot(&mut gpu, serde_json::json!([white, grey]));
    let glow = shot(&mut gpu, serde_json::json!([white, grey, bloom]));
    // Just outside the square: black without bloom, lit with it.
    assert_eq!(plain.get_pixel(21, 32).0, [0, 0, 0, 255]);
    let near = glow.get_pixel(21, 32).0;
    assert!(near[0] > 30 && near[0] == near[1] && near[1] == near[2], "{near:?}");
    // Farther out it fades; the far corner and the dim bar get little of it.
    assert!(glow.get_pixel(12, 32).0[0] < near[0]);
    assert!(glow.get_pixel(1, 1).0[0] < near[0] / 2, "{:?} {near:?} {:?}", glow.get_pixel(1, 1).0, glow.get_pixel(12, 32).0);
    assert!(glow.get_pixel(2, 62).0[0] <= plain.get_pixel(2, 62).0[0] + 4);
    assert_eq!(glow.get_pixel(32, 32).0, [255, 255, 255, 255]);
    // strength 0 is no glow; a higher threshold glows less (its soft knee
    // starts half the threshold below it).
    let none = serde_json::json!({"post": "bloom", "params": {"strength": 0}});
    assert_eq!(shot(&mut gpu, serde_json::json!([white, grey, none])).get_pixel(21, 32).0, [0, 0, 0, 255]);
    let high = serde_json::json!({"post": "bloom", "params": {"threshold": 1}});
    assert!(shot(&mut gpu, serde_json::json!([white, high])).get_pixel(21, 32).0[0] < near[0]);
    // Stronger glows more.
    let strong = serde_json::json!({"post": "bloom", "params": {"strength": 2}});
    assert!(shot(&mut gpu, serde_json::json!([white, strong])).get_pixel(21, 32).0[0] > near[0]);
    // Bad params are reported and the step still runs with defaults.
    let mut b = draw::Builder::new(&mut gpu);
    let e = b.command(&serde_json::json!({"post": "bloom", "params": {"glow": 1, "strength": "x"}})).unwrap_err();
    assert!(e.contains("unknown param glow") && e.contains("strength should be a number"), "{e}");
    assert_eq!(b.posts.iter().map(|p| (p.0, p.1[1])).collect::<Vec<_>>(), [(draw::BLOOM_POST, 0.8)]);
    drop(b);
    // A game's own bloom shader wins.
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader bloom(uv color):\n  =>: vec4(0 1 0 1)\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert!(gpu.set_shaders(&game.shaders).is_empty());
    assert_eq!(shot(&mut gpu, serde_json::json!([white, bloom])).get_pixel(1, 1).0, [0, 255, 0, 255]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn additive_blend_with_built_in_and_defshader() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-blend-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader blue(uv color):\n  =>: vec4(0 0 1 1)\n\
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
    let px = |gpu: &mut Gpu, view: serde_json::Value| {
        let img = gpu.render_to_image((8, 4), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        img.get_pixel(2, 2).0
    };
    let red = serde_json::json!({"rect": [0, 0, 8, 4], "color": [1, 0, 0, 1]});
    // Alpha (the default) covers; add adds.
    assert_eq!(px(&mut gpu, serde_json::json!([red, {"rect": [0, 0, 8, 4], "color": [0, 1, 0, 1]}])), [0, 255, 0, 255]);
    assert_eq!(px(&mut gpu, serde_json::json!([red, {"rect": [0, 0, 8, 4], "color": [0, 1, 0, 1], "blend": "add"}])), [255, 255, 0, 255]);
    // Added colour is scaled by its alpha (in linear light, like the
    // rest of the GPU blending: half of full green is 188 in sRGB).
    let half = px(&mut gpu, serde_json::json!([red, {"rect": [0, 0, 8, 4], "color": [0, 1, 0, 0.5], "blend": "add"}]));
    assert_eq!((half[0], half[2]), (255, 0));
    assert!((186..=189).contains(&half[1]), "{half:?}");
    // Adding stacks up: two adds of a dim grey are brighter than one.
    let grey = serde_json::json!({"rect": [0, 0, 8, 4], "color": [0.5, 0.5, 0.5, 1], "blend": "add"});
    let one = px(&mut gpu, serde_json::json!([grey]));
    let two = px(&mut gpu, serde_json::json!([grey, grey]));
    assert!(two[0] > one[0], "{one:?} {two:?}");
    // A defshader shader draws additively too.
    assert_eq!(px(&mut gpu, serde_json::json!([red, {"rect": [0, 0, 8, 4], "shader": "blue"}])), [0, 0, 255, 255]);
    assert_eq!(px(&mut gpu, serde_json::json!([red, {"rect": [0, 0, 8, 4], "shader": "blue", "blend": "add"}])), [255, 0, 255, 255]);
    // In a clipped group, outside the clip nothing is added.
    let clipped = serde_json::json!({"group": [{"rect": [0, 0, 8, 4], "color": [0, 1, 0, 1]}], "clip": [4, 0, 4, 4], "blend": "add"});
    let img = gpu.render_to_image((8, 4), [0.0, 0.0, 0.0, 1.0], &[red, clipped], None).unwrap();
    assert_eq!((img.get_pixel(1, 1).0, img.get_pixel(6, 1).0), ([255, 0, 0, 255], [255, 255, 0, 255]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `transparent`: the frame starts clear, a clear background stays so, and
/// what is drawn keeps its alpha, so the window shows what is behind it.
#[test]
fn transparent_frames_keep_alpha() {
    let instance = instance_for(true);
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    // A 4x2 canvas at 2x: a half-red square on the left, nothing on the
    // right. (Offscreen images have no letterbox; its bars are cleared
    // as the frame is.)
    let view = serde_json::json!([{"rect": [0, 0, 2, 2], "color": [1, 0, 0, 0.5]}]);
    let mut shot = |gpu: &mut Gpu, bg: [f32; 4]| gpu.render_to_image_at((4, 2), (8, 4), bg, view.as_array().unwrap(), None).unwrap();
    let opaque = shot(&mut gpu, [0.0, 0.0, 0.0, 0.0]);
    assert_eq!(opaque.get_pixel(6, 2).0, [0, 0, 0, 255], "an opaque window's frame starts black");
    gpu.transparent = true;
    let img = shot(&mut gpu, [0.0, 0.0, 0.0, 0.0]);
    assert_eq!(img.get_pixel(6, 2).0, [0, 0, 0, 0], "a see-through one starts clear");
    let [r, g, b, a] = img.get_pixel(1, 2).0;
    assert!((120..=135).contains(&a) && r > 0 && g == 0 && b == 0, "half red: {:?}", [r, g, b, a]);
    let img = shot(&mut gpu, [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(img.get_pixel(6, 2).0[3], 255, "an opaque background is opaque");
    // Unpremultiplied, the half red is full red again (in linear light:
    // dividing the sRGB bytes would make faint colours white).
    let mut img = shot(&mut gpu, [0.0, 0.0, 0.0, 0.0]);
    unpremultiply(&mut img);
    let [r, g, b, _] = img.get_pixel(1, 2).0;
    assert!(r >= 250 && g == 0 && b == 0, "straight half red: {:?}", [r, g, b]);
    let mut faint = image::RgbaImage::from_pixel(1, 1, image::Rgba([41, 0, 0, 28]));
    unpremultiply(&mut faint);
    assert!((120..=135).contains(&faint.get_pixel(0, 0).0[0]), "faint: {:?}", faint.get_pixel(0, 0).0);
}

#[test]
fn canvases_draw_once_and_show_as_sprites() {
    let dir = std::env::temp_dir().join(format!("gay-engine-canvas-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    // A 4x4 canvas: blue left half over red; drawn as a 32x32 sprite.
    let paint = |left: serde_json::Value, bg: serde_json::Value| {
        serde_json::json!([
            {"canvas": "c", "size": [4, 4], "background": bg, "draw": [{"rect": [0, 0, 2, 4], "color": left}]},
            {"sprite": "c", "x": 0, "y": 0, "w": 32, "h": 32}
        ])
    };
    let draw = |gpu: &mut Gpu, view: &serde_json::Value| {
        gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
    };
    let red = serde_json::json!([1, 0, 0, 1]);
    let img = draw(&mut gpu, &paint(serde_json::json!([0, 0, 1, 1]), red.clone()));
    assert_eq!(img.get_pixel(4, 16).0, [0, 0, 255, 255], "what the canvas drew");
    assert_eq!(img.get_pixel(28, 16).0, [255, 0, 0, 255], "its background");
    assert_eq!(gpu.canvas_draws, 1);
    let id = gpu.canvases["c"].id;
    // The same view again: the image is kept, not drawn again.
    draw(&mut gpu, &paint(serde_json::json!([0, 0, 1, 1]), red.clone()));
    assert_eq!(gpu.canvas_draws, 1, "nothing changed, nothing drawn");
    // A change draws it again, in the same slot.
    let img = draw(&mut gpu, &paint(serde_json::json!([0, 1, 0, 1]), red.clone()));
    assert_eq!(gpu.canvas_draws, 2);
    assert_eq!(gpu.canvases["c"].id, id);
    assert_eq!(img.get_pixel(4, 16).0, [0, 255, 0, 255], "the new picture shows");
    // A clear background stays clear: the frame shows through.
    let img = draw(&mut gpu, &paint(serde_json::json!([0, 1, 0, 1]), serde_json::Value::Null));
    assert_eq!(img.get_pixel(28, 16).0, [0, 0, 0, 255], "clear canvas, black frame behind");
    assert_eq!(img.get_pixel(4, 16).0, [0, 255, 0, 255]);
    // A frame without the canvas drops it; the next one takes its slot.
    let img = draw(&mut gpu, &serde_json::json!([{"sprite": "c", "x": 0, "y": 0, "w": 32, "h": 32}]));
    assert!(gpu.canvases.is_empty(), "dropped with the view");
    assert_eq!(img.get_pixel(4, 16).0, [0, 0, 0, 255], "and no longer drawn");
    let view = serde_json::json!([{"canvas": "d", "size": [2, 2], "background": [1, 1, 1, 1]}]);
    draw(&mut gpu, &view);
    assert_eq!(gpu.canvases["d"].id, id, "a dropped canvas's slot is reused");
    // A canvas that draws itself, or is too big, is refused without a GPU error.
    let own = serde_json::json!([{"canvas": "d", "size": [2, 2], "draw": [{"sprite": "d", "x": 0, "y": 0}]}]);
    draw(&mut gpu, &own);
    let size = draw::MAX_CANVAS as u32 + 1;
    let big = serde_json::json!([{"canvas": "e", "size": [size, 2]}]);
    draw(&mut gpu, &big);
    assert!(!gpu.canvases.contains_key("e"));
    // A canvas drawn from another is drawn again when that one changes,
    // though its own commands are the same.
    let nested = |color: serde_json::Value| {
        serde_json::json!([
            {"canvas": "inner", "size": [2, 2], "background": color},
            {"canvas": "outer", "size": [4, 4], "draw": [{"sprite": "inner", "x": 0, "y": 0, "w": 4, "h": 4}]},
            {"sprite": "outer", "x": 0, "y": 0, "w": 32, "h": 32}
        ])
    };
    let img = draw(&mut gpu, &nested(red.clone()));
    assert_eq!(img.get_pixel(16, 16).0, [255, 0, 0, 255]);
    let draws = gpu.canvas_draws;
    draw(&mut gpu, &nested(red.clone()));
    assert_eq!(gpu.canvas_draws, draws, "nothing changed, nothing drawn");
    let img = draw(&mut gpu, &nested(serde_json::json!([0, 0, 1, 1])));
    assert_eq!(gpu.canvas_draws, draws + 2, "inner changed, so both are drawn");
    assert_eq!(img.get_pixel(16, 16).0, [0, 0, 255, 255], "outer shows the new inner");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn http_images_draw_by_name_until_dropped() {
    let dir = std::env::temp_dir().join(format!("gay-engine-netimg-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let view = serde_json::json!([{"sprite": "tile", "x": 0, "y": 0, "w": 32, "h": 32}]);
    let draw = |gpu: &mut Gpu| gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    let solid = |c: [u8; 4]| image::RgbaImage::from_pixel(2, 2, image::Rgba(c));
    assert_eq!(draw(&mut gpu).get_pixel(16, 16).0, [0, 0, 0, 255], "nothing yet");
    gpu.add_image("tile", solid([255, 0, 0, 255]));
    assert_eq!(draw(&mut gpu).get_pixel(16, 16).0, [255, 0, 0, 255], "drawn by its name");
    let id = gpu.by_name["tile"].unwrap();
    // The same name again replaces it; a code reload keeps it.
    gpu.add_image("tile", solid([0, 0, 255, 255]));
    assert_eq!(draw(&mut gpu).get_pixel(16, 16).0, [0, 0, 255, 255], "replaced");
    assert_eq!(gpu.by_name["tile"], Some(id), "in the slot the old one left");
    gpu.reload_assets();
    assert_eq!(draw(&mut gpu).get_pixel(16, 16).0, [0, 0, 255, 255], "kept over a reload");
    // Dropped, it is gone, and its slot waits for the next one.
    gpu.drop_image("tile");
    assert_eq!(draw(&mut gpu).get_pixel(16, 16).0, [0, 0, 0, 255], "dropped");
    assert_eq!(gpu.spare_slots.len(), 1);
    // A replay's answer naming an image it lacks: a checkerboard of its size.
    let answers = serde_json::json!({"t": {"ok": true, "status": 200, "image": "tile", "size": [16, 16]}, "x": {"ok": false, "status": 0}});
    gpu.image_placeholders(Some(&answers));
    assert_eq!(gpu.net_images["tile"].0.dimensions(), (16, 16));
    let img = draw(&mut gpu);
    assert_ne!(img.get_pixel(4, 4).0, img.get_pixel(20, 4).0, "a checkerboard");
    assert!(gpu.spare_slots.is_empty(), "the spare slot was used");
    // One it has is left alone.
    gpu.add_image("tile", solid([0, 255, 0, 255]));
    gpu.image_placeholders(Some(&answers));
    assert_eq!(draw(&mut gpu).get_pixel(16, 16).0, [0, 255, 0, 255]);
    // A canvas drawn from one is drawn again when it is replaced.
    let framed = serde_json::json!([
        {"canvas": "c", "size": [2, 2], "draw": [{"sprite": "tile", "x": 0, "y": 0}]},
        {"sprite": "c", "x": 0, "y": 0, "w": 32, "h": 32}
    ]);
    let draw_c = |gpu: &mut Gpu| gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], framed.as_array().unwrap(), None).unwrap();
    assert_eq!(draw_c(&mut gpu).get_pixel(16, 16).0, [0, 255, 0, 255]);
    let n = gpu.canvas_draws;
    draw_c(&mut gpu);
    assert_eq!(gpu.canvas_draws, n, "unchanged, not drawn again");
    gpu.add_image("tile", solid([255, 255, 0, 255]));
    assert_eq!(draw_c(&mut gpu).get_pixel(16, 16).0, [255, 255, 0, 255], "the canvas follows the new image");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mip_chain_levels_and_bleed() {
    // 4x2: an opaque red pixel top left and a half-transparent white
    // one bottom right; the rest fully transparent black.
    let mut px = vec![0u8; 4 * 2 * 4];
    px[..4].copy_from_slice(&[255, 0, 0, 255]);
    px[4 * 7..4 * 8].copy_from_slice(&[255, 255, 255, 128]);
    let levels = mip_chain(4, 2, px);
    assert_eq!(levels.iter().map(|l| (l.0, l.1)).collect::<Vec<_>>(), [(4, 2), (2, 1), (1, 1)]);
    // Transparent pixels took their visible neighbour's colour, alpha still 0.
    assert_eq!(levels[0].2[4..8], [255, 0, 0, 0]);
    assert_eq!(levels[0].2[8..12], [255, 255, 255, 0]);
    // Level 1, left: red (the bled red doesn't count: weighted by alpha), a quarter opaque.
    assert_eq!(levels[1].2[..4], [255, 0, 0, 64]);
    // Level 1, right: white at an eighth.
    assert_eq!(levels[1].2[4..8], [255, 255, 255, 32]);
    // The last level mixes them in linear light, by alpha.
    let last = &levels[2].2;
    assert_eq!((last[0], last[3]), (255, 48));
    assert!(last[1] > 150 && last[1] < 200, "{last:?}");
    // An opaque image is left as it is at the top level.
    let solid = mip_chain(3, 3, vec![10; 36]);
    assert_eq!(solid[0].2, vec![10; 36]);
    assert_eq!(solid.len(), 2);
}

#[test]
fn linear_filter_smooths_sprites() {
    let dir = std::env::temp_dir().join(format!("gay-engine-filter-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // 2x1: black then white.
    let mut img = image::RgbaImage::new(2, 1);
    img.put_pixel(0, 0, image::Rgba([0, 0, 0, 255]));
    img.put_pixel(1, 0, image::Rgba([255, 255, 255, 255]));
    img.save(dir.join("bw.png")).unwrap();
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let row = |gpu: &mut Gpu, filter: serde_json::Value| {
        let view = serde_json::json!([{"sprite": "bw", "x": 0, "y": 0, "w": 32, "h": 4, "filter": filter}]);
        let img = gpu.render_to_image((32, 4), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        (0..32).map(|x| img.get_pixel(x, 2).0[0]).collect::<Vec<u8>>()
    };
    let sharp = row(&mut gpu, serde_json::Value::Null);
    assert!(sharp.iter().all(|&v| v == 0 || v == 255), "nearest: two flat halves {sharp:?}");
    let smooth = row(&mut gpu, serde_json::json!("linear"));
    assert!(smooth.windows(2).all(|w| w[0] <= w[1]), "linear: a ramp {smooth:?}");
    assert!(smooth.iter().any(|&v| v > 20 && v < 235), "linear: greys between {smooth:?}");
    // The game's default, and a command that keeps nearest.
    gpu.linear = true;
    assert_eq!(row(&mut gpu, serde_json::Value::Null), smooth);
    assert_eq!(row(&mut gpu, serde_json::json!("nearest")), sharp);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A character a font lacks comes from its first fallback font that has
/// it (#507), drawn as that font draws it, on the same baseline.
#[test]
fn fallback_fonts_draw_what_a_font_lacks() {
    let dir = std::env::temp_dir().join(format!("gay-engine-font-fallback-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    std::fs::copy(root.join("games/typeset/assets/outfit.ttf"), dir.join("outfit.ttf")).unwrap();
    std::fs::copy(root.join("tests/fonts/cjk-test.ttf"), dir.join("cjk.ttf")).unwrap();
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let shoot = |gpu: &mut Gpu, font: &str| {
        let view = serde_json::json!([{"text": "\u{4E01}a", "font": font, "size": 24, "x": 4, "y": 4}]);
        gpu.render_to_image((64, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap()
    };
    let none = shoot(&mut gpu, "outfit");
    let fallbacks: fonts::Fallbacks = [("outfit".to_string(), vec!["nope".to_string(), "cjk".to_string()])].into();
    gpu.set_font_fallbacks(&fallbacks);
    let with = shoot(&mut gpu, "outfit");
    assert_ne!(with, none, "the fallback changes the picture");
    // The first glyph is the cjk font's (0.8 em wide here), on outfit's
    // baseline: the same pixels as the cjk font draws, moved down or up.
    let cjk = shoot(&mut gpu, "cjk");
    // Up to just before the next glyph, whose edge may reach back a pixel.
    let cut = 4 + (0.8f32 * 24.0) as u32 - 2;
    let lit = |img: &image::RgbaImage| {
        let px: Vec<(u32, u32, u8)> = (0..cut).flat_map(|x| (0..32).map(move |y| (x, y))).map(|(x, y)| (x, y, img.get_pixel(x, y).0[0])).filter(|p| p.2 > 0).collect();
        let top = px.iter().map(|p| p.1).min().unwrap_or(0);
        px.into_iter().map(|(x, y, v)| (x, y - top, v)).collect::<Vec<_>>()
    };
    assert!(!lit(&cjk).is_empty());
    assert_eq!(lit(&with), lit(&cjk));
    assert!((cut..64).any(|x| (0..32).any(|y| with.get_pixel(x, y).0[0] > 0)), "the 'a' is drawn");
    let _ = std::fs::remove_dir_all(&dir);
}

/// With timestamp queries, every pass of a frame is timed (2D, a 3D
/// scene, post shaders) and the frames come back as GPU ms.
#[test]
fn gpu_timing_counts_frames() {
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    if !gpu.gpu_timing() {
        assert_eq!(gpu.gpu_time_take(true), None);
        eprintln!("no timestamp queries on this adapter; skipping");
        return;
    }
    let view = serde_json::json!([
        {"rect": [0, 0, 64, 32], "color": [1, 0, 0, 1]},
        {"camera3d": [0, 0, 1.2]},
        {"mesh": "cube", "color": [0, 1, 0, 1]},
    ]);
    for _ in 0..4 {
        gpu.render_to_image((64, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    }
    // The last frame's numbers come back on the next frame or a take.
    let (ms, frames) = gpu.gpu_time_take(true).unwrap();
    assert_eq!(frames, 4);
    assert!(ms > 0.0 && ms < 4000.0, "{ms} ms");
    assert!(gpu.gpu_ms().is_some_and(|m| m > 0.0));
    assert_eq!(gpu.gpu_time_take(false), Some((0.0, 0)), "a take empties the sum");
}

/// A lit group is darkened to its ambient and brightened by its lights;
/// 2D outside it, `unlit` commands and `defshader` shaders as expected.
#[test]
fn lights_2d() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-lights-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ys"), "!ys-0\ndefn init(env): 0\ndefn update(s i): s\ndefn view(s): vector()\ndefshader flat(uv color): vec4(1.0 1.0 1.0 1.0)\n").unwrap();
    let game = crate::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    assert!(gpu.set_shaders(&game.shaders).is_empty());
    let white = [1, 1, 1, 1];
    let view = serde_json::json!([
        {"rect": [0, 0, 64, 32], "color": white},
        {"group": [
            {"rect": [0, 0, 64, 32], "color": white},
            // A point light at the left, a cone at the right pointing down.
            {"light2d": [16, 16], "radius": 12, "color": [1, 0, 0, 1]},
            {"light2d": [48, 0], "radius": 40, "cone": 1.0, "rot": std::f32::consts::FRAC_PI_2, "color": [0, 1, 0, 1], "soft": 0},
            {"rect": [30, 28, 4, 4], "color": white, "unlit": true},
            {"rect": [0, 28, 4, 4], "shader": "flat"},
        ], "ambient": [0.2, 0.2, 0.2, 1], "clip": [0, 0, 64, 32]},
        {"rect": [60, 0, 4, 4], "color": white},
    ]);
    let img = gpu.render_to_image((64, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    let px = |x, y| img.get_pixel(x, y).0;
    // Colours are sRGB, as everywhere: white times 0.2 grey is 0.2 grey.
    let amb = px(16, 30);
    assert_eq!(amb, [51, 51, 51, 255], "ambient");
    let red = px(16, 16);
    assert_eq!(red[0], 255, "the point light's centre: ambient plus full red {red:?}");
    assert_eq!(red[1], amb[1]);
    let near = px(16, 22);
    assert!(near[0] > amb[0] && near[0] < 255, "it fades with distance {near:?}");
    assert_eq!(px(16, 29), amb, "past its radius");
    let green = px(48, 20);
    assert!(green[1] > 180 && green[0] == amb[0], "in the cone {green:?}");
    assert_eq!(px(30, 4), amb, "beside the cone");
    assert_eq!(px(31, 29), [255; 4], "unlit");
    assert_eq!(px(1, 29), amb, "a defshader shader is lit too");
    assert_eq!(px(61, 1), [255; 4], "outside the group: unlit");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Occluders in a lit group shadow its lights from their far side:
/// past a box nothing reaches, beside it and on its own face the light
/// does; `shadows: false` ignores them, and a wide lamp's shadow edge
/// is soft.
#[test]
fn occluder_shadows() {
    let _guard = crate::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-shadows-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ys"), "!ys-0\ndefn init(env): 0\ndefn update(s i): s\ndefn view(s): vector()\n").unwrap();
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let white = [1, 1, 1, 1];
    let scene = |light: serde_json::Value| {
        serde_json::json!([{"group": [
            {"rect": [0, 0, 128, 64], "color": white},
            // A box in the middle, and a line below it.
            {"rect": [56, 8, 16, 16], "color": white, "occluder": true},
            {"line": [40, 48, 88, 48], "width": 1, "color": white, "occluder": true},
            light,
        ], "ambient": [0, 0, 0, 1]}])
    };
    let hard = scene(serde_json::json!({"light2d": [20, 16], "radius": 200, "energy": 3}));
    let img = gpu.render_to_image((128, 64), [0.0; 4], hard.as_array().unwrap(), None).unwrap();
    let px = |x, y| img.get_pixel(x, y).0;
    assert_eq!(px(100, 16), [0, 0, 0, 255], "behind the box");
    assert!(px(40, 16)[0] > 200, "in front of it {:?}", px(40, 16));
    assert!(px(60, 16)[0] > 200, "its own face is lit {:?}", px(60, 16));
    assert!(px(100, 34)[0] > 150, "beside its shadow {:?}", px(100, 34));
    assert!(px(64, 40)[0] > 150, "above the line {:?}", px(64, 40));
    assert_eq!(px(64, 56), [0, 0, 0, 255], "below the line (it blocks from both sides)");
    let off = scene(serde_json::json!({"light2d": [20, 16], "radius": 200, "energy": 3, "shadows": false}));
    let img = gpu.render_to_image((128, 64), [0.0; 4], off.as_array().unwrap(), None).unwrap();
    assert!(img.get_pixel(100, 16).0[0] > 150, "shadows: false");
    // The box's shadow edge (past its top right corner) crosses x = 100
    // near y = 4; a wide lamp blurs it, a point lamp doesn't.
    let edge = |img: &image::RgbaImage| (0..14).filter(|&y| { let v = img.get_pixel(100, y).0[0]; v > 20 && v < 230 }).count();
    let soft = scene(serde_json::json!({"light2d": [20, 16], "radius": 200, "energy": 3, "penumbra": 16}));
    let soft_img = gpu.render_to_image((128, 64), [0.0; 4], soft.as_array().unwrap(), None).unwrap();
    let hard_img = gpu.render_to_image((128, 64), [0.0; 4], hard.as_array().unwrap(), None).unwrap();
    assert!(edge(&soft_img) > edge(&hard_img) + 2, "penumbra: {} vs {} grey pixels", edge(&soft_img), edge(&hard_img));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A normal-mapped sprite in a lit group is lit by the lights it faces;
/// its normals turn with flips and rotation; a flat normal map under a
/// light right above it, and a normal map outside a lit group, draw as
/// a plain sprite does.
#[test]
fn normal_maps_2d() {
    let dir = std::env::temp_dir().join(format!("gay-engine-normals-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fill = |name: &str, c: [u8; 4]| image::RgbaImage::from_pixel(4, 4, image::Rgba(c)).save(dir.join(format!("{name}.png"))).unwrap();
    fill("wall", [255, 255, 255, 255]);
    // Every pixel's surface faces right (+x); and one facing the viewer.
    fill("right", [255, 128, 128, 255]);
    fill("flat", [128, 128, 255, 255]);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    // The red channel at the sprite's centre (8, 16), lit by one white
    // light at `light` (height 4) over an ambient of 0.2 grey.
    let lit_by = |gpu: &mut Gpu, sprite: serde_json::Value, light: [f32; 2], energy: f32| {
        let view = serde_json::json!([{"group": [sprite, {"light2d": light, "radius": 100, "height": 4, "energy": energy}], "ambient": [0.2, 0.2, 0.2, 1]}]);
        let img = gpu.render_to_image((64, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        img.get_pixel(8, 16).0[0]
    };
    let lit = |gpu: &mut Gpu, sprite: serde_json::Value, light: [f32; 2]| lit_by(gpu, sprite, light, 1.0);
    let sprite = |more: serde_json::Value| {
        let mut s = serde_json::json!({"sprite": "wall", "x": 8, "y": 16, "w": 16, "h": 16, "pivot": [0.5, 0.5], "normal": "right"});
        s.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        s
    };
    let (right, left, below) = ([40.0, 16.0], [-24.0, 16.0], [8.0, 48.0]);
    let amb = 51;
    assert!(lit(&mut gpu, sprite(serde_json::json!({})), right) > 200, "facing the light");
    assert_eq!(lit(&mut gpu, sprite(serde_json::json!({})), left), amb, "facing away: ambient only");
    assert!(lit(&mut gpu, sprite(serde_json::json!({"flip-x": true})), left) > 200, "flipped, it faces left");
    assert_eq!(lit(&mut gpu, sprite(serde_json::json!({"flip-x": true})), right), amb);
    assert_eq!(lit(&mut gpu, sprite(serde_json::json!({"flip-y": true})), left), amb, "flip-y keeps it facing right");
    assert!(lit(&mut gpu, sprite(serde_json::json!({"rot": std::f32::consts::PI})), left) > 200, "turned half round");
    assert!(lit(&mut gpu, sprite(serde_json::json!({"rot": std::f32::consts::FRAC_PI_2})), below) > 200, "a quarter turn faces down");
    assert_eq!(lit(&mut gpu, sprite(serde_json::json!({"rot": std::f32::consts::FRAC_PI_2})), right), amb);
    // A group's turn turns it too.
    let turned = serde_json::json!({"group": [sprite(serde_json::json!({}))], "rot": std::f32::consts::PI, "origin": [8, 16]});
    assert!(lit(&mut gpu, turned, left) > 200, "in a turned group");
    // Batches: sprites and tilemap take it as sprite does.
    let many = serde_json::json!({"sprites": [0, 8, 16, 16], "sprite": "wall", "normal": "right"});
    assert_eq!(lit(&mut gpu, many.clone(), left), amb, "sprites");
    assert!(lit(&mut gpu, many, right) > 200);
    let tiles = serde_json::json!({"tilemap": [[0]], "sheet": "wall", "tile": 4, "size": 16, "x": 0, "y": 8, "normal": "right"});
    assert_eq!(lit(&mut gpu, tiles.clone(), left), amb, "tilemap");
    assert!(lit(&mut gpu, tiles, right) > 200);
    // Flat, right under the light: as bright as without a normal map.
    let plain = serde_json::json!({"sprite": "wall", "x": 0, "y": 8, "w": 16, "h": 16});
    let flat = serde_json::json!({"sprite": "wall", "x": 0, "y": 8, "w": 16, "h": 16, "normal": "flat"});
    let (flat, plain) = (lit_by(&mut gpu, flat, [8.5, 16.5], 0.3), lit_by(&mut gpu, plain, [8.5, 16.5], 0.3));
    assert!(flat > amb + 40 && flat.abs_diff(plain) <= 1, "flat {flat}, plain {plain}");
    // Outside a lit group a normal map changes nothing.
    let unlit = |gpu: &mut Gpu, cmd: serde_json::Value| {
        let img = gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], &[cmd], None).unwrap();
        img.into_raw()
    };
    assert_eq!(unlit(&mut gpu, sprite(serde_json::json!({}))), unlit(&mut gpu, sprite(serde_json::json!({"normal": null}))));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn invalidating_written_assets_reloads_only_those() {
    use crate::draw::Textures;
    let dir = std::env::temp_dir().join(format!("gay-engine-inval-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let quad = |s: f32| format!("v -{s} -{s} 0\nv {s} -{s} 0\nv {s} {s} 0\nv -{s} {s} 0\nf 1 2 3 4\n");
    std::fs::write(dir.join("a.obj"), quad(1.0)).unwrap();
    std::fs::write(dir.join("b.obj"), quad(1.0)).unwrap();
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let (a, b) = (gpu.mesh("a").unwrap(), gpu.mesh("b").unwrap());
    let width = |gpu: &mut Gpu, m| gpu.mesh_bounds(m).map(|(lo, hi)| hi[0] - lo[0]).unwrap();
    assert_eq!((width(&mut gpu, a), width(&mut gpu, b)), (2.0, 2.0));
    // Both files change on disk; only a was written through the game's fs effect.
    std::fs::write(dir.join("a.obj"), quad(3.0)).unwrap();
    std::fs::write(dir.join("b.obj"), quad(3.0)).unwrap();
    gpu.invalidate_assets(&["assets/a.obj".to_string()]);
    assert_eq!(gpu.mesh("a").unwrap(), a, "the slot is reused, not grown");
    assert_eq!(width(&mut gpu, a), 6.0, "the written mesh is read again");
    let b2 = gpu.mesh("b").unwrap();
    assert_eq!((b2, width(&mut gpu, b2)), (b, 2.0), "an untouched mesh is not reloaded");
    assert_eq!(gpu.meshes.len(), 2);
    // A rewritten sprite keeps its slot; one in a renamed folder is read again.
    std::fs::create_dir_all(dir.join("d")).unwrap();
    image::RgbaImage::new(1, 1).save(dir.join("s.png")).unwrap();
    image::RgbaImage::new(1, 1).save(dir.join("d/t.png")).unwrap();
    let (s, t) = (gpu.sprite("s").unwrap().0, gpu.sprite("d/t").unwrap().0);
    let count = gpu.textures.len();
    image::RgbaImage::new(3, 2).save(dir.join("s.png")).unwrap();
    image::RgbaImage::new(5, 4).save(dir.join("d/t.png")).unwrap();
    gpu.invalidate_assets(&["assets/s.png".to_string(), "assets/d".to_string()]);
    assert_eq!(gpu.sprite("s"), Some((s, 3.0, 2.0)));
    assert_eq!(gpu.sprite("d/t"), Some((t, 5.0, 4.0)));
    assert_eq!(gpu.textures.len(), count, "no texture slot grows");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn image_alpha_kinds() {
    assert_eq!(Alpha::of(&[1, 2, 3, 255, 0, 0, 0, 255]), Alpha::Opaque);
    assert_eq!(Alpha::of(&[1, 2, 3, 255, 0, 0, 0, 0, 9, 9, 9, 2]), Alpha::Cutout);
    assert_eq!(Alpha::of(&[1, 2, 3, 255, 0, 0, 0, 0, 9, 9, 9, 128]), Alpha::Soft);
}
