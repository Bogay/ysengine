//! The renderer's tests: 2D drawing, shaders, post passes, images and fonts.

use super::*;

#[test]
fn overlay_wraps_at_spaces() {
    assert_eq!(wrap("", 10), vec![""]);
    assert_eq!(wrap("one two three four", 10), vec!["one two", "three four"]);
    assert_eq!(wrap("  ab cd", 10), vec!["  ab cd"]);
    assert_eq!(wrap("abcdefghijklmnop", 10), vec!["abcdefghij", "klmnop"]);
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

/// `transparent`: the frame starts clear, a clear background stays so, and
/// what is drawn keeps its alpha, so the window shows what is behind it.
#[test]
fn transparent_frames_keep_alpha() {
    let instance = instance_for(true);
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    // A 4x2 canvas at 2x: a half-red square on the left, nothing on the
    // right. (Offscreen images have no letterbox; its bars are cleared
    // as the frame is.)
    let view = serde_json::json!([{"rect": [0, 0, 2, 2], "color": [1, 0, 0, 0.5]}]);
    let shot = |gpu: &mut Gpu, bg: [f32; 4]| gpu.render_to_image_at((4, 2), (8, 4), bg, view.as_array().unwrap(), None).unwrap();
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

/// A `feedback` canvas reads its own last picture and is drawn once per tick,
/// however many frames show it, catching up when frames are slower.
#[test]
fn feedback_canvases_build_on_their_last_picture() {
    let dir = gay_test_tmp::dir().join(format!("gay-engine-feedback-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    // Each tick the last picture moves a pixel right and a new dot is drawn at the left.
    let view = |color: serde_json::Value, side: u32| {
        serde_json::json!([
            {"canvas": "c", "size": [side, 1], "background": [0, 0, 0, 1], "feedback": true, "draw": [
                {"sprite": "c", "x": 1, "y": 0},
                {"rect": [0, 0, 1, 1], "color": color}
            ]},
            {"sprite": "c", "x": 0, "y": 0}
        ])
    };
    let draw = |gpu: &mut Gpu, tick: u64, view: &serde_json::Value| -> String {
        gpu.tick = tick;
        let img = gpu.render_to_image((12, 1), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        img.pixels().map(|p| match p.0 { [255, 0, 0, _] => 'r', [0, 255, 0, _] => 'g', [0, 0, 0, _] => '.', _ => '?' }).collect()
    };
    let (red, green) = (view(serde_json::json!([1, 0, 0, 1]), 12), view(serde_json::json!([0, 1, 0, 1]), 12));
    assert_eq!(draw(&mut gpu, 5, &red), "r...........", "starts from its background");
    assert_eq!(draw(&mut gpu, 5, &red), "r...........", "the same tick again: not drawn again");
    assert_eq!(draw(&mut gpu, 6, &green), "gr..........");
    let textures = gpu.textures.len();
    assert_eq!(draw(&mut gpu, 8, &red), "rrgr........", "two ticks in one frame");
    assert_eq!(draw(&mut gpu, 100, &green), "ggggggggrrgr", "a long gap draws only the last few ticks");
    assert_eq!(gpu.textures.len(), textures, "its two images are kept");
    // Ticks without a frame.
    gpu.tick = 101;
    gpu.advance_canvases((12, 1), red.as_array().unwrap());
    assert_eq!(draw(&mut gpu, 101, &red), "rggggggggrrg");
    assert_eq!(draw(&mut gpu, 50, &red), "r...........", "back in time: starts over");
    assert_eq!(draw(&mut gpu, 51, &view(serde_json::json!([1, 0, 0, 1]), 6)), "r...........", "another size: starts over");
    assert_eq!(gpu.textures.len(), textures, "in the slots it had");
    // Left out of a frame it is gone, both images, and starts over after.
    draw(&mut gpu, 52, &serde_json::json!([]));
    assert_eq!((gpu.canvases.len(), gpu.spare_slots.len()), (0, 2));
    assert_eq!(draw(&mut gpu, 53, &red), "r...........");
    let _ = std::fs::remove_dir_all(&dir);
}

/// In a tick no frame shows, a canvas that a `feedback` one can read is drawn
/// and one after the last of them isn't; the next frame draws that one.
#[test]
fn hidden_ticks_draw_only_what_feedback_reads() {
    let dir = gay_test_tmp::dir().join(format!("gay-engine-feedback-hidden-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    // `dot` is red or green, `trail` keeps the last ones, `shown` is a copy of `trail`.
    let view = |color: [f32; 4], shift: f32| {
        serde_json::json!([
            {"canvas": "dot", "size": [1, 1], "draw": [{"rect": [0, 0, 1, 1], "color": color}]},
            {"canvas": "trail", "size": [4, 1], "background": [0, 0, 0, 1], "feedback": true, "draw": [{"sprite": "trail", "x": 1, "y": 0}, {"sprite": "dot", "x": 0, "y": 0}]},
            {"canvas": "shown", "size": [4, 1], "background": [0, 0, 0, 1], "draw": [{"sprite": "trail", "x": shift, "y": 0}]},
            {"sprite": "shown", "x": 0, "y": 0}
        ])
    };
    let (red, green) = ([1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]);
    let draw = |gpu: &mut Gpu, tick: u64, view: &serde_json::Value| -> String {
        gpu.tick = tick;
        let img = gpu.render_to_image((4, 1), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        img.pixels().map(|p| match p.0 { [255, 0, 0, _] => 'r', [0, 255, 0, _] => 'g', [0, 0, 0, _] => '.', _ => '?' }).collect()
    };
    assert_eq!(draw(&mut gpu, 1, &view(red, 0.0)), "r...");
    let (slot, version) = (gpu.canvases["shown"].id, gpu.canvases["shown"].version);
    for (tick, color) in [(2, green), (3, red)] {
        gpu.tick = tick;
        gpu.advance_canvases((4, 1), view(color, tick as f32).as_array().unwrap());
    }
    assert_eq!(gpu.canvases["shown"].version, version, "not drawn in a tick nobody sees");
    assert_eq!(draw(&mut gpu, 4, &view(green, 0.0)), "grgr", "and no step of the trail is lost");
    assert_eq!(gpu.canvases["shown"].id, slot, "its image was kept");
    // Left out of a hidden tick, a `feedback` canvas starts over, with the rest still kept.
    gpu.tick = 5;
    gpu.advance_canvases((4, 1), view(red, 0.0).as_array().unwrap()[2..].iter());
    assert!(!gpu.canvases.contains_key("trail"));
    assert_eq!(draw(&mut gpu, 6, &view(red, 0.0)), "r...");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A frame's draws wait for one submit: each keeps its own vertices and
/// canvas size, also past `MAX_PENDING` draws and when their buffer grows.
#[test]
fn many_draws_in_one_submit_keep_their_own_data() {
    let dir = gay_test_tmp::dir().join(format!("gay-engine-one-submit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    // Canvas k is k + 1 wide and white in its last pixel alone; the first
    // ones are drawn over by enough rects to outgrow the buffer.
    let n = 70;
    let mut view = Vec::new();
    for k in 0..n {
        let mut draw = vec![serde_json::json!({"rect": [0, 0, k + 1, 1], "color": [0, 0, 0, 1]}); if k < 4 { 2000 } else { 1 }];
        draw.push(serde_json::json!({"rect": [k, 0, 1, 1], "color": [1, 1, 1, 1]}));
        view.push(serde_json::json!({"canvas": format!("c{k}"), "size": [k + 1, 1], "draw": draw}));
        view.push(serde_json::json!({"sprite": format!("c{k}"), "x": 0, "y": k}));
    }
    let img = gpu.render_to_image((n, n), [1.0, 0.0, 0.0, 1.0], &view, None).unwrap();
    for (x, y, p) in img.enumerate_pixels() {
        let want = match x.cmp(&y) {
            std::cmp::Ordering::Less => [0, 0, 0],
            std::cmp::Ordering::Equal => [255, 255, 255],
            std::cmp::Ordering::Greater => [255, 0, 0],
        };
        assert_eq!(p.0[..3], want, "at {x}, {y}");
    }
    assert!(gpu.pending.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A canvas drawn inside another one's `draw` lives as long as it: when a
/// frame shows the same tick again nothing is drawn, and nothing is dropped.
#[test]
fn feedback_canvases_nest() {
    let dir = gay_test_tmp::dir().join(format!("gay-engine-feedback-nest-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let draw = |gpu: &mut Gpu, tick: u64, outer: bool, inner: bool| -> String {
        gpu.tick = tick;
        let dot = serde_json::json!({"rect": [0, 0, 1, 1], "color": [1, 0, 0, 1]});
        let cmds = if inner { vec![serde_json::json!({"sprite": "in", "x": 1, "y": 0}), dot] } else { vec![dot] };
        let view = serde_json::json!([
            {"canvas": "out", "size": [2, 1], "feedback": outer, "draw": [
                {"canvas": "in", "size": [6, 1], "background": [0, 0, 0, 1], "feedback": inner, "draw": cmds}
            ]},
            {"sprite": "in", "x": 0, "y": 0}
        ]);
        let img = gpu.render_to_image((6, 1), [0.0, 0.0, 1.0, 1.0], view.as_array().unwrap(), None).unwrap();
        img.pixels().map(|p| match p.0 { [255, 0, 0, _] => 'r', [0, 0, 0, _] => '.', _ => '?' }).collect()
    };
    for (outer, inner) in [(true, true), (true, false), (false, true), (false, false)] {
        let rows = [1, 1, 2, 2, 3].map(|t| draw(&mut gpu, t, outer, inner));
        let want = if inner { ["r.....", "r.....", "rr....", "rr....", "rrr..."] } else { ["r....."; 5] };
        assert_eq!(rows, want, "outer feedback {outer}, inner {inner}");
        gpu.render_to_image((6, 1), [0.0; 4], &[] as &[serde_json::Value], None).unwrap();
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn canvases_draw_once_and_show_as_sprites() {
    let dir = gay_test_tmp::dir().join(format!("gay-engine-canvas-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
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
    let dir = gay_test_tmp::dir().join(format!("gay-engine-netimg-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let view = serde_json::json!([{"sprite": "tile", "x": 0, "y": 0, "w": 32, "h": 32}]);
    let draw = |gpu: &mut Gpu| gpu.render_to_image((32, 32), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
    let solid = |c: [u8; 4]| image::RgbaImage::from_pixel(2, 2, image::Rgba(c));
    assert_eq!(draw(&mut gpu).get_pixel(16, 16).0, [0, 0, 0, 255], "nothing yet");
    gpu.add_image("tile", solid([255, 0, 0, 255]));
    assert_eq!(draw(&mut gpu).get_pixel(16, 16).0, [255, 0, 0, 255], "drawn by its name");
    let id = gpu.by_name["tile"].unwrap();
    // A picture that the game makes is one too, and a bad one changes nothing.
    let mut png = std::io::Cursor::new(Vec::new());
    solid([0, 255, 0, 255]).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let b64 = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, png.get_ref());
    gpu.made_effect(&serde_json::json!({"image-make": "tile", "bytes": b64}));
    gpu.made_effect(&serde_json::json!({"image-make": "tile", "bytes": "AAAA"}));
    assert_eq!(draw(&mut gpu).get_pixel(16, 16).0, [0, 255, 0, 255], "made");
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
fn mip_chain_averages_in_linear_light() {
    // A 1 px black and white checker: every level is half the light, which is
    // about 188 in sRGB (averaging the stored values would give 128).
    let px: Vec<u8> = (0..8 * 8).flat_map(|i| if (i % 8 + i / 8) % 2 == 0 { [255, 255, 255, 255] } else { [0, 0, 0, 255] }).collect();
    let levels = mip_chain(8, 8, px);
    assert_eq!(levels.len(), 4);
    for l in &levels[1..] {
        assert!(l.2.chunks_exact(4).all(|p| p[..3].iter().all(|&c| c.abs_diff(188) <= 1) && p[3] == 255), "{}x{}: {:?}", l.0, l.1, &l.2[..4]);
    }
}

#[test]
fn linear_filter_smooths_sprites() {
    let dir = gay_test_tmp::dir().join(format!("gay-engine-filter-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // 2x1: black then white.
    let mut img = image::RgbaImage::new(2, 1);
    img.put_pixel(0, 0, image::Rgba([0, 0, 0, 255]));
    img.put_pixel(1, 0, image::Rgba([255, 255, 255, 255]));
    img.save(dir.join("bw.png")).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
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
    let dir = gay_test_tmp::dir().join(format!("gay-engine-font-fallback-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    std::fs::copy(root.join("examples/games/typeset/assets/outfit.ttf"), dir.join("outfit.ttf")).unwrap();
    std::fs::copy(root.join("tests/fonts/cjk-test.ttf"), dir.join("cjk.ttf")).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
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

/// Text in more sizes than one page of the glyph atlas holds (a title that
/// scales up) shows its own letters, and the pages don't pile up.
#[test]
fn many_text_sizes_keep_their_letters() {
    let dir = gay_test_tmp::dir().join(format!("gay-engine-glyph-pages-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    std::fs::copy(root.join("examples/games/typeset/assets/outfit.ttf"), dir.join("outfit.ttf")).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    // A word, then letters below the picture's edge in each of the sizes.
    let shoot = |gpu: &mut Gpu, sizes: std::ops::Range<u32>| {
        let mut view = vec![serde_json::json!({"text": "Sky", "font": "outfit", "size": 24, "x": 4, "y": 2})];
        view.extend(sizes.map(|s| serde_json::json!({"text": "MWQ", "font": "outfit", "size": s, "x": 0, "y": 400})));
        gpu.render_to_image((64, 32), [0.0, 0.0, 0.0, 1.0], &view, None).unwrap()
    };
    let word = shoot(&mut gpu, 0..0);
    assert!(word.pixels().any(|p| p.0[0] > 0), "the word is drawn");
    // Far more than the kept pages in one frame.
    assert!(shoot(&mut gpu, 200..260) == word, "one frame's glyphs share no place");
    assert!(gpu.glyphs.pages.len() > GLYPH_PAGES, "{}", gpu.glyphs.pages.len());
    let slots = gpu.textures.len();
    // New sizes every frame.
    for i in 0..12 {
        assert!(shoot(&mut gpu, 200 + i * 5..205 + i * 5) == word, "frame {i}");
    }
    assert!(gpu.glyphs.pages.len() <= GLYPH_PAGES + 1, "{}", gpu.glyphs.pages.len());
    assert!(shoot(&mut gpu, 200..260) == word);
    assert_eq!(gpu.textures.len(), slots, "the slots of pages let go are used again");
    let _ = std::fs::remove_dir_all(&dir);
}

/// With timestamp queries, every pass of a frame is timed (2D, a 3D
/// scene, post shaders) and the frames come back as GPU ms.
#[test]
fn gpu_timing_counts_frames() {
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    if !gpu.gpu_timing() {
        assert_eq!(gpu.gpu_time_take(true), None);
        gay_test_skip::skip("gpu-timestamps", "no timestamp queries on this adapter");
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

/// A normal-mapped sprite in a lit group is lit by the lights it faces;
/// its normals turn with flips and rotation; a flat normal map under a
/// light right above it, and a normal map outside a lit group, draw as
/// a plain sprite does.
#[test]
fn normal_maps_2d() {
    let dir = gay_test_tmp::dir().join(format!("gay-engine-normals-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fill = |name: &str, c: [u8; 4]| image::RgbaImage::from_pixel(4, 4, image::Rgba(c)).save(dir.join(format!("{name}.png"))).unwrap();
    fill("wall", [255, 255, 255, 255]);
    // Every pixel's surface faces right (+x); and one facing the viewer.
    fill("right", [255, 128, 128, 255]);
    fill("flat", [128, 128, 255, 255]);
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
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
    let dir = gay_test_tmp::dir().join(format!("gay-engine-inval-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let quad = |s: f32| format!("v -{s} -{s} 0\nv {s} -{s} 0\nv {s} {s} 0\nv -{s} {s} 0\nf 1 2 3 4\n");
    std::fs::write(dir.join("a.obj"), quad(1.0)).unwrap();
    std::fs::write(dir.join("b.obj"), quad(1.0)).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, dir.clone())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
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

/// Shaders that read images by name share one bind group a set of images, from
/// frame to frame; a replaced image gets a new one and the old one goes.
#[test]
fn image_bind_groups_are_kept_while_their_images_stay() {
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok((mut gpu, _)) = pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    let solid = |c: [u8; 4]| image::RgbaImage::from_pixel(2, 2, image::Rgba(c));
    gpu.add_image("a", solid([255, 0, 0, 255]));
    gpu.add_image("b", solid([0, 255, 0, 255]));
    let reads = |name: &str| serde_json::json!({"wgsl": "  return vec4<f32>(textureSampleLevel(ys_img0, ys_isamp, in.uv, 0.0).rgb, 1.0);\n", "images": [name]});
    assert_eq!(gpu.set_shaders(&serde_json::json!({"ra": reads("a"), "rb": reads("b")})), Vec::<String>::new());
    let view = serde_json::json!([
        {"rect": [0, 0, 8, 8], "shader": "ra"},
        {"rect": [8, 0, 8, 8], "shader": "rb"},
        {"rect": [16, 0, 8, 8], "shader": "ra"},
        {"camera3d": [0, 0, 5]},
        {"mesh": "cube", "scale": 0.5, "shader": "rb", "unlit": true}
    ]);
    let draw = |gpu: &mut Gpu| {
        let img = gpu.render_to_image((32, 8), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap();
        let mut made: Vec<wgpu::BindGroup> = gpu.image_binds.borrow().made.values().map(|(b, _)| b.clone()).collect();
        made.sort();
        (img, made)
    };
    let (first, made) = draw(&mut gpu);
    assert_eq!(made.len(), 2, "one for each image, in 2D and 3D");
    let (second, again) = draw(&mut gpu);
    assert_eq!(again, made, "the next frame makes none");
    assert!(first == second, "and draws the same");
    gpu.add_image("a", solid([0, 0, 255, 255]));
    let (third, more) = draw(&mut gpu);
    assert_eq!((first.get_pixel(4, 4).0, third.get_pixel(4, 4).0), ([255, 0, 0, 255], [0, 0, 255, 255]), "the replaced image is seen");
    assert_eq!(more.iter().filter(|b| !made.contains(b)).count(), 1);
    let last = (0..=ImageBinds::KEEP).map(|_| draw(&mut gpu).1.len()).last();
    assert_eq!(last, Some(2), "what no frame asks for goes");
}

#[test]
fn from_device_draws_on_a_device_made_elsewhere() {
    let dir = std::env::temp_dir().join(format!("gay-engine-from-device-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let instance = instance();
    let _one_at_a_time = gpu_test_lock();
    let Ok(adapter) = pollster::block_on(instance.request_adapter(&Default::default())) else {
        gay_test_skip::skip("gpu", "no GPU adapter");
        return;
    };
    // The host's device, made as the host likes.
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("host"),
        required_limits: wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .unwrap();
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let (mut gpu, _) = Gpu::from_device(adapter, device, queue, format, dir.clone()).unwrap();
    // The host's own texture: the renderer draws into it and reads nothing back.
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("host target"),
        size: wgpu::Extent3d { width: 4, height: 2, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let target = tex.create_view(&Default::default());
    let view = serde_json::json!([{"rect": [0, 0, 2, 2], "color": [1, 0, 0, 1]}]);
    let problems = gpu.complete(|g| g.render(&target, (4, 2), (4, 2), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None));
    assert!(problems.is_empty(), "{problems:?}");
    let img = gpu.read_image(&tex, (4, 2)).unwrap();
    assert_eq!(img.get_pixel(0, 0).0, [255, 0, 0, 255]);
    assert_eq!(img.get_pixel(3, 1).0, [0, 0, 0, 255]);
    let _ = std::fs::remove_dir_all(&dir);
}
