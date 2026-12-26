//! The renderer's (crates/gay-render) tests: 2D drawing, shaders, post passes, images and fonts.
//! These open a game, so they live in the engine; the rest are in
//! crates/gay-render/src/gpu/.

use gay_render::draw::{self, Textures};
use gay_render::gpu::*;

/// Every shader in src/testdata/shaders.ys converts to valid WGSL, and the
/// bad-* ones are reported without stopping the game from loading.
#[test]
fn defshader_cases() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-shaders-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ys"), include_str!("../testdata/shaders.ys")).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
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
            "hash-noise",
            "helper-fn",
            "hyphen-param",
            "if-in-args",
            "loop-capped",
            "loop-early",
            "loop-sum",
            "misc",
            "name-clash",
            "negate",
            "rebind",
            "splat-bounds",
            "vector-params"
        ],
        "problems: {problems:#?}"
    );
    assert_eq!(problems.len(), 20, "{problems:#?}");
    for (bad, msg) in [
        ("bad-two-arg-if", "needs a then and an else"),
        ("bad-on-mesh", "ys_noise"),
        ("bad-string", "strings are not allowed"),
        ("bad-unknown-fn", "sinn"),
        ("bad-ys-fn", "unknown function det-sin"),
        ("bad-namespaced", "unknown function str/join"),
        ("bad-recursive", "shader fn loops-itself calls itself"),
        ("bad-helper-free-name", "unknown name strength in shader fn free-name"),
        ("bad-helper-arity", "shader fn sq takes 1 argument(s), not 2"),
        ("bad-loop-count", "loops over range(n) or range(a b), with whole numbers"),
        ("bad-loop-long", "at most 1024 times"),
        ("bad-range-max-cap", "a cap that is a whole number"),
        ("bad-range-max-long", "at most 1024 times"),
        ("bad-capped-deriv", "derivative"),
        ("bad-early-deriv", "derivative"),
        ("bad-reduced-outside", "reduced is allowed only"),
        ("bad-param-type", "param takes a type"),
        ("bad-whole-array", "pts is an array param"),
        ("bad-index-range", "index 4 is outside an array param of 4"),
        ("bad-too-many-floats", "parameters take 57 floats, more than 56"),
    ] {
        let p = problems.iter().find(|p| p.starts_with(&format!("shader {bad}:"))).expect(bad);
        assert!(p.contains(msg), "{p}");
    }
    let sb = ok.iter().find(|s| s.name == "splat-bounds").unwrap().wgsl.as_ref().unwrap();
    for call in ["clamp(v_v, vec3<f32>(0.0), vec3<f32>(1.0))", "max(vec3<f32>(0.1), in.uv.xyx)", "mix(vec3<f32>(0.0), v_v, 0.5)", "mix(vec3<f32>(0.0), vec3<f32>(1.0), v_v)", "clamp(in.uv.x, 0.0, 1.0)", "pow(v_v, vec3<f32>((1.0 / 2.2)))"] {
        assert!(sb.contains(call), "{call} in {sb}");
    }
    // A capped loop runs to its cap and breaks at the bound, worked out once.
    let wgsl = |n: &str| ok.iter().find(|s| s.name == n).unwrap().wgsl.as_ref().unwrap().as_str();
    let lc = wgsl("loop-capped");
    assert!(lc.contains("let v_ys_n") && lc.contains("= i32(ys_params.p_steps);"), "{lc}");
    assert!(lc.contains("for (var v_ys_k") && lc.contains("= 0i; v_ys_k") && lc.contains("< 32i;"), "{lc}");
    assert!(lc.contains(">= v_ys_n") && lc.contains("{ break; }"), "{lc}");
    assert!(lc.contains("< 8i;") && lc.contains("i32((ys_params.p_steps * 2.0))"), "{lc}");
    // A constant range has no bound and no guard.
    assert!(!wgsl("loop-early").contains("{ break; }") && !wgsl("loop-early").contains("let v_ys_n") && !wgsl("loop-sum").contains("let v_ys_n"));
    // Hash and noise helpers come with the shaders that call them, once each.
    let hn = wgsl("hash-noise");
    for f in ["ys_hash1(", "ys_hash2(", "ys_hash3(", "ys_noise1(", "ys_noise2(", "ys_noise3("] {
        assert!(hn.contains(&format!("fn {f}")), "{f}");
        assert!(hn.contains(&format!("= {f}")) || hn.contains(&format!("+ {f}")), "{f} called: {hn}");
    }
    assert_eq!(hn.matches("fn ys_pcg(").count(), 1);
    assert!(hn.contains("fn ys_noise3(p: vec3<f32>) -> f32"));
    assert!(!wgsl("loop-sum").contains("ys_pcg"), "helpers only when used");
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

/// A shader with a helper, a loop and vector and array params draws
/// what the CPU works out from the same values.
#[test]
fn shader_loops_and_array_params() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-shader-arrays-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader-fn half(x): x * 0.5\n\
               defshader sum(uv color):\n  vs =: param(float 6)\n  c =: param(vec3)\n  s =:\n    reduce _ 0 range(6):\n      \
               fn(acc i):\n        if (i > 3):\n          reduced: acc\n          else: acc + vs.$i\n  =>: vec4((c * half(s)) 1)\n\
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
    // 0.4 + 0.2 + 0.2 + 0.2, stopping before the fifth: 1.0, halved
    // (0.5 and 0.25, which the sRGB target stores as 187 and 137).
    let view = serde_json::json!([{"rect": [0, 0, 4, 4], "shader": "sum",
        "params": {"vs": [0.4, 0.2, 0.2, 0.2, 5, 5], "c": [1, 0.5, 0]}}]);
    let img = gpu.render_to_image((4, 4), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    let [r, g, b, _] = img.get_pixel(1, 1).0;
    assert!(r.abs_diff(187) <= 2 && g.abs_diff(137) <= 2 && b == 0, "{:?}", img.get_pixel(1, 1).0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A capped loop runs as many times as its param says, and hash and noise
/// stay in 0..1 and give the same number for the same input.
#[test]
fn shader_capped_loop_and_noise() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-shader-capped-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader capped(uv color):\n  s =:\n    reduce _ 0 range-max(steps 8):\n      fn(acc i): acc + 0.1\n  \
               h =: hash2(vec2(3 4)) - hash2(vec2(3 4))\n  n =: noise3(vec3(2.5 1.5 0.5))\n  m =: noise2(vec2(2 5)) - hash2(vec2(2 5))\n  \
               ok =: if(((n >= 0) && (n <= 1)) 1 0)\n  =>: vec4(s (ok + h + m) 0 1)\n\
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
    // 5 steps of 0.1 is 0.5 (187 in sRGB), 2 steps 0.2 (124), and a bound
    // past the cap stops at the cap: 8 steps, 0.8 (231). Noise at a lattice
    // point is its hash, so g is 1 (255) everywhere.
    for (steps, red) in [(5, 187u8), (2, 124), (20, 231)] {
        let view = serde_json::json!([{"rect": [0, 0, 4, 4], "shader": "capped", "params": {"steps": steps}}]);
        let img = gpu.render_to_image((4, 4), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        let [r, g, _, _] = img.get_pixel(1, 1).0;
        assert!(r.abs_diff(red) <= 2 && g == 255, "{steps}: {:?}", img.get_pixel(1, 1).0);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// The sdf plugin draws a shape where its CPU distance says it is:
/// every pixel 2 pixels inside is filled, every one 2 outside is not.
/// Between them the shapes use every op, and each is drawn a second time
/// with other numbers through the same shader.
#[test]
fn sdf_package_gpu_matches_cpu() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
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
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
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
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-post-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader invert(uv color):\n  c =: sample(uv)\n  =>: vec4((1 - c.rgb) 1)\n\
               defshader left(uv color):\n  c =: sample(uv)\n  =>: if((uv.x < 0.5) c vec4(0 0 1 1))\n\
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
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    if !gpu.hdr_ok {
        gay_test_skip::skip("gpu-hdr", "no 16-bit float drawing on this adapter");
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
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-into-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader invert(uv color):\n  c =: sample(uv)\n  =>: vec4((vec3(c.a c.a c.a) - c.rgb) c.a)\n\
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
    let mut b = gay_render::draw::Builder::new(&mut gpu);
    b.logical = Some((16, 8));
    assert!(b.command(&json!({"sprite": "glow"})).is_err(), "no such image");
    assert!(b.command(&json!({"group": [], "into": {"size": 0.5}})).is_err(), "into needs a name");
    assert!(b.command(&json!({"group": [], "into": {"name": "x", "size": "big"}})).is_err());
}

/// A post `into` a named image leaves the frame as it is: the posts after it
/// read what it drew, at its own size, and so does what comes after its group.
#[test]
fn post_into_draws_a_named_image() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-post-into-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // step: how much of the picture one pixel is, in red; the picture's red in green.
    let src = "!ys-0\ndefshader step(uv color):\n  =>: vec4(fwidth(uv).x sample(uv).r 0 1)\n\
               defshader more(uv color):\n  =>: image(\"side\" uv) + vec4(0 0 0.25 0)\n\
               defshader show(uv color):\n  =>: vec4(image(\"side\" uv).rgb 1)\n\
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
    // Linear light, in eighths.
    let shot = |gpu: &mut Gpu, view: serde_json::Value| {
        let img = gpu.render_to_image((16, 8), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        let eighths = |v: u8| (f64::from(v) / 255.0).powf(2.2) * 8.0;
        let p = img.get_pixel(3, 3).0;
        [p[0], p[1], p[2]].map(|v| eighths(v).round() as u32)
    };
    let red = json!({"rect": [0, 0, 16, 8], "color": [1, 0, 0, 1]});
    let side = |post: &str, size: f64| json!({"post": post, "into": {"name": "side", "size": size}});
    let show = json!({"post": "show"});
    // One pixel in 8 across at half size, one in 4 at a quarter.
    assert_eq!(shot(&mut gpu, json!([red, side("step", 0.5), show])), [1, 8, 0]);
    assert_eq!(shot(&mut gpu, json!([red, side("step", 0.25), show])), [2, 8, 0]);
    // A post reads the name's image from before it draws the next one.
    assert_eq!(shot(&mut gpu, json!([red, side("step", 0.5), side("more", 0.5), side("more", 0.5), show])), [1, 8, 4]);
    // Alone it leaves the frame as it is.
    assert_eq!(shot(&mut gpu, json!([red, side("step", 0.5)])), [8, 0, 0]);
    // In a group: the group shows as it was, and what is drawn after it reads the image.
    let group = json!({"group": [red, side("step", 0.5)]});
    assert_eq!(shot(&mut gpu, json!([group])), [8, 0, 0]);
    assert_eq!(shot(&mut gpu, json!([group, {"sprite": "side"}])), [1, 8, 0]);
    let hidden = json!({"group": [red, side("step", 0.5)], "into": "unread"});
    assert_eq!(shot(&mut gpu, json!([hidden, {"sprite": "side"}])), [1, 8, 0], "a group not read itself still draws it");
    // In a canvas.
    let canvas = json!({"canvas": "c", "size": [16, 8], "draw": [red, side("step", 0.5), show]});
    assert_eq!(shot(&mut gpu, json!([canvas, {"sprite": "c"}])), [1, 8, 0]);
}

/// Shaders read images by name: a post composing a group drawn `into`
/// an image over the frame, a shape reading a canvas; a name with no
/// image reads clear and says so.
#[test]
fn shaders_read_images_by_name() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-images-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader compose(uv color):\n  base =: sample(uv)\n  g =: image(\"glow\" uv)\n  =>: vec4((base.rgb + (g.rgb * k)) 1)\n\
               defshader pic(uv color):\n  =>: image(\"pic\" uv) * color\n\
               defshader npic(uv color):\n  =>: image(\"pic\" uv) * abs(dot(world-normal view-dir))\n\
               defshader two(uv color):\n  =>: image(\"a\" uv) + image(\"b\" uv) + image(\"a\" uv)\n\
               defshader five(uv color):\n  =>: image(\"a\" uv) + image(\"b\" uv) + image(\"c\" uv) + image(\"d\" uv) + image(\"e\" uv)\n\
               defshader grow(uv color):\n  =>: image(\"pic\" uv) + vec4(0 0.25 0 1)\n\
               defshader tiled(uv color):\n  =>: image-repeat(\"pic\" (uv * vec2(4 1)))\n\
               defshader near(uv color):\n  =>: image-pixel(\"pic\" uv)\n\
               defshader mixed(uv color):\n  =>: image(\"pic\" uv)\n\
               defshader ways(uv color):\n  =>: image-repeat(\"pic\" (uv * vec2(4 1))) + image(\"pic\" (uv * vec2(4 1)))\n\
               defn init(env): hash-map()\ndefn update(s i): s\ndefn view(s): vector()\n";
    std::fs::write(dir.join("main.ys"), src).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let (ok, problems) = compile_shaders(&game.shaders);
    assert_eq!(ok.iter().find(|s| s.name == "ways").unwrap().images, ["pic", "pic"], "a slot a way of reading");
    assert_eq!(ok.iter().find(|s| s.name == "two").unwrap().images, ["a", "b"], "one slot a name");
    assert!(problems.iter().any(|p| p.contains("five") && p.contains("at most 4 images")), "{problems:?}");
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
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
    // A canvas of two pixels, stretched: image mixes them, image-pixel reads one or the other.
    let two = json!({"canvas": "pic", "size": [2, 1], "draw": [{"rect": [0, 0, 2, 1], "color": [0, 0, 0, 1]}, {"rect": [1, 0, 1, 1], "color": [1, 1, 1, 1]}]});
    let row = shot(&mut gpu, json!([two, {"rect": [0, 0, 16, 8], "shader": "near"}]));
    assert_eq!((row[7][0], row[8][0]), (0, 255));
    let row = shot(&mut gpu, json!([two, {"rect": [0, 0, 16, 8], "shader": "mixed"}]));
    assert!(row[7][0] > 40 && row[8][0] < 215, "{row:?}");
    // A shape reading a canvas, tinted.
    let row = shot(&mut gpu, json!([
        {"canvas": "pic", "size": [2, 2], "draw": [{"rect": [0, 0, 2, 2], "color": [0, 1, 0, 1]}]},
        {"rect": [0, 0, 16, 8], "shader": "pic", "params": {}, "color": [1, 1, 1, 1]}
    ]));
    assert_eq!(row[5], [0, 255, 0, 255]);
    // Red then green, four times across: tiled, or its edge going on (or
    // the sum of both).
    let half = json!({"canvas": "pic", "size": [4, 2], "draw": [{"rect": [0, 0, 2, 2], "color": [1, 0, 0, 1]}, {"rect": [2, 0, 2, 2], "color": [0, 1, 0, 1]}]});
    let tiled = |shader: &str| json!([half.clone(), {"rect": [0, 0, 16, 8], "shader": shader, "params": {}, "color": [1, 1, 1, 1]}]);
    let row = shot(&mut gpu, tiled("tiled"));
    assert_eq!((row[0], row[3], row[12], row[15]), ([255, 0, 0, 255], [0, 255, 0, 255], [255, 0, 0, 255], [0, 255, 0, 255]));
    let row = shot(&mut gpu, tiled("ways"));
    assert_eq!((row[12], row[15]), ([255, 255, 0, 255], [0, 255, 0, 255]));
    // In a `feedback` canvas, a shape's shader and a post's read the
    // canvas's own last picture: a quarter more light each tick.
    for draw in [json!({"rect": [0, 0, 2, 2], "shader": "grow", "params": {}}), json!({"post": "grow", "params": {}})] {
        let view = json!([
            {"canvas": "pic", "size": [2, 2], "feedback": true, "draw": [draw]},
            {"rect": [0, 0, 16, 8], "shader": "pic", "params": {}, "color": [1, 1, 1, 1]}
        ]);
        let greens = [1, 2, 2, 5].map(|tick| {
            gpu.tick = tick;
            shot(&mut gpu, view.clone())[5][1]
        });
        assert_eq!(greens, [137, 188, 188, 255], "{draw}");
        shot(&mut gpu, json!([]));
    }
    // No such image: clear, and a message.
    let mut b = gay_render::draw::Builder::new(&mut gpu);
    b.logical = Some((16, 8));
    let e = b.command(&json!({"post": "compose", "params": {"k": 1}})).unwrap_err();
    assert!(e.contains("no image glow"), "{e}");
    assert_eq!(b.posts.len(), 1, "it still runs");
    let row = shot(&mut gpu, json!([{"rect": [0, 0, 8, 8], "color": [1, 0, 0, 1]}, {"post": "compose", "params": {"k": 1}}]));
    assert_eq!((row[2], row[12]), ([255, 0, 0, 255], [0, 0, 0, 255]));
    // Meshes read images by name too: a canvas, and a group drawn `into`
    // an image earlier in the frame (a toon ramp, a matcap).
    assert!(gpu.shader_works(gpu.shader_names["pic"].0, true).is_ok());
    let mesh = |gpu: &mut Gpu, first: serde_json::Value| {
        let view = json!([first, {"camera3d": [0, 0, 3]}, {"mesh": "cube", "unlit": true, "shader": "pic", "params": {}}]);
        gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap().get_pixel(8, 8).0
    };
    let canvas = json!({"canvas": "pic", "size": [2, 2], "draw": [{"rect": [0, 0, 2, 2], "color": [0, 1, 0, 1]}]});
    assert_eq!(mesh(&mut gpu, canvas), [0, 255, 0, 255]);
    // A mesh-only shader (it reads world-normal) reads images as well.
    let view = json!([{"canvas": "pic", "size": [2, 2], "draw": [{"rect": [0, 0, 2, 2], "color": [0, 1, 0, 1]}]},
        {"camera3d": [0, 0, 3]}, {"mesh": "cube", "unlit": true, "shader": "npic", "params": {}}]);
    let img = gpu.render_to_image((16, 16), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    assert_eq!(img.get_pixel(8, 8).0, [0, 255, 0, 255]);
    let into = json!({"group": [{"rect": [0, 0, 16, 16], "color": [0, 0, 1, 1]}], "into": "pic"});
    assert_eq!(mesh(&mut gpu, into), [0, 0, 255, 255]);
    // Read only from inside another image, by its post, its shape's or its mesh's
    // shader: drawn all the same (an unread image is not), in a canvas too.
    let fill = json!({"group": [{"rect": [0, 0, 16, 8], "color": [0, 0, 1, 1]}], "into": "glow"});
    let pic = json!({"group": [{"rect": [0, 0, 16, 8], "color": [0, 0, 1, 1]}], "into": "pic"});
    for (what, first, inside) in [
        ("post", &fill, json!([{"post": "compose", "params": {"k": 1}}])),
        ("shape", &pic, json!([{"rect": [0, 0, 16, 8], "shader": "pic", "params": {}, "color": [1, 1, 1, 1]}])),
        ("mesh", &pic, json!([{"camera3d": [0, 0, 1.5]}, {"mesh": "cube", "scale": 2, "unlit": true, "shader": "pic", "params": {}}])),
    ] {
        let outer = json!({"group": inside, "into": "outer"});
        let row = shot(&mut gpu, json!([first, outer, {"sprite": "outer"}]));
        assert_eq!(row[8], [0, 0, 255, 255], "{what} in a group into an image");
        let row = shot(&mut gpu, json!([{"canvas": "c", "size": [16, 8], "draw": [first, outer, {"sprite": "outer"}]}, {"sprite": "c"}]));
        assert_eq!(row[8], [0, 0, 255, 255], "{what} in a canvas's group");
    }
    // With no such image the mesh reads clear, and the command says so.
    let mut b = gay_render::draw::Builder::new(&mut gpu);
    b.logical = Some((16, 16));
    let e = b.command(&json!({"mesh": "cube", "shader": "pic", "params": {}})).unwrap_err();
    assert!(e.contains("no image pic"), "{e}");
}

/// `defshader-glsl`: GLSL in a Shadertoy-style wrapper becomes a 2D
/// shader with parameters and images; broken ones are reported with the
/// game's own line numbers.
#[test]
fn glsl_shaders() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-glsl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ys"), include_str!("../testdata/glsl.ys")).unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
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
        gay_test_skip::skip("gpu", "no GPU adapter");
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
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-layer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader shift(uv color):\n  =>: sample(uv - vec2((4 / size.x) 0))\n\
               defshader same(uv color):\n  =>: sample(uv)\n\
               defshader invert(uv color):\n  c =: sample(uv)\n  =>: vec4((vec3(c.a c.a c.a) - c.rgb) c.a)\n\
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

/// The built-in `post: bloom` spreads light past what is brighter than
/// its threshold, leaves dim parts and far pixels alone, chains with
/// other passes and gives way to a game's own defshader of that name.
#[test]
fn bloom_post() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let instance = instance();
    let dir = std::env::temp_dir().join(format!("gay-engine-bloom-{}", std::process::id()));
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.join("assets"))) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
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
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert!(gpu.set_shaders(&game.shaders).is_empty());
    assert_eq!(shot(&mut gpu, serde_json::json!([white, bloom])).get_pixel(1, 1).0, [0, 255, 0, 255]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn additive_blend_with_built_in_and_defshader() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-blend-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let src = "!ys-0\ndefshader blue(uv color):\n  =>: vec4(0 0 1 1)\n\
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

/// A lit group is darkened to its ambient and brightened by its lights;
/// 2D outside it, `unlit` commands and `defshader` shaders as expected.
#[test]
fn lights_2d() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-lights-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ys"), "!ys-0\ndefn init(env): 0\ndefn update(s i): s\ndefn view(s): vector()\ndefshader flat(uv color): vec4(1.0 1.0 1.0 1.0)\n").unwrap();
    let game = gay_core::game::Game::open(&dir, 1, Default::default()).unwrap();
    assert_eq!(game.error, None);
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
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
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-shadows-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("main.ys"), "!ys-0\ndefn init(env): 0\ndefn update(s i): s\ndefn view(s): vector()\n").unwrap();
    let instance = instance();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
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
