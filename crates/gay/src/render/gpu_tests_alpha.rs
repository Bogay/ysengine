//! A group's `alpha`: drawn as one layer shown at that opacity (crates/gay-render/src/draw/alpha.rs).

use gay_render::gpu::*;
use serde_json::{Value, json};

/// 8-bit sRGB of linear light `x`, the way the target encodes a blend.
fn enc(x: f32) -> u8 {
    let s = if x <= 0.0031308 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round() as u8
}

fn near(got: [u8; 4], want: [u8; 3], what: &str) {
    assert!(got[3] == 255 && got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 3), "{what}: {got:?} want {want:?}");
}

fn rect(x: i32, y: i32, w: i32, h: i32, c: [f32; 3]) -> Value {
    json!({"rect": [x, y, w, h], "color": [c[0], c[1], c[2], 1]})
}

#[test]
fn group_alpha_fades_the_group_as_one_layer() {
    let _guard = gay_core::ys::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("gay-engine-alpha-{}", std::process::id()));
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
    let shot = |gpu: &mut Gpu, view: Vec<Value>| gpu.render_to_image((16, 8), [0.0, 0.0, 0.0, 1.0], &view, None).unwrap();
    let (red, green, blue) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
    let bg = rect(0, 0, 16, 8, blue);
    // Half of a colour over blue, in linear light.
    let half = enc(0.5);

    // (a) Overlapping shapes don't show through each other: the overlap is
    // the top one at 50% over the background, not three layers.
    let group = json!({"group": [rect(0, 0, 8, 8, red), rect(4, 0, 8, 8, green)], "alpha": 0.5});
    let img = shot(&mut gpu, vec![bg.clone(), group]);
    near(img.get_pixel(2, 4).0, [half, 0, half], "red alone");
    near(img.get_pixel(6, 4).0, [0, half, half], "the overlap: green over blue only");
    near(img.get_pixel(10, 4).0, [0, half, half], "green alone");
    near(img.get_pixel(14, 4).0, [0, 0, 255], "outside");
    // Alpha 1 or none draws as ever.
    for g in [json!({"group": [rect(0, 0, 8, 8, red)], "alpha": 1}), json!({"group": [rect(0, 0, 8, 8, red)]})] {
        near(shot(&mut gpu, vec![bg.clone(), g]).get_pixel(2, 4).0, [255, 0, 0], "opaque");
    }

    // (b) Shaders, sprites (tinted or not) and text fade too.
    let img = shot(&mut gpu, vec![bg.clone(), json!({"group": [{"rect": [0, 0, 8, 8], "shader": "blue"}], "alpha": 0.5}), rect(8, 0, 8, 8, red)]);
    near(img.get_pixel(2, 4).0, [0, 0, 255], "blue shader over blue");
    let red_bg = rect(0, 0, 16, 8, red);
    let img = shot(&mut gpu, vec![red_bg.clone(), json!({"group": [{"rect": [0, 0, 8, 8], "shader": "blue"}], "alpha": 0.5})]);
    near(img.get_pixel(2, 4).0, [half, 0, half], "shader");
    let canvas = json!({"canvas": "c", "size": [8, 8], "background": [0, 1, 0, 1], "draw": []});
    let sprite = json!({"sprite": "c", "x": 0, "y": 0, "w": 8, "h": 8});
    let img = shot(&mut gpu, vec![canvas.clone(), red_bg.clone(), json!({"group": [sprite], "alpha": 0.5})]);
    near(img.get_pixel(2, 4).0, [half, half, 0], "sprite");
    let tinted = json!({"sprite": "c", "x": 0, "y": 0, "w": 8, "h": 8, "color": [1, 1, 1, 0.5]});
    let img = shot(&mut gpu, vec![canvas, red_bg.clone(), json!({"group": [tinted], "alpha": 0.5})]);
    near(img.get_pixel(2, 4).0, [enc(0.75), enc(0.25), 0], "tinted sprite: 0.5 * 0.5");
    let text = |a: f64| vec![json!({"group": [{"text": "MMMM", "x": 0, "y": 0, "size": 8, "color": "white"}], "alpha": a})];
    let top = |img: &image::RgbaImage| img.pixels().map(|p| p.0[0]).max().unwrap();
    let (full, faded) = (top(&shot(&mut gpu, text(1.0))), top(&shot(&mut gpu, text(0.5))));
    assert!(full >= 250 && faded.abs_diff(half) <= 3, "text {full} {faded}");

    // (c) Nested alpha groups multiply: 0.5 inside 0.5 is 0.25.
    let inner = json!({"group": [rect(0, 0, 8, 8, red)], "alpha": 0.5});
    let img = shot(&mut gpu, vec![bg.clone(), json!({"group": [inner], "alpha": 0.5})]);
    near(img.get_pixel(2, 4).0, [enc(0.25), 0, enc(0.75)], "nested");

    // (d) Alpha 0 draws nothing.
    near(shot(&mut gpu, vec![bg.clone(), json!({"group": [rect(0, 0, 8, 8, red)], "alpha": 0})]).get_pixel(2, 4).0, [0, 0, 255], "alpha 0");

    // (e) A clip still clips the layer.
    let g = json!({"group": [rect(0, 0, 16, 8, red)], "alpha": 0.5, "clip": [0, 0, 8, 8]});
    let img = shot(&mut gpu, vec![bg.clone(), g]);
    near(img.get_pixel(2, 4).0, [half, 0, half], "inside the clip");
    near(img.get_pixel(12, 4).0, [0, 0, 255], "outside the clip");
    // Scale and rotation move what is inside, the layer fades as one.
    let g = json!({"group": [rect(0, 0, 4, 4, red), rect(2, 0, 4, 4, green)], "alpha": 0.5, "scale": 2});
    let img = shot(&mut gpu, vec![bg.clone(), g]);
    near(img.get_pixel(2, 2).0, [half, 0, half], "scaled");
    near(img.get_pixel(6, 2).0, [0, half, half], "scaled overlap");
    near(img.get_pixel(14, 2).0, [0, 0, 255], "beyond");
    let g = json!({"group": [rect(0, 0, 4, 8, red)], "alpha": 0.5, "x": 8, "rot": std::f64::consts::FRAC_PI_2});
    let img = shot(&mut gpu, vec![bg.clone(), g]);
    near(img.get_pixel(4, 2).0, [half, 0, half], "rotated");
    near(img.get_pixel(4, 6).0, [0, 0, 255], "rotated, outside");
    // blend: add adds the faded layer.
    let g = json!({"group": [rect(0, 0, 8, 8, red)], "alpha": 0.5, "blend": "add"});
    near(shot(&mut gpu, vec![bg.clone(), g]).get_pixel(2, 4).0, [half, 0, 255], "add");

    // (f) `into` ignores alpha, even 0: the image is made and drawn at full strength.
    let into = json!({"group": [rect(0, 0, 8, 8, red)], "into": "img", "alpha": 0});
    let img = shot(&mut gpu, vec![bg.clone(), into, json!({"sprite": "img", "x": 8, "y": 0})]);
    near(img.get_pixel(2, 4).0, [0, 0, 255], "into draws nothing where it stands");
    near(img.get_pixel(10, 4).0, [255, 0, 0], "into at alpha 0");

    // (g) An unlit alpha group in a lit group keeps its light: the lit rect is lit.
    let lamp = json!({"group": [{"light2d": [4, 4], "radius": 20}], "unlit": true, "alpha": 0.5});
    let lit = json!({"group": [lamp, {"rect": [0, 0, 8, 8], "color": [1, 1, 1, 1]}], "ambient": "black"});
    let img = shot(&mut gpu, vec![lit]);
    assert!(img.get_pixel(4, 4).0[0] > 100, "lit by the lamp: {:?}", img.get_pixel(4, 4));

    // (h) One plain shape fades the same as a layer would.
    let g = json!({"group": [rect(0, 0, 8, 8, red)], "alpha": 0.5});
    near(shot(&mut gpu, vec![bg, g]).get_pixel(2, 4).0, [half, 0, half], "one rect");
    let _ = std::fs::remove_dir_all(&dir);
}
