//! Tests of the pipelines: kept over a change of the shaders, and built
//! behind the frames of a live window (pipes.rs).

use super::*;
use serde_json::{json, Value};

fn gpu() -> Option<Gpu> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    match pollster::block_on(Gpu::new(&instance, None, None, std::env::temp_dir())) {
        Ok((gpu, _)) => Some(gpu),
        Err(_) => {
            gay_test_skip::skip("gpu", "no GPU adapter");
            None
        }
    }
}

/// A renderer that builds behind its frames, past its first one.
fn live_gpu() -> Option<Gpu> {
    let mut gpu = gpu()?;
    gpu.load_in_background();
    if !gpu.pipes.has_thread() {
        // Elsewhere than on Vulkan everything is built up front (`builds_behind`).
        if cfg!(target_os = "linux") {
            gay_test_skip::skip("gpu", "no Vulkan adapter");
        }
        return None;
    }
    window(&mut gpu, &json!([]));
    Some(gpu)
}

/// A shader that draws `c`.
fn solid(c: &str) -> Value {
    json!({"wgsl": format!("  return vec4<f32>({c}, 1.0);\n"), "params": []})
}

/// The middle of a frame as a window shows it, over black.
fn window(gpu: &mut Gpu, view: &Value) -> [u8; 4] {
    let size = (8, 8);
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: 8, height: 8, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: gpu.format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let problems = gpu.render(&tex.create_view(&Default::default()), size, size, [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None);
    assert_eq!(problems, Vec::<String>::new());
    gpu.read_image(&tex, size).unwrap().get_pixel(4, 4).0
}

/// Frames until one waits for nothing: its middle.
fn settled(gpu: &mut Gpu, view: &Value) -> [u8; 4] {
    for _ in 0..3000 {
        let p = window(gpu, view);
        if !gpu.waits_for_pipelines() {
            return p;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the pipelines never came");
}

const BLACK: [u8; 4] = [0, 0, 0, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// In a live window a frame doesn't wait for a new shader: what draws with
/// it is left out until it is built, an edited one draws as before, and a
/// post leaves the picture alone. A picture that is kept waits.
#[test]
fn a_live_window_builds_behind_its_frames() {
    let _one = gpu_test_lock();
    let Some(mut gpu) = live_gpu() else { return };
    let rect = json!([{"rect": [0, 0, 8, 8], "shader": "s"}]);
    assert!(gpu.set_shaders(&json!({"s": solid("1.0, 0.0, 0.0")})).is_empty());
    assert_eq!(window(&mut gpu, &rect), BLACK, "left out");
    assert!(gpu.waits_for_pipelines());
    assert_eq!(settled(&mut gpu, &rect), RED);
    // Edited: as before until the new one is there.
    assert!(gpu.set_shaders(&json!({"s": solid("0.0, 1.0, 0.0")})).is_empty());
    assert_eq!(window(&mut gpu, &rect), RED);
    assert!(gpu.waits_for_pipelines());
    assert_eq!(settled(&mut gpu, &rect), GREEN);
    // Edited twice, the first edit still being built: the last one wins.
    gpu.set_shaders(&json!({"s": solid("1.0, 0.0, 0.0")}));
    window(&mut gpu, &rect);
    gpu.set_shaders(&json!({"s": solid("0.0, 0.0, 1.0")}));
    // ... and until then it draws as it last did, also when another joins.
    assert_ne!(window(&mut gpu, &rect), BLACK);
    gpu.set_shaders(&json!({"a": solid("1.0, 1.0, 1.0"), "s": solid("0.0, 0.0, 1.0")}));
    assert_ne!(window(&mut gpu, &rect), BLACK);
    assert_eq!(settled(&mut gpu, &rect), BLUE);
    // On a mesh, with its back faces left out.
    let cube = json!([{"camera3d": [0, 0, 2]}, {"mesh": "cube", "unlit": true, "shader": "m", "cull": "back"}]);
    gpu.set_shaders(&json!({"m": solid("0.0, 1.0, 0.0")}));
    assert_eq!(window(&mut gpu, &cube), BLACK);
    assert_eq!(settled(&mut gpu, &cube), GREEN);
    // A post, over a green frame.
    let post = json!([{"rect": [0, 0, 8, 8], "color": "#00ff00"}, {"post": "p"}]);
    gpu.set_shaders(&json!({"p": solid("0.0, 0.0, 1.0")}));
    assert_eq!(window(&mut gpu, &post), GREEN);
    assert_eq!(settled(&mut gpu, &post), BLUE);
    // A canvas is drawn once, but again when it left something out.
    let canvas = json!([{"canvas": "c", "size": [8, 8], "draw": [{"rect": [0, 0, 8, 8], "shader": "c"}]}, {"sprite": "c", "x": 0, "y": 0}]);
    gpu.set_shaders(&json!({"c": solid("1.0, 0.0, 0.0")}));
    assert_eq!(window(&mut gpu, &canvas), BLACK);
    assert_eq!(settled(&mut gpu, &canvas), RED);
    // Saved while it still leaves something out: drawn whole first.
    gpu.set_shaders(&json!({"c": solid("0.0, 1.0, 0.0"), "d": solid("0.0, 0.0, 1.0")}));
    let saved = json!([{"canvas": "d", "size": [8, 8], "draw": [{"rect": [0, 0, 8, 8], "shader": "d"}]}, {"sprite": "d", "x": 0, "y": 0}]);
    assert_eq!(window(&mut gpu, &saved), BLACK);
    gpu.finish_canvases((8, 8), saved.as_array().unwrap());
    let png = image::load_from_memory(&gpu.canvas_png("d").unwrap()).unwrap().to_rgba8();
    assert_eq!(png.get_pixel(4, 4).0, BLUE);
    // A post the driver refuses leaves the picture as it is.
    gpu.set_shaders(&json!({"r": solid("1.0, 0.0, 0.0")}));
    gpu.codes[1].fail();
    let refused = json!([{"rect": [0, 0, 8, 8], "color": "#00ff00"}, {"post": "r"}]);
    assert_eq!(settled(&mut gpu, &refused), GREEN);
    // One with feedback, and a picture to keep, wait.
    let feedback = json!([{"canvas": "f", "size": [8, 8], "feedback": true, "draw": [{"rect": [0, 0, 8, 8], "shader": "f"}]}, {"sprite": "f", "x": 0, "y": 0}]);
    gpu.set_shaders(&json!({"f": solid("0.0, 1.0, 0.0")}));
    assert_eq!(window(&mut gpu, &feedback), GREEN);
    gpu.set_shaders(&json!({"s": solid("0.0, 0.2, 1.0")}));
    let kept = gpu.render_to_image((8, 8), [0.0, 0.0, 0.0, 1.0], rect.as_array().unwrap(), None).unwrap();
    assert_eq!(kept.get_pixel(4, 4).0[2], 255);
}

/// A hosted game stays out of its viewport until the shaders of its first
/// picture are built, so the host's own picture is seen there; later ones
/// are left out as in any game.
#[test]
fn a_hosted_game_shows_once_its_shaders_are_built() {
    let _one = gpu_test_lock();
    let Some(mut gpu) = live_gpu() else { return };
    let game = |shader: &str| draw::HostedView {
        view: Arc::new(vec![json!({"rect": [0, 0, 8, 8], "color": "#00ff00"}), json!({"rect": [0, 0, 8, 8], "shader": shader})]),
        before: None,
        size: (8, 8),
        scale: "fit".into(),
        background: json!("#000000"),
        error: None,
        linear: false,
    };
    let view = json!([{"rect": [0, 0, 8, 8], "color": "#0000ff"}, {"viewport": "g", "rect": [0, 0, 8, 8]}]);
    let scoped = |n: &str| format!("{}{n}", draw::scope_prefix("g"));
    gpu.set_shaders(&json!({scoped("a"): solid("1.0, 0.0, 0.0")}));
    gpu.hosted = [("g".to_string(), Arc::new(game("a")))].into();
    assert_eq!(window(&mut gpu, &view), BLUE, "the host's card");
    assert!(gpu.waits_for_pipelines());
    assert_eq!(settled(&mut gpu, &view), RED);
    // Shown once, it stays: only the draw with the new shader is left out.
    gpu.set_shaders(&json!({scoped("a"): solid("1.0, 0.0, 0.0"), scoped("b"): solid("0.0, 0.0, 1.0")}));
    gpu.hosted = [("g".to_string(), Arc::new(game("b")))].into();
    assert_eq!(window(&mut gpu, &view), GREEN);
    assert_eq!(settled(&mut gpu, &view), BLUE);
    // The shader of its post, and of a group it draws into an image, count.
    let into = json!({"group": [{"rect": [0, 0, 8, 8], "shader": "i"}], "into": {"name": "i"}});
    let sprite = json!({"sprite": "i", "x": 0, "y": 0, "w": 8, "h": 8});
    for (view_of, shader, code, shown) in [(json!([{"rect": [0, 0, 8, 8]}, {"post": "p"}]), "p", "1.0, 0.0, 1.0", [255, 0, 255, 255]), (json!([into, sprite]), "i", "0.0, 1.0, 1.0", [0, 255, 255, 255])] {
        gpu.hosted.clear();
        window(&mut gpu, &view);
        gpu.set_shaders(&json!({scoped(shader): solid(code)}));
        gpu.hosted = [("g".to_string(), Arc::new(draw::HostedView { view: Arc::new(view_of.as_array().unwrap().clone()), ..game("a") }))].into();
        assert_eq!(window(&mut gpu, &view), BLUE, "the host's card, for {shader}");
        assert_eq!(settled(&mut gpu, &view), shown, "{shader}");
    }
}

/// What no frame asked for is built too, after what one did, so its first
/// draw later on finds it.
#[test]
fn the_rest_is_built_after_what_is_drawn() {
    let _one = gpu_test_lock();
    let Some(mut gpu) = live_gpu() else { return };
    gpu.set_shaders(&json!({"a": solid("1.0, 0.0, 0.0"), "b": solid("0.0, 1.0, 0.0")}));
    let a = json!([{"rect": [0, 0, 8, 8], "shader": "a"}]);
    assert_eq!(settled(&mut gpu, &a), RED);
    let b = json!([{"rect": [0, 0, 8, 8], "shader": "b"}]);
    let id = gpu.shader_names["b"].0;
    for _ in 0..3000 {
        if gpu.pipes.made.contains_key(&(id, Kind::flat(draw::Blend::Add))) {
            break;
        }
        window(&mut gpu, &a);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(window(&mut gpu, &b), GREEN, "at once");
    assert!(!gpu.waits_for_pipelines());
}

/// A shader that is as it was keeps its pipelines when the table changes
/// around it (a hosted game opens or closes) and under another name; one
/// that changed doesn't, and neither does any after an HDR switch.
#[test]
fn unchanged_shaders_keep_their_pipelines() {
    let _one = gpu_test_lock();
    let Some(mut gpu) = gpu() else { return };
    let (red, green) = (solid("1.0, 0.0, 0.0"), solid("0.0, 1.0, 0.0"));
    // Draws a cube with `name`, its back faces left out, so its `culled` pipeline is made too.
    let draw = |gpu: &mut Gpu, name: &str| {
        let view = json!([{"camera3d": [0, 0, 2]}, {"mesh": "cube", "unlit": true, "shader": name, "cull": "back"}]);
        gpu.render_to_image((8, 8), [0.0, 0.0, 0.0, 1.0], view.as_array().unwrap(), None).unwrap().get_pixel(4, 4).0
    };
    let made = |gpu: &Gpu, name: &str| {
        let id = gpu.shader_names[name].0;
        let blend = draw::Blend::Alpha;
        let kinds = [Kind::flat(blend), Kind::mesh(blend, draw::Cull::None), Kind::mesh(blend, draw::Cull::Back)];
        kinds.map(|k| gpu.pipes.made[&(id, k)].clone())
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

/// In the browser WebGL2 goes through naga, which has to take the line too.
#[test]
fn naga_takes_the_line_that_lets_branches_read() {
    let src = "@group(0) @binding(0) var t: texture_2d<f32>;\n@group(0) @binding(1) var s: sampler;\n@fragment fn fs(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {\n    if (uv.x > 0.5) { return textureSample(t, s, uv); }\n    return vec4<f32>(0.0);\n}\n";
    assert_eq!(shaders::validate_wgsl(&format!("{}{src}", pipes::LET_BRANCHES_READ)), Ok(()));
}

/// A particle system whose one particle covers the frame's middle.
fn dot() -> Value {
    json!({"dot": {
        "spawn": [{"burst": 1}],
        "init": [{"life": [9, 9]}, {"size": 6}],
        "output": [{"shape": "rect"}]}})
}

fn particle_pipes(gpu: &Gpu) -> usize {
    gpu.pipes.made.keys().filter(|(id, _)| *id == PARTICLE_SHADER).count()
}

/// Nothing waits for the particles' pipelines in a live window: the CPU
/// draws them until the thread has built them, which it does as soon as the
/// game has a system, drawn or not.
#[test]
fn particles_are_drawn_while_their_pipelines_are_built() {
    let _one = gpu_test_lock();
    let Some(mut gpu) = live_gpu() else { return };
    gpu.gpu_particles = true;
    let view = json!([{"particles": "dot", "t": 1, "x": 4, "y": 4}]);
    assert!(gpu.set_shaders(&json!({"s": solid("1.0, 0.0, 0.0")})).is_empty());
    gpu.set_particles(&dot());
    assert_eq!(window(&mut gpu, &view), [255; 4], "the CPU's");
    assert_eq!(particle_pipes(&gpu), 0);
    let built = |gpu: &mut Gpu| {
        for _ in 0..3000 {
            window(gpu, &json!([]));
            if particle_pipes(gpu) == draw::Blend::ALL.len() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the pipelines never came");
    };
    built(&mut gpu);
    assert_eq!(window(&mut gpu, &view), [255; 4], "the GPU's");
    // Another format needs its own.
    gpu.set_hdr(true);
    assert_eq!(particle_pipes(&gpu), 0);
    window(&mut gpu, &view);
    built(&mut gpu);
}

/// A driver that can't build them leaves the particles to the CPU.
#[test]
fn particles_the_driver_refuses_stay_on_the_cpu() {
    let _one = gpu_test_lock();
    let Some(mut gpu) = live_gpu() else { return };
    gpu.gpu_particles = true;
    gpu.particle_gpu().code.fail();
    gpu.set_particles(&dot());
    let view = json!([{"particles": "dot", "t": 1, "x": 4, "y": 4}]);
    for _ in 0..3 {
        assert_eq!(window(&mut gpu, &view), [255; 4]);
    }
    assert_eq!(particle_pipes(&gpu), 0);
}

/// Where nothing builds behind the frames they are built with the game's
/// systems, before one is drawn; a game without any never builds them.
#[test]
fn particle_pipelines_come_with_the_systems() {
    let _one = gpu_test_lock();
    let Some(mut gpu) = gpu() else { return };
    gpu.gpu_particles = true;
    gpu.set_particles(&json!({}));
    assert!(gpu.set_shaders(&json!({"s": solid("1.0, 0.0, 0.0")})).is_empty());
    assert_eq!(particle_pipes(&gpu), 0);
    gpu.set_particles(&dot());
    assert_eq!(particle_pipes(&gpu), draw::Blend::ALL.len());
}
